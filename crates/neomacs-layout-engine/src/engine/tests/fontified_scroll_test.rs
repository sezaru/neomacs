//! Scrolling through text that gets its faces while it comes into view.

use super::face_overlay_replay_test::assert_matches_full_layout;
use super::*;

#[test]
fn every_scroll_into_unfontified_text_keeps_the_rows_that_stay() {
    let text = (0..600)
        .map(|n| format!("line {n} of the text\n"))
        .collect::<String>();
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str(
        "(progn
           (setq bidi-paragraph-direction 'left-to-right)
           (defalias 'embolden-chunk (function (lambda (start)
             (save-excursion
               (goto-char start)
               (forward-line 3)
               (put-text-property start (point) 'face 'bold)
               (put-text-property start (point) 'fontified t)))))
           (setq fontification-functions '(embolden-chunk))
           (defalias 'show-line (function (lambda (n)
             (goto-char 1)
             (forward-line n)
             (set-window-start nil (point))
             (forward-line 12)))))",
    )
    .expect("setup");
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    eval.eval_str("(show-line 300)").expect("start");
    engine.layout_frame_rust(&mut eval, frame);
    let full = engine.last_layout_stats().relaid_body_rows;
    for line in [
        290, 280, 270, 279, 288, 297, 306, 296, 286, 276, 266, 256, 262,
    ] {
        let step = format!("(show-line {line})");
        eval.eval_str(&step).expect("scroll");
        engine.layout_frame_rust(&mut eval, frame);
        let stats = engine.last_layout_stats().clone();
        assert!(
            stats.full_windows == 0 && stats.relaid_body_rows < full,
            "{step}: {stats:?}"
        );
        assert_matches_full_layout(&mut eval, &mut engine, frame, &step);
    }
}
