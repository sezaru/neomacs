//! Search and regex builtins for the Elisp interpreter.
//!
//! Pure builtins:
//! - `string-match`, `string-match-p`, `regexp-quote`
//! - `match-beginning`, `match-end`, `match-data`, `set-match-data`
//! - `looking-at`, `looking-at-p`, `replace-regexp-in-string`
//!
//! Eval-dependent builtins:
//! - `search-forward`, `search-backward`
//! - `re-search-forward`, `re-search-backward`
//! - `posix-search-forward`, `posix-search-backward`
//! - `replace-match`
//! - `word-search-forward`, `word-search-backward`

use super::regex::{LispMatchPosition, SliceByteRange};
use neovm_edit::buffer::{EmacsBytePos, EmacsByteRange};
use neovm_value::error::LispCondition;
use neovm_value::error::{EvalResult, Flow, signal};
use neovm_value::error::{expect_args, expect_fixnum};
use neovm_value::value::ValueKind;
use neovm_value::value::positions::CharLen;
use neovm_value::value::text_props::{
    PropertyPlistApplication, ShiftedTextPropertySource, TextPropertyTable,
};
use neovm_value::value::*;
use std::borrow::Cow;

// ---------------------------------------------------------------------------
// Argument helpers
// ---------------------------------------------------------------------------

#[inline]
fn buffer_match_char_pos_to_byte_pos(
    buf: &neovm_edit::buffer::Buffer,
    lisp_char_pos: LispMatchPosition,
) -> EmacsBytePos {
    buf.char_pos_to_emacs_byte_pos_clamped(lisp_char_pos.zero_based())
}

#[allow(dead_code)] // grandfathered when dead_code lint was enabled; delete or wire up
fn expect_int(val: &Value) -> Result<i64, Flow> {
    match val.kind() {
        ValueKind::Fixnum(n) => Ok(n),
        _other => Err(signal(
            LispCondition::WrongTypeArgument,
            vec![Value::symbol("integerp"), *val],
        )),
    }
}

#[allow(dead_code)] // grandfathered when dead_code lint was enabled; delete or wire up
fn expect_integer_or_marker(val: &Value) -> Result<i64, Flow> {
    match val.kind() {
        ValueKind::Fixnum(n) => Ok(n),
        _other => Err(signal(
            LispCondition::WrongTypeArgument,
            vec![Value::symbol("integer-or-marker-p"), *val],
        )),
    }
}

/// See `builtins::expect_lisp_string`: the borrow is tied to VAL's place, not
/// to `'static` (DIVERGENCES.md 163).
#[cfg_attr(feature = "test-support", visibility::make(pub))]
fn expect_lisp_string(val: &Value) -> Result<&neovm_value::heap_types::LispString, Flow> {
    val.as_lisp_string().ok_or_else(|| {
        signal(
            LispCondition::WrongTypeArgument,
            vec![Value::symbol("stringp"), *val],
        )
    })
}

fn cloned_lisp_string_value(string: &neovm_value::heap_types::LispString) -> Value {
    Value::heap_string(string.clone())
}

fn regexp_special_byte(byte: u8) -> bool {
    matches!(byte, b'.' | b'*' | b'+' | b'?' | b'[' | b'^' | b'$' | b'\\')
}

fn regexp_quote_lisp_string(
    input: &neovm_value::heap_types::LispString,
) -> neovm_value::heap_types::LispString {
    let mut out = Vec::with_capacity(input.as_bytes().len() + 8);
    for &byte in input.as_bytes() {
        if regexp_special_byte(byte) {
            out.push(b'\\');
        }
        out.push(byte);
    }

    if input.is_multibyte() {
        neovm_value::heap_types::LispString::from_emacs_bytes(out)
    } else {
        neovm_value::heap_types::LispString::from_unibyte(out)
    }
}

