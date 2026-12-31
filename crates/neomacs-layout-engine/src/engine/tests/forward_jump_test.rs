//! A jump far below the window must land where laying out the old window first
//! and measuring from its rows would have put it.

use super::plain_rows_test::Lcg;
use super::*;
use std::sync::atomic::Ordering::Relaxed;

const SETTINGS: [&str; 7] = [
    "(setq word-wrap t)",
    "(setq word-wrap nil)",
    "(setq truncate-lines t)",
    "(setq word-wrap t scroll-conservatively 10 scroll-margin 1)",
    "(setq word-wrap nil scroll-conservatively 101 scroll-margin 3)",
    "(setq word-wrap t scroll-step 4)",
    "(setq truncate-lines t scroll-conservatively 10 display-line-numbers t)",
];

fn text(rng: &mut Lcg) -> String {
    (0..500)
        .map(|_| {
            let words = [0, 2, 9, 9, 40][rng.below(5)];
            let mut line = (0..words)
                .map(|_| ["a", "word", "wrapping", "(defun", "end\t"][rng.below(5)])
                .collect::<Vec<_>>()
                .join(" ");
            line.push('\n');
            line
        })
        .collect()
}

#[test]
fn a_far_jump_lands_where_the_rows_of_the_old_window_put_it() {
    let mut decided = 0;
    for seed in 0..70 {
        let mut rng = Lcg::new(seed);
        let setup = SETTINGS[seed as usize % SETTINGS.len()];
        let text = text(&mut rng);
        let (mut ev, frame, _, window) =
            incr_editing_frame(&text, [420, 800][rng.below(2)], [300, 610][rng.below(2)]);
        let max = text.chars().count();
        let from = 1 + rng.below(max / 2);
        let distance = [60, 1500, 4000, 12_000][rng.below(4)];
        let to = (from + rng.below(distance)).min(max);
        let folds: String = (0..rng.below(6))
            .map(|_| {
                let start = 1 + rng.below(max);
                let end = (start + rng.below(600)).min(max);
                format!("(put-text-property {start} {end} 'invisible t)")
            })
            .collect();
        ev.eval_str(&format!("(progn {setup} {folds})")).unwrap();
        let mut land = |from_rows: bool| {
            FORWARD_JUMPS_FROM_ROWS.store(from_rows, Relaxed);
            let mut engine = crate::font::metrics::test_catalog::layout_engine();
            ev.eval_str(&format!(
                "(progn (goto-char {from}) (beginning-of-line) (set-window-start nil (point)))"
            ))
            .unwrap();
            engine.layout_frame_rust(&mut ev, frame);
            ev.eval_str(&format!("(goto-char {to})")).unwrap();
            engine.layout_frame_rust(&mut ev, frame);
            let start = ev.eval_str("(window-start)").unwrap().as_fixnum().unwrap();
            (start, engine.last_frame_window_layout_attempts(window))
        };
        let (measured, slow) = land(true);
        let (start, attempts) = land(false);
        FORWARD_JUMPS_FROM_ROWS.store(false, Relaxed);
        assert_eq!(
            start, measured,
            "seed {seed}: {setup} {folds} from {from} to {to}, {slow} and {attempts} layouts"
        );
        decided += usize::from(attempts < slow);
    }
    assert!(decided > 15, "only {decided} jumps were decided at once");
}

/// The region narrowed to lies far from the window as it was.
#[test]
fn narrowing_away_from_the_window_shows_point() {
    let text: String = (0..400)
        .map(|line| format!("line {line} with some text\n"))
        .collect();
    let (mut ev, frame, _, _) = incr_editing_frame(&text, 700, 900);
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    let number =
        |ev: &mut Context, form: &str| ev.eval_str(form).expect(form).as_fixnum().expect(form);
    for truncate in ["t", "nil"] {
        for conservatively in [0, 1, 50, 100, 101, 1000] {
            for (from, to, point) in [
                (1, 2000, 1900),
                (1, 2000, 2000),
                (6000, 9000, 6000),
                (6000, 9000, 6100),
                (3500, 3800, 3800),
            ] {
                let case = format!("{truncate} {conservatively} {from}-{to} {point}");
                ev.eval_str(&format!(
                    "(progn (widen) (setq truncate-lines {truncate} scroll-conservatively 0)
                            (goto-char 4300) (set-window-start nil 4000))"
                ))
                .unwrap();
                engine.layout_frame_rust(&mut ev, frame);
                let end = number(&mut ev, "(window-end)");
                assert!(end > 4300, "{case}: {end}");
                ev.eval_str(&format!(
                    "(progn (setq scroll-conservatively {conservatively})
                            (narrow-to-region {from} {to}) (goto-char {point}))"
                ))
                .unwrap();
                assert_eq!(number(&mut ev, "(window-end)"), end, "{case}");
                engine.layout_frame_rust(&mut ev, frame);
                let (start, shown_to) = (
                    number(&mut ev, "(window-start)"),
                    number(&mut ev, "(window-end)"),
                );
                assert!(
                    start <= point && point <= shown_to && start < to,
                    "{case}: shows {start} to {shown_to}"
                );
                if from == 6000 {
                    assert_eq!(start, 6000, "{case}");
                }
            }
        }
    }
}

