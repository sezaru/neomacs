//! Unit tests for the pure auto-hscroll computation
//! (`super::compute_auto_hscroll`).
//!
//! These are the fast iteration loop for issue #140.  Each case is the column
//! form of a GNU `hscroll_window_tree` scenario; the headline case is the
//! oracle-verified `C-e` on a 300-column line in a 160-column window with the
//! default `hscroll-step` of 0, which GNU resolves to `window-hscroll` = 220.

use super::*;

/// Convenience builder for the pure decision tests: one-pixel cells, no
/// gutter, `point_col`/`text_cols`/`h_margin` in columns. The trigger flags
/// reproduce the column form's right-edge approximation.
fn centered(point_col: i64, text_cols: i64, h_margin: i64, cur_hscroll: i64) -> AutoHscrollInput {
    let right_edge = text_cols - h_margin;
    let screen_col = point_col - cur_hscroll;
    AutoHscrollInput {
        trigger: AutoHscrollTrigger {
            cursor_x: WindowX::new(screen_col),
            body_px: text_cols,
            gutter_px: 0,
            h_margin_px: h_margin,
            cur_hscroll,
            min_hscroll: 0,
            truncated_right: screen_col >= right_edge,
            truncated_left: point_col >= right_edge,
            // GNU's default `auto-hscroll-mode' is t, not `current-line', so
            // `hscl' is false in every scenario that does not say otherwise.
            hscrolling_current_line: false,
            line_truncated: true,
        },
        point_x: LineX::new(point_col),
        column_width: FrameColumnWidth::new(1),
        point_at_eol: false,
        step: HscrollStep::Center,
    }
}

/// Convenience builder for the end-of-line (`C-e`) case: GNU targets
/// `text_cols - 4` instead of the center.
fn at_eol(point_col: i64, text_cols: i64, h_margin: i64, cur_hscroll: i64) -> AutoHscrollInput {
    let mut input = centered(point_col, text_cols, h_margin, cur_hscroll);
    input.point_at_eol = true;
    input
}

// -------------------------------------------------------------------------
// The issue #140 headline case.
// -------------------------------------------------------------------------

#[test]
fn ce_on_long_line_targets_window_right_end_oracle_144() {
    // C-e puts point at end of line, so GNU uses the `text_cols - 4` target,
    // NOT the center. Live GNU on a 300-col line / 160-col window: cursor lands
    // at screen col 156, window-hscroll = 300 - (160 - 4) = 144.
    let input = at_eol(300, 160, 5, 0);
    assert_eq!(compute_auto_hscroll(&input), Some(144));
}

#[test]
fn ce_already_scrolled_to_eol_target_no_change() {
    // If we are already at the EOL target, no further change.
    let input = at_eol(300, 160, 5, 144);
    assert_eq!(compute_auto_hscroll(&input), None);
}

#[test]
fn mid_line_centers_point_220() {
    // The same column but NOT at end of line (point in the middle of a longer
    // line) uses the center target: 300 - 160/2 = 220.
    let input = centered(300, 160, 5, 0);
    assert_eq!(compute_auto_hscroll(&input), Some(220));
}

// -------------------------------------------------------------------------
// Point already visible -> no scroll.
// -------------------------------------------------------------------------

#[test]
fn point_visible_unscrolled_no_change() {
    // Short line, point at column 40 in a 160-col window, not hscrolled.
    // Point is well within the window (40 < 160 - 5), so no trigger fires.
    let input = centered(40, 160, 5, 0);
    assert_eq!(compute_auto_hscroll(&input), None);
}

#[test]
fn point_just_inside_right_margin_no_trigger() {
    // screen_col = 154, right_edge = 160 - 5 = 155. 154 < 155 -> not in margin.
    let input = centered(154, 160, 5, 0);
    assert_eq!(compute_auto_hscroll(&input), None);
}

#[test]
fn point_exactly_at_right_margin_triggers() {
    // screen_col = 155 == right_edge -> triggers (>= comparison).
    // new = 155 - 80 = 75.
    let input = centered(155, 160, 5, 0);
    assert_eq!(compute_auto_hscroll(&input), Some(75));
}

// -------------------------------------------------------------------------
// Short-line reset (case C): hscrolled, then point fits unscrolled.
// -------------------------------------------------------------------------

