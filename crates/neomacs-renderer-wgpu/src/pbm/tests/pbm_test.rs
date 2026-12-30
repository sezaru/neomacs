use super::*;

const FG: [u8; 4] = [1, 2, 3, 255];
const BG: [u8; 4] = [7, 8, 9, 255];

fn bits(data: &[u8]) -> Option<(u32, u32, String)> {
    let (width, height, rgba) = decode_bitmap(data, FG, BG)?;
    let bits = rgba
        .chunks_exact(4)
        .map(|pixel| if pixel == FG { '1' } else { '0' })
        .collect();
    Some((width, height, bits))
}

#[test]
fn set_bits_take_the_foreground_and_the_others_the_background() {
    let (_, _, rgba) = decode_bitmap(b"P1\n2 1\n10\n", FG, BG).unwrap();
    assert_eq!(rgba, [FG, BG].concat());
}

#[test]
fn plain_bitmaps_take_digits_with_and_without_spaces_and_comments() {
    let expected = Some((3, 2, "101011".to_string()));
    assert_eq!(bits(b"P1\n3 2\n101011\n"), expected);
    assert_eq!(bits(b"P1 # one\n3 # two\n2\n1 0 1\n# x\n0 1 1"), expected);
}

#[test]
fn a_plain_bitmap_that_ends_early_is_filled_with_the_background() {
    assert_eq!(bits(b"P1\n2 2\n11"), Some((2, 2, "1100".to_string())));
}

#[test]
fn raw_bitmaps_pad_their_rows_to_whole_bytes() {
    assert_eq!(
        bits(b"P4\n9 2\n\x80\x80\x01\x00"),
        Some((9, 2, "100000001000000010".to_string()))
    );
    assert_eq!(bits(b"P4\n9 2\n\x80\x80\x01"), None);
}

#[test]
fn other_formats_and_broken_headers_are_refused() {
    for data in [
        &b"P2\n1 1\n255\n9"[..],
        b"P5\n1 1\n255\n9",
        b"P1\nx 1\n1",
        b"P1\n0 1\n",
        b"P1\n99999999999 1\n1",
        b"P1\n65535 65535\n1",
        b"P1",
        b"",
    ] {
        assert_eq!(bits(data), None);
    }
}