/// Selecting another window makes redisplay look for the line a window starts
/// in, which is not the last line of the region when the start lies behind it.
#[test]
fn a_start_behind_the_region_is_chosen_anew_after_another_window_was_selected() {
    let text: String = (0..400)
        .map(|line| format!("line {line} with some text\n"))
        .collect();
    let (mut ev, frame, _, _) = incr_editing_frame(&text, 700, 900);
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    ev.eval_str(
        "(progn (setq truncate-lines t) (goto-char 4300) (set-window-start nil 3995)
                (set-window-new-pixel nil (/ (window-pixel-height) 2))
                (split-window-internal nil (/ (window-pixel-height) 2) nil nil))",
    )
    .unwrap();
    engine.layout_frame_rust(&mut ev, frame);
    ev.eval_str("(progn (narrow-to-region 3700 3800) (select-window (next-window)))")
        .unwrap();
    engine.layout_frame_rust(&mut ev, frame);
    let starts = ev
        .eval_str("(+ (* 10000 (window-start)) (window-start (next-window)))")
        .unwrap()
        .as_fixnum()
        .unwrap();
    assert_eq!((starts / 10000, starts % 10000), (3700, 3700));
}

/// Narrowing in one window leaves the point of another one on the same text
/// outside of the region. That window shows the edge of the region then.
#[test]
fn a_window_whose_point_was_cut_off_shows_the_edge_of_the_region() {
    let text: String = (0..400)
        .map(|line| format!("line {line} with some text\n"))
        .collect();
    let (mut ev, frame, _, _) = incr_editing_frame(&text, 700, 900);
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    ev.eval_str(
        "(progn (goto-char 1950) (set-window-start nil 1693)
                (set-window-new-pixel nil (/ (window-pixel-height) 2))
                (setq other (split-window-internal nil (/ (window-pixel-height) 2) nil nil)))",
    )
    .unwrap();
    let number =
        |ev: &mut Context, form: &str| ev.eval_str(form).expect(form).as_fixnum().expect(form);
    for truncate in ["t", "nil"] {
        for conservatively in [0, 10, 101] {
            for (from, to, start, point, moved) in [
                (1, 2000, 1693, 1900, 6100),
                (1, 2000, 1693, 1900, 2100),
                (1693, 6000, 1900, 2100, 1),
                (1693, 3000, 1900, 2100, 4000),
            ] {
                let case = format!("{truncate} {conservatively} {from}-{to} {moved}");
                ev.eval_str(&format!(
                    "(progn (widen) (goto-char 1950) (set-window-start nil 1693)
                            (setq truncate-lines {truncate} scroll-conservatively 0)
                            (set-window-start other {start}) (set-window-point other {point}))"
                ))
                .unwrap();
                engine.layout_frame_rust(&mut ev, frame);
                ev.eval_str(&format!(
                    "(progn (setq scroll-conservatively {conservatively})
                            (set-window-point other {moved}) (narrow-to-region {from} {to}))"
                ))
                .unwrap();
                engine.layout_frame_rust(&mut ev, frame);
                let shown = (
                    number(&mut ev, "(window-start other)"),
                    number(&mut ev, "(window-end other)"),
                );
                let edge = moved.clamp(from, to);
                assert!(
                    shown.0 <= edge && edge <= shown.1 && shown.0 < to,
                    "{case}: shows {shown:?}"
                );
                if to == 2000 || edge == from {
                    assert_eq!(shown.0, 1693, "{case}");
                }
            }
        }
    }
}

#[test]
fn deleting_the_rest_of_a_buffer_in_two_windows_shows_half_a_page() {
    let text: String = (0..400)
        .map(|line| format!("line {line} with some text\n"))
        .collect();
    let number =
        |ev: &mut Context, form: &str| ev.eval_str(form).expect(form).as_fixnum().expect(form);
    for truncate in ["t", "nil"] {
        for from in [3000, 3995, 2990, 1000] {
            let case = format!("{truncate} {from}");
            let (mut ev, frame, _, _) = incr_editing_frame(&text, 700, 900);
            let mut engine = crate::font::metrics::test_catalog::layout_engine();
            ev.eval_str(&format!(
                "(progn (setq truncate-lines {truncate})
                        (set-window-new-pixel nil (/ (window-pixel-height) 2))
                        (setq other (split-window-internal nil (/ (window-pixel-height) 2) nil nil))
                        (goto-char 4300) (set-window-start nil 3995))"
            ))
            .unwrap();
            engine.layout_frame_rust(&mut ev, frame);
            assert_eq!(number(&mut ev, "(window-start)"), 3995, "{case}");
            ev.eval_str(&format!("(delete-region {from} (point-max))"))
                .unwrap();
            engine.layout_frame_rust(&mut ev, frame);
            let start = number(&mut ev, "(window-start)");
            ev.eval_str("(recenter)").unwrap();
            engine.layout_frame_rust(&mut ev, frame);
            assert_eq!(start, number(&mut ev, "(window-start)"), "{case}");
            assert!(start < from - 100, "{case}: {start}");
        }
    }
}