#[test]
fn reset_onto_short_line_back_to_zero() {
    // Window is hscrolled to 220 but point is now at column 10 (short line):
    // 10 < 155 fits unscrolled, and cur_hscroll(220) != min_hscroll(0).
    // Centering target: 10 - 80 = -70 -> max(0) = 0.
    let input = centered(10, 160, 5, 220);
    assert_eq!(compute_auto_hscroll(&input), Some(0));
}

#[test]
fn reset_respects_min_hscroll_lower_bound() {
    // Same short line but min_hscroll = 30: never go below it.
    let mut input = centered(10, 160, 5, 220);
    input.trigger.min_hscroll = 30;
    assert_eq!(compute_auto_hscroll(&input), Some(30));
}

#[test]
fn eol_target_respects_min_hscroll_floor() {
    // FOLLOW-UP A: when scroll-left set a min_hscroll higher than the natural
    // EOL target, the floor wins. C-e on a 300-col line / 160-col window would
    // compute 300 - 156 = 144, but min_hscroll = 200 floors it to 200.
    let mut input = at_eol(300, 160, 5, 0);
    input.trigger.min_hscroll = 200;
    assert_eq!(compute_auto_hscroll(&input), Some(200));
}

/// GNU arms case (C) only through `hscl` (`hscrolling_current_line_p`,
/// src/xdisp.c:16644 and :3074), i.e. only under `auto-hscroll-mode' =
/// `current-line'.  Under the default `t' a window whose point sits to the
/// RIGHT of its hscroll -- so cases (A) and (B) both stay quiet -- must keep the
/// hscroll it was explicitly given.  This is the shape `set-window-hscroll'
/// leaves behind, and without the `hscl` guard the next redisplay pass reset it
/// to 0.
#[test]
fn explicit_hscroll_survives_when_only_current_line_mode_would_reset() {
    // A 40-column window, point at column 9, window hscrolled to 2: point is
    // on screen (screen col 7) and nowhere near either margin.
    let input = centered(9, 40, 0, 2);
    assert_eq!(compute_auto_hscroll(&input), None);
}

/// The same scenario with `auto-hscroll-mode' = `current-line' does reset,
/// which is the behaviour case (C) exists to provide.
#[test]
fn current_line_mode_resets_the_same_short_line() {
    let mut input = centered(9, 40, 0, 2);
    input.trigger.hscrolling_current_line = true;
    assert_eq!(compute_auto_hscroll(&input), Some(0));
}

#[test]
fn at_min_hscroll_short_line_no_change() {
    // Already at min_hscroll and point fits -> case C does not fire
    // (cur_hscroll == min_hscroll), and point is left of the right edge so the
    // right-margin case does not fire either.
    let input = centered(10, 160, 5, 0);
    assert_eq!(compute_auto_hscroll(&input), None);
}

// -------------------------------------------------------------------------
// Left-margin scroll-back (case A).
// -------------------------------------------------------------------------

#[test]
fn left_margin_scrolls_back() {
    // Hscrolled to 220, point moved left to column 222: screen_col = 2 <=
    // h_margin(5) -> case A. Point still well past column 80, so centering
    // pulls hscroll back to 222 - 80 = 142.
    let input = centered(222, 160, 5, 220);
    assert_eq!(compute_auto_hscroll(&input), Some(142));
}

#[test]
fn left_margin_not_triggered_when_not_hscrolled() {
    // cur_hscroll == 0 disables case A even though screen_col <= h_margin.
    // And point fits unscrolled so nothing else fires.
    let input = centered(3, 160, 5, 0);
    assert_eq!(compute_auto_hscroll(&input), None);
}

// -------------------------------------------------------------------------
// Wrapped lines never auto-hscroll.
// -------------------------------------------------------------------------

#[test]
fn wrapped_line_never_scrolls() {
    let mut input = centered(300, 160, 5, 0);
    input.trigger.line_truncated = false;
    assert_eq!(compute_auto_hscroll(&input), None);
}

// -------------------------------------------------------------------------
// Integer hscroll-step = N.
// -------------------------------------------------------------------------

