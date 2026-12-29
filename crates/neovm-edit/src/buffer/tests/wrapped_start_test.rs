use super::*;
use crate::buffer::{BufferManager, CharPos0};

fn put(from: usize, to: usize, property: WellKnown) -> impl FnOnce(&mut Buffer) {
    move |buffer| {
        buffer.text_props_put_property_in_emacs_byte_range(
            EmacsByteRange::new(EmacsBytePos::new(from), EmacsBytePos::new(to)),
            Value::symbol(property),
            Value::T,
        );
    }
}

fn restarts(text: &str, at: usize, change: impl FnOnce(&mut Buffer)) -> bool {
    crate::test_utils::init_test_tracing();
    let mut manager = BufferManager::new();
    let id = manager.create_buffer("wrapped");
    manager.insert_into_buffer(id, text).expect("insert");
    let buffer = manager.get_mut(id).expect("buffer");
    change(buffer);
    buffer.wrapped_line_restarts_at(buffer.char_pos_to_emacs_byte_pos_clamped(CharPos0::new(at)))
}

#[test]
fn a_row_of_plain_text_stands_alone() {
    let text = "first\na long line of 中文 words\nlast";
    assert!(restarts(text, 12, |_| {}));
    assert!(restarts(text, 21, |_| {}));
    for line_start in [0, 6, 30] {
        assert!(!restarts(text, line_start, |_| {}), "{line_start}");
    }
    assert!(!restarts(text, text.chars().count(), |_| {}));
}

#[test]
fn a_tab_counts_only_behind_the_row_start() {
    let text = "a\tb some words\tand more\n\tnext";
    assert!(!restarts(text, 7, |_| {}));
    assert!(restarts(text, 19, |_| {}));
}

#[test]
fn text_from_right_to_left_does_not_stand_alone() {
    for text in [
        "some words \u{5d0}\u{5d1} more words",
        "\u{5d0} some more words",
    ] {
        assert!(!restarts(text, 5, |_| {}), "{text}");
    }
}

#[test]
fn a_very_long_line_is_not_read() {
    let text = "word ".repeat(10_000);
    assert!(!restarts(&text, 25_000, |_| {}));
}

#[test]
fn replaced_and_hidden_text_reaches_over_the_row_start() {
    for (property, blocks) in [
        (WellKnown::Display, true),
        (WellKnown::Invisible, true),
        (WellKnown::Category, true),
        (WellKnown::Face, false),
    ] {
        let text = "some words that wrap";
        for (from, to) in [(3, 10), (8, 12), (10, 14)] {
            assert_eq!(
                restarts(text, 10, put(from, to, property)),
                !blocks,
                "{property:?} {from}-{to}"
            );
        }
        assert!(restarts(text, 10, put(2, 9, property)), "{property:?}");
        assert!(restarts(text, 10, put(11, 14, property)), "{property:?}");
    }
}

#[test]
fn a_string_at_the_row_start_belongs_to_either_row() {
    for (property, blocks) in [
        (WellKnown::BeforeString, true),
        (WellKnown::AfterString, true),
        (WellKnown::Display, true),
        (WellKnown::Face, false),
    ] {
        for (from, to) in [(10, 10), (4, 10), (10, 14), (4, 14)] {
            let add = |buffer: &mut Buffer| {
                let overlay = Value::make_overlay(neovm_value::heap_types::OverlayDataInit {
                    serial: neovm_value::heap_types::OverlaySerialSource::Mint,
                    plist: Value::list(vec![Value::symbol(property), Value::T]),
                    buffer: Some(buffer.id()),
                    start: from,
                    end: to,
                    front_advance: false,
                    rear_advance: false,
                });
                buffer.overlays.insert_overlay(overlay);
            };
            assert_eq!(
                restarts("some words that wrap", 10, add),
                !blocks,
                "{property:?} {from}-{to}"
            );
        }
    }
}
