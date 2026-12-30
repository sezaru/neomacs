//! Where a word-wrapped line breaks when a tab or a two-column control
//! character meets the right edge.

use super::*;

fn row_starts(text: &str, width: u32) -> Vec<i64> {
    let (mut eval, frame, _, window) = incr_editing_frame(text, width, 240);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str("(setq word-wrap t truncate-lines nil)")
        .unwrap();
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    let snapshot = eval.frame_manager().get(frame).unwrap();
    let snapshot = snapshot.redisplay_snapshot(window).unwrap();
    let starts = snapshot.rows.iter().filter_map(|row| row.start_buffer_pos);
    starts.map(|position| position.as_i64()).skip(1).collect()
}

/// The row starts are GNU's, in a window of 25 columns.
#[test]
fn tabs_and_control_characters_move_down_with_the_word_before_them() {
    let columns = |width| row_starts(&"a".repeat(60), width)[0] - 1;
    let width = (200 + 8 * (25 - columns(200))) as u32;
    assert_eq!(columns(width), 25);
    let mut wrong = Vec::new();
    for (columns, tail, starts) in [
        (22, "\t", vec![25, 45]),
        (22, "  \tz", vec![22, 37, 48]),
        (23, "\tz", vec![25, 47]),
        (23, "  \tz", vec![23, 38, 49]),
        (23, " \u{1}z", vec![25, 48]),
        (23, "x\u{1}", vec![23, 47]),
        (24, "\tz", vec![24, 42, 48]),
        (24, "\u{1}z", vec![24, 48]),
        (24, " \u{1}z", vec![26, 49]),
        (24, "x\u{1}", vec![24, 48]),
        (25, "\tz", vec![25, 43, 49]),
        (25, "\u{1}z", vec![25, 49]),
        (25, " \u{a0} \u{a0} z", vec![25, 47, 53]),
    ] {
        let text = format!(
            "{} b{tail} and some more words\n",
            "a".repeat(columns - 2)
        );
        let actual = row_starts(&text, width);
        if actual != starts {
            wrong.push(format!("{columns} {tail:?}: {actual:?}, GNU {starts:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