#[allow(dead_code)] // grandfathered when dead_code lint was enabled; delete or wire up
fn normalize_string_start_arg(string: &str, start: Option<&Value>) -> Result<usize, Flow> {
    let Some(start_val) = start else {
        return Ok(0);
    };
    if start_val.is_nil() {
        return Ok(0);
    }

    let raw_start = expect_fixnum(start_val)?;
    let string_bytes = string.as_bytes();
    let len = neovm_value::emacs_char::chars_in_multibyte(string_bytes) as i64;
    let normalized = if raw_start < 0 {
        len.checked_add(raw_start)
    } else {
        Some(raw_start)
    };

    let Some(start_idx) = normalized else {
        return Err(signal(
            LispCondition::ArgsOutOfRange,
            vec![Value::string(string), Value::fixnum(raw_start)],
        ));
    };

    if !(0..=len).contains(&start_idx) {
        return Err(signal(
            LispCondition::ArgsOutOfRange,
            vec![Value::string(string), Value::fixnum(raw_start)],
        ));
    }

    let start_char_idx = start_idx as usize;
    if start_char_idx == len as usize {
        return Ok(string.len());
    }

    Ok(neovm_value::emacs_char::char_to_byte_pos(
        string_bytes,
        start_char_idx,
    ))
}

pub(crate) fn normalize_lisp_string_start_arg(
    string: &neovm_value::heap_types::LispString,
    start: Option<&Value>,
) -> Result<usize, Flow> {
    normalize_lisp_string_start_arg_for(None, string, start)
}

/// [`normalize_lisp_string_start_arg`] for the string object `value`: START
/// converts through the position cache, which a `string-match' loop that
/// resumes at the previous `match-end' (`split-string') hits every time.
#[doc(hidden)]
pub fn normalize_lisp_string_value_start_arg(
    value: Value,
    start: Option<&Value>,
) -> Result<usize, Flow> {
    let string = value
        .as_lisp_string()
        .expect("caller passes a string object");
    normalize_lisp_string_start_arg_for(Some(value), string, start)
}

fn normalize_lisp_string_start_arg_for(
    value: Option<Value>,
    string: &neovm_value::heap_types::LispString,
    start: Option<&Value>,
) -> Result<usize, Flow> {
    let Some(start_val) = start else {
        return Ok(0);
    };
    if start_val.is_nil() {
        return Ok(0);
    }

    let raw_start = expect_fixnum(start_val)?;
    if !string.is_multibyte() {
        let len = string.byte_len() as i64;
        let normalized = if raw_start < 0 {
            len.checked_add(raw_start)
        } else {
            Some(raw_start)
        };
        let Some(start_idx) = normalized else {
            return Err(signal(
                LispCondition::ArgsOutOfRange,
                vec![cloned_lisp_string_value(string), Value::fixnum(raw_start)],
            ));
        };
        if !(0..=len).contains(&start_idx) {
            return Err(signal(
                LispCondition::ArgsOutOfRange,
                vec![cloned_lisp_string_value(string), Value::fixnum(raw_start)],
            ));
        }
        return Ok(start_idx as usize);
    }

    let len = string.schars() as i64;
    let normalized = if raw_start < 0 {
        len.checked_add(raw_start)
    } else {
        Some(raw_start)
    };
    let Some(start_idx) = normalized else {
        return Err(signal(
            LispCondition::ArgsOutOfRange,
            vec![cloned_lisp_string_value(string), Value::fixnum(raw_start)],
        ));
    };
    if !(0..=len).contains(&start_idx) {
        return Err(signal(
            LispCondition::ArgsOutOfRange,
            vec![cloned_lisp_string_value(string), Value::fixnum(raw_start)],
        ));
    }
    let start_char_idx = start_idx as usize;
    Ok(match value {
        Some(value) => {
            neovm_value::string_pos_cache::string_char_to_byte(value, string, start_char_idx)
        }
        None => string.char_to_byte_pos(start_char_idx),
    })
}

// ---------------------------------------------------------------------------
// Pure builtins
// ---------------------------------------------------------------------------

/// `(regexp-quote STRING)` -- return a regexp that matches STRING literally,
/// quoting all special regex characters.
#[doc(hidden)]
pub fn builtin_regexp_quote(args: &[Value]) -> EvalResult {
    crate::emacs_core::substrate_hooks::time_op(
        crate::emacs_core::substrate_hooks::TextPerfOp::RegexpQuote,
        || {
            expect_args("regexp-quote", &args, 1)?;
            let string = expect_lisp_string(&args[0])?;
            // With nothing to quote GNU returns the string itself.
            if !string.as_bytes().iter().copied().any(regexp_special_byte) {
                return Ok(args[0]);
            }
            Ok(Value::heap_string(regexp_quote_lisp_string(string)))
        },
    )
}

