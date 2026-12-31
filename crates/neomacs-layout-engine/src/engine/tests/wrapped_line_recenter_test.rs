//! Point leaving the bottom of a window whose lines wrap, with the default
//! `scroll-conservatively` 0. GNU `redisplay_window` goes to `recenter:`,
//! which moves back from point by DISPLAY rows (`move_it_vertically_backward`,
//! src/xdisp.c:21128-21223): point lands in the middle of the window after one
//! `try_window`, and the following motions stay on screen.

use super::*;
use crate::engine::viewport_retry_depth_probe as probe;

/// Text rows of `window` in the last published snapshot.
fn text_rows(
    eval: &Context,
    frame: neovm_core::window::FrameId,
    window: neovm_core::window::WindowId,
) -> Vec<neovm_core::window::DisplayRowSnapshot> {
    eval.frame_manager()
        .get(frame)
        .unwrap()
        .redisplay_snapshot(window)
        .unwrap()
        .rows
        .iter()
        .filter(|row| row.start_buffer_pos.is_some())
        .cloned()
        .collect()
}

/// Row index of a point that sits at the start of a logical line.
fn row_starting_at(rows: &[neovm_core::window::DisplayRowSnapshot], point: i64) -> Option<usize> {
    rows.iter()
        .position(|row| row.start_buffer_pos.map(LispCharPos1::as_i64) == Some(point))
}

fn window_start(
    eval: &Context,
    frame: neovm_core::window::FrameId,
    window: neovm_core::window::WindowId,
) -> i64 {
    match eval
        .frame_manager()
        .get(frame)
        .unwrap()
        .find_window(window)
        .unwrap()
    {
        neovm_core::window::Window::Leaf { window_start, .. } => window_start.as_i64(),
        _ => unreachable!("selected window is a leaf"),
    }
}

/// Characters per text row, measured from the first (continued) row.
fn row_columns(rows: &[neovm_core::window::DisplayRowSnapshot]) -> i64 {
    let row = &rows[0];
    row.end_buffer_pos.unwrap().as_i64() - row.start_buffer_pos.unwrap().as_i64()
}

#[test]
fn recentering_below_wrapped_lines_takes_one_walk_and_centres_point() {
    const LINE_CHARS: usize = 520;
    let line = format!("{}\n", "x".repeat(LINE_CHARS));
    let (mut eval, frame, _buffer, window) = incr_editing_frame(&line.repeat(200), 640, 400);
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    let rows = text_rows(&eval, frame, window);
    let window_rows = rows.len();
    let rows_per_line = LINE_CHARS.div_ceil(row_columns(&rows) as usize);
    assert!(
        rows_per_line >= 3 && window_rows >= 12,
        "fixture must wrap every line over several rows: {window_rows} rows, {rows_per_line} rows per line"
    );

    // A motion that stays on screen: the cost of a frame with no scroll.
    eval.eval_str("(goto-char (point-min)) (forward-line 1)")
        .unwrap();
    probe::reset();
    engine.layout_frame_rust(&mut eval, frame);
    let still_attempts = probe::attempts();

    // Point at the start of the first logical line that begins below the
    // last visible row.
    let line_len = line.len() as i64;
    let last_visible = rows.last().unwrap().end_buffer_pos.unwrap().as_i64();
    let point = ((last_visible - 1) / line_len + 1) * line_len + 1;
    eval.eval_str(&format!("(goto-char {point})")).unwrap();
    probe::reset();
    engine.layout_frame_rust(&mut eval, frame);
    let scroll_attempts = probe::attempts();

    let rows = text_rows(&eval, frame, window);
    let point_row = row_starting_at(&rows, point).unwrap_or_else(|| {
        panic!(
            "point {point} must be visible after redisplay; window-start {}",
            window_start(&eval, frame, window)
        )
    });
    assert!(
        scroll_attempts <= still_attempts + 1,
        "recentering must lay the window out at most once more than a frame \
         without scrolling: {scroll_attempts} walks vs {still_attempts} \
         (point on row {point_row} of {window_rows}, {rows_per_line} rows per line)"
    );
    assert!(
        point_row.abs_diff(window_rows / 2) <= 1,
        "recenter puts point half the window's DISPLAY rows down: row {point_row} of {window_rows}"
    );
}

/// Under `scroll-conservatively` GNU `try_scrolling` measures the rows down to
/// point (src/xdisp.c:19437-19445), gives up past the limit, and recenters. A
/// line with no newline between the window and point must not look one row away.
#[test]
fn conservative_scrolling_to_the_end_of_a_long_wrapped_line_recenters() {
    let text = format!("{}\nlast\n", "x".repeat(60_000));
    let (mut eval, frame, _buffer, window) = incr_editing_frame(&text, 640, 400);
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    eval.eval_str("(setq scroll-conservatively 10)").unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    let window_rows = text_rows(&eval, frame, window).len();

    eval.eval_str("(goto-char 60001)").unwrap();
    probe::reset();
    engine.layout_frame_rust(&mut eval, frame);
    let attempts = probe::attempts();
    let rows = text_rows(&eval, frame, window);
    let point_row = rows
        .iter()
        .position(|row| {
            row.start_buffer_pos.unwrap().as_i64() <= 60_001
                && 60_001 <= row.end_buffer_pos.unwrap().as_i64()
        })
        .unwrap_or_else(|| {
            panic!(
                "point must be visible after redisplay; window-start {} after {attempts} walks",
                window_start(&eval, frame, window)
            )
        });
    assert!(
        attempts <= 4,
        "one jump laid the window out {attempts} times"
    );
    assert!(
        point_row.abs_diff(window_rows / 2) <= 1,
        "point must be centred: row {point_row} of {window_rows}"
    );
}

#[test]
fn forward_line_through_wrapped_lines_recenters_by_display_rows() {
    const STEPS: usize = 200;
    let (mut eval, frame, buffer, window) = incr_editing_frame("x\n", 800, 1000);
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    // Size the lines to wrap over exactly three rows of this window.
    eval.eval_str(&format!(
        "(progn (erase-buffer) (insert (make-string {} ?x) \"\\n\") (goto-char (point-min)))",
        8 * 1024
    ))
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    let columns = row_columns(&text_rows(&eval, frame, window));
    let line_chars = 2 * columns + columns / 2;
    eval.eval_str(&format!(
        "(let ((lines {}))
           (erase-buffer)
           (while (> lines 0)
             (insert (make-string {line_chars} ?x) \"\\n\")
             (setq lines (1- lines)))
           (goto-char (point-min)))",
        STEPS * 2
    ))
    .unwrap();
    scroll_window_to(&mut eval, frame, window, buffer, 1, 0);
    engine.layout_frame_rust(&mut eval, frame);
    let window_rows = text_rows(&eval, frame, window).len() as i64;
    assert!(
        window_rows >= 40,
        "fixture needs a tall window: {window_rows} rows"
    );

    let mut start = window_start(&eval, frame, window);
    let mut changes = 0usize;
    for step in 0..STEPS {
        eval.eval_str("(forward-line 1)").unwrap();
        engine.layout_frame_rust(&mut eval, frame);
        let point = eval.eval_str("(point)").unwrap().as_fixnum().unwrap();
        assert!(
            row_starting_at(&text_rows(&eval, frame, window), point).is_some(),
            "step {step}: point {point} must be visible"
        );
        let now = window_start(&eval, frame, window);
        if now != start {
            changes += 1;
            start = now;
        }
    }
    // Model of a display-row recenter (GNU `recenter:`): point lands on row
    // rows/2; each step moves it three rows, so it leaves the window again
    // after `steps_per_recenter` motions.
    let steps_per_recenter = ((window_rows - 1 - window_rows / 2) / 3 + 1) as usize;
    let model_changes = STEPS.div_ceil(steps_per_recenter);
    assert!(
        changes <= model_changes + 2,
        "{STEPS} forward-line steps changed window-start {changes} times; \
         recentering by display rows does it about {model_changes} times \
         ({window_rows} rows, 3 rows per line)"
    );
}

