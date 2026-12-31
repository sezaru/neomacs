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

#[test]
fn moving_point_above_the_window_keeps_the_rows_that_stay() {
    let text = (0..600)
        .map(|n| format!("line {n} of the text\n"))
        .collect::<String>();
    for (numbers, fontify) in [
        ("nil", false),
        ("t", false),
        ("'relative", false),
        ("'relative", true),
    ] {
        let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
        realize_test_gui_frame(&mut eval, frame);
        eval.eval_str(&format!(
            "(progn
               (setq bidi-paragraph-direction 'left-to-right scroll-conservatively 10
                     display-line-numbers {numbers}
                     current-line (make-overlay 1 1))
               (overlay-put current-line 'face 'highlight)
               (defalias 'mark-line (function (lambda ()
                 (move-overlay current-line (line-beginning-position)
                               (line-beginning-position 2)))))
               (defalias 'embolden-line (function (lambda (start)
                 (save-excursion
                   (goto-char start)
                   (put-text-property start (line-beginning-position 3) 'face 'bold)
                   (put-text-property start (line-beginning-position 2) 'fontified t)))))
               (if {fontify} (setq fontification-functions '(embolden-line)))
               (goto-char 1)
               (forward-line 300)
               (set-window-start nil (point))
               (forward-line 3)
               (mark-line))",
            fontify = if fontify { "t" } else { "nil" },
        ))
        .expect("setup");
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        engine.layout_frame_rust(&mut eval, frame);
        engine.layout_frame_rust(&mut eval, frame);
        for lines in [1, 2, 1, 1, 1, 4, 1, 3] {
            let step = format!("(progn (forward-line -{lines}) (mark-line))");
            eval.eval_str(&step).expect("move");
            engine.layout_frame_rust(&mut eval, frame);
            let stats = engine.last_layout_stats().clone();
            let label = format!("numbers {numbers}, fontify {fontify}: {step}");
            assert_eq!(stats.full_windows, 0, "{label}: {stats:?}");
            assert_matches_full_layout(&mut eval, &mut engine, frame, &label);
        }
    }
}

#[test]
fn the_scroll_hook_of_one_window_runs_a_limited_number_of_times() {
    use crate::engine::{
        MAX_WINDOW_SCROLL_HOOK_RUNS, RedisplayLispLedger, WindowPositionPublication,
        WindowScrollHookSite,
    };
    let window = neovm_core::window::WindowId(5);
    let other = neovm_core::window::WindowId(6);
    let start = |position: usize| ResolvedWindowStart::from_layout_charpos(position as i64);
    let runs = |ledger: &RedisplayLispLedger, window, position| {
        matches!(
            ledger.publication_for_site(
                WindowPositionPublication::Redisplay,
                WindowScrollHookSite::new(window, start(position)),
            ),
            WindowPositionPublication::Redisplay
        )
    };
    let mut ledger = RedisplayLispLedger::default();
    for run in 0..MAX_WINDOW_SCROLL_HOOK_RUNS {
        assert!(runs(&ledger, window, 10 * run), "run {run}");
        ledger.acknowledge_hook_resume(window, start(10 * run));
        assert!(!runs(&ledger, window, 10 * run), "run {run}");
    }
    assert!(!runs(&ledger, window, 100_000));
    assert!(runs(&ledger, other, 100_000));
}
