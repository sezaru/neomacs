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
        let text = format!("{} b{tail} and some more words\n", "a".repeat(columns - 2));
        let actual = row_starts(&text, width);
        if actual != starts {
            wrong.push(format!("{columns} {tail:?}: {actual:?}, GNU {starts:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

struct WideImageHost;

impl DisplayHost for WideImageHost {
    fn realize_gui_frame(&mut self, _request: GuiFrameHostRequest) -> Result<(), String> {
        Ok(())
    }

    fn resize_gui_frame(&mut self, _request: GuiFrameHostRequest) -> Result<(), String> {
        Ok(())
    }

    fn image_catalog(&self) -> Option<&dyn ImageCatalog> {
        Some(self)
    }
}

impl ImageCatalog for WideImageHost {
    fn lookup(&self, _request: ImageResolveRequest, _limit: ImageSizeLimit) -> ImageLookup {
        ImageLookup::Pending(PendingImage::new(
            test_image_load(7),
            neomacs_display_protocol::ImageLayoutExtent::new(100, 40),
        ))
    }
}

/// What a replacement or a taller word does to the end of a row, in a window
/// of 25 columns of 8 pixels. The row starts are GNU's, and so is which part of
/// a pair of rows is the taller one.
#[test]
fn what_moves_to_the_next_row_leaves_no_height_behind() {
    const TALL: &str = "'(face (:height 1.6))";
    const IMAGE: &str = "'(display (image :type png :file \"/nonexistent/wide.png\"))";
    const STRETCH: &str = "'(display (space :width 10))";
    let columns = |width| row_starts(&"a".repeat(60), width)[0] - 1;
    let width = (200 + 8 * (25 - columns(200))) as u32;
    let (ten, seventeen, twenty) = ("a".repeat(10), "a".repeat(17), "a".repeat(20));
    let mut wrong = Vec::new();
    for (before, covered, properties, after, starts, first_row_is_taller) in [
        (
            format!("{seventeen} "),
            "tallword",
            TALL,
            "",
            vec![19],
            false,
        ),
        (format!("{seventeen} "), "Q", IMAGE, "", vec![19, 32], false),
        (
            format!("{ten} "),
            "Q",
            IMAGE,
            "bbbbbbbbbbbbbb",
            vec![12, 25],
            false,
        ),
        (ten.clone(), " ", IMAGE, "bbbbbbbb", vec![12, 32], true),
        (
            format!("{ten} "),
            "Q",
            STRETCH,
            "bbbbbbbbbbbbbb",
            vec![12, 28],
            false,
        ),
        (ten.clone(), " ", STRETCH, "bbbbbbbb", vec![12, 32], false),
        (
            format!("{twenty} "),
            "Q",
            "'(display \"wordword\")",
            "",
            vec![22, 35],
            false,
        ),
        (
            twenty.clone(),
            "Q",
            "'(display \"wordword\")",
            "",
            vec![21, 34],
            false,
        ),
        (
            format!("{ten} "),
            "Q",
            "'(display \"bbbbb\")",
            "cccccccccccc",
            vec![12, 31],
            false,
        ),
        (
            format!("{ten} "),
            "Q",
            "'(display \"bbb \")",
            "cccccccccccc",
            vec![13, 37],
            false,
        ),
        (
            format!("{twenty} "),
            "Q",
            "'(display \"word word\")",
            "",
            vec![22, 35],
            false,
        ),
        (
            format!("{ten} "),
            "Q",
            "'(display \"wordwordwordwordwordwordwordword\")",
            "",
            vec![12, 12],
            false,
        ),
        (
            ten.clone(),
            " ",
            "'(display \"bbbbb\")",
            "cccccccccccc",
            vec![12, 36],
            false,
        ),
    ] {
        let text = format!("{before}{covered}{after} more words\nnext");
        let (mut eval, frame, _, window) = incr_editing_frame(&text, width, 240);
        realize_test_gui_frame(&mut eval, frame);
        eval.set_display_host(Box::new(WideImageHost));
        let from = before.len() + 1;
        let to = from + covered.len();
        eval.eval_str(&format!(
            "(progn (setq word-wrap t truncate-lines nil)
                    (add-text-properties {from} {to} {properties}))"
        ))
        .unwrap();
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        engine.layout_frame_rust(&mut eval, frame);
        let snapshot = eval.frame_manager().get(frame).unwrap();
        let rows = &snapshot.redisplay_snapshot(window).unwrap().rows;
        let actual = rows[1..=starts.len()]
            .iter()
            .map(|row| row.start_buffer_pos.map_or(0, |position| position.as_i64()))
            .collect::<Vec<_>>();
        let plain = rows
            .iter()
            .find(|row| row.start_buffer_pos.map(|pos| pos.as_i64()) == Some(text.len() as i64 - 3))
            .map(|row| row.height);
        let taller = plain.is_some_and(|plain| rows[0].height > plain);
        if actual != starts || taller != first_row_is_taller || plain.is_none() {
            wrong.push(format!(
                "{text:?} {properties}: {actual:?}, GNU {starts:?}; heights {:?}",
                rows.iter().map(|row| row.height).collect::<Vec<_>>()
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