#[allow(dead_code)] // grandfathered when dead_code lint was enabled; delete or wire up
fn parse_replace_regexp_subexp_start_lisp(
    args: &[Value],
    string: &neovm_value::heap_types::LispString,
) -> Result<ReplaceRegexpSubexpStart, Flow> {
    let subexp = match args.get(5) {
        Some(v) if v.is_nil() => 0i64,
        None => 0i64,
        Some(value) => expect_int(value)?,
    };
    if subexp < 0 {
        return Err(signal(
            LispCondition::ArgsOutOfRange,
            vec![
                Value::fixnum(subexp),
                Value::fixnum(0),
                Value::fixnum(string.schars() as i64),
            ],
        ));
    }
    let start = normalize_lisp_string_start_arg(string, args.get(6))?;
    Ok(ReplaceRegexpSubexpStart {
        subexp: subexp as usize,
        start,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(dead_code)] // grandfathered when dead_code lint was enabled; delete or wire up
struct ReplaceRegexpSubexpStart {
    subexp: usize,
    start: usize,
}

/// Test-support view of the subexp/start parse (struct fields cannot carry
/// `visibility::make`; this tuple wrapper is the TEST-SUPPORT-VIS A1 row).
#[cfg(any(test, feature = "test-support"))]
pub fn parse_replace_regexp_subexp_start(
    args: &[Value],
    string: &neovm_value::heap_types::LispString,
) -> Result<(usize, usize), Flow> {
    let parsed = parse_replace_regexp_subexp_start_lisp(args, string)?;
    Ok((parsed.start, parsed.subexp))
}

#[allow(dead_code)] // grandfathered when dead_code lint was enabled; delete or wire up
fn translate_match_data_to_substring(
    match_data: &super::regex::MatchData,
    delta: i64,
    searched_string: super::regex::SearchedString,
) -> super::regex::MatchData {
    match_data.translated_to_substring(delta, searched_string)
}

#[allow(dead_code)] // grandfathered when dead_code lint was enabled; delete or wire up
#[cfg_attr(feature = "test-support", visibility::make(pub))]
fn replace_match_on_substring(
    source: &neovm_value::heap_types::LispString,
    replacement: &neovm_value::heap_types::LispString,
    fixedcase: bool,
    literal: bool,
    subexp: usize,
    match_data: &Option<super::regex::MatchData>,
) -> Result<neovm_value::heap_types::LispString, Flow> {
    if let Some(md) = match_data
        && subexp >= md.group_count()
    {
        return Err(signal(
            LispCondition::ArgsOutOfRange,
            vec![
                Value::fixnum(subexp as i64),
                Value::fixnum(0),
                Value::fixnum(md.group_count().saturating_sub(1) as i64),
            ],
        ));
    }
    replace_match_lisp_string_with_syntax(
        source,
        replacement,
        fixedcase,
        literal,
        subexp,
        match_data,
    )
    .map_err(|msg| signal("error", vec![Value::string(msg)]))
}

fn joined_plain_bytes(pieces: &[&[u8]], multibyte: bool) -> neovm_value::heap_types::LispString {
    // One more for the NUL every string ends in.
    let len: usize = pieces.iter().map(|piece| piece.len()).sum();
    let mut bytes = Vec::with_capacity(len + 1);
    for piece in pieces {
        bytes.extend_from_slice(piece);
    }
    if multibyte {
        neovm_value::heap_types::LispString::from_emacs_bytes(bytes)
    } else {
        neovm_value::heap_types::LispString::from_unibyte(bytes)
    }
}

fn concat_lisp_string_pieces(
    pieces: Vec<neovm_value::heap_types::LispString>,
) -> neovm_value::heap_types::LispString {
    let multibyte = pieces.iter().any(|piece| piece.is_multibyte());
    let plain = |piece: &neovm_value::heap_types::LispString| {
        piece.is_multibyte() == multibyte && !piece.has_intervals()
    };
    if pieces.len() > 1 && pieces.iter().all(plain) {
        let bytes: Vec<_> = pieces.iter().map(|piece| piece.as_bytes()).collect();
        return joined_plain_bytes(&bytes, multibyte);
    }
    let mut iter = pieces.into_iter();
    let Some(mut acc) = iter.next() else {
        return neovm_value::heap_types::LispString::from_unibyte(Vec::new());
    };
    for piece in iter {
        acc = acc.concat(&piece);
    }
    acc
}

fn empty_lisp_string(multibyte: bool) -> neovm_value::heap_types::LispString {
    if multibyte {
        neovm_value::heap_types::LispString::from_emacs_bytes(Vec::new())
    } else {
        neovm_value::heap_types::LispString::from_unibyte(Vec::new())
    }
}

fn lisp_char_at_byte(
    string: &neovm_value::heap_types::LispString,
    byte_pos: usize,
) -> Option<(u32, usize)> {
    if byte_pos >= string.byte_len() {
        return None;
    }
    if string.is_multibyte() {
        let (c, n) = neovm_value::emacs_char::string_char(&string.as_bytes()[byte_pos..]);
        Some((c.code(), n))
    } else {
        Some((string.as_bytes()[byte_pos] as u32, 1))
    }
}

fn match_group_to_byte_range(
    source: &neovm_value::heap_types::LispString,
    md: &super::regex::MatchData,
    group: usize,
) -> Option<SliceByteRange> {
    let range = md.group_zero_based_char_range(group)?;
    Some(SliceByteRange::new(
        super::regex::char_pos_to_byte_lisp_string(source, range.start().get()),
        super::regex::char_pos_to_byte_lisp_string(source, range.end().get()),
    ))
}

fn build_replacement_lisp_string<'a>(
    source: &neovm_value::heap_types::LispString,
    newtext: &'a neovm_value::heap_types::LispString,
    literal: bool,
    md: &super::regex::MatchData,
    // Which group `\&' stands for. GNU replaces the SUBEXP, so `\&' is the
    // text being replaced (`substart = sub_start' in the string branch,
    // src/search.c:2544-2547; `idx = sub' in the buffer branch, :2685-2686),
    // NOT group 0. `\1'..`\9' keep addressing the whole match's groups.
    subexp: usize,
    preserve_substitution_properties: bool,
    string_replacement: bool,
) -> Result<Cow<'a, neovm_value::heap_types::LispString>, String> {
    const INVALID_BACKSLASH_MSG: &str = "Invalid use of `\\' in replacement text";

    if literal || !newtext.as_bytes().contains(&b'\\') {
        return Ok(Cow::Borrowed(newtext));
    }

    let mut pieces = Vec::new();
    // How many of the pieces each backslash construct ended.
    let mut steps = Vec::new();
    let mut pos = 0usize;
    let mut last = 0usize;
    let len = newtext.byte_len();

    while pos < len {
        let Some((ch, ch_len)) = lisp_char_at_byte(newtext, pos) else {
            break;
        };
        let ch_start = pos;
        pos += ch_len;

        if ch != b'\\' as u32 {
            continue;
        }

        let Some((next, next_len)) = lisp_char_at_byte(newtext, pos) else {
            return Err(INVALID_BACKSLASH_MSG.to_string());
        };
        let next_start = pos;
        pos += next_len;

        match next {
            c if c == b'&' as u32 => {
                if ch_start != last {
                    pieces.push(
                        lisp_string_slice_for_replace_match(
                            newtext,
                            last,
                            ch_start,
                            preserve_substitution_properties,
                        )
                        .expect("validated replacement literal slice"),
                    );
                }
                if let Some(range) = match_group_to_byte_range(source, md, subexp) {
                    pieces.push(
                        lisp_string_slice_for_replace_match(
                            source,
                            range.start(),
                            range.end(),
                            preserve_substitution_properties,
                        )
                        .expect("validated whole-match replacement slice"),
                    );
                }
                last = pos;
                steps.push(pieces.len());
            }
            c if (b'1' as u32..=b'9' as u32).contains(&c) => {
                if ch_start != last {
                    pieces.push(
                        lisp_string_slice_for_replace_match(
                            newtext,
                            last,
                            ch_start,
                            preserve_substitution_properties,
                        )
                        .expect("validated replacement literal slice"),
                    );
                }
                let group = (c as u8 - b'0') as usize;
                if let Some(range) = match_group_to_byte_range(source, md, group) {
                    pieces.push(
                        lisp_string_slice_for_replace_match(
                            source,
                            range.start(),
                            range.end(),
                            preserve_substitution_properties,
                        )
                        .expect("validated submatch replacement slice"),
                    );
                }
                last = pos;
                steps.push(pieces.len());
            }
            c if c == b'\\' as u32 => {
                pieces.push(
                    lisp_string_slice_for_replace_match(
                        newtext,
                        last,
                        next_start,
                        preserve_substitution_properties,
                    )
                    .expect("validated escaped-backslash replacement slice"),
                );
                last = pos;
                steps.push(pieces.len());
            }
            c if c == b'?' as u32 && string_replacement => {
                // GNU `Freplace_match` (search.c:2567) only tolerates `\?' as a
                // literal when replacing into a STRING (`else if (c != '?')`);
                // it is reserved for query-replace-regexp.  The buffer path
                // (search.c:2694) rejects it like any other invalid escape, so
                // we only whitelist it here when `string_replacement` is set.
            }
            _ => return Err(INVALID_BACKSLASH_MSG.to_string()),
        }
    }

    if last < len {
        pieces.push(
            lisp_string_slice_for_replace_match(
                newtext,
                last,
                len,
                preserve_substitution_properties,
            )
            .expect("validated trailing replacement slice"),
        );
    }

    if preserve_substitution_properties {
        pieces = order_properties_like_accumulated_concat(pieces, &steps);
    }

    Ok(Cow::Owned(if pieces.is_empty() {
        empty_lisp_string(source.is_multibyte() || newtext.is_multibyte())
    } else {
        concat_lisp_string_pieces(pieces)
    }))
}

