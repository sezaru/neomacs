//! Scrolling with point on text that is hidden or shown as something else.
//! The expected places are those of Emacs 31.2 with
//! `scroll-preserve-screen-position` t.

use super::*;
use neovm_core::window::WindowLayoutQueryOutcome;

/// Lines 60.. of the text get PROPERTY on LENGTH characters from COLUMN, point
/// goes there with OFF lines above it in the window, and AMOUNT is how far
/// `scroll-up` goes. The result is the line of the window start and the line
/// and column of point, counted from line 60.
fn scrolled(column: i64, length: i64, property: &str, off: i64, amount: i64) -> (i64, i64, i64) {
    let text: String = (0..200)
        .map(|i| format!("line {i} and some more text here\n"))
        .collect();
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
    realize_test_gui_frame(&mut eval, frame);
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    let mut query = WindowLayoutQueryEngine::new_without_font_metrics();
    eval.install_window_layout_query(move |eval, frame, window, scope| {
        match query.query_window_layout(eval, frame, window, scope) {
            Ok(query) => WindowLayoutQueryOutcome::Ready(query),
            Err(error) => WindowLayoutQueryOutcome::Failed(error),
        }
    })
    .expect("install the layout-query handler");
    let result = eval
        .eval_str(&format!(
            "(let ((noninteractive nil) (last-command nil) p)
               (setq scroll-preserve-screen-position t)
               (goto-char 1)
               (forward-line 60)
               (setq p (point))
               (let ((o (make-overlay (+ p {column}) (+ p {column} {length}))))
                 (overlay-put o {property}))
               (set-window-start nil (save-excursion (forward-line {}) (point)))
               (goto-char (+ p {column}))
               (scroll-up {amount})
               (list (- (line-number-at-pos (window-start)) 61)
                     (- (line-number-at-pos (point)) 61)
                     (- (point) (save-excursion (forward-line 0) (point)))))",
            -off
        ))
        .expect("scroll");
    let ints: Vec<i64> = neovm_core::emacs_core::value::list_to_vec(&result)
        .expect("list")
        .iter()
        .map(|value| value.as_fixnum().expect("fixnum"))
        .collect();
    (ints[0], ints[1], ints[2])
}

#[test]
fn scrolling_puts_point_where_the_text_behind_it_was() {
    const STRING: &str = "'display \"hello\"";
    const LINE: &str = "'display \"hello\\n\"";
    const TWO_LINES: &str = "'display \"he\\nllo\"";
    const HIDDEN: &str = "'invisible t";
    for (column, length, property, off, amount, expected) in [
        // Reached from above, a line start is in front of the hidden text.
        (0, 4, LINE, 3, 1, (-2, 0, 0)),
        (0, 4, HIDDEN, 3, 1, (-2, 0, 0)),
        // Otherwise point is taken for the text behind it.
        (0, 4, STRING, 3, -5, (-8, -5, 0)),
        (0, 4, STRING, 0, -5, (-5, -5, 5)),
        (0, 4, LINE, 0, -5, (-5, -4, 0)),
        (0, 4, TWO_LINES, 0, -5, (-5, -4, 3)),
        (0, 4, HIDDEN, 0, -5, (-5, -5, 0)),
        (3, 4, STRING, 9, 1, (-8, 1, 8)),
        (3, 4, LINE, 9, 1, (-8, 1, 0)),
        (3, 4, TWO_LINES, 9, 1, (-8, 1, 3)),
        (3, 4, HIDDEN, 9, 1, (-8, 1, 3)),
        (0, 32, STRING, 0, 5, (6, 6, 5)),
        (0, 32, LINE, 0, 5, (5, 6, 0)),
        (0, 32, TWO_LINES, 0, 5, (5, 6, 3)),
        // Every row of the string counts.
        (0, 4, "'display \"a\\nb\\nc\\n\"", 0, 5, (2, 5, 0)),
        // The breadcrumbs of an Info node, by one page.
        (0, 32, LINE, 0, 20, (20, 21, 0)),
    ] {
        assert_eq!(
            scrolled(column, length, property, off, amount),
            expected,
            "{property} on {length} characters from column {column}, {off} lines above, {amount}"
        );
    }
}
