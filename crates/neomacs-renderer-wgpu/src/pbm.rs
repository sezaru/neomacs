//! Portable bitmaps (`P1` and `P4`) in the colors of an image spec.

/// Upper bound on one decoded RGBA buffer (256 MiB) so crafted headers never
/// trigger an out-of-memory abort.
const MAX_RGBA_BYTES: usize = 256 * 1024 * 1024;

/// Decode a portable bitmap, painting its set bits in `fg` and the others in
/// `bg`. `None` for everything else, graymaps and pixmaps included.
pub fn decode_bitmap(data: &[u8], fg: [u8; 4], bg: [u8; 4]) -> Option<(u32, u32, Vec<u8>)> {
    let (raw, header) = match data {
        [b'P', b'1', rest @ ..] => (false, rest),
        [b'P', b'4', rest @ ..] => (true, rest),
        _ => return None,
    };
    let mut bytes = Bytes(header);
    let width = bytes.number()?;
    let height = bytes.number()?;
    let row = usize::try_from(width).ok()?;
    let rows = usize::try_from(height).ok()?;
    let pixels = row.checked_mul(rows)?;
    let size = pixels.checked_mul(4)?;
    if size == 0 || size > MAX_RGBA_BYTES {
        return None;
    }
    let mut rgba = Vec::with_capacity(size);
    if raw {
        let stride = row.div_ceil(8);
        for line in bytes
            .0
            .get(..stride.checked_mul(rows)?)?
            .chunks_exact(stride)
        {
            for x in 0..row {
                let set = line[x / 8] & (0x80 >> (x % 8)) != 0;
                rgba.extend_from_slice(if set { &fg } else { &bg });
            }
        }
    } else {
        for _ in 0..pixels {
            let set = bytes.after_spaces() == Some(b'1');
            rgba.extend_from_slice(if set { &fg } else { &bg });
        }
    }
    Some((width, height, rgba))
}

struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    /// The next byte; a comment up to the end of its line reads as the newline.
    fn next(&mut self) -> Option<u8> {
        let (&first, rest) = self.0.split_first()?;
        self.0 = rest;
        if first != b'#' {
            return Some(first);
        }
        let end = self.0.iter().position(|&byte| byte == b'\n')?;
        self.0 = &self.0[end + 1..];
        Some(b'\n')
    }

    fn after_spaces(&mut self) -> Option<u8> {
        loop {
            let byte = self.next()?;
            if !byte.is_ascii_whitespace() && byte != 0x0b {
                return Some(byte);
            }
        }
    }

    /// A decimal number and the one byte that ends it.
    fn number(&mut self) -> Option<u32> {
        let mut byte = self.after_spaces()?;
        let mut number = 0u32;
        if !byte.is_ascii_digit() {
            return None;
        }
        loop {
            number = number
                .checked_mul(10)?
                .checked_add(u32::from(byte - b'0'))?;
            match self.next() {
                Some(next) if next.is_ascii_digit() => byte = next,
                _ => return Some(number),
            }
        }
    }
}

#[cfg(test)]
#[path = "pbm/tests/pbm_test.rs"]
mod tests;
