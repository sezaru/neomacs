//! Where a window may start inside a wrapped line.

use super::{Buffer, EmacsByteLen, EmacsBytePos, EmacsByteRange};
use neovm_value::emacs_char::{EmacsChar, char_bytes};
use neovm_value::intern::WellKnown;
use neovm_value::value::Value;

/// How much of a line is worth reading to answer the question.
const LINE_LIMIT_BYTES: usize = 8192;

/// Properties that replace, hide or join text. A category may hold any of them.
const REPLACING: [WellKnown; 4] = [
    WellKnown::Display,
    WellKnown::Invisible,
    WellKnown::Composition,
    WellKnown::Category,
];
const INSERTING: [WellKnown; 2] = [WellKnown::BeforeString, WellKnown::AfterString];

fn is_right_to_left_or_bidi_control(code: u32) -> bool {
    matches!(
        code,
        0x0590..=0x08FF
            | 0x200E..=0x200F
            | 0x202A..=0x202E
            | 0x2066..=0x2069
            | 0xFB1D..=0xFDFF
            | 0xFE70..=0xFEFF
            | 0x10800..=0x10FFF
            | 0x1E800..=0x1EFFF
    )
}

impl Buffer {
    /// Whether the rows from `pos` on are the same for a line that wraps there
    /// and for a window that starts there. `pos` is inside of a line.
    ///
    /// They are not when text at `pos` belongs to something that began before
    /// it, and when tabs, which line up with the start of the line, follow.
    pub fn wrapped_line_restarts_at(&self, pos: EmacsBytePos) -> bool {
        let accessible = self.accessible_emacs_byte_region();
        if pos <= accessible.start() || pos >= accessible.end() {
            return false;
        }
        let char_len = |code: u32| {
            if self.get_multibyte() {
                char_bytes(code)
            } else {
                1
            }
        };
        let Some(before) = self
            .char_before_emacs_byte_pos(pos)
            .map(EmacsChar::code)
            .map(|code| pos.saturating_sub_len(EmacsByteLen::new(char_len(code))))
        else {
            return false;
        };
        let floor = EmacsBytePos::new(
            accessible
                .start()
                .get()
                .max(pos.get().saturating_sub(LINE_LIMIT_BYTES)),
        );
        let limit = EmacsBytePos::new(accessible.end().get().min(pos.get() + LINE_LIMIT_BYTES));
        let line_start = match self.prev_newline_emacs_byte(pos, floor) {
            Some(newline) => EmacsBytePos::new(newline.get() + 1),
            None if floor == accessible.start() => floor,
            None => return false,
        };
        let line_end = match self.next_newline_emacs_byte(pos, limit) {
            Some(newline) => newline,
            None if limit == accessible.end() => limit,
            None => return false,
        };
        if line_start == pos {
            return false;
        }
        let mut ascii = true;
        let mut offset = line_start.get();
        let read = self.try_for_each_emacs_byte_range_chunk(
            EmacsByteRange::new(line_start, line_end),
            |chunk| {
                ascii &= chunk.is_ascii();
                let below = pos.get().saturating_sub(offset).min(chunk.len());
                offset += chunk.len();
                if chunk[below..].contains(&b'\t') {
                    Err(())
                } else {
                    Ok(())
                }
            },
        );
        if read.is_err() {
            return false;
        }
        if !ascii && self.get_multibyte() {
            let mut at = line_start;
            while at < line_end {
                match self.char_after_emacs_byte_pos(at).map(EmacsChar::code) {
                    Some(code) if !is_right_to_left_or_bidi_control(code) => {
                        at = EmacsBytePos::new(at.get() + char_bytes(code));
                    }
                    _ => return false,
                }
            }
        }
        let replaced = |at: EmacsBytePos| {
            REPLACING.iter().any(|&property| {
                self.text_props_get_property_at_emacs_byte_pos(at, Value::symbol(property))
                    .is_some_and(|value| value.is_truthy())
            })
        };
        if replaced(before) || replaced(pos) {
            return false;
        }
        let overlays = self.overlays();
        overlays.is_empty()
            || overlays
                .iter_overlays_in_accessible_emacs_byte_range(
                    EmacsByteRange::new(before, EmacsBytePos::new(pos.get() + 1)),
                    accessible.end(),
                )
                .all(|overlay| {
                    REPLACING.iter().chain(&INSERTING).all(|&property| {
                        overlays
                            .overlay_get_named(overlay, Value::symbol(property))
                            .is_none_or(|value| value.is_nil())
                    })
                })
    }
}

#[cfg(test)]
#[path = "tests/wrapped_start_test.rs"]
mod tests;
