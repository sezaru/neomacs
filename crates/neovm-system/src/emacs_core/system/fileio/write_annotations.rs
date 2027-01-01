//! The annotations `write-region` intersperses with the text
//! (GNU `build_annotations` and `a_write`, src/fileio.c).

use neovm_edit::buffer::{CharLen, CharPos0, CharRange, LispCharPos1};
use neovm_edit::emacs_core::textprop::TextPropertyTable;
use neovm_eval::emacs_core::builtins::{builtin_car_1, builtin_cdr_1, builtin_setcdr_2};
use neovm_eval::emacs_core::eval::{Context, SpecpdlRootSlot};
use neovm_value::error::{EvalResult, Flow};
use neovm_value::heap_types::LispString;
use neovm_value::value::Value;

/// The merged annotation list.
///
/// This is the Lisp list itself. Annotation functions see it in
/// `write-region-annotations-so-far`, and merging relinks the conses that the
/// functions returned, as GNU's `merge` does. Elements are read when the text
/// is written, so an element of the wrong type matters only if it is reached.
pub(super) struct WriteAnnotations(SpecpdlRootSlot);

impl WriteAnnotations {
    pub(super) fn new(eval: &mut Context) -> Self {
        Self(eval.push_specpdl_root_slot(Value::NIL))
    }

    pub(super) fn clear(&self, eval: &mut Context) {
        eval.set_specpdl_root_slot(&self.0, Value::NIL);
    }

    /// Show the list to the next annotation function.
    pub(super) fn publish(&self, eval: &mut Context) {
        let list = eval.specpdl_root_value(&self.0);
        eval.set_variable("write-region-annotations-so-far", list);
    }

    pub(super) fn merge(&self, eval: &mut Context, newer: Value) -> Result<(), Flow> {
        let roots = eval.save_specpdl_roots();
        let older = eval.specpdl_root_value(&self.0);
        let merged = merge(eval, older, newer);
        eval.restore_specpdl_roots(roots);
        eval.set_specpdl_root_slot(&self.0, merged?);
        Ok(())
    }

    pub(super) fn is_empty(&self, eval: &Context) -> bool {
        eval.specpdl_root_value(&self.0).is_nil()
    }

    /// GNU `a_write` over SOURCE, the text from START to END.
    ///
    /// The first element whose position is not in the text that is left ends
    /// the annotations. So does an element without a position. A list that is
    /// neither nil nor a cons writes nothing at all.
    pub(super) fn intersperse(
        &self,
        eval: &Context,
        source: LispString,
        start: LispCharPos1,
        end: LispCharPos1,
    ) -> LispString {
        if self.is_empty(eval) {
            return source;
        }
        let start = start.as_i64();
        let end = end.as_i64();
        let mut inserted = Vec::new();
        let mut position = start;
        let mut rest = eval.specpdl_root_value(&self.0);
        while rest.is_cons() {
            let annotation = rest.cons_car();
            let next = annotation
                .is_cons()
                .then(|| annotation.cons_car().as_fixnum())
                .flatten()
                .filter(|next| (position..=end).contains(next));
            let Some(next) = next else {
                break;
            };
            position = next;
            let offset = usize::try_from(position - start)
                .expect("a position in the text is not before its start")
                .min(source.schars());
            inserted.push((offset, annotation.cons_cdr()));
            rest = rest.cons_cdr();
        }
        let with_end = rest.is_nil() || rest.is_cons();

        let texts = || {
            inserted
                .iter()
                .filter_map(|(_, text)| text.as_lisp_string())
        };
        let mut mixture = TextMixture {
            multibyte: source.is_multibyte() || texts().any(LispString::is_multibyte),
            bytes: Vec::with_capacity(
                source.sbytes() + texts().map(LispString::sbytes).sum::<usize>() + 1,
            ),
            chars: 0,
            properties: TextPropertyTable::new(),
        };
        let (mut bytes, mut chars) = (0, 0);
        for &(char_end, ref text) in &inserted {
            let byte_end = if source.is_multibyte() {
                bytes
                    + neovm_value::emacs_char::char_to_byte_pos(
                        &source.as_bytes()[bytes..],
                        char_end - chars,
                    )
            } else {
                char_end
            };
            mixture.push(&source, bytes..byte_end, chars..char_end);
            (bytes, chars) = (byte_end, char_end);
            if let Some(text) = text.as_lisp_string() {
                mixture.push(text, 0..text.sbytes(), 0..text.schars());
            }
        }
        if with_end {
            mixture.push(&source, bytes..source.sbytes(), chars..source.schars());
        }
        mixture.finish()
    }
}

/// A string made of parts of others.
struct TextMixture {
    multibyte: bool,
    bytes: Vec<u8>,
    chars: usize,
    properties: TextPropertyTable,
}

impl TextMixture {
    fn push(
        &mut self,
        text: &LispString,
        bytes: std::ops::Range<usize>,
        chars: std::ops::Range<usize>,
    ) {
        let part = &text.as_bytes()[bytes];
        if self.multibyte && !text.is_multibyte() {
            self.bytes
                .extend_from_slice(&neovm_value::emacs_char::str_to_multibyte(part));
        } else {
            self.bytes.extend_from_slice(part);
        }
        if let Some(properties) = text.intervals().as_table() {
            self.properties.append_source_slice_at_char_offset(
                properties,
                CharRange::new(CharPos0::new(chars.start), CharPos0::new(chars.end)),
                CharLen::new(self.chars),
            );
        }
        self.chars += chars.len();
    }

    fn finish(self) -> LispString {
        let text = if self.multibyte {
            LispString::from_emacs_bytes_with_chars(self.bytes, self.chars)
        } else {
            LispString::from_unibyte(self.bytes)
        };
        if self.properties.is_empty() {
            text
        } else {
            text.with_text_properties(self.properties)
        }
    }
}

/// GNU `merge` (src/fns.c) with `car-less-than-car`: relink two lists into
/// one. An element of NEWER precedes an element of OLDER at the same position.
fn merge(eval: &mut Context, older: Value, newer: Value) -> EvalResult {
    let older = eval.push_specpdl_root_slot(older);
    let newer = eval.push_specpdl_root_slot(newer);
    let head = eval.push_specpdl_root_slot(Value::NIL);
    let last = eval.push_specpdl_root_slot(Value::NIL);
    loop {
        let old = eval.specpdl_root_value(&older);
        let new = eval.specpdl_root_value(&newer);
        // One list is used up: the other one is the end of the result.
        if old.is_nil() || new.is_nil() {
            let remainder = if old.is_nil() { new } else { old };
            let end = eval.specpdl_root_value(&last);
            if end.is_nil() {
                return Ok(remainder);
            }
            builtin_setcdr_2(eval, end, remainder)?;
            return Ok(eval.specpdl_root_value(&head));
        }
        let left = builtin_car_1(eval, old)?;
        let right = builtin_car_1(eval, new)?;
        let source = if eval
            .funcall_general(Value::symbol("car-less-than-car"), vec![left, right])?
            .is_truthy()
        {
            &older
        } else {
            &newer
        };
        let taken = eval.specpdl_root_value(source);
        let rest = builtin_cdr_1(eval, taken)?;
        eval.set_specpdl_root_slot(source, rest);
        let end = eval.specpdl_root_value(&last);
        if end.is_nil() {
            eval.set_specpdl_root_slot(&head, taken);
        } else {
            builtin_setcdr_2(eval, end, taken)?;
        }
        eval.set_specpdl_root_slot(&last, taken);
    }
}