#[test]
fn integer_step_right_margin_leaves_slack() {
    // hscroll-step = 10. Right-margin case (point at col 300, screen_col 300 >=
    // 155). wanted = text_cols - N - h_margin = 160 - 10 - 5 = 145.
    // new = 300 - 145 = 155.
    let mut input = centered(300, 160, 5, 0);
    input.step = HscrollStep::Columns(10);
    assert_eq!(compute_auto_hscroll(&input), Some(155));
}

#[test]
fn integer_step_left_margin_case() {
    // hscroll-step = 10, hscrolled to 220, point at col 222 (left margin).
    // Not the right-margin branch -> wanted = N + h_margin = 10 + 5 = 15.
    // new = 222 - 15 = 207.
    let mut input = centered(222, 160, 5, 220);
    input.step = HscrollStep::Columns(10);
    assert_eq!(compute_auto_hscroll(&input), Some(207));
}

// -------------------------------------------------------------------------
// Float (relative) hscroll-step.
// -------------------------------------------------------------------------

#[test]
fn fraction_step_right_margin() {
    // hscroll-step = 0.25 (fraction). Right-margin case.
    // wanted = text_cols * (1 - 0.25) - h_margin = 160 * 0.75 - 5 = 120 - 5 = 115.
    // new = 300 - 115 = 185.
    let mut input = centered(300, 160, 5, 0);
    input.step = HscrollStep::Fraction(0.25);
    assert_eq!(compute_auto_hscroll(&input), Some(185));
}

// -------------------------------------------------------------------------
// hscroll-step decode (STEP 0).
// -------------------------------------------------------------------------

#[test]
fn decode_default_zero_is_center() {
    assert_eq!(
        HscrollStep::decode(Some(&Value::fixnum(0))),
        HscrollStep::Center
    );
}

#[test]
fn decode_positive_integer_is_columns() {
    assert_eq!(
        HscrollStep::decode(Some(&Value::fixnum(7))),
        HscrollStep::Columns(7)
    );
}

#[test]
fn decode_negative_integer_is_center() {
    assert_eq!(
        HscrollStep::decode(Some(&Value::fixnum(-3))),
        HscrollStep::Center
    );
}

#[test]
fn decode_positive_float_is_fraction() {
    crate::test_utils::init_test_tracing();
    assert_eq!(
        HscrollStep::decode(Some(&Value::make_float(0.3))),
        HscrollStep::Fraction(0.3)
    );
}

#[test]
fn decode_negative_float_is_center() {
    crate::test_utils::init_test_tracing();
    assert_eq!(
        HscrollStep::decode(Some(&Value::make_float(-0.3))),
        HscrollStep::Center
    );
}

#[test]
fn decode_nil_is_center() {
    assert_eq!(HscrollStep::decode(Some(&Value::NIL)), HscrollStep::Center);
    assert_eq!(HscrollStep::decode(None), HscrollStep::Center);
}

// -------------------------------------------------------------------------
// h_margin clamping interaction (margin pushes the right edge inward).
// -------------------------------------------------------------------------

#[test]
fn larger_margin_triggers_earlier() {
    // h_margin = 20: right_edge = 140. Point at col 145 (screen_col 145 >= 140)
    // triggers; new = 145 - 80 = 65.
    let input = centered(145, 160, 20, 0);
    assert_eq!(compute_auto_hscroll(&input), Some(65));
}

// -------------------------------------------------------------------------
// The post-layout decision reads the produced rows in pixels.
// -------------------------------------------------------------------------

use crate::window::display::WindowDisplayContextExt;
use crate::window::{
    DisplayFrameTestExt, DisplayPointRole, DisplayPointSnapshot, DisplayRowLeadingSkip,
};
use neovm_edit::buffer::LispCharPos1;

/// A visible frame whose selected window shows the current buffer.
fn post_layout_context() -> (Context, crate::window::FrameId, crate::window::WindowId) {
    let mut ctx = crate::test_utils::xdisp_test_upper_layer_helpers::interactive_context(|| {
        neovm_eval::emacs_core::eval::Context::new(crate::test_utils::unit_runtime())
    });
    let buffer_id = ctx
        .edit
        .buffers
        .current_buffer()
        .expect("current buffer")
        .id();
    let frame_id = ctx
        .frame_manager_mut()
        .create_frame("hscroll-post-layout", 800, 480, buffer_id);
    let window_id = ctx
        .frame_manager()
        .get(frame_id)
        .expect("frame")
        .selected_window;
    ctx.edit
        .buffers
        .get_mut(buffer_id)
        .expect("buffer")
        .insert("aa b\nccccd\n");
    (ctx, frame_id, window_id)
}