#[test]
fn forward_line_through_two_row_wrapped_lines_recenters_by_display_rows() {
    // Two-row wrapped lines in an odd-height window (such as 57 rows in a
    // 200x60 terminal) are the critical regression case for a speculative
    // buffer-line recenter: `line_start_above(point, H/2)` advances past the
    // old window start (e.g., line 30 - 28 = line 2 > line 1), so accepting
    // any advancing buffer-line start places point on the bottom row and
    // rescrolls on every subsequent `forward-line`.
    const STEPS: usize = 200;
    // 944px frame height -> 57 text rows (odd, matching a 200x60 terminal).
    let (mut eval, frame, buffer, window) = incr_editing_frame("x\n", 800, 944);
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    eval.eval_str(&format!(
        "(progn (erase-buffer) (insert (make-string {} ?x) \"\\n\") (goto-char (point-min)))",
        8 * 1024
    ))
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    let columns = row_columns(&text_rows(&eval, frame, window));
    let line_chars = columns + columns / 2;
    eval.eval_str(&format!(
        "(let ((lines {}))
           (erase-buffer)
           (while (> lines 0)
             (insert (make-string {line_chars} ?x) \"\\n\")
             (setq lines (1- lines)))
           (goto-char (point-min)))",
        STEPS * 2
    ))
    .unwrap();
    scroll_window_to(&mut eval, frame, window, buffer, 1, 0);
    engine.layout_frame_rust(&mut eval, frame);
    let window_rows = text_rows(&eval, frame, window).len() as i64;
    assert!(
        window_rows >= 41 && window_rows % 2 == 1,
        "fixture needs a tall odd-row window: {window_rows} rows"
    );

    let mut start = window_start(&eval, frame, window);
    let mut changes = 0usize;
    for step in 0..STEPS {
        eval.eval_str("(forward-line 1)").unwrap();
        engine.layout_frame_rust(&mut eval, frame);
        let point = eval.eval_str("(point)").unwrap().as_fixnum().unwrap();
        assert!(
            row_starting_at(&text_rows(&eval, frame, window), point).is_some(),
            "step {step}: point {point} must be visible"
        );
        let now = window_start(&eval, frame, window);
        if now != start {
            changes += 1;
            start = now;
        }
    }
    let steps_per_recenter = ((window_rows - 1 - window_rows / 2) / 2 + 1) as usize;
    let model_changes = STEPS.div_ceil(steps_per_recenter);
    assert!(
        changes <= model_changes + 2,
        "{STEPS} forward-line steps through 2-row wrapped lines changed \
         window-start {changes} times; GNU display-row recentering does it \
         about {model_changes} times ({window_rows} rows, 2 rows per line)"
    );
}

#[test]
fn recentering_below_unwrapped_lines_takes_one_walk_and_centres_point() {
    // Short lines: counting buffer lines is exact, so the retry needs no
    // display motion and the window is still laid out once more at most.
    let (mut eval, frame, _buffer, window) = incr_editing_frame(&"x\n".repeat(400), 640, 400);
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    let rows = text_rows(&eval, frame, window);
    let window_rows = rows.len();
    assert!(
        window_rows >= 12,
        "fixture needs a tall window: {window_rows} rows"
    );

    eval.eval_str("(goto-char (point-min)) (forward-line 1)")
        .unwrap();
    probe::reset();
    engine.layout_frame_rust(&mut eval, frame);
    let still_attempts = probe::attempts();

    let last_visible = rows.last().unwrap().end_buffer_pos.unwrap().as_i64();
    // The start of the first line below the last visible row (2-char lines).
    let point = ((last_visible - 1) / 2 + 1) * 2 + 1;
    eval.eval_str(&format!("(goto-char {point})")).unwrap();
    probe::reset();
    engine.layout_frame_rust(&mut eval, frame);
    let scroll_attempts = probe::attempts();

    let rows = text_rows(&eval, frame, window);
    let point_row = row_starting_at(&rows, point).unwrap_or_else(|| {
        panic!(
            "point {point} must be visible after redisplay; window-start {}",
            window_start(&eval, frame, window)
        )
    });
    assert!(
        scroll_attempts <= still_attempts + 1,
        "{scroll_attempts} walks vs {still_attempts} (point on row {point_row} of {window_rows})"
    );
    assert!(
        point_row.abs_diff(window_rows / 2) <= 1,
        "recenter puts point half the window down: row {point_row} of {window_rows}"
    );
}

/// GNU `recenter:` moves back from point by the height of half the window
/// (`move_it_vertically_backward`, src/xdisp.c), whatever the rows hold.
#[test]
fn recentering_below_tall_lines_puts_point_in_the_middle() {
    for (tall, policy) in [
        (vec![2, 3], 0),
        (vec![2, 3], 10),
        (vec![7, 8, 9, 10], 0),
        (vec![7, 8, 9, 10], 10),
        (vec![6, 7, 8, 9, 10, 11, 12, 13], 10),
        (vec![12, 13], 10),
    ] {
        for from in ["(point-min)", "(point-max)"] {
            let label = format!("{tall:?} lines above point are tall, from {from}, {policy}");
            let (mut eval, frame, _buffer, window) =
                incr_editing_frame(&"x\n".repeat(400), 640, 400);
            eval.eval_str(&format!("(setq scroll-conservatively {policy})"))
                .unwrap();
            for above in &tall {
                eval.eval_str(&format!(
                    "(put-text-property {0} (1+ {0}) 'line-height 6.0)",
                    (200 - above) * 2 + 2
                ))
                .unwrap();
            }
            let mut engine = crate::font::metrics::test_catalog::layout_engine();
            for place in [from, "401"] {
                eval.eval_str(&format!("(goto-char {place})")).unwrap();
                engine.layout_frame_rust(&mut eval, frame);
            }
            let rows = text_rows(&eval, frame, window);
            let start = window_start(&eval, frame, window);
            let point_row = row_starting_at(&rows, 401)
                .unwrap_or_else(|| panic!("{label}: point is not visible, start {start}"));
            let line = rows[point_row].height;
            let middle = (rows.last().unwrap().y + rows.last().unwrap().height - rows[0].y) / 2;
            let above = rows[point_row].y - rows[0].y;
            assert!(
                (middle - 2 * line..middle + line).contains(&above),
                "{label}: {above} pixels above point, the middle is {middle}, start {start}"
            );
        }
    }
}

