//! `translate-region-internal`: GNU `Ftranslate_region_internal`.
//!
//! The text is changed character by character, never as one block, so that
//! everything attached to it (text properties, markers, overlays, point) stays
//! where it was.

use super::{
    after_change_functions_symbol, buffer_has_overlays, hook_symbol_value_truthy,
    live_edit_range_for_chars, normalize_current_buffer_region_bounds_in_manager,
    signal_after_text_change, signal_before_text_change,
};
use crate::buffer::{
    Buffer, BufferId, CharLen, CharPos0, CharRange, EmacsByteLen, EmacsBytePos, ModificationPermit,
    TextChange, TextEditRange, TextExtent,
};
use crate::emacs_core::edit_host::EditHost;
use neovm_value::chartab::{builtin_char_table_subtype, ct_lookup_with_symbols, is_char_table};
use neovm_value::emacs_char::{
    MAX_CHAR, MAX_MULTIBYTE_LENGTH, byte8_to_char, char_string, string_char,
};
use neovm_value::error::{EvalResult, Flow, signal};
use neovm_value::heap_types::LispString;
use neovm_value::tagged::SymbolMode;
use neovm_value::value::Value;

/// TABLE, with a string's characters in the representation of the buffer.
enum Table {
    Codes(Vec<u32>),
    Chars(Value, SymbolMode),
}

/// What a table makes of the text at one place.
struct Translation {
    /// How much text it replaces.
    old: TextExtent,
    new: Vec<u8>,
    new_chars: usize,
    multibyte: bool,
    /// Whether it is one character for one of the same length.
    in_place: bool,
}

struct Translator {
    table: Table,
    multibyte: bool,
}

impl Translator {
    fn char_at(&self, text: &[u8]) -> (u32, usize) {
        if self.multibyte {
            let (code, len) = string_char(text);
            (code.code(), len.max(1))
        } else {
            (u32::from(text[0]), 1)
        }
    }

    fn push_char(&self, code: u32, out: &mut Vec<u8>) {
        if self.multibyte {
            let mut buf = [0u8; MAX_MULTIBYTE_LENGTH];
            let len = char_string(code, &mut buf);
            out.extend_from_slice(&buf[..len]);
        } else {
            out.push(code as u8);
        }
    }

    /// The text of TO: a character or a vector of characters.
    fn text_of(&self, to: Value) -> (Vec<u8>, usize) {
        let codes: Vec<u32> = match to.as_vector_data() {
            Some(items) => items
                .iter()
                .filter_map(|item| character_code(&item))
                .collect(),
            None => character_code(&to).into_iter().collect(),
        };
        let mut out = Vec::with_capacity(codes.len());
        for &code in &codes {
            self.push_char(code, &mut out);
        }
        (out, codes.len())
    }

    fn one_for_one(&self, old: u32, old_len: usize, new: u32) -> Option<Translation> {
        if old == new {
            return None;
        }
        let mut text = Vec::with_capacity(MAX_MULTIBYTE_LENGTH);
        self.push_char(new, &mut text);
        Some(Translation {
            old: TextExtent::new(CharLen::new(1), EmacsByteLen::new(old_len)),
            in_place: text.len() == old_len,
            new: text,
            new_chars: 1,
            multibyte: self.multibyte,
        })
    }

    /// GNU `check_translation`: the first element of the alist
    /// `(([FROM-CHAR ...] . TO) ...)` whose characters begin `text`.
    fn sequence(&self, text: &[u8], alist: Value) -> Option<Translation> {
        let mut rest = alist;
        while rest.is_cons() {
            let element = rest.cons_car();
            rest = rest.cons_cdr();
            if !element.is_cons() {
                continue;
            }
            let from = element.cons_car();
            let Some(from) = from.as_vector_data() else {
                continue;
            };
            let mut len = 0;
            let matches = from.iter().all(|item| {
                len < text.len() && {
                    let (code, step) = self.char_at(&text[len..]);
                    len += step;
                    item.as_fixnum() == Some(i64::from(code))
                }
            });
            if matches && !from.is_empty() {
                let old = TextExtent::new(CharLen::new(from.len()), EmacsByteLen::new(len));
                let (new, new_chars) = self.text_of(element.cons_cdr());
                return Some(Translation {
                    old,
                    new,
                    new_chars,
                    multibyte: self.multibyte,
                    in_place: false,
                });
            }
        }
        None
    }

    fn at(&self, text: &[u8]) -> Result<Option<Translation>, Flow> {
        let (code, len) = self.char_at(text);
        let (table, mode) = match &self.table {
            Table::Codes(codes) => {
                return Ok(codes
                    .get(code as usize)
                    .and_then(|&new| self.one_for_one(code, len, new)));
            }
            Table::Chars(table, mode) => (table, *mode),
        };
        let to = ct_lookup_with_symbols(table, i64::from(code), mode)?;
        if let Some(new) = character_code(&to) {
            return Ok(self.one_for_one(code, len, new));
        }
        if to.is_vector() {
            let (new, new_chars) = self.text_of(to);
            return Ok(Some(Translation {
                old: TextExtent::new(CharLen::new(1), EmacsByteLen::new(len)),
                new,
                new_chars,
                multibyte: self.multibyte,
                in_place: false,
            }));
        }
        Ok(self.sequence(text, to))
    }
}