/// Publish the rows a redisplay would have produced for the selected window.
fn publish_rows(
    ctx: &mut Context,
    frame_id: crate::window::FrameId,
    window_id: crate::window::WindowId,
    points: Vec<DisplayPointSnapshot>,
    row: crate::window::DisplayRowSnapshot,
    cursor: (i64, i64),
) {
    // GNU reads `w->cursor` from the desired matrix; production snapshots
    // always publish it for a window whose cursor has a row.
    let snapshot = crate::window::WindowDisplaySnapshot {
        window_id,
        rows: vec![row],
        points,
        logical_cursor: Some(crate::window::WindowCursorPos {
            x: cursor.0,
            y: 0,
            row: 0,
            col: cursor.1,
        }),
        ..Default::default()
    };
    ctx.frame_manager_mut()
        .get_mut(frame_id)
        .expect("frame")
        .commit_redisplay_cache_for_test(vec![snapshot]);
}

fn point(pos: i64, x: i64) -> DisplayPointSnapshot {
    DisplayPointSnapshot {
        role: DisplayPointRole::Glyph,
        buffer_pos: LispCharPos1::new(pos),
        x,
        y: 0,
        width: 10,
        height: 16,
        row: 0,
        col: pos - 1,
    }
}

/// Move point in the current buffer to 1-based Lisp char position `lisp`.
///
/// `core::goto-char` belongs to the eval upper layer, which the display unit
/// runtime does not link; the buffer's own move is the layer this decision
/// reads anyway.
fn set_point(ctx: &mut Context, lisp: i64) {
    let buffer_id = ctx
        .edit
        .buffers
        .current_buffer()
        .expect("current buffer")
        .id();
    ctx.edit
        .buffers
        .goto_buffer_emacs_byte_pos(
            buffer_id,
            neovm_edit::buffer::EmacsBytePos::new((lisp - 1) as usize),
        )
        .expect("goto point");
}

fn set_hscroll(
    ctx: &mut Context,
    frame_id: crate::window::FrameId,
    window_id: crate::window::WindowId,
    hscroll: usize,
) {
    if let Some(crate::window::Window::Leaf { hscroll: slot, .. }) = ctx
        .frame_manager_mut()
        .get_mut(frame_id)
        .and_then(|frame| frame.find_window_mut(window_id))
    {
        *slot = hscroll;
    }
}

fn window_hscroll(
    ctx: &Context,
    frame_id: crate::window::FrameId,
    window_id: crate::window::WindowId,
) -> usize {
    match ctx
        .frame_manager()
        .get(frame_id)
        .and_then(|frame| frame.find_window(window_id))
    {
        Some(crate::window::Window::Leaf { hscroll, .. }) => *hscroll,
        _ => 0,
    }
}

/// H1: an explicit hscroll whose point sits far from the left margin is kept.
///
/// The produced row puts point's end at window x = 100 px (the line-end cell
/// after a display stretch, with hscroll 2). GNU compares that PIXEL x against
/// `hscroll-margin * FRAME_COLUMN_WIDTH` (5 * 10 = 50 px); a logical-column
/// comparison (`current-column` 4 - hscroll 2 = 2) would wrongly put point
/// inside the 5-column margin and reset the window to 0.
#[test]
fn post_layout_decision_keeps_hscroll_when_point_is_far_from_the_margin() {
    let (mut ctx, frame_id, window_id) = post_layout_context();
    ctx.frame_manager_mut()
        .get_mut(frame_id)
        .expect("frame")
        .char_width = 10.0;
    set_hscroll(&mut ctx, frame_id, window_id, 2);
    set_point(&mut ctx, 5);
    let mut row = crate::window::DisplayRowSnapshot {
        row: 0,
        start_buffer_pos: Some(LispCharPos1::new(1)),
        end_buffer_pos: Some(LispCharPos1::new(5)),
        end_x: 100,
        leading_skip: DisplayRowLeadingSkip::Hscroll,
        scrolled_start: None,
        ..Default::default()
    };
    row.start_x = 0;
    publish_rows(
        &mut ctx,
        frame_id,
        window_id,
        vec![
            point(1, -20),
            point(2, -10),
            point(3, -9),
            point(4, -1),
            point(5, 100),
        ],
        row,
        (100, 4),
    );
    let changed = update_auto_hscroll_after_layout(&mut ctx, frame_id);
    assert!(!changed);
    assert_eq!(window_hscroll(&ctx, frame_id, window_id), 2);
}