/// GNU appends what each backslash construct stands for with a `concat` of its
/// own, and `concat` turns the order of every property list around. So the
/// pieces of the last construct come out turned around, those of the one
/// before it do not, and so on. STEPS says after how many pieces each
/// construct ends.
fn order_properties_like_accumulated_concat(
    pieces: Vec<neovm_value::heap_types::LispString>,
    steps: &[usize],
) -> Vec<neovm_value::heap_types::LispString> {
    pieces
        .into_iter()
        .enumerate()
        .map(|(index, piece)| {
            let step = steps.partition_point(|&end| end <= index);
            if step < steps.len() && (steps.len() - step) % 2 == 1 {
                with_property_order_turned_around(piece)
            } else {
                piece
            }
        })
        .collect()
}

fn with_property_order_turned_around(
    string: neovm_value::heap_types::LispString,
) -> neovm_value::heap_types::LispString {
    let turned = string.intervals().as_table().map(|table| {
        TextPropertyTable::from_shifted_sources(
            &[ShiftedTextPropertySource::new(table, CharLen::ZERO)],
            PropertyPlistApplication::AddProperties,
        )
    });
    match turned {
        Some(turned) => string.with_text_properties(turned),
        None => string,
    }
}

fn lisp_string_slice_for_replace_match(
    string: &neovm_value::heap_types::LispString,
    start: usize,
    end: usize,
    preserve_properties: bool,
) -> Option<neovm_value::heap_types::LispString> {
    if preserve_properties {
        string.slice(start, end)
    } else {
        string.slice_no_properties(start, end)
    }
}