/// Emacs keeps point on the last whole row and starts the window at the
/// beginning of a line, however long the lines are that are cut off.
#[test]
fn text_appended_behind_cut_lines_moves_the_window_by_as_many_lines() {
    for (height, graphical) in (296..=320).flat_map(|height| [(height, false), (height, true)]) {
        let mut text = "line\n".repeat(60);
        let (mut ev, frame, _, window) = incr_editing_frame(&text, 480, height);
        if graphical {
            realize_test_gui_frame(&mut ev, frame);
        }
        ev.eval_str(
            "(progn (setq truncate-lines t auto-hscroll-mode nil scroll-conservatively 101)
                    (goto-char (point-max)))",
        )
        .unwrap();
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        engine.layout_frame_rust(&mut ev, frame);
        for count in [1, 2, 3, 1, 4, 6, 2, 3, 5, 1] {
            let more: String = (1..=count)
                .map(|line| format!("more {}\n", "w".repeat(line % 2 * (400 + 97 * line))))
                .collect();
            ev.eval_str(&format!("(insert {more:?})")).unwrap();
            text.push_str(&more);
            engine.layout_frame_rust(&mut ev, frame);
            let start = ev.eval_str("(window-start)").unwrap().as_fixnum().unwrap() as usize - 1;
            assert!(
                text[..start].ends_with('\n'),
                "{height} {graphical} {count}: {start}"
            );
            let frame = ev.frame_manager().get(frame).unwrap();
            let snapshot = frame.redisplay_snapshot(window).unwrap();
            let row = &snapshot.rows[text[start..].matches('\n').count()];
            let body = snapshot.regions.text_body.height as i64;
            let bottom = row.y + row.height;
            assert!(
                bottom <= body && bottom + row.height > body,
                "{height} {graphical} {count}: {bottom} of {body}"
            );
        }
    }
}

/// Point goes to the end of a cut line below the window: the line comes to the
/// last whole row, not to the top.
#[test]
fn a_jump_to_the_end_of_a_cut_line_scrolls_just_far_enough() {
    let lengths = [
        0, 165, 373, 394, 36, 0, 311, 397, 297, 422, 247, 197, 41, 65, 37, 0, 397, 0, 0, 452, 0,
        108, 413, 344, 463, 380, 462, 0, 30, 310, 0, 0, 0,
    ];
    let text: String = lengths
        .iter()
        .chain([0; 60].iter())
        .map(|&length| "w".repeat(length) + "\n")
        .collect();
    let line_end = |line: usize| lengths[..=line].iter().sum::<usize>() + line + 1;
    let mut wrong = Vec::new();
    for (height, graphical) in (290..=325).flat_map(|height| [(height, false), (height, true)]) {
        for jump in 16..=32 {
            let (mut ev, frame, _, window) = incr_editing_frame(&text, 480, height);
            if graphical {
                realize_test_gui_frame(&mut ev, frame);
            }
            ev.eval_str(
                "(progn (setq truncate-lines t auto-hscroll-mode nil scroll-conservatively 101)
                        (goto-char 1))",
            )
            .unwrap();
            let mut engine = crate::font::metrics::test_catalog::layout_engine();
            engine.layout_frame_rust(&mut ev, frame);
            ev.eval_str(&format!("(goto-char {})", line_end(jump)))
                .unwrap();
            engine.layout_frame_rust(&mut ev, frame);
            let start = ev.eval_str("(window-start)").unwrap().as_fixnum().unwrap() as usize - 1;
            let top = text[..start].matches('\n').count();
            let frame = ev.frame_manager().get(frame).unwrap();
            let snapshot = frame.redisplay_snapshot(window).unwrap();
            let body = snapshot.regions.text_body.height as i64;
            let row = &snapshot.rows[jump - top];
            let bottom = row.y + row.height;
            if top > 0 && bottom + row.height <= body || bottom > body {
                wrong.push((height, graphical, jump, top, bottom, body));
            }
        }
    }
    assert!(wrong.is_empty(), "{} {wrong:?}", wrong.len());
}