/// The classic `C-e` shape: a right-truncated row whose cursor sits in the
/// right margin scrolls by `(point_x - wanted_x) / FRAME_COLUMN_WIDTH`.
#[test]
fn post_layout_decision_scrolls_a_right_margin_cursor() {
    let (mut ctx, frame_id, window_id) = post_layout_context();
    ctx.frame_manager_mut()
        .get_mut(frame_id)
        .expect("frame")
        .char_width = 10.0;
    set_point(&mut ctx, 3);
    // Body 800 px, margin 5 cells = 50 px, so 780 is inside the right margin.
    let mut row = crate::window::DisplayRowSnapshot {
        row: 0,
        start_buffer_pos: Some(LispCharPos1::new(1)),
        end_buffer_pos: Some(LispCharPos1::new(3)),
        truncated_end_buffer_pos: Some(LispCharPos1::new(60)),
        end_x: 780,
        ..Default::default()
    };
    row.start_x = 0;
    publish_rows(
        &mut ctx,
        frame_id,
        window_id,
        vec![point(1, 0), point(3, 780)],
        row,
        (780, 2),
    );
    // GNU STEP 7 re-walks the line to an infinite width; the inert
    // `TextExtent` query answers with point's line x (780 px), not the
    // matrix cursor's clamped 780. Without this walk the pass must skip the
    // commit (`layout_busy_walk_keeps_hscroll_until_the_next_redisplay`).
    let line_end = crate::window::WindowDisplaySnapshot {
        rows: vec![crate::window::DisplayRowSnapshot {
            row: 0,
            start_buffer_pos: Some(LispCharPos1::new(1)),
            end_buffer_pos: Some(LispCharPos1::new(60)),
            end_x: 780,
            ..Default::default()
        }],
        ..Default::default()
    };
    ctx.install_window_layout_query(move |_eval, _frame, _window, _scope| {
        crate::window::WindowLayoutQueryOutcome::Ready(crate::window::WindowLayoutQuery::new(
            LispCharPos1::new(60),
            Some(line_end.clone()),
        ))
    })
    .expect("install the STEP 7 walk");
    let changed = update_auto_hscroll_after_layout(&mut ctx, frame_id);
    assert!(changed);
    // Center target = body/2 = 400 px; (780 - 400) / 10 = 38 columns.
    assert_eq!(window_hscroll(&ctx, frame_id, window_id), 38);
}

/// A line goes on behind a newline that is invisible, and point's x counts
/// from where it begins.
#[test]
fn post_layout_decision_measures_across_a_hidden_newline() {
    let (mut ctx, frame_id, window_id) = post_layout_context();
    let first = {
        let buffer = ctx.edit.buffers.current_buffer_mut().expect("buffer");
        let end = buffer.point_max_emacs_byte_pos();
        buffer.goto_emacs_byte_pos(end);
        buffer.insert(&format!("{}\n{}", "a".repeat(70), "b".repeat(70)));
        end.get() as i64 + 1
    };
    ctx.frame_manager_mut()
        .get_mut(frame_id)
        .expect("frame")
        .char_width = 10.0;
    set_point(&mut ctx, first + 99);
    let row = crate::window::DisplayRowSnapshot {
        row: 0,
        start_buffer_pos: Some(LispCharPos1::new(first)),
        end_buffer_pos: Some(LispCharPos1::new(first + 79)),
        truncated_end_buffer_pos: Some(LispCharPos1::new(first + 141)),
        end_x: 780,
        ..Default::default()
    };
    publish_rows(
        &mut ctx,
        frame_id,
        window_id,
        vec![point(first, 0), point(first + 79, 780)],
        row,
        (780, 79),
    );
    let measured_from = std::rc::Rc::new(std::cell::Cell::new(None));
    let asked = measured_from.clone();
    ctx.install_window_layout_query(move |_eval, _frame, _window, scope| {
        if let crate::window::WindowLayoutQueryScope::TextExtent { start, .. } = scope {
            asked.set(Some(start.as_i64()));
        }
        crate::window::WindowLayoutQueryOutcome::Unavailable
    })
    .expect("install the walk");
    update_auto_hscroll_after_layout(&mut ctx, frame_id);
    assert_eq!(measured_from.get(), Some(first));
}