#[doc(hidden)]
pub fn replace_match_lisp_string_with_syntax(
    source: &neovm_value::heap_types::LispString,
    newtext: &neovm_value::heap_types::LispString,
    fixedcase: bool,
    literal: bool,
    subexp: usize,
    match_data: &Option<super::regex::MatchData>,
) -> Result<neovm_value::heap_types::LispString, String> {
    // Replacing into a STRING: `\?' is tolerated as a literal (search.c:2567).
    replace_match_lisp_string_with_syntax_and_properties(
        source, newtext, fixedcase, literal, subexp, match_data, None,
    )
}

/// Like [`replace_match_lisp_string_with_syntax`], using `current_buffer`'s
/// case table and the word test `is_word` for GNU `Freplace_match` case
/// analysis (`src/search.c:2430-2508`).
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn replace_match_lisp_string_with_buffer_context(
    source: &neovm_value::heap_types::LispString,
    newtext: &neovm_value::heap_types::LispString,
    fixedcase: bool,
    literal: bool,
    subexp: usize,
    match_data: &Option<super::regex::MatchData>,
    current_buffer: Option<&neovm_edit::buffer::Buffer>,
    is_word: &dyn Fn(u32) -> bool,
    mode: neovm_value::tagged::SymbolMode,
) -> Result<neovm_value::heap_types::LispString, String> {
    let casetab = current_buffer.map_or_else(
        || crate::emacs_core::casetab::CaseTableOverride::standard_with_symbols(mode),
        |buf| {
            crate::emacs_core::casetab::CaseTableOverride::for_buffer_readonly_with_symbols(
                buf, mode,
            )
        },
    );
    replace_match_lisp_string_with_syntax_and_properties(
        source,
        newtext,
        fixedcase,
        literal,
        subexp,
        match_data,
        Some((is_word, &casetab)),
    )
}