/// Pixels above point in GNU Emacs 31.2 with lines of 20 pixels, a text area of
/// 564 by 792 and tall lines of 56, after a jump from the start of the buffer to
/// each of the lines 150 to 156.
#[test]
fn a_jump_leaves_as_much_above_point_as_emacs() {
    let long = |columns: usize| "x".repeat(columns);
    let cases: [(&str, String, i64, [i64; 7]); 6] = [
        ("short", "x\n".repeat(400), 0, [280; 7]),
        ("two rows", (long(120) + "\n").repeat(300), 0, [300; 7]),
        ("three rows", (long(220) + "\n").repeat(300), 0, [300; 7]),
        (
            "mixed",
            format!("x\n{}\nx\n", long(120)).repeat(300),
            0,
            [300; 7],
        ),
        (
            "tall",
            "x\n".repeat(400),
            7,
            [292, 292, 312, 332, 296, 292, 292],
        ),
        (
            "tall and wrapped",
            format!("{}\nx\nx\n", long(120)).repeat(100),
            5,
            [332, 292, 292, 292, 312, 332, 292],
        ),
    ];
    for (label, text, tall_every, expected) in cases {
        let (mut eval, frame, _buffer, window) = incr_editing_frame(&text, 808, 600);
        realize_test_gui_frame(&mut eval, frame);
        if tall_every > 0 {
            eval.eval_str(&format!(
                "(save-excursion
                   (goto-char 1)
                   (let ((line 0))
                     (while (< (point) (point-max))
                       (end-of-line)
                       (if (= 0 (mod line {tall_every}))
                           (put-text-property (point) (1+ (point)) 'line-height 56))
                       (forward-line 1)
                       (setq line (1+ line)))))"
            ))
            .expect(label);
        }
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        let above = (150..157).map(|line| {
            eval.eval_str("(progn (goto-char 1) (set-window-start nil 1))")
                .unwrap();
            engine.layout_frame_rust(&mut eval, frame);
            let point = eval
                .eval_str(&format!("(progn (forward-line {line}) (point))"))
                .unwrap()
                .as_fixnum()
                .unwrap();
            engine.layout_frame_rust(&mut eval, frame);
            let rows = text_rows(&eval, frame, window);
            row_starting_at(&rows, point).map(|row| rows[row].y - rows[0].y)
        });
        assert_eq!(
            above.collect::<Vec<_>>(),
            expected.map(Some),
            "{label}, columns {}",
            row_columns(&text_rows(&eval, frame, window))
        );
    }
}

/// Lines above point in Emacs 31.2 after a jump down with `scroll-conservatively`
/// 10, in a window of 28.2 lines by 100 columns. Up to ten rows below the last
/// whole one the window scrolls just as far.
#[test]
fn a_jump_just_below_the_window_scrolls_or_recenters_like_emacs() {
    let two_rows = || ("x".repeat(120) + "\n").repeat(300);
    let folded = format!("ab\n{}\n", "h".repeat(30)).repeat(60);
    let cases: [(&str, String, i64, i64, [i64; 10]); 6] = [
        (
            "one row",
            "x\n".repeat(300),
            35,
            0,
            [27, 27, 27, 14, 14, 14, 14, 14, 14, 14],
        ),
        (
            "two rows",
            two_rows(),
            17,
            0,
            [27, 27, 15, 15, 15, 15, 15, 15, 15, 15],
        ),
        (
            "inside",
            two_rows(),
            17,
            110,
            [27, 27, 15, 15, 15, 15, 15, 15, 15, 15],
        ),
        (
            "three rows",
            ("x".repeat(220) + "\n").repeat(300),
            12,
            0,
            [27, 15, 15, 15, 15, 15, 15, 15, 15, 15],
        ),
        (
            "two rows, then one",
            ("x".repeat(120) + "\n").repeat(21) + &"x\n".repeat(40),
            24,
            0,
            [15; 10],
        ),
        (
            "folded",
            folded,
            50,
            0,
            [25, 25, 26, 26, 27, 27, 27, 27, 27, 27],
        ),
    ];
    let mut wrong = Vec::new();
    for (label, text, first_line, column, expected) in cases {
        let (mut eval, frame, _buffer, window) = incr_editing_frame(&text, 808, 600);
        realize_test_gui_frame(&mut eval, frame);
        eval.eval_str("(setq scroll-conservatively 10)").unwrap();
        if label == "folded" {
            eval.eval_str(
                "(save-excursion
                   (goto-char 1)
                   (while (search-forward \"h\n\" nil t)
                     (put-text-property (- (point) 32) (1- (point)) 'invisible t)))",
            )
            .unwrap();
        }
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        for (line, expected) in (first_line..).zip(expected) {
            eval.eval_str("(progn (goto-char 1) (set-window-start nil 1))")
                .unwrap();
            engine.layout_frame_rust(&mut eval, frame);
            let point = eval
                .eval_str(&format!(
                    "(progn (forward-line {line})
                            (goto-char (min (+ (point) {column}) (line-end-position)))
                            (point))"
                ))
                .unwrap()
                .as_fixnum()
                .unwrap();
            probe::reset();
            engine.layout_frame_rust(&mut eval, frame);
            let walks = probe::attempts();
            let rows = text_rows(&eval, frame, window);
            let above = rows
                .iter()
                .rposition(|row| {
                    row.start_buffer_pos
                        .is_some_and(|start| start.as_i64() <= point)
                })
                .map(|row| (rows[row].y - rows[0].y) / 20);
            if above != Some(expected) || walks > 4 {
                wrong.push((label, line, above, expected, walks));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "(text, line, lines above, in Emacs, walks): {wrong:?}"
    );
}

/// The heights are those of Emacs 31.2 for windows of 28.1 to 29.3 lines, with
/// every tenth line in two rows.
#[test]
fn recentering_from_inside_a_line_counts_the_way_to_its_start() {
    const BODY: i64 = 572;
    let text = format!("{}\n{}", "x".repeat(120), "ab\n".repeat(9)).repeat(20);
    let body = |height| {
        let (mut eval, frame, _buffer, _window) = incr_editing_frame(&text, 808, height);
        realize_test_gui_frame(&mut eval, frame);
        let body = eval.eval_str("(window-body-height nil t)").unwrap();
        body.as_fixnum().unwrap()
    };
    let height = (600 + BODY - body(600)) as u32;
    assert_eq!(body(height), BODY);
    let (mut eval, frame, _buffer, window) = incr_editing_frame(&text, 808, height);
    realize_test_gui_frame(&mut eval, frame);
    let engine = std::rc::Rc::new(std::cell::RefCell::new(
        crate::font::metrics::test_catalog::layout_engine(),
    ));
    let queries = engine.clone();
    eval.install_window_layout_query(move |eval, frame, window, scope| {
        use neovm_core::window::WindowLayoutQueryOutcome as Outcome;
        let mut engine = queries.borrow_mut();
        match engine.query_window_layout(eval, frame, window, scope) {
            Ok(query) => Outcome::Ready(query),
            Err(error) => Outcome::Failed(error),
        }
    })
    .expect("install the layout-query handler");
    for (column, expected) in [
        (0, [300; 10]),
        (1, [280, 300, 300, 300, 280, 280, 280, 280, 280, 280]),
        (110, [300, 300, 300, 300, 280, 280, 280, 280, 280, 280]),
    ] {
        let above = (90..100).map(|line| {
            eval.eval_str("(progn (goto-char 1) (set-window-start nil 1))")
                .unwrap();
            engine.borrow_mut().layout_frame_rust(&mut eval, frame);
            let point = eval
                .eval_str(&format!(
                    "(progn (forward-line {line})
                            (goto-char (min (+ (point) {column}) (line-end-position)))
                            (let ((noninteractive nil)) (recenter)) (point))"
                ))
                .unwrap()
                .as_fixnum()
                .unwrap();
            engine.borrow_mut().layout_frame_rust(&mut eval, frame);
            let rows = text_rows(&eval, frame, window);
            let row = rows
                .iter()
                .rposition(|row| {
                    row.start_buffer_pos
                        .is_some_and(|start| start.as_i64() <= point)
                })
                .unwrap();
            rows[row].y - rows[0].y
        });
        assert_eq!(above.collect::<Vec<_>>(), expected, "column {column}");
    }
}

/// Emacs keeps the start of a window when the text below or around point goes
/// away, whatever else has to be drawn again.
#[test]
fn deleting_text_below_point_keeps_the_window_start() {
    let text: String = (0..1000).map(|line| format!("line {line}\n")).collect();
    for (from, to) in [(530, 1000), (500, 900), (530, 540)] {
        let (mut eval, frame, _buffer, window) = incr_editing_frame(&text, 640, 1000);
        // Gives the window the markers that move its start along with the text.
        eval.eval_str("(progn (set-window-buffer nil (current-buffer)) (setq truncate-lines t))")
            .unwrap();
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        let line = |eval: &mut Context, line: i64| {
            eval.eval_str(&format!(
                "(progn (goto-char 1) (forward-line {line}) (point))"
            ))
            .unwrap()
            .as_fixnum()
            .unwrap()
        };
        let start = line(&mut eval, 500);
        eval.eval_str(&format!("(set-window-start nil {start})"))
            .unwrap();
        line(&mut eval, 530);
        engine.layout_frame_rust(&mut eval, frame);
        assert_eq!(window_start(&eval, frame, window), start);
        let end = line(&mut eval, to);
        let begin = line(&mut eval, from);
        eval.eval_str(&format!(
            "(progn (delete-region {begin} {end}) (setq tab-width 3))"
        ))
        .unwrap();
        engine.layout_frame_rust(&mut eval, frame);
        assert_eq!(window_start(&eval, frame, window), start, "{from} to {to}");
    }
}

#[test]
fn forced_start_above_wrapped_lines_moves_point_into_the_window() {
    // GNU `redisplay_window`'s force_start branch keeps a start set with
    // `set-window-start` and moves POINT into the window instead.
    const LINE_CHARS: usize = 520;
    let line = format!("{}\n", "x".repeat(LINE_CHARS));
    let (mut eval, frame, _buffer, window) = incr_editing_frame(&line.repeat(200), 640, 400);
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    let rows = text_rows(&eval, frame, window);
    let line_len = line.len() as i64;
    let last_visible = rows.last().unwrap().end_buffer_pos.unwrap().as_i64();
    // The start of the first logical line below the last visible row.
    let below = ((last_visible - 1) / line_len + 1) * line_len + 1;

    eval.eval_str(&format!("(goto-char {below}) (set-window-start nil 1)"))
        .unwrap();
    engine.layout_frame_rust(&mut eval, frame);

    let start = window_start(&eval, frame, window);
    let point = eval.eval_str("(point)").unwrap().as_fixnum().unwrap();
    let rows = text_rows(&eval, frame, window);
    let first = rows.first().unwrap().start_buffer_pos.unwrap().as_i64();
    let end = rows.last().unwrap().end_buffer_pos.unwrap().as_i64();
    assert_eq!(start, 1, "a forced window start is kept");
    // Point moves back to the end of the last text row
    // (`forced_start_point_target`), not further.
    assert!(
        (first..=end).contains(&point),
        "point moves back to the window {first}..={end}: point {point}, was {below}"
    );
}

#[test]
fn recentering_counts_leading_before_string_rows_as_display_rows() {
    // Rows produced only by a before-string at the window start occupy
    // screen space but offer no buffer position past the start. GNU
    // `recenter:` moves back from point by display height
    // (`move_it_vertically_backward`, src/xdisp.c:21219), so those rows
    // count like any other row.
    const STRING_ROWS: usize = 7;
    let (mut eval, frame, _buffer, window) = incr_editing_frame(&"x\n".repeat(400), 640, 400);
    eval.eval_str(&format!(
        "(progn (setq scroll-margin 3)
                (overlay-put (make-overlay 1 2) 'before-string {:?}))",
        "s\n".repeat(STRING_ROWS)
    ))
    .unwrap();
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    let all_rows = |eval: &Context| {
        eval.frame_manager()
            .get(frame)
            .unwrap()
            .redisplay_snapshot(window)
            .unwrap()
            .rows
            .clone()
    };
    let rows = all_rows(&eval);
    let string_rows = rows
        .iter()
        .take_while(|row| row.end_source.is_overlay_before_string())
        .count();
    let window_rows = rows
        .iter()
        .filter(|row| row.start_buffer_pos.is_some())
        .count();
    assert!(
        string_rows == STRING_ROWS && window_rows >= 2 * STRING_ROWS,
        "fixture needs {STRING_ROWS} string rows above the first buffer line: \
         {string_rows} string rows of {window_rows}"
    );

    // Point inside the bottom scroll margin, on a row that was laid out.
    let point = rows[window_rows - 2].start_buffer_pos.unwrap().as_i64();
    assert!(
        point > 1,
        "point must sit on a buffer row, not a string row"
    );
    eval.eval_str(&format!("(goto-char {point})")).unwrap();
    engine.layout_frame_rust(&mut eval, frame);

    let rows = all_rows(&eval);
    let point_row = row_starting_at(&rows, point).unwrap_or_else(|| {
        panic!(
            "point {point} must be visible after redisplay; window-start {}",
            window_start(&eval, frame, window)
        )
    });
    assert!(
        point_row.abs_diff(window_rows / 2) <= 1,
        "recenter puts point half the window's DISPLAY rows down, string rows \
         included: row {point_row} of {window_rows}, window-start {}",
        window_start(&eval, frame, window)
    );
}

#[test]
fn forced_start_scroll_down_off_bottom_moves_point_to_middle_row_start_21151() {
    // Mirrors GNU `redisplay_window`'s `force_start` branch
    // (`src/xdisp.c:20774-20873`): when a forced start (e.g. `scroll-down`
    // followed by `next-line` pushing point to `window-end`, which is also
    // eligible for the Phase 2 pure-scroll replay!) leaves point off-screen,
    // redisplay MUST keep the forced window start and move point to
    // `MATRIX_ROW_START_CHARPOS(row)` where `MATRIX_ROW_BOTTOM_Y(row) >=
    // window_box_height / 2` — NOT leave point off-screen via Phase 2 scroll
    // replay and NOT clamp to `visible_end - 1`.
    let mut text = String::new();
    for i in 0..200usize {
        text.push_str(&format!("line-{i:03}-abcdefghijklmnopqrstuvwxyz\n"));
    }
    let (mut eval, frame, _buffer, window) = incr_editing_frame(&text, 640, 400);
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);

    let initial_rows = text_rows(&eval, frame, window);
    let visible_count = initial_rows.len();
    assert!(
        visible_count >= 10,
        "need >= 10 visible rows, got {visible_count}"
    );
    let line_len = "line-000-abcdefghijklmnopqrstuvwxyz\n".len() as i64;
    let start_line_80 = 80 * line_len + 1;
    let start_line_60 = 60 * line_len + 1;

    // 1. Lay out at line 80 so Phase 2 pure-scroll replay has a retained
    //    viewport starting at line 80.
    eval.eval_str(&format!(
        "(progn (goto-char {start_line_80}) (set-window-start nil {start_line_80}))"
    ))
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    assert_eq!(window_start(&eval, frame, window), start_line_80);

    // 2. Simulate `scroll-down` moving window-start up by a partial screenful
    //    (e.g. 20 lines -> line 60, leaving bottom rows reusable by Phase 2
    //    scroll replay!) while `next-line` pushes point onto `window-end`
    //    (first char of the row just past the last visible row).
    let off_bottom = (60 + visible_count as i64) * line_len + 1;
    eval.eval_str(&format!(
        "(progn (set-window-start nil {start_line_60}) (goto-char {off_bottom}))"
    ))
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);

    let after_start = window_start(&eval, frame, window);
    let after_point = eval.eval_str("(point)").unwrap().as_fixnum().unwrap();
    let rows = text_rows(&eval, frame, window);
    let text_top = rows.first().unwrap().y;
    let text_bottom = rows.last().unwrap().y + rows.last().unwrap().height;
    let half_height = (text_bottom - text_top) / 2;
    let expected_mid_row = rows
        .iter()
        .find(|row| row.y + row.height >= half_height)
        .unwrap_or_else(|| rows.last().unwrap());
    let expected_mid_start = expected_mid_row.start_buffer_pos.unwrap().as_i64();

    assert_eq!(
        after_start, start_line_60,
        "forced window-start must be preserved when point moves off-bottom"
    );
    assert_eq!(
        after_point, expected_mid_start,
        "forced-start off-bottom point must move to middle visible row start (GNU xdisp.c:20803, 20866-20872), not {after_point}"
    );

    // 3. With a header-line (`text_area_top > 0`), GNU's `MATRIX_ROW_BOTTOM_Y`
    //    already includes header-line height while `window_box_height` excludes
    //    it (`src/xdisp.c:3522-3523, 20803, 20867`), so point lands one
    //    header-height higher than a text-relative origin would compute.
    eval.eval_str("(setq header-line-format \"h\")").unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    let hdr_rows = text_rows(&eval, frame, window);
    let hdr_top = hdr_rows.first().unwrap().y;
    assert!(
        hdr_top > 0,
        "header-line must shift row.y > 0, got {hdr_top}"
    );
    eval.eval_str(&format!(
        "(progn (set-window-start nil {start_line_60}) (goto-char {off_bottom}))"
    ))
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    let hdr_after_point = eval.eval_str("(point)").unwrap().as_fixnum().unwrap();
    let hdr_rows = text_rows(&eval, frame, window);
    let hdr_bottom = hdr_rows.last().unwrap().y + hdr_rows.last().unwrap().height;
    let hdr_half = (hdr_bottom - hdr_top) / 2;
    let expected_hdr_row = hdr_rows
        .iter()
        .find(|row| row.y + row.height >= hdr_half)
        .unwrap_or_else(|| hdr_rows.last().unwrap());
    let expected_hdr_start = expected_hdr_row.start_buffer_pos.unwrap().as_i64();
    assert_eq!(
        hdr_after_point, expected_hdr_start,
        "header-line force_start must compare window-relative row bottom against box_height/2"
    );
    assert!(
        hdr_after_point < after_point,
        "header-line must shift force_start point up vs no-header-line: hdr={hdr_after_point} no_hdr={after_point}"
    );

    // 4. `scroll-margin = 3` with point inside the top margin under
    //    `force_start` must drop `force_start` and recenter (GNU
    //    `src/xdisp.c:20837-20842`).
    let line_61 = 61 * line_len + 1;
    eval.eval_str(&format!(
        "(progn (setq header-line-format nil) (setq scroll-margin 3) \
                (set-window-start nil {start_line_60}) (goto-char {line_61}))"
    ))
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    let margin_start = window_start(&eval, frame, window);
    let margin_point = eval.eval_str("(point)").unwrap().as_fixnum().unwrap();
    assert_eq!(
        margin_point, line_61,
        "point stays at line 61 when recentering out of top scroll-margin"
    );
    assert!(
        margin_start < start_line_60,
        "force_start with point inside top scroll-margin must drop force_start and scroll up: {margin_start} vs {start_line_60}"
    );
}

#[test]
fn forced_start_point_clamp_single_pass_vs_dirty_retry() {
    // GH #914 RC1 (GNU `src/xdisp.c:20862-20904`):
    // When `force_start` moves point to the middle visible row because point
    // fell outside the laid-out viewport:
    // 1. Plain buffer with non-dirtying `pre-redisplay-function`: completes in
    //    ONE `layout_window_rust` pass, placing both logical and physical
    //    cursors on the clamped row and updating chrome (`header-line-format`
    //    `:eval`) with the new `(point)`.
    // 2. `pre-redisplay-function` dirtying the buffer/window: runs with
    //    `(list window)` observing the clamped `(point)` and triggers a 2nd
    //    layout pass so the edit is rendered.
    // 3. `display-line-numbers = 'relative`: triggers a 2nd layout pass so
    //    relative line numbers reflect the clamped point row.
    let mut text = String::new();
    for i in 0..200usize {
        text.push_str(&format!("line-{i:03}-abcdefghijklmnopqrstuvwxyz\n"));
    }
    let (mut eval, frame, _buffer, window) = incr_editing_frame(&text, 640, 400);
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);

    let initial_rows = text_rows(&eval, frame, window);
    let visible_count = initial_rows.len();
    assert!(visible_count >= 10);
    let line_len = "line-000-abcdefghijklmnopqrstuvwxyz\n".len() as i64;
    let start_line_60 = 60 * line_len + 1;
    let off_bottom = (60 + visible_count as i64 + 2) * line_len + 1;

    // 1. Plain buffer + header-line `:eval` reading `(point)`: single pass!
    // Establish the header-line once first so its chrome height is reserved.
    eval.eval_str("(setq header-line-format '(:eval (format \"PT=%d\" (point))))")
        .unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    eval.eval_str(&format!(
        "(progn
           (setq rc1-hook-calls nil)
           (setq pre-redisplay-function
                 (lambda (wins)
                   (setq rc1-hook-calls (cons (list wins (point)) rc1-hook-calls))))
           (set-window-start nil {start_line_60})
           (goto-char {off_bottom}))"
    ))
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);

    let attempts_plain = engine.last_frame_window_layout_attempts(window);
    assert_eq!(
        attempts_plain, 1,
        "plain force_start point clamp must complete in 1 layout pass (GNU xdisp.c:20862-20904), got {attempts_plain}"
    );
    let clamped_point = eval.eval_str("(point)").unwrap().as_fixnum().unwrap();
    assert!(
        clamped_point >= start_line_60 && clamped_point < off_bottom,
        "point must clamp inside visible viewport, got {clamped_point}"
    );
    let hook_saw_point = eval
        .eval_str("(car (cdr (car rc1-hook-calls)))")
        .unwrap()
        .as_fixnum()
        .unwrap();
    assert_eq!(
        hook_saw_point, clamped_point,
        "pre-redisplay-function must run after force_start clamp with clamped (point)"
    );
    let phys_cursor = engine
        .last_frame_display_state
        .as_ref()
        .and_then(|s| s.phys_cursor.as_ref())
        .expect("phys_cursor must be placed on clamped row");
    assert_eq!(
        phys_cursor.charpos as i64 + 1,
        clamped_point,
        "phys_cursor charpos must match clamped point"
    );
    // Header line must reflect the NEW clamped point, not the old off-bottom point.
    let header_text: String = engine
        .last_frame_display_state
        .as_ref()
        .and_then(|s| {
            s.window_matrices
                .iter()
                .find(|m| m.window_id.get() as u64 == window.0)
        })
        .and_then(|m| {
            m.matrix
                .rows
                .iter()
                .find(|r| r.role == neomacs_display_protocol::GlyphRowRole::HeaderLine)
        })
        .map(|row| {
            row.glyphs
                .iter()
                .flatten()
                .filter_map(|g| match g.glyph_type {
                    neomacs_display_protocol::GlyphType::Char { ch } => Some(ch),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    assert!(
        header_text.contains(&format!("PT={clamped_point}")),
        "header-line :eval must see clamped point PT={clamped_point}, got {header_text:?}"
    );

    // 2. `pre-redisplay-function` dirtying the buffer MUST trigger a 2nd pass!
    eval.eval_str("(setq header-line-format nil pre-redisplay-function nil)")
        .unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    let start_line_40 = 40 * line_len + 1;
    let off_bottom_2 = (40 + visible_count as i64 + 2) * line_len + 1;
    eval.eval_str(&format!(
        "(progn
           (setq rc1-dirty-ran nil)
           (setq pre-redisplay-function
                 (lambda (_wins)
                   (if (null rc1-dirty-ran)
                       (progn
                         (setq rc1-dirty-ran t)
                         (save-excursion
                           (insert \"MARK:\"))))))
           (set-window-start nil {start_line_40})
           (goto-char {off_bottom_2}))"
    ))
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);

    let attempts_dirty = engine.last_frame_window_layout_attempts(window);
    assert_eq!(
        attempts_dirty, 2,
        "dirtying pre-redisplay-function must trigger a 2nd pass, got {attempts_dirty}"
    );
    let clamped_row_text: String = engine
        .last_frame_display_state
        .as_ref()
        .and_then(|s| {
            s.window_matrices
                .iter()
                .find(|m| m.window_id.get() as u64 == window.0)
        })
        .map(|m| {
            m.matrix
                .rows
                .iter()
                .map(|row| {
                    row.glyphs
                        .iter()
                        .flatten()
                        .filter_map(|g| match g.glyph_type {
                            neomacs_display_protocol::GlyphType::Char { ch } => Some(ch),
                            _ => None,
                        })
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    assert!(
        clamped_row_text.contains("MARK:"),
        "2nd pass after dirtying pre-redisplay-function must render inserted MARK:"
    );

    // 3. `display-line-numbers = 'relative` MUST trigger a 2nd pass!
    let start_line_20 = 20 * line_len + 1;
    let off_bottom_3 = (20 + visible_count as i64 + 2) * line_len + 1;
    eval.eval_str(&format!(
        "(progn
           (setq pre-redisplay-function nil)
           (setq display-line-numbers 'relative)
           (set-window-start nil {start_line_20})
           (goto-char {off_bottom_3}))"
    ))
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    let attempts_rel = engine.last_frame_window_layout_attempts(window);
    assert_eq!(
        attempts_rel, 2,
        "display-line-numbers = 'relative must trigger a 2nd pass on force_start clamp, got {attempts_rel}"
    );
}

#[test]
fn forced_start_invisible_text_skips_to_alt_pt_row_like_gnu() {
    // GNU `redisplay_window` `force_start` invisible-text skip
    // (`src/xdisp.c:20774-20804, 20866-20872`): when point did not appear on a
    // forced window start and `TEXT_PROP_MEANS_INVISIBLE (get-char-property PT
    // 'invisible)` is non-zero, GNU looks up `alt_pt =
    // next-single-char-property-change (PT, 'invisible)` (or ZV) and moves point
    // to the start of the fully visible row containing `alt_pt` instead of the
    // middle of the window.
    let mut text = String::new();
    for i in 0..60usize {
        text.push_str(&format!("line-{i:02}-abcdefghij\n"));
    }
    let line_len = "line-00-abcdefghij\n".len() as i64;
    let p2 = 2 * line_len + 1;
    let p3 = 3 * line_len + 6;
    let p5 = 5 * line_len + 1;
    let p6 = 6 * line_len + 1;
    let p10 = 10 * line_len + 1;

    // 1. Text property `'invisible t` on [p2..p10), ws=p6, pt=p3:
    //    `alt_pt = p10` lies on Row 0 (whose start is p6) -> PT moves to p6,
    //    NOT the middle of the window.
    {
        let (mut eval, frame, _buffer, _window) = incr_editing_frame(&text, 640, 400);
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        engine.layout_frame_rust(&mut eval, frame);
        eval.eval_str(&format!(
            "(progn
               (setq buffer-invisibility-spec t)
               (put-text-property {p2} {p10} 'invisible t)
               (set-window-start nil {p6})
               (goto-char {p3}))"
        ))
        .unwrap();
        engine.layout_frame_rust(&mut eval, frame);
        let pt_text_prop = eval.eval_str("(point)").unwrap().as_fixnum().unwrap();
        assert_eq!(
            pt_text_prop, p6,
            "force_start invisible text-prop skip must land on Row 0 start ({p6}), got {pt_text_prop}"
        );
    }

    // 2. Overlay `'invisible t` on [p2..p10), ws=p6, pt=p3 -> same p6.
    {
        let (mut eval, frame, _buffer, _window) = incr_editing_frame(&text, 640, 400);
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        engine.layout_frame_rust(&mut eval, frame);
        eval.eval_str(&format!(
            "(progn
               (setq buffer-invisibility-spec t)
               (overlay-put (make-overlay {p2} {p10}) 'invisible t)
               (set-window-start nil {p6})
               (goto-char {p3}))"
        ))
        .unwrap();
        engine.layout_frame_rust(&mut eval, frame);
        let pt_overlay = eval.eval_str("(point)").unwrap().as_fixnum().unwrap();
        assert_eq!(
            pt_overlay, p6,
            "force_start invisible overlay skip must land on Row 0 start ({p6}), got {pt_overlay}"
        );
    }

    // 3. Multi-line `before-string` at ws=p6 pushes `alt_pt = p10` onto Row 3
    //    (whose start is p10) -> PT moves to p10, NOT p6 and NOT middle.
    {
        let (mut eval, frame, _buffer, _window) = incr_editing_frame(&text, 640, 400);
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        engine.layout_frame_rust(&mut eval, frame);
        eval.eval_str(&format!(
            "(progn
               (setq buffer-invisibility-spec t)
               (put-text-property {p2} {p10} 'invisible t)
               (overlay-put (make-overlay {p6} {p6}) 'before-string \"HDR0\\nHDR1\\nHDR2\\n\")
               (set-window-start nil {p6})
               (goto-char {p3}))"
        ))
        .unwrap();
        engine.layout_frame_rust(&mut eval, frame);
        let pt_before_str = eval.eval_str("(point)").unwrap().as_fixnum().unwrap();
        assert_eq!(
            pt_before_str, p10,
            "force_start invisible skip past multiline before-string must land on Row 3 start ({p10}), got {pt_before_str}"
        );
    }

    // 4. Two adjacent distinct invisible symbols `'a` on [p2..p5) and `'b` on
    //    [p5..p10): GNU calls `next-single-char-property-change` ONCE, stopping
    //    at p5 (< ws=p6), so `row_containing_pos` is NULL and GNU falls back to
    //    the exact middle row of the window (matching an identical viewport
    //    where `p3` is not invisible and `alt_pt` is absent).
    {
        let (mut eval, frame, _buffer, _window) = incr_editing_frame(&text, 640, 400);
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        engine.layout_frame_rust(&mut eval, frame);
        eval.eval_str(&format!(
            "(progn
               (setq buffer-invisibility-spec '(a b))
               (put-text-property {p2} {p5} 'invisible 'a)
               (put-text-property {p5} {p10} 'invisible 'b)
               (set-window-start nil {p6})
               (goto-char {p3}))"
        ))
        .unwrap();
        engine.layout_frame_rust(&mut eval, frame);
        let pt_adj = eval.eval_str("(point)").unwrap().as_fixnum().unwrap();
        drop((engine, eval));

        let (mut ctrl_eval, ctrl_frame, _ctrl_buf, _ctrl_win) = incr_editing_frame(&text, 640, 400);
        let mut ctrl_engine = crate::font::metrics::test_catalog::layout_engine();
        ctrl_engine.layout_frame_rust(&mut ctrl_eval, ctrl_frame);
        ctrl_eval
            .eval_str(&format!(
                "(progn
                   (setq buffer-invisibility-spec '(b))
                   (put-text-property {p2} {p5} 'invisible 'a)
                   (put-text-property {p5} {p10} 'invisible 'b)
                   (set-window-start nil {p6})
                   (goto-char {p3}))"
            ))
            .unwrap();
        ctrl_engine.layout_frame_rust(&mut ctrl_eval, ctrl_frame);
        let expected_mid = ctrl_eval.eval_str("(point)").unwrap().as_fixnum().unwrap();
        assert_eq!(
            pt_adj, expected_mid,
            "adjacent distinct invisible symbols must stop at first change ({p5} < {p6}) and fall back to exact middle row ({expected_mid}), got {pt_adj}"
        );
        assert!(expected_mid > p10);
    }
}

#[test]
fn forced_start_non_selected_window_runs_buffer_local_pre_redisplay_like_gnu() {
    // GNU `redisplay_window` (`src/xdisp.c:20555, 20871-20903, 21607-21633`):
    // 1. A non-selected window displaying another buffer runs that buffer's
    //    buffer-local `pre-redisplay-function` with `(current-buffer)` set to
    //    the window's buffer and `(point)` temporarily equal to the clamped
    //    point, then restores the buffer's own point afterward while keeping
    //    `(window-point w2)` at the clamped point.
    // 2. A non-selected window sharing the SAME buffer as the selected window
    //    runs `pre-redisplay-function` with `(point)` temporarily equal to the
    //    clamped point, triggers a 2nd layout pass if the hook edits the buffer,
    //    and restores the selected window's `(point)` afterward.
    let mut text = String::new();
    for i in 0..60usize {
        text.push_str(&format!("line-{i:02}-abcdefghij\n"));
    }
    let line_len = "line-00-abcdefghij\n".len() as i64;
    let p20 = 20 * line_len + 1;
    let p50 = 50 * line_len + 1;

    // 1. Non-selected window displaying a DIFFERENT buffer with buffer-local hook.
    {
        let (mut eval, frame, _buf1, w1) = incr_editing_frame(&text, 640, 400);
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        engine.layout_frame_rust(&mut eval, frame);
        let buf2 = eval.buffer_manager_mut().create_buffer("*non-sel-buf2*");
        let w2 = eval
            .frame_manager_mut()
            .split_window(
                frame,
                w1,
                neovm_core::window::SplitDirection::Vertical,
                buf2,
                None,
                neovm_core::window::SplitPlacement::AfterTarget,
            )
            .expect("split vertical window");
        let _ = w2;
        eval.eval_str(&format!(
            "(progn
               (setq w1 (selected-window))
               (setq w2 (next-window w1))
               (setq buf2 (window-buffer w2))
               (set-window-buffer w2 buf2)
               (save-current-buffer
                 (set-buffer buf2)
                 (erase-buffer)
                 (insert {text:?})
                 (goto-char (point-min)))
               (select-window w1))"
        ))
        .unwrap();
        engine.layout_frame_rust(&mut eval, frame);
        eval.eval_str(&format!(
            "(progn
               (setq hook-log nil)
               (save-current-buffer
                 (set-buffer buf2)
                 (set (make-local-variable 'pre-redisplay-function)
                      (lambda (wins)
                        (setq hook-log
                              (cons (list (eq (current-buffer) buf2)
                                          (eq (car wins) w2)
                                          (point)
                                          (window-point w2))
                                    hook-log)))))
               (set-window-start w2 {p20})
               (set-window-point w2 {p50}))"
        ))
        .unwrap();
        engine.layout_frame_rust(&mut eval, frame);

        let w2_pt = eval
            .eval_str("(window-point w2)")
            .unwrap()
            .as_fixnum()
            .unwrap();
        let buf2_pt = eval
            .eval_str("(save-current-buffer (set-buffer buf2) (point))")
            .unwrap()
            .as_fixnum()
            .unwrap();
        assert!(
            w2_pt >= p20 && w2_pt < p50,
            "w2 point must clamp inside viewport, got {w2_pt}"
        );
        assert_eq!(
            buf2_pt, 1,
            "non-selected buffer's own point must be restored to opoint=1, got {buf2_pt}"
        );
        let hook_entry = eval
            .eval_str("(format \"%S\" hook-log)")
            .unwrap()
            .as_utf8_str()
            .unwrap()
            .to_string();
        assert_eq!(
            hook_entry,
            format!("((t t {w2_pt} {w2_pt}))"),
            "buffer-local pre-redisplay-function in non-selected window must run in buf2 with temp PT={w2_pt}"
        );
    }

    // 2. Non-selected window sharing the SAME buffer with hook editing at clamped PT.
    {
        let (mut eval, frame, buf1, w1) = incr_editing_frame(&text, 640, 400);
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        engine.layout_frame_rust(&mut eval, frame);
        let _w2 = eval
            .frame_manager_mut()
            .split_window(
                frame,
                w1,
                neovm_core::window::SplitDirection::Vertical,
                buf1,
                None,
                neovm_core::window::SplitPlacement::AfterTarget,
            )
            .expect("split vertical same-buffer window");
        eval.eval_str(
            "(progn
               (setq w1 (selected-window))
               (setq w2 (next-window w1))
               (set-window-buffer w2 (window-buffer w1))
               (select-window w1)
               (goto-char (point-min)))",
        )
        .unwrap();
        engine.layout_frame_rust(&mut eval, frame);
        eval.eval_str(&format!(
            "(progn
               (setq did nil)
               (set (make-local-variable 'pre-redisplay-function)
                    (lambda (wins)
                      (if (and (null did) (eq (car wins) w2)
                               (>= (point) {p20}) (< (point) {p50}))
                          (progn
                            (setq did t)
                            (save-excursion (insert \"W2MARK:\"))))))
               (set-window-start w2 {p20})
               (set-window-point w2 {p50}))"
        ))
        .unwrap();
        engine.layout_frame_rust(&mut eval, frame);

        let w1_pt = eval.eval_str("(point)").unwrap().as_fixnum().unwrap();
        let did = eval.eval_str("did").unwrap().is_truthy();
        assert_eq!(w1_pt, 1, "selected window point must stay 1, got {w1_pt}");
        assert!(
            did,
            "pre-redisplay-function on non-selected same-buffer window must see clamped (point)"
        );
        let inserted_line = eval
            .eval_str(
                "(save-excursion
                   (goto-char (window-point w2))
                   (buffer-substring-no-properties (line-beginning-position) (line-end-position)))",
            )
            .unwrap()
            .as_utf8_str()
            .unwrap()
            .to_string();
        assert!(
            inserted_line.starts_with("W2MARK:"),
            "hook edit must land at w2's clamped point, got {inserted_line:?}"
        );
    }

    // 3. Selected window redisplayed while another buffer is current:
    //    GNU `src/xdisp.c:20876-20877, 21607-21633` runs `buf1`'s
    //    `pre-redisplay-function` in `buf1` with temp PT=clamped, then restores
    //    `buf1`'s own point (`opoint`) because `current_buffer != old`.
    {
        let (mut eval, frame, _buf1, _w1) = incr_editing_frame(&text, 640, 400);
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        engine.layout_frame_rust(&mut eval, frame);
        eval.eval_str(&format!(
            "(progn
               (setq w1 (selected-window))
               (setq buf1 (current-buffer))
               (setq other (get-buffer-create \"*other-buf*\"))
               (setq other-hook-log nil)
               (set (make-local-variable 'pre-redisplay-function)
                    (lambda (wins)
                      (setq other-hook-log
                            (cons (list (eq (current-buffer) buf1)
                                        (eq (car wins) w1)
                                        (point))
                                  other-hook-log))))
               (set-window-start w1 {p20})
               (goto-char {p50})
               (set-buffer other))"
        ))
        .unwrap();
        engine.layout_frame_rust(&mut eval, frame);
        let buf1_pt = eval
            .eval_str("(save-current-buffer (set-buffer buf1) (point))")
            .unwrap()
            .as_fixnum()
            .unwrap();
        assert_eq!(
            buf1_pt, p50,
            "selected window redisplayed from another buffer must restore buf1 opoint={p50}, got {buf1_pt}"
        );
        let other_log = eval
            .eval_str("(format \"%S\" other-hook-log)")
            .unwrap()
            .as_utf8_str()
            .unwrap()
            .to_string();
        assert!(
            other_log.starts_with("((t t ") && !other_log.contains(&format!(" {p50})")),
            "buf1's pre-redisplay-function must have run in buf1 with clamped temp PT, got {other_log}"
        );
    }

    // 4. Selected window redisplayed while another buffer is current, with a
    //    DIRTYING `pre-redisplay-function` AND mode-line `:eval (point)`:
    //    GNU `src/xdisp.c:20866-20903, 21607-21622` keeps temporary `PT` at
    //    the clamped row through the dirty retry and mode-line formatting, so
    //    `(window-start w1)` stays at `p20`, mode-line `:eval (point)` sees the
    //    clamped point, and `buf1`'s own `opoint` (`p50`) is restored only when
    //    `w1`'s redisplay finishes.
    {
        let (mut eval, frame, _buf1, _w1) = incr_editing_frame(&text, 640, 400);
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        engine.layout_frame_rust(&mut eval, frame);
        eval.eval_str(&format!(
            "(progn
               (setq w1 (selected-window))
               (setq buf1 (current-buffer))
               (setq other (get-buffer-create \"*other-buf-dirty*\"))
               (setq c3-did nil)
               (setq c3-hook-pt nil)
               (setq c3-ml-log nil)
               (set (make-local-variable 'mode-line-format)
                    '(\" \" (:eval (progn (setq c3-ml-log (cons (point) c3-ml-log))
                                          (format \"MLPT=%d\" (point)))) \" \"))
               (set (make-local-variable 'pre-redisplay-function)
                    (lambda (wins)
                      (if (and (null c3-did) (eq (car wins) w1)
                               (>= (point) {p20}) (< (point) {p50}))
                          (progn
                            (setq c3-did t)
                            (setq c3-hook-pt (point))
                            (save-excursion (insert \"C3MARK:\"))))))
               (set-window-start w1 {p20})
               (goto-char {p50})
               (set-buffer other))"
        ))
        .unwrap();
        engine.layout_frame_rust(&mut eval, frame);
        let w1_start = eval
            .eval_str("(window-start w1)")
            .unwrap()
            .as_fixnum()
            .unwrap();
        let buf1_pt = eval
            .eval_str("(save-current-buffer (set-buffer buf1) (point))")
            .unwrap()
            .as_fixnum()
            .unwrap();
        let hook_pt = eval.eval_str("c3-hook-pt").unwrap().as_fixnum().unwrap();
        let ml_log = eval
            .eval_str("(format \"%S\" (nreverse c3-ml-log))")
            .unwrap()
            .as_utf8_str()
            .unwrap()
            .to_string();
        assert_eq!(
            w1_start, p20,
            "dirtying Case 3 hook must keep window-start at {p20}, got {w1_start}"
        );
        assert_eq!(
            buf1_pt, p50,
            "dirtying Case 3 hook must restore buf1 opoint={p50} at end of window redisplay, got {buf1_pt}"
        );
        assert_eq!(
            ml_log,
            format!("({hook_pt})"),
            "mode-line :eval (point) must see clamped temp PT={hook_pt}, got {ml_log}"
        );
    }
}

#[test]
fn forced_start_hook_face_change_relayouts_earlier_window_rows() {
    // Regression test: when `pre-redisplay-function` runs during a `force_start`
    // clamp in a later window (`w2`) and mutates a frame-global face (e.g.
    // `set-face-attribute 'mode-line`), the layout must trigger a whole-frame
    // relayout so earlier windows (`w1`) refresh their rows with the new face
    // definitions instead of retaining pre-hook rows.
    let mut text = String::new();
    for i in 0..60usize {
        text.push_str(&format!("face-line-{i:02}-abcdefghij\n"));
    }
    let line_len = "face-line-00-abcdefghij\n".len() as i64;
    let p20 = 20 * line_len + 1;
    let p50 = 50 * line_len + 1;

    let (mut eval, frame, _buf1, w1) = incr_editing_frame(&text, 640, 400);
    realize_test_gui_frame(&mut eval, frame);
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    let buf2 = eval.buffer_manager_mut().create_buffer("*fs-face-buf2*");
    let _w2 = eval
        .frame_manager_mut()
        .split_window(
            frame,
            w1,
            neovm_core::window::SplitDirection::Vertical,
            buf2,
            None,
            neovm_core::window::SplitPlacement::AfterTarget,
        )
        .expect("split vertical window");
    eval.eval_str(&format!(
        "(progn
           (setq w1 (selected-window))
           (setq w2 (next-window w1))
           (setq buf2 (window-buffer w2))
           (internal-set-lisp-face-attribute 'mode-line :inverse-video nil (selected-frame))
           (internal-set-lisp-face-attribute 'mode-line :background \"#445566\" (selected-frame))
           (save-current-buffer
             (set-buffer buf2)
             (erase-buffer)
             (insert {text:?})
             (goto-char (point-min)))
           (select-window w1))"
    ))
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);

    let mode_line_bg_for = |state: &neomacs_display_protocol::FrameDisplayState,
                            win_id: neovm_core::window::WindowId|
     -> neomacs_display_protocol::Color {
        let matrix = state
            .window_matrices
            .iter()
            .find(|m| m.window_id.get() as u64 == win_id.0)
            .expect("window matrix must exist");
        let row = matrix
            .matrix
            .rows
            .iter()
            .find(|r| r.role == neomacs_display_protocol::GlyphRowRole::ModeLine)
            .expect("mode-line row must exist");
        let face_id = row
            .glyphs
            .iter()
            .flatten()
            .next()
            .expect("mode-line must have at least one glyph")
            .face_id;
        state
            .faces
            .get(&face_id)
            .expect("mode-line face must exist")
            .background
    };

    let initial_bg = mode_line_bg_for(
        engine
            .last_frame_display_state
            .as_ref()
            .expect("display state"),
        w1,
    );
    let old_expected = neomacs_display_protocol::Color::from_pixel(0x445566);
    assert!(
        (initial_bg.r - old_expected.r).abs() < 0.02
            && (initial_bg.g - old_expected.g).abs() < 0.02
            && (initial_bg.b - old_expected.b).abs() < 0.02,
        "baseline w1 mode-line background must be #445566 ({old_expected:?}), got {initial_bg:?}"
    );

    // Arm a buffer-local `pre-redisplay-function` on `buf2` that mutates the
    // frame-global `mode-line` face AND dirties `buf2` when `w2` clamps.
    eval.eval_str(&format!(
        "(progn
           (setq fs-face-did nil)
           (save-current-buffer
             (set-buffer buf2)
             (set (make-local-variable 'pre-redisplay-function)
                  (lambda (wins)
                    (if (and (null fs-face-did) (eq (car wins) w2))
                        (progn
                          (setq fs-face-did t)
                          (internal-set-lisp-face-attribute 'mode-line :background \"#112233\" (selected-frame))
                          (save-excursion (insert \"FACEMARK:\")))))))
           (set-window-start w2 {p20})
           (set-window-point w2 {p50}))"
    ))
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);

    assert!(
        eval.eval_str("fs-face-did").unwrap().is_truthy(),
        "pre-redisplay-function must have fired during w2 force_start clamp"
    );
    let refreshed_bg = mode_line_bg_for(
        engine
            .last_frame_display_state
            .as_ref()
            .expect("display state"),
        w1,
    );
    let new_expected = neomacs_display_protocol::Color::from_pixel(0x112233);
    assert!(
        (refreshed_bg.r - new_expected.r).abs() < 0.02
            && (refreshed_bg.g - new_expected.g).abs() < 0.02
            && (refreshed_bg.b - new_expected.b).abs() < 0.02,
        "earlier window w1 mode-line background must refresh to #112233 ({new_expected:?}) after w2 clamp hook changed face, got {refreshed_bg:?}"
    );
}

/// GNU `redisplay_window` looks for another start once the one it had is no
/// longer the beginning of a line (src/xdisp.c, `w->start_at_line_beg`).
#[test]
fn a_window_start_that_lost_its_newline_is_recentered() {
    let text: String = (0..200).map(|line| format!("line {line}\n")).collect();
    let (mut eval, frame, _buffer, window) = incr_editing_frame(&text, 640, 400);
    // Gives the window the markers that move its start along with the text.
    eval.eval_str("(set-window-buffer nil (current-buffer))")
        .unwrap();
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    let mut layout = |eval: &mut Context, form: &str| {
        eval.settle_gnu_redisplay_marks_for_test();
        eval.eval_str(form).unwrap();
        engine.layout_frame_rust(eval, frame);
        window_start(eval, frame, window)
    };
    let row_of =
        |eval: &Context, point: i64| row_starting_at(&text_rows(eval, frame, window), point);
    let begins_line = |eval: &mut Context, start: i64| {
        eval.eval_str(&format!("(char-before {start})"))
            .unwrap()
            .as_fixnum()
            == Some('\n' as i64)
    };

    let before = layout(
        &mut eval,
        "(progn (goto-char (point-min)) (forward-line 100) (recenter 3))",
    );
    let kept = layout(
        &mut eval,
        &format!("(save-excursion (goto-char {before}) (insert \"new \"))"),
    );
    assert_eq!(kept, before, "text put at the start stays below it");

    let after = layout(
        &mut eval,
        &format!("(delete-region {} {before})", before - 1),
    );
    assert!(
        begins_line(&mut eval, after),
        "start {after} is inside a line"
    );
    let point = eval.eval_str("(point)").unwrap().as_fixnum().unwrap();
    let rows = text_rows(&eval, frame, window).len();
    let row = row_of(&eval, point).unwrap();
    assert!(
        row.abs_diff(rows / 2) <= 1,
        "point is in row {row} of {rows}"
    );

    let unmoved = layout(
        &mut eval,
        &format!(
            "(save-excursion (goto-char {after}) (forward-line -3) (delete-region (point) (+ (point) 4)))"
        ),
    );
    assert_eq!(
        unmoved,
        after - 4,
        "an edit above the start does not move the text"
    );
}

#[test]
fn a_start_placed_in_new_text_goes_to_the_nearest_line() {
    for (point, placed, start) in [
        (60, 30, 29),
        (60, 33, 36),
        (1000, 950, 946),
        (1000, 953, 955),
    ] {
        let (mut eval, frame, _buffer, window) = incr_editing_frame("", 640, 400);
        eval.eval_str("(set-window-buffer nil (current-buffer))")
            .unwrap();
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        engine.layout_frame_rust(&mut eval, frame);
        eval.settle_gnu_redisplay_marks_for_test();
        eval.eval_str(&format!(
            "(progn (let ((n 0)) (while (< n 200) (insert (format \"line %d\\n\" (setq n (1+ n))))))
                    (goto-char {point}) (set-window-start nil {placed} t))"
        ))
        .unwrap();
        engine.layout_frame_rust(&mut eval, frame);
        let shown = (
            window_start(&eval, frame, window),
            eval.eval_str("(point)").unwrap().as_fixnum().unwrap(),
        );
        assert_eq!(shown, (start, point), "placed at {placed}");
    }
}

/// GNU `redisplay_window` avoids a start at the end of the buffer, but takes
/// the one `recenter` asked for (src/xdisp.c, `optional_new_start`).
#[test]
fn recentering_the_empty_last_line_to_the_top_stays() {
    let (mut eval, frame, _buffer, window) = incr_editing_frame(&"line\n".repeat(60), 640, 400);
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    let end = eval
        .eval_str("(progn (goto-char (point-max)) (recenter 0) (point))")
        .unwrap()
        .as_fixnum()
        .unwrap();
    assert_eq!(window_start(&eval, frame, window), end);
    engine.layout_frame_rust(&mut eval, frame);
    assert_eq!(window_start(&eval, frame, window), end);
}

/// Rows of strings are not counted as lines, so the start has to be corrected
/// from the rows that a layout measures.
#[test]
fn point_stays_in_the_window_among_rows_of_strings() {
    let label = "(put-text-property p (1+ p) 'display \"Me \\n\")";
    let labels = [
        label.to_owned(),
        format!("{label} (put-text-property (1+ p) (+ 2 p) 'display \"\\n\")"),
        "(overlay-put (make-overlay p p) 'before-string \"Me \\n\\n\")".to_owned(),
        "(overlay-put (make-overlay p (1+ p)) 'after-string \"\\nMe\\n\\n\")".to_owned(),
        format!("{label} (put-text-property (+ p 6) (min (point-max) (+ p 27)) 'invisible t)"),
    ];
    for (labels, policy) in labels
        .iter()
        .flat_map(|labels| [0, 10, 101].map(|policy| (labels, policy)))
    {
        for (from, to) in [
            (1, 78),
            (1, 92),
            (1, 113),
            (1, 1401),
            (701, 337),
            (1401, 701),
        ] {
            let what = format!("{labels} from {from} to {to}, {policy}");
            let (mut eval, frame, _buffer, window) =
                incr_editing_frame(&"Claude\n".repeat(300), 640, 400);
            eval.eval_str(&format!(
                "(let ((p 1)) (setq scroll-conservatively {policy}) \
                   (while (< p 2101) {labels} (setq p (+ p 7))))"
            ))
            .unwrap();
            let mut engine = crate::font::metrics::test_catalog::layout_engine();
            for place in [from, to] {
                eval.eval_str(&format!("(goto-char {place})")).unwrap();
                engine.layout_frame_rust(&mut eval, frame);
            }
            let snapshot = eval
                .frame_manager()
                .get(frame)
                .unwrap()
                .redisplay_snapshot(window)
                .unwrap();
            let start = window_start(&eval, frame, window);
            let cursor = snapshot
                .phys_cursor
                .as_ref()
                .unwrap_or_else(|| panic!("{what}: no cursor, start {start}"));
            let bottom = snapshot.regions.text_body.height as i64;
            assert!(
                cursor.y >= 0 && cursor.y + cursor.height <= bottom,
                "{what}: the cursor is cut off, start {start}"
            );
        }
    }
}

/// A prefix leaves room for a few characters in each row, many less than the
/// count behind the start assumed. The layout still has to arrive at point.
#[test]
fn point_far_down_a_line_with_a_wide_prefix_comes_into_the_window() {
    for (prefix, length) in [(76, 3_000), (70, 9_000), (40, 9_000), (0, 9_000)] {
        for policy in [0, 101] {
            let what = format!("prefix {prefix}, {length} characters, {policy}");
            let (mut eval, frame, _buffer, window) =
                incr_editing_frame(&format!("k\n\n{}", "x".repeat(length)), 640, 400);
            eval.eval_str(&format!(
                "(setq scroll-conservatively {policy} wrap-prefix (make-string {prefix} ?p))"
            ))
            .unwrap();
            let mut engine = crate::font::metrics::test_catalog::layout_engine();
            for place in ["1", "(point-max)"] {
                eval.eval_str(&format!("(goto-char {place})")).unwrap();
                engine.layout_frame_rust(&mut eval, frame);
            }
            let snapshot = eval
                .frame_manager()
                .get(frame)
                .unwrap()
                .redisplay_snapshot(window)
                .unwrap();
            let start = window_start(&eval, frame, window);
            let cursor = snapshot
                .phys_cursor
                .as_ref()
                .unwrap_or_else(|| panic!("{what}: no cursor, start {start}"));
            let bottom = snapshot.regions.text_body.height as i64;
            assert!(
                cursor.y >= bottom / 2 - 2 * cursor.height && cursor.y + cursor.height <= bottom,
                "{what}: cursor at {}, start {start}",
                cursor.y
            );
        }
    }
}