fn character_code(value: &Value) -> Option<u32> {
    let code = u32::try_from(value.as_fixnum()?).ok()?;
    (code <= MAX_CHAR).then_some(code)
}

/// The rest of the region: a copy of its text, good until Lisp edits it, and
/// the place reached.
struct Rest {
    text: Vec<u8>,
    at: usize,
    byte: EmacsBytePos,
    char: CharPos0,
    end: CharPos0,
}

impl Rest {
    fn read(buf: &Buffer, start: CharPos0, end: CharPos0) -> Self {
        let range = live_edit_range_for_chars(buf, CharRange::new(start.min(end), end));
        Self {
            text: buf.buffer_substring_bytes_range(range.byte_range()),
            at: 0,
            byte: range.byte_start(),
            char: range.char_start(),
            end: range.char_end(),
        }
    }

    fn read_again(&mut self, host: &mut impl EditHost, buffer_id: BufferId) -> Result<(), Flow> {
        let (edit, _vars) = host.edit_and_vars();
        let buf = edit.buffers.get(buffer_id).ok_or_else(deleted_buffer)?;
        *self = Self::read(buf, self.char, self.end);
        Ok(())
    }

    /// Step over `old`, in whose place the buffer now has `new`.
    fn pass(&mut self, old: TextExtent, new: TextExtent) {
        self.at += old.emacs_bytes().get();
        self.byte = self.byte.add_len(new.emacs_bytes());
        self.char = self.char.add_len(new.chars());
        self.end = CharPos0::new(self.end.get() + new.chars().get() - old.chars().get());
    }

    /// Go to the next text that `translator` changes.
    fn next(&mut self, translator: &Translator) -> Result<Option<Translation>, Flow> {
        while self.at < self.text.len() {
            if let Some(found) = translator.at(&self.text[self.at..])? {
                return Ok(Some(found));
            }
            let (_, len) = translator.char_at(&self.text[self.at..]);
            let same = TextExtent::new(CharLen::new(1), EmacsByteLen::new(len));
            self.pass(same, same);
        }
        Ok(None)
    }

    /// Change one character in the copy; the buffer follows in
    /// [`InPlace::write`].
    fn overwrite(&mut self, found: &Translation, batch: &mut Option<InPlace>) {
        let batch = batch.get_or_insert_with(|| InPlace {
            text_start: self.at,
            changes: Vec::new(),
        });
        batch.changes.push(TextEditRange::from_start_extent(
            self.byte, self.char, found.old,
        ));
        self.text[self.at..self.at + found.new.len()].copy_from_slice(&found.new);
        self.pass(found.old, found.old);
    }

    fn replace(
        &mut self,
        host: &mut impl EditHost,
        buffer_id: BufferId,
        found: Translation,
    ) -> Result<(), Flow> {
        let mut range = TextEditRange::from_start_extent(self.byte, self.char, found.old);
        let new = if found.multibyte {
            LispString::from_emacs_bytes(found.new)
        } else {
            LispString::from_unibyte(found.new)
        };
        let extent = super::lisp_string_text_extent(&new);
        let start = tick(host, buffer_id);
        let permit = signal_before_text_change(host, TextChange::new(range, extent))?;
        let mut edited = tick(host, buffer_id) != start;
        let (edit, _vars) = host.edit_and_vars();
        if edited {
            let buf = edit.buffers.get(buffer_id).ok_or_else(deleted_buffer)?;
            range = live_edit_range_for_chars(buf, range.char_range());
        }
        let extent = edit
            .buffers
            .replace_measured(&permit, range, &new)
            .ok_or_else(deleted_buffer)?;
        let written = tick(host, buffer_id);
        signal_after_text_change(host, TextChange::new(range, extent))?;
        edited |= tick(host, buffer_id) != written;
        self.pass(found.old, extent);
        if edited {
            self.read_again(host, buffer_id)?;
        }
        Ok(())
    }
}

/// Changes of one character for another of its length, not yet in the buffer.
struct InPlace {
    text_start: usize,
    changes: Vec<TextEditRange>,
}