#[allow(clippy::too_many_arguments)]
fn replace_match_lisp_string_with_syntax_and_properties(
    source: &neovm_value::heap_types::LispString,
    newtext: &neovm_value::heap_types::LispString,
    fixedcase: bool,
    literal: bool,
    subexp: usize,
    match_data: &Option<super::regex::MatchData>,
    buffer_case_context: Option<(
        &dyn Fn(u32) -> bool,
        &crate::emacs_core::casetab::CaseTableOverride,
    )>,
) -> Result<neovm_value::heap_types::LispString, String> {
    let md = match match_data {
        Some(md) => md,
        None => return Err(super::regex::REPLACE_MATCH_SUBEXP_MISSING.to_string()),
    };
    let Some(range) = match_group_to_byte_range(source, md, subexp) else {
        return Err(super::regex::REPLACE_MATCH_SUBEXP_MISSING.to_string());
    };
    if range.end() > source.byte_len() || range.start() > range.end() {
        return Err(super::regex::REPLACE_MATCH_SUBEXP_MISSING.to_string());
    }
    let whole = range.start() == 0 && range.end() == source.byte_len();
    let mut text = build_replacement_lisp_string(source, newtext, literal, md, subexp, true, true)?;
    if !fixedcase {
        let matched = if whole {
            Cow::Borrowed(source)
        } else {
            Cow::Owned(
                source
                    .slice_no_properties(range.start(), range.end())
                    .expect("validated replace-match matched slice"),
            )
        };
        if let Some(cased) = in_case_of_match(&text, &matched, true, buffer_case_context) {
            text = Cow::Owned(cased);
        }
    }
    if text.has_intervals() {
        text = Cow::Owned(with_property_order_turned_around(text.into_owned()));
    }
    if whole && (text.is_multibyte() || !source.is_multibyte()) {
        return Ok(text.into_owned());
    }
    if text.is_multibyte() == source.is_multibyte()
        && !text.has_intervals()
        && !source.has_intervals()
    {
        let around = source.as_bytes();
        return Ok(joined_plain_bytes(
            &[
                &around[..range.start()],
                text.as_bytes(),
                &around[range.end()..],
            ],
            text.is_multibyte(),
        ));
    }
    let before = source
        .slice(0, range.start())
        .expect("validated replace-match prefix slice");
    let after = source
        .slice(range.end(), source.byte_len())
        .expect("validated replace-match suffix slice");
    Ok(concat_lisp_string_pieces(vec![
        before,
        text.into_owned(),
        after,
    ]))
}

