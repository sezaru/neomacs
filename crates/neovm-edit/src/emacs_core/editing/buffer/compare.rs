//! Comparing the text of two buffer ranges where it lies.

use crate::buffer::{Buffer, EmacsBytePos, EmacsByteRange};
use neovm_value::emacs_char::{self, EmacsChar};

/// The characters of a buffer range that are still to be read.
pub(super) struct RangeChars<'a> {
    buf: &'a Buffer,
    multibyte: bool,
    pos: usize,
    end: usize,
    /// The unread bytes of the contiguous piece of text at `pos`.
    window: &'a [u8],
}

impl<'a> RangeChars<'a> {
    pub(super) fn new(buf: &'a Buffer, range: EmacsByteRange) -> Self {
        Self {
            buf,
            multibyte: buf.get_multibyte(),
            pos: range.start().get(),
            end: range.end().get(),
            window: &[],
        }
    }

    /// The unread bytes that can be looked at in place; empty at the end of
    /// the range, and for storage that lends no windows.
    #[inline]
    fn window(&mut self) -> &'a [u8] {
        if self.window.is_empty()
            && self.pos < self.end
            && let Some((start, base, len)) = self.buf.contiguous_window_at(self.pos)
        {
            // SAFETY: `base` heads `len` bytes of this buffer's text, and
            // the shared borrow of the buffer keeps the text in place.
            let bytes = unsafe { std::slice::from_raw_parts(base, len) };
            self.window = &bytes[self.pos - start..(self.end - start).min(len)];
        }
        self.window
    }

    #[inline]
    fn skip(&mut self, bytes: usize) {
        self.pos += bytes;
        self.window = &self.window[bytes..];
    }

    #[inline]
    fn next(&mut self) -> Option<u32> {
        if self.pos >= self.end {
            return None;
        }
        let window = self.window();
        let Some(&byte) = window.first() else {
            let pos = EmacsBytePos::new(self.pos);
            let code = self
                .buf
                .char_after_emacs_byte_pos(pos)
                .map(EmacsChar::code)?;
            self.pos += self.buf.char_after_emacs_byte_len(pos)?.get();
            return Some(self.unified(code));
        };
        let (code, len) = if self.multibyte && byte >= 0x80 {
            let (character, len) = emacs_char::string_char(window);
            (character.code(), len)
        } else {
            (u32::from(byte), 1)
        };
        self.skip(len);
        Some(self.unified(code))
    }

    /// CODE as a multibyte character, as unibyte text is compared.
    #[inline]
    fn unified(&self, code: u32) -> u32 {
        if self.multibyte || code < 0x80 {
            code
        } else {
            emacs_char::byte8_to_char(code as u8)
        }
    }
}

fn common_prefix_len(left: &[u8], right: &[u8]) -> usize {
    const BLOCK: usize = 64;
    let blocks = left
        .chunks_exact(BLOCK)
        .zip(right.chunks_exact(BLOCK))
        .take_while(|(a, b)| a == b)
        .count()
        * BLOCK;
    blocks
        + left[blocks..]
            .iter()
            .zip(&right[blocks..])
            .take_while(|(a, b)| a == b)
            .count()
}

/// Read past the characters both ranges have in common in their current
/// windows, and return how many there were.
fn skip_common_chars(left: &mut RangeChars<'_>, right: &mut RangeChars<'_>) -> usize {
    if left.multibyte != right.multibyte {
        return 0;
    }
    let (a, b) = (left.window(), right.window());
    let mut same = common_prefix_len(a, b);
    if left.multibyte {
        while same < a.len() && same > 0 && a[same] & 0xc0 == 0x80 {
            same -= 1;
        }
    }
    if same == 0 {
        return 0;
    }
    let chars = if left.multibyte {
        emacs_char::chars_in_multibyte(&a[..same])
    } else {
        same
    };
    left.skip(same);
    right.skip(same);
    chars
}

/// GNU `Fcompare_buffer_substrings`: zero for equal ranges, otherwise the
/// number of the first character that differs, negative when LEFT is less.
/// FOLD translates both characters of a pair that differs.
pub(super) fn compare_ranges(
    mut left: RangeChars<'_>,
    mut right: RangeChars<'_>,
    fold: impl Fn(u32) -> u32,
) -> i64 {
    let mut chars = 0i64;
    loop {
        chars += skip_common_chars(&mut left, &mut right) as i64;
        let next = (left.next(), right.next());
        chars += 1;
        match next {
            (Some(a), Some(b)) => {
                if a != b {
                    let (a, b) = (fold(a), fold(b));
                    if a != b {
                        return if a < b { -chars } else { chars };
                    }
                }
            }
            (Some(_), None) => return chars,
            (None, Some(_)) => return -chars,
            (None, None) => return 0,
        }
    }
}