impl InPlace {
    fn write(
        self,
        host: &mut impl EditHost,
        permit: &ModificationPermit,
        rest: &mut Rest,
    ) -> Result<(), Flow> {
        let (Some(first), Some(last)) = (self.changes.first(), self.changes.last()) else {
            return Ok(());
        };
        let range = TextEditRange::from_start_end(first.start_anchor(), last.end_anchor());
        let text = &rest.text[self.text_start..self.text_start + range.byte_len().get()];
        let (edit, _vars) = host.edit_and_vars();
        edit.buffers
            .rewrite_characters_in_place(permit, range, text.to_vec(), self.changes)
            .ok_or_else(deleted_buffer)?;
        let written = tick(host, permit.buffer_id());
        signal_after_text_change(host, TextChange::unchanged_extent(range))?;
        if tick(host, permit.buffer_id()) != written {
            rest.read_again(host, permit.buffer_id())?;
        }
        Ok(())
    }
}

fn tick(host: &mut impl EditHost, buffer_id: BufferId) -> Option<i64> {
    let (edit, _vars) = host.edit_and_vars();
    edit.buffers
        .get(buffer_id)
        .map(|buf| buf.chars_modified_tick())
}

fn deleted_buffer() -> Flow {
    signal("error", vec![Value::string("Selecting deleted buffer")])
}

/// `(translate-region-internal START END TABLE)`
///
/// TABLE is a string (character N of it is what character N becomes) or a
/// char-table whose purpose is `translation-table`, whose values are
/// characters, vectors of characters and `(([FROM-CHAR ...] . TO) ...)`.
/// Returns the number of characters changed.
#[doc(hidden)]
pub fn builtin_translate_region_internal<H: EditHost>(
    host: &mut H,
    start: Value,
    end: Value,
    table: Value,
) -> EvalResult {
    let roots = host.save_specpdl_roots();
    host.push_specpdl_root(table);
    let changed = translate_region(host, start, end, table);
    host.restore_specpdl_roots(roots);
    changed
}

fn translate_region<H: EditHost>(
    host: &mut H,
    start: Value,
    end: Value,
    table: Value,
) -> EvalResult {
    let not_a_table = || signal("error", vec![Value::string("Not a translation table")]);
    let mode = host.symbol_mode();
    let string = host.lisp_string(table).map(|s| {
        (
            neovm_value::strings_core::lisp_string_char_codes(&s),
            s.is_multibyte(),
        )
    });
    if string.is_none()
        && !(is_char_table(&table)
            && neovm_value::value::eq_value_swp(
                &builtin_char_table_subtype(table)?,
                &Value::symbol("translation-table"),
                matches!(mode, SymbolMode::Positioned),
            ))
    {
        return Err(not_a_table());
    }

    let (edit, _vars) = host.edit_and_vars();
    let (buffer_id, region) =
        normalize_current_buffer_region_bounds_in_manager(&edit.buffers, &start, &end)?;
    if region.is_empty() {
        return Ok(Value::fixnum(0));
    }
    let buf = edit.buffers.get(buffer_id).ok_or_else(deleted_buffer)?;
    let multibyte = buf.get_multibyte();
    let region = buf.edit_range_for_emacs_byte_range(region);
    let table = match string {
        None => Table::Chars(table, mode),
        Some((codes, table_multibyte)) => Table::Codes(match (multibyte, table_multibyte) {
            // A byte that equals the code it is for means no change, also where
            // the character is Latin and not a raw byte.
            (true, false) => (0..)
                .zip(codes)
                .map(|(from, code)| match code {
                    0x80.. if code != from => byte8_to_char(code as u8),
                    _ => code,
                })
                .collect(),
            (false, true) => codes
                .into_iter()
                .map(|code| u32::from(code as u8))
                .collect(),
            _ => codes,
        }),
    };
    let translator = Translator { table, multibyte };

    let mut rest = Rest::read(buf, region.char_start(), region.char_end());
    if rest.next(&translator)?.is_none() {
        return Ok(Value::fixnum(0));
    }
    let before = tick(host, buffer_id);
    let permit = signal_before_text_change(host, TextChange::unchanged_extent(region))?;
    if tick(host, buffer_id) != before {
        rest.char = region.char_start();
        rest.read_again(host, buffer_id)?;
    }

    // GNU reports every character changed in place on its own. With nobody
    // listening, neighbouring ones are written together.
    let heard = hook_symbol_value_truthy(host, after_change_functions_symbol())
        || buffer_has_overlays(host, buffer_id);
    let mut changed = 0;
    let mut pending: Option<InPlace> = None;
    loop {
        let next = rest.next(&translator)?;
        let in_place = next.as_ref().filter(|found| found.in_place);
        if let Some(found) = in_place {
            rest.overwrite(found, &mut pending);
            changed += 1;
            if !heard {
                continue;
            }
        }
        if let Some(batch) = pending.take() {
            batch.write(host, &permit, &mut rest)?;
        }
        match next {
            None => return Ok(Value::fixnum(changed)),
            Some(found) if !found.in_place => {
                changed += found.new_chars as i64;
                rest.replace(host, buffer_id, found)?;
            }
            Some(_) => {}
        }
    }
}