/// `text` in the case of `matched`, if that changes it.
fn in_case_of_match(
    text: &neovm_value::heap_types::LispString,
    matched: &neovm_value::heap_types::LispString,
    string_replacement: bool,
    buffer_case_context: Option<(
        &dyn Fn(u32) -> bool,
        &crate::emacs_core::casetab::CaseTableOverride,
    )>,
) -> Option<neovm_value::heap_types::LispString> {
    // Issue #131: case-preserve over the real Emacs char codes of the
    // matched/replacement LispStrings instead of round-tripping through the
    // PUA-sentinel storage form, so eight-bit bytes and PUA glyphs are not
    // confused.
    let cased = if let Some((is_word, casetab)) = buffer_case_context {
        crate::emacs_core::casefiddle::replacement_in_case_of_match(text, matched, is_word, casetab)
    } else {
        let cased = crate::emacs_core::casefiddle::apply_replace_match_case_lisp(text, matched);
        (cased.as_bytes() != text.as_bytes()).then_some(cased)
    }?;
    // GNU changes the case of a buffer's text in place, but of a
    // multibyte string in a copy that has no text properties.
    let keeps_properties =
        cased.schars() == text.schars() && (!string_replacement || !text.is_multibyte());
    Some(if keeps_properties {
        cased.with_text_properties(text.intervals().to_owned_table())
    } else {
        cased
    })
}

/// The buffer text all groups of `md` lie in, and the groups as positions in it.
///
/// A group can lie outside of group 0 when Lisp has set the match data.
fn text_of_groups(
    buf: &neovm_edit::buffer::Buffer,
    md: &super::regex::MatchData,
) -> Option<(neovm_value::heap_types::LispString, super::regex::MatchData)> {
    let groups = move || (0..md.group_count()).filter_map(move |index| md.buffer_group(index));
    let start = groups()
        .map(|group| group.start())
        .min_by_key(|at| at.get())?;
    let end = groups()
        .map(|group| group.end())
        .max_by_key(|at| at.get())?;
    let text = buf.buffer_substring_lisp_string_range(EmacsByteRange::new(
        buffer_match_char_pos_to_byte_pos(buf, start),
        buffer_match_char_pos_to_byte_pos(buf, end),
    ));
    let searched = super::regex::SearchedString::Owned(text.clone());
    Some((text, md.rebased_onto_slice(start, searched)))
}

/// The text `replace-match` puts over one group of a buffer match.
#[doc(hidden)]
pub struct BufferReplacement {
    pub byte_start: usize,
    pub byte_end: usize,
    pub text: neovm_value::heap_types::LispString,
    /// `text` before the match gave it its case, without text properties.
    pub uncased: Option<neovm_value::heap_types::LispString>,
}

#[doc(hidden)]
pub fn compute_buffer_replacement_lisp_string(
    buf: &neovm_edit::buffer::Buffer,
    newtext: &neovm_value::heap_types::LispString,
    fixedcase: bool,
    literal: bool,
    subexp: usize,
    match_data: &Option<super::regex::MatchData>,
    is_word: &dyn Fn(u32) -> bool,
    mode: neovm_value::tagged::SymbolMode,
) -> Result<BufferReplacement, String> {
    let md = match match_data {
        Some(md) => md,
        None => return Err(super::regex::REPLACE_MATCH_SUBEXP_MISSING.to_string()),
    };
    // Every group here is read as a Lisp buffer position, whatever the match
    // data records as its origin.  GNU's `Freplace_match' (search.c:2396)
    // decides between buffer and string purely from its STRING argument and
    // never consults `last_thing_searched', so a match installed by
    // `set-match-data' from plain integers -- which both editors record as
    // string-sourced, since no element names a buffer (search.c:2966) -- still
    // replaces in the current buffer.
    let Some(group) = md.buffer_group(subexp) else {
        return Err(super::regex::REPLACE_MATCH_SUBEXP_MISSING.to_string());
    };
    let range = EmacsByteRange::new(
        buffer_match_char_pos_to_byte_pos(buf, group.start()),
        buffer_match_char_pos_to_byte_pos(buf, group.end()),
    );
    let buffer_case_override =
        crate::emacs_core::casetab::CaseTableOverride::for_buffer_readonly_with_symbols(buf, mode);
    // The case of a character can depend on the representation, so the text
    // takes the one of the buffer first.
    let multibyte = buf.get_multibyte();
    let newtext = if newtext.is_multibyte() == multibyte {
        Cow::Borrowed(newtext)
    } else {
        Cow::Owned(neovm_edit::buffer::convert_lisp_string_for_buffer_mode(
            newtext, multibyte,
        ))
    };
    // GNU copies the matched text only for the parts of NEWTEXT that name it.
    // Copying more than the match made a replace loop (query-replace /
    // replace-string) O(n^2).
    let mut text = if literal || !newtext.as_bytes().contains(&b'\\') {
        newtext.into_owned()
    } else {
        let (source, groups) = text_of_groups(buf, md)
            .ok_or_else(|| super::regex::REPLACE_MATCH_SUBEXP_MISSING.to_string())?;
        // Replacing into a BUFFER: `\?' is an invalid escape (search.c:2694).
        build_replacement_lisp_string(&source, &newtext, literal, &groups, subexp, false, false)?
            .into_owned()
    };
    let mut uncased = None;
    if !fixedcase {
        let matched = buf.buffer_substring_lisp_string_no_properties_range(range);
        let case_context = Some((is_word, &buffer_case_override));
        if let Some(cased) = in_case_of_match(&text, &matched, false, case_context) {
            uncased = Some(text.without_properties());
            text = cased;
        }
    }

    Ok(BufferReplacement {
        byte_start: range.start().get(),
        byte_end: range.end().get(),
        text,
        uncased,
    })
}

