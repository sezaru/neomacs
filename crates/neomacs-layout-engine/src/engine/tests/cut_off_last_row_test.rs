//! Point on, or just below, the last row of a window when that row is cut
//! off. The expected starts and points are those of Emacs 31.2 with
//! `scroll-conservatively` 10.

use super::*;

#[derive(Clone, Copy, Debug)]
enum Arrival {
    /// Point moved there, nothing else changed.
    Motion,
    /// `set-window-start` with NOFORCE.
    Start,
    /// `set-window-start`, as scroll commands do.
    ForcedStart,
}

#[derive(Clone, Copy, Debug)]
struct Case {
    header_line: bool,
    whole_cursor_line: bool,
    final_newline: bool,
    /// Whether the text goes on below the window.
    more_text: bool,
    line_numbers: bool,
    arrival: Arrival,
}

/// How many lines the window scrolls and point goes back when point is BELOW
/// lines under the last whole line of a window that holds WHOLE of them.
fn in_emacs(case: Case, below: i64, whole: i64, last_line: bool) -> (i64, i64) {
    let last_line_without_newline = last_line && !case.final_newline;
    match (case.arrival, below) {
        (_, 0) => (0, 0),
        (Arrival::ForcedStart, 1) if !case.whole_cursor_line => (0, 0),
        (Arrival::ForcedStart, 1) if case.header_line => (0, 1),
        (Arrival::ForcedStart, 1) => (1, 0),
        (Arrival::ForcedStart, _) => (0, -whole),
        (_, 1) if !case.whole_cursor_line && last_line_without_newline => (0, 0),
        (_, _) => (below, 0),
    }
}

fn line_at(eval: &mut Context, position: &str) -> i64 {
    eval.eval_str(&format!(
        "(1- (line-number-at-pos (let ((p {position})) p) t))"
    ))
    .expect("line")
    .as_fixnum()
    .expect("fixnum")
}

#[test]
fn point_on_a_cut_off_last_row_scrolls_like_emacs() {
    for bits in 0..32 {
        for arrival in [Arrival::Motion, Arrival::Start, Arrival::ForcedStart] {
            check(Case {
                header_line: bits & 1 != 0,
                whole_cursor_line: bits & 2 != 0,
                final_newline: bits & 4 != 0,
                more_text: bits & 8 != 0,
                line_numbers: bits & 16 != 0,
                arrival,
            });
        }
    }
}

fn check(case: Case) {
    const LINES: i64 = 120;
    let mut text: String = (0..LINES).map(|i| format!("line {i}\n")).collect();
    if !case.final_newline {
        text.pop();
    }
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
    realize_test_gui_frame(&mut eval, frame);
    let header = if case.header_line { "\"top\"" } else { "nil" };
    let (whole_cursor_line, line_numbers) = if case.whole_cursor_line {
        ("t", case.line_numbers)
    } else {
        ("nil", case.line_numbers)
    };
    eval.eval_str(&format!(
        "(progn (setq scroll-conservatively 10 header-line-format {header}
                      make-cursor-line-fully-visible {whole_cursor_line}
                      display-line-numbers {})
                (goto-char 1))",
        if line_numbers { "'relative" } else { "nil" },
    ))
    .expect("setup");
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    let pixels = |eval: &mut Context, form: &str| {
        eval.eval_str(form)
            .expect("pixels")
            .as_fixnum()
            .expect("fixnum")
    };
    let height = pixels(&mut eval, "(window-body-height nil t)");
    let line = pixels(&mut eval, "(frame-char-height)");
    let whole = height / line;
    assert_ne!(height % line, 0, "the last row must be cut off");

    let last = if case.final_newline { LINES } else { LINES - 1 };
    for below in 0..=4 {
        let target = whole - 1 + below;
        let start = if case.more_text { 7 } else { last - target };
        let go = format!("(progn (goto-char 1) (forward-line {}))", start + target);
        let place = format!("(save-excursion (goto-char 1) (forward-line {start}) (point))");
        let forms = match case.arrival {
            Arrival::Motion => vec![
                format!("(progn (goto-char {place}) (set-window-start nil (point)))"),
                go,
            ],
            Arrival::Start => vec![format!("(progn {go} (set-window-start nil {place} t))")],
            Arrival::ForcedStart => vec![format!("(progn {go} (set-window-start nil {place}))")],
        };
        for form in forms {
            eval.eval_str(&form).expect("move");
            engine.layout_frame_rust(&mut eval, frame);
        }
        let (scrolled, back) = in_emacs(case, below, whole, start + target == last);
        assert_eq!(
            line_at(&mut eval, "(window-start)"),
            start + scrolled,
            "start, {below} below: {case:?}"
        );
        let point = line_at(&mut eval, "(point)");
        if back < 0 {
            assert!(
                (start + whole / 3..start + whole).contains(&point),
                "point {point} in the middle, {below} below: {case:?}"
            );
        } else {
            assert_eq!(
                point,
                start + target - back,
                "point, {below} below: {case:?}"
            );
        }
    }
}

#[test]
fn a_window_that_starts_at_the_end_stays_until_the_text_changes() {
    let text: String = (0..120).map(|i| format!("line {i}\n")).collect();
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
    realize_test_gui_frame(&mut eval, frame);
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    let mut start_after = |form: &str| {
        eval.eval_str(form).expect("form");
        engine.layout_frame_rust(&mut eval, frame);
        line_at(&mut eval, "(window-start)")
    };
    assert_eq!(
        start_after("(progn (goto-char (point-max)) (set-window-start nil (point)))"),
        120
    );
    assert_eq!(start_after("(force-window-update (selected-window))"), 120);
    assert_eq!(start_after("(force-window-update)"), 120);
    assert!(start_after("(save-excursion (goto-char 1) (insert \"x\"))") < 120);
}
