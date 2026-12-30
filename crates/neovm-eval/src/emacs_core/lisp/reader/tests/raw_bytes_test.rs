use super::*;
use neovm_value::heap_types::LispString;

#[test]
fn invalid_read_syntax_in_unibyte_string_counts_raw_bytes_by_line_and_column() {
    crate::test_utils::init_test_tracing();
    let payload = invalid_read_syntax_data_in_text(
        &LispString::from_unibyte(b"a\n\xffz".to_vec()),
        3,
        "bad read".to_string(),
    );

    assert_eq!(payload[0].as_utf8_str(), Some("bad read"));
    assert_eq!(payload[1].as_fixnum(), Some(2));
    assert_eq!(payload[2].as_fixnum(), Some(1));
}

#[test]
fn invalid_read_syntax_in_multibyte_string_counts_chars_not_storage_bytes() {
    crate::test_utils::init_test_tracing();
    let payload = invalid_read_syntax_data_in_text(
        &LispString::from_utf8("é\nλx"),
        "é\nλ".len(),
        "bad read".to_string(),
    );

    assert_eq!(payload[0].as_utf8_str(), Some("bad read"));
    assert_eq!(payload[1].as_fixnum(), Some(2));
    assert_eq!(payload[2].as_fixnum(), Some(1));
}