/// Test-only: production `replace-regexp-in-string` is the subr.el Lisp
/// definition (which goes through the syntax-carrying `string-match`
/// builtin); this Rust port survives for its unit tests.
#[cfg(any(test, feature = "test-support"))]
#[cfg_attr(feature = "test-support", visibility::make(pub))]
fn replace_regexp_in_string_lisp<F>(
    args: &[Value],
    case_fold: bool,
    mut replacement_for_match: F,
) -> EvalResult
where
    F: FnMut(
        &neovm_value::heap_types::LispString,
        &Option<super::regex::MatchData>,
    ) -> Result<neovm_value::heap_types::LispString, Flow>,
{
    let pattern = expect_lisp_string(&args[0])?;
    let source = expect_lisp_string(&args[2])?;
    let parsed = parse_replace_regexp_subexp_start_lisp(args, source)?;
    let start = parsed.start;
    let mut cursor = start;
    let mut search_at = start;
    let mut pieces = Vec::new();
    let mut match_data = None;
    let total_chars = source.schars();

    // GNU `replace-regexp-in-string` searches the original Lisp string,
    // translates match data onto the matched substring, then runs
    // `replace-match` semantics on that substring.
    while search_at < source.byte_len() {
        let found = super::regex::string_match_full_with_case_fold_source_lisp_pattern_posix(
            pattern,
            source,
            super::regex::SearchedString::Heap(args[2]),
            search_at,
            case_fold,
            false,
            &mut match_data,
        )
        .map_err(|msg| signal(LispCondition::InvalidRegexp, vec![Value::string(msg)]))?;
        if found.is_none() {
            break;
        }

        let Some(current_md) = match_data.clone() else {
            break;
        };
        let Some(full_group) = current_md.group_zero_based_char_range(0) else {
            break;
        };
        let full_start_char = full_group.start().get();
        let full_end_char = full_group.end().get();

        let match_span_end_char = if full_start_char == full_end_char {
            (full_start_char + 1).min(total_chars)
        } else {
            full_end_char
        };
        let full_start_byte = super::regex::char_pos_to_byte_lisp_string(source, full_start_char);
        let match_span_end_byte =
            super::regex::char_pos_to_byte_lisp_string(source, match_span_end_char);

        pieces.push(
            source
                .slice(cursor, full_start_byte)
                .expect("validated match prefix must slice"),
        );

        let match_span = source
            .slice(full_start_byte, match_span_end_byte)
            .expect("validated match span must slice");
        let translated_md = Some(translate_match_data_to_substring(
            &current_md,
            -(full_start_char as i64),
            super::regex::SearchedString::Owned(match_span.clone()),
        ));
        pieces.push(replacement_for_match(&match_span, &translated_md)?);
        cursor = match_span_end_byte;
        search_at = match_span_end_byte;
    }

    pieces.push(
        source
            .slice(cursor, source.byte_len())
            .expect("validated match tail must slice"),
    );
    Ok(Value::heap_string(concat_lisp_string_pieces(pieces)))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------
