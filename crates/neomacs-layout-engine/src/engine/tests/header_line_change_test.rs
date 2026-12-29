//! A new header, mode or tab line leaves the text of a window as it is unless
//! it takes another height.

use super::face_overlay_replay_test::assert_matches_full_layout;
use super::*;

#[test]
fn a_header_line_of_the_same_height_keeps_the_rows() {
    let text = (0..200)
        .map(|n| format!("line {n} of the text\n"))
        .collect::<String>();
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str(
        "(progn (setq header-line-format \"busy 0\" bidi-paragraph-direction 'left-to-right)
                (goto-char 1)
                (setq marker (make-overlay 60 61)))",
    )
    .expect("setup");
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    let rows = |eval: &mut Context| {
        eval.eval_str("(window-end nil t)")
            .expect("window end")
            .as_fixnum()
            .expect("fixnum")
    };
    let before = rows(&mut eval);
    // The change, and whether the text has to be laid out again.
    let steps = [
        ("(setq header-line-format \"busy 1\")", false),
        ("(setq mode-line-format \"other\")", false),
        (
            "(progn (setq header-line-format \"busy 2\")
                    (overlay-put marker 'before-string \"*\"))",
            false,
        ),
        (
            "(progn (setq header-line-format \"busy 3\")
                    (overlay-put marker 'before-string \"o\"))",
            false,
        ),
        (
            "(setq header-line-format (propertize \"tall\" 'face '(:height 3.0)))",
            true,
        ),
        ("(setq header-line-format \"busy 4\")", true),
        ("(setq header-line-format nil)", true),
        ("(setq header-line-format \"busy 5\")", true),
        ("(setq tab-line-format \"tabs\")", true),
        ("(setq tab-line-format \"other tabs\")", false),
    ];
    for (change, whole) in steps {
        eval.eval_str(change).expect("change");
        engine.layout_frame_rust(&mut eval, frame);
        let stats = engine.last_layout_stats().clone();
        assert_eq!(stats.full_windows > 0, whole, "{change}: {stats:?}");
        assert_matches_full_layout(&mut eval, &mut engine, frame, change);
    }
    eval.eval_str("(setq tab-line-format nil header-line-format \"end\")")
        .expect("change");
    engine.layout_frame_rust(&mut eval, frame);
    assert_eq!(rows(&mut eval), before);
}