/// Point left of the visible part of a line whose window shows line numbers.
///
/// Expected values are from GNU 31.2 with a number field of 5 columns,
/// `hscroll-margin` 2, `hscroll-step` 1 and an old hscroll of 20.
#[test]
fn post_layout_decision_leaves_the_line_number_out_of_a_hidden_point() {
    for (column, expected) in [
        (6, 0),
        (7, 0),
        (8, 0),
        (12, 4),
        (19, 11),
        (20, 12),
        (21, 18),
        (22, 19),
    ] {
        let (mut ctx, frame_id, window_id) = post_layout_context();
        let frame = ctx.frame_manager_mut().get_mut(frame_id).expect("frame");
        frame.char_width = 10.0;
        frame.set_window_system(Some(neovm_value::value::Value::symbol("neo")));
        ctx.set_variable("hscroll-margin", neovm_value::value::Value::fixnum(2));
        ctx.set_variable("hscroll-step", neovm_value::value::Value::fixnum(1));
        let buffer_id = ctx.edit.buffers.current_buffer().expect("buffer").id();
        let line_start = {
            let buffer = ctx.edit.buffers.get_mut(buffer_id).expect("buffer");
            let line_start = buffer.point_max_lisp_char_pos().as_i64();
            buffer.goto_emacs_byte_pos(buffer.accessible_emacs_byte_region().end());
            buffer.insert(&"a".repeat(200));
            line_start
        };
        set_hscroll(&mut ctx, frame_id, window_id, 20);
        set_point(&mut ctx, line_start + column);
        let snapshot = crate::window::WindowDisplaySnapshot {
            window_id,
            line_number_pixel_width: 50,
            rows: vec![crate::window::DisplayRowSnapshot {
                row: 0,
                start_buffer_pos: Some(LispCharPos1::new(line_start)),
                end_buffer_pos: Some(LispCharPos1::new(line_start + 95)),
                truncated_end_buffer_pos: Some(LispCharPos1::new(line_start + 200)),
                leading_skip: DisplayRowLeadingSkip::Hscroll,
                end_x: 800,
                ..Default::default()
            }],
            logical_cursor: Some(crate::window::WindowCursorPos {
                x: 50 + (column - 20).max(0) * 10,
                y: 0,
                row: 0,
                col: 5 + (column - 20).max(0),
            }),
            ..Default::default()
        };
        ctx.frame_manager_mut()
            .get_mut(frame_id)
            .expect("frame")
            .commit_redisplay_cache_for_test(vec![snapshot]);
        ctx.install_window_layout_query(move |_eval, _frame, _window, _scope| {
            crate::window::WindowLayoutQueryOutcome::Ready(crate::window::WindowLayoutQuery::new(
                LispCharPos1::new(line_start + column),
                Some(crate::window::WindowDisplaySnapshot {
                    rows: vec![crate::window::DisplayRowSnapshot {
                        row: 0,
                        end_x: 50 + column * 10,
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
            ))
        })
        .expect("install the walk");
        assert!(update_auto_hscroll_after_layout(&mut ctx, frame_id));
        assert_eq!(
            window_hscroll(&ctx, frame_id, window_id),
            expected,
            "point at column {column}"
        );
    }
}

/// Whether a window scrolled by hand keeps its hscroll after an edit, in GNU
/// 31.2 with point beyond the right edge.
#[test]
fn a_text_change_at_point_ends_a_manual_hscroll() {
    use neovm_edit::buffer::{Buffer, EmacsBytePos, EmacsByteRange};
    fn insert_at(buffer: &mut Buffer, at: usize, point: usize) {
        buffer.goto_emacs_byte_pos(EmacsBytePos::new(at));
        buffer.insert("x");
        buffer.goto_emacs_byte_pos(EmacsBytePos::new(point));
    }
    fn delete(buffer: &mut Buffer, from: usize) {
        buffer.delete_emacs_byte_range(EmacsByteRange::new(
            EmacsBytePos::new(from),
            EmacsBytePos::new(from + 1),
        ));
    }
    type Edit = fn(&mut Buffer, usize);
    let edits: [(&str, Edit, bool); 9] = [
        ("nothing", |_, _| {}, true),
        (
            "(delete-char -1)",
            |buffer, point| delete(buffer, point - 1),
            false,
        ),
        ("(delete-char 1)", delete, false),
        (
            "(save-excursion (insert \"x\"))",
            |buffer, point| insert_at(buffer, point, point),
            false,
        ),
        (
            "(insert \"x\")",
            |buffer, point| insert_at(buffer, point, point + 1),
            false,
        ),
        (
            "insert on the first line",
            |buffer, point| insert_at(buffer, 1, point + 1),
            true,
        ),
        (
            "insert three characters before point",
            |buffer, point| insert_at(buffer, point - 3, point + 1),
            true,
        ),
        (
            "delete three characters before point",
            |buffer, point| delete(buffer, point - 3),
            true,
        ),
        (
            "a face around point",
            |buffer, point| {
                assert!(buffer.text_props_put_property_in_emacs_byte_range(
                    EmacsByteRange::new(EmacsBytePos::new(point - 3), EmacsBytePos::new(point + 3)),
                    Value::symbol("face"),
                    Value::symbol("bold"),
                ));
            },
            true,
        ),
    ];
    for (label, edit, kept) in edits {
        let (mut ctx, frame_id, window_id) = post_layout_context();
        let buffer_id = ctx.edit.buffers.current_buffer_id().unwrap();
        ctx.create_window_markers_for_root(frame_id, buffer_id);
        let point = {
            let buffer = ctx.edit.buffers.current_buffer_mut().unwrap();
            let end = buffer.point_max_emacs_byte_pos();
            buffer.goto_emacs_byte_pos(end);
            buffer.insert(&"a".repeat(300));
            let point = end.get() + 220;
            buffer.goto_emacs_byte_pos(EmacsBytePos::new(point));
            point
        };
        update_auto_hscroll_before_redisplay(&mut ctx);
        ctx.eval_str("(set-window-hscroll nil 3)").unwrap();
        let buffer = ctx.edit.buffers.current_buffer_mut().unwrap();
        buffer.reset_unchanged_region();
        edit(buffer, point);
        ctx.sync_window_positions(buffer_id);
        update_auto_hscroll_before_redisplay(&mut ctx);
        let window = ctx
            .frame_manager()
            .get(frame_id)
            .unwrap()
            .find_window(window_id)
            .unwrap();
        assert_eq!(window.suspend_auto_hscroll(), kept, "{label}");
    }
}

/// Emacs keeps the scroll of `(progn (insert "\na\n") (goto-char 1)
/// (set-window-hscroll nil 5))` although the insertion was at old point.
#[test]
fn a_scroll_set_after_an_edit_at_point_stays() {
    let (mut ctx, frame_id, window_id) = post_layout_context();
    let buffer_id = ctx.edit.buffers.current_buffer_id().unwrap();
    ctx.create_window_markers_for_root(frame_id, buffer_id);
    set_point(&mut ctx, 1);
    update_auto_hscroll_before_redisplay(&mut ctx);
    let suspended = |ctx: &Context| {
        ctx.frame_manager()
            .get(frame_id)
            .unwrap()
            .find_window(window_id)
            .unwrap()
            .suspend_auto_hscroll()
    };
    for edit_first in [true, false] {
        let buffer = ctx.edit.buffers.current_buffer_mut().unwrap();
        buffer.reset_unchanged_region();
        if edit_first {
            buffer.insert("xy");
            set_point(&mut ctx, 1);
            ctx.eval_str("(set-window-hscroll nil 5)").unwrap();
        } else {
            ctx.eval_str("(set-window-hscroll nil 6)").unwrap();
            ctx.edit.buffers.current_buffer_mut().unwrap().insert("xy");
            set_point(&mut ctx, 1);
        }
        ctx.sync_window_positions(buffer_id);
        update_auto_hscroll_before_redisplay(&mut ctx);
        assert_eq!(suspended(&ctx), edit_first);
    }
}

/// GNU counts one column per character on a long line instead of walking it
/// (src/xdisp.c:16813-16823), so the pass must answer without a layout query.
#[test]
fn post_layout_decision_does_not_walk_a_long_line() {
    let (mut ctx, frame_id, window_id) = post_layout_context();
    ctx.frame_manager_mut()
        .get_mut(frame_id)
        .expect("frame")
        .char_width = 10.0;
    let buffer_id = ctx.edit.buffers.current_buffer().expect("buffer").id();
    let line_start = {
        let buffer = ctx.edit.buffers.get_mut(buffer_id).expect("buffer");
        let line_start = buffer.point_max_lisp_char_pos().as_i64();
        buffer.goto_emacs_byte_pos(buffer.accessible_emacs_byte_region().end());
        buffer.insert(&"a".repeat(60_000));
        buffer.refresh_long_line_optimizations(50_000);
        assert!(buffer.long_line_optimizations_p());
        line_start
    };
    let point_pos = line_start + 30_000;
    set_point(&mut ctx, point_pos);
    let row = crate::window::DisplayRowSnapshot {
        row: 0,
        start_buffer_pos: Some(LispCharPos1::new(line_start)),
        end_buffer_pos: Some(LispCharPos1::new(line_start + 78)),
        truncated_end_buffer_pos: Some(LispCharPos1::new(line_start + 60_000)),
        end_x: 780,
        ..Default::default()
    };
    publish_rows(
        &mut ctx,
        frame_id,
        window_id,
        vec![point(line_start, 0)],
        row,
        (780, 78),
    );
    ctx.install_window_layout_query(|_eval, _frame, _window, scope| {
        panic!("auto-hscroll must not lay out a long line: {scope:?}")
    })
    .expect("install the layout query");
    assert!(update_auto_hscroll_after_layout(&mut ctx, frame_id));
    // Center target: (300_000 px - 400 px) / 10.
    assert_eq!(window_hscroll(&ctx, frame_id, window_id), 29_960);
}

/// A wrapped row (no right truncation, no hscroll) never auto-scrolls.
#[test]
fn post_layout_decision_ignores_a_wrapped_row() {
    let (mut ctx, frame_id, window_id) = post_layout_context();
    ctx.frame_manager_mut()
        .get_mut(frame_id)
        .expect("frame")
        .char_width = 10.0;
    set_point(&mut ctx, 5);
    let mut row = crate::window::DisplayRowSnapshot {
        row: 0,
        start_buffer_pos: Some(LispCharPos1::new(1)),
        end_buffer_pos: Some(LispCharPos1::new(5)),
        end_x: 40,
        ..Default::default()
    };
    row.start_x = 0;
    publish_rows(
        &mut ctx,
        frame_id,
        window_id,
        vec![point(1, 0), point(5, 40)],
        row,
        (40, 4),
    );
    assert!(!update_auto_hscroll_after_layout(&mut ctx, frame_id));
    assert_eq!(window_hscroll(&ctx, frame_id, window_id), 0);
}

/// GNU STEP 7 always walks the line. A frontend whose inert `TextExtent`
/// query cannot answer this cycle (`LayoutBusy`, `Unavailable`, `Failed`)
/// must keep the window's hscroll and retry on the next redisplay instead of
/// committing an amount derived from the clamped matrix cursor x.
#[test]
fn layout_busy_walk_keeps_hscroll_until_the_next_redisplay() {
    let input = at_eol(300, 160, 5, 0);
    assert!(auto_hscroll_triggered(&input.trigger));
    // The walk produces GNU's 300 - (160 - 4) = 144 columns.
    assert_eq!(
        compute_auto_hscroll_with_walk(
            &input.trigger,
            Some(input.point_x),
            input.column_width,
            input.point_at_eol,
            input.step,
        ),
        Some(144)
    );
    // LayoutBusy/Unavailable/Failed => no measured line x => no commit.
    assert_eq!(
        compute_auto_hscroll_with_walk(
            &input.trigger,
            None,
            input.column_width,
            input.point_at_eol,
            input.step,
        ),
        None
    );
}
