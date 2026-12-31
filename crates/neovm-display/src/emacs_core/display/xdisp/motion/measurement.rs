//! Offscreen motion through the canonical row producer. Source newlines only
//! choose a safe backtracking region; they never answer a display-row count.

use super::super::read_invisibility_spec;
use super::*;
use crate::window::display::WindowDisplayContextExt;
use crate::window::{DisplayFrameManagerExt, WindowLayoutQueryOutcome, WindowLayoutQueryScope};
use neovm_edit::buffer::{Buffer, EmacsByteLen, EmacsBytePos};
use neovm_edit::emacs_core::line_start_reach::LineStartReach;
use neovm_value::display_vocab::{Invisibility, text_prop_means_invisible};
use neovm_value::intern::WellKnown;
use std::num::NonZeroUsize;

/// GNU `get_narrowed_width` (src/xdisp.c:3717-3730).  A truncated line is one
/// row however long it is, so its row must start at the line start.
pub(super) fn line_start_reach(
    eval: &mut Context,
    frame_id: FrameId,
    window_id: WindowId,
    buffer_id: BufferId,
) -> LineStartReach {
    let has_long_lines = eval
        .edit
        .buffers
        .get(buffer_id)
        .is_some_and(|buffer| buffer.long_line_optimizations_p());
    if !has_long_lines
        || crate::emacs_core::window_cmds::window_line_wrap(
            eval,
            Some(Value::make_window(window_id.0)),
            buffer_id,
            MotionEngine::DisplayIterator,
        ) == LineWrap::Truncate
    {
        return LineStartReach::WHOLE_LINE;
    }
    let frames = eval.frame_manager();
    let Some((frame, window)) = frames
        .get(frame_id)
        .and_then(|frame| Some((frame, frame.find_window(window_id)?)))
    else {
        return LineStartReach::WHOLE_LINE;
    };
    let graphical = frame.effective_window_system().is_some();
    let columns =
        crate::emacs_core::window_cmds::window_body_width_pixels(&frames, frame_id, window)
            / FrameColumnWidth::from_char_width(frame.char_width)
                .px()
                .max(1);
    let has_fringes = graphical
        && frames
            .window_fringes(window_id)
            .is_some_and(|(left, right, ..)| left > 0 && right > 0);
    let columns = (columns - i64::from(!has_fringes)).max(1);
    LineStartReach::rows(columns as usize, graphical)
}

pub(super) fn source_line_start(
    buffer: &Buffer,
    pos: EmacsBytePos,
    reach: LineStartReach,
) -> EmacsBytePos {
    let region = buffer.accessible_emacs_byte_region();
    let raw_line_start = |position| {
        let line_start = buffer
            .prev_newline_emacs_byte(position, region.start())
            .map_or(region.start(), |newline| {
                newline.add_len(EmacsByteLen::new(1))
            });
        reach.bound(buffer, line_start, position, 0)
    };
    let mut start = raw_line_start(region.clamp(pos));
    // A source newline is not necessarily a display boundary. A replacing
    // or invisible property may consume it. Retreat to the owning span and
    // measure forward; never start a fresh interpretation in its middle.
    // Conservatively include all overlay carriers: over-measuring is safe,
    // choosing a boundary based on a lower-priority carrier is not.
    // Fixed GNU text-property DEFSYMs; this measurement runs for every
    // queried motion stop and previously re-interned both spellings.
    static DISPLAY_PROPERTY: WellKnown = WellKnown::Display;
    static INVISIBLE_PROPERTY: WellKnown = WellKnown::Invisible;
    let properties = [
        (
            Value::symbol(DISPLAY_PROPERTY),
            buffer.text_props_has_property_anywhere(Value::symbol(DISPLAY_PROPERTY)),
            buffer
                .overlays()
                .may_contain_property(Value::symbol(DISPLAY_PROPERTY)),
        ),
        (
            Value::symbol(INVISIBLE_PROPERTY),
            buffer.text_props_has_property_anywhere(Value::symbol(INVISIBLE_PROPERTY)),
            buffer
                .overlays()
                .may_contain_property(Value::symbol(INVISIBLE_PROPERTY)),
        ),
    ];
    if properties
        .iter()
        .all(|&(_, has_text, has_overlay)| !has_text && !has_overlay)
    {
        return start;
    }
    while start > region.start() {
        let newline = start.saturating_sub_len(EmacsByteLen::new(1));
        let mut owner_start = start;
        for &(property, has_text, has_overlay) in &properties {
            if has_text
                && buffer
                    .text_props_get_property_at_emacs_byte_pos(newline, property)
                    .is_some_and(|value| value.is_truthy())
            {
                owner_start = owner_start.min(
                    buffer
                        .text_props_previous_single_change_before_emacs_byte_pos(newline, property)
                        .unwrap_or(region.start()),
                );
            }
            if has_overlay {
                for overlay in buffer.overlays().iter_overlays_at_emacs_byte_pos(newline) {
                    if buffer
                        .overlays()
                        .overlay_get_named(overlay, property)
                        .is_some_and(|value| value.is_truthy())
                    {
                        owner_start = owner_start.min(
                            buffer
                                .overlays()
                                .overlay_start_emacs_byte_pos(overlay)
                                .unwrap_or(start),
                        );
                    }
                }
            }
        }
        if owner_start >= start {
            break;
        }
        start = raw_line_start(region.clamp(owner_start));
    }
    start
}

pub(super) fn backtrack(
    buffer: &Buffer,
    start: LispCharPos1,
    count: usize,
    reach: LineStartReach,
) -> LispCharPos1 {
    let begv = buffer.accessible_emacs_byte_region().start();
    let mut position = source_line_start(buffer, buffer.lisp_pos_to_emacs_byte_pos(start), reach);
    for _ in 0..count {
        if position <= begv {
            break;
        }
        position = source_line_start(
            buffer,
            position.saturating_sub_len(EmacsByteLen::new(1)),
            reach,
        );
    }
    buffer.emacs_byte_pos_to_lisp_char_pos(position)
}

/// Sanitized integer default line height in pixels for backtracking heuristics.
pub(super) fn default_line_height_px(eval: &Context, frame: FrameId) -> u64 {
    eval.frame_manager()
        .get(frame)
        .and_then(|f| f.char_height.is_finite().then_some(f.char_height))
        .map_or(16, |h| h.round().clamp(1.0, i32::MAX as f32) as u64)
}

/// The line that scroll margins and pages are counted in: the default one with
/// the `line-spacing` of `buffer`.
pub(super) fn spaced_line_height_px(eval: &Context, frame: FrameId, buffer: BufferId) -> i64 {
    let Some(frame) = eval.frame_manager().get(frame) else {
        return default_line_height_px(eval, frame) as i64;
    };
    let spacing = eval.variables().value_in_buffer(
        eval.edit.buffers.get(buffer),
        neovm_value::intern::WellKnown::LineSpacing.id(),
    );
    crate::window::default_line_pixel_height(spacing, frame)
}

/// Backtrack from `origin` by enough source lines to cover `delta_px` pixels,
/// bounding line retreat by estimated wrap columns when the window wraps lines
/// (GNU `move_it_vertically_backward`, `src/xdisp.c:11270-11281`).
pub(super) fn backtrack_for_pixel_delta(
    eval: &mut Context,
    frame: FrameId,
    window: WindowId,
    buffer: BufferId,
    origin: LispCharPos1,
    delta_px: u64,
    max_lines: usize,
) -> Option<(LispCharPos1, usize, u64)> {
    let line_h = spaced_line_height_px(eval, frame, buffer) as u64;
    let est_lines = delta_px.div_ceil(line_h).clamp(1, max_lines.max(1) as u64) as usize;
    let (start, lines_backed) =
        backtrack_estimated_rows(eval, frame, window, buffer, origin, est_lines)?;
    Some((start, lines_backed, line_h))
}

/// Backtrack from `origin` by at least one source line and until the source
/// passed is estimated to fill `rows` rows, returning `(start, lines_backed)`.
pub(super) fn backtrack_estimated_rows(
    eval: &mut Context,
    frame: FrameId,
    window: WindowId,
    buffer: BufferId,
    origin: LispCharPos1,
    rows: usize,
) -> Option<(LispCharPos1, usize)> {
    let wrap = crate::emacs_core::window_cmds::window_line_wrap(
        eval,
        Some(Value::make_window(window.0)),
        buffer,
        MotionEngine::DisplayIterator,
    );
    let wrap = (!matches!(wrap, LineWrap::Truncate))
        .then(|| WrapEstimate::capture(eval, frame, window, buffer))
        .flatten();
    let reach = line_start_reach(eval, frame, window, buffer);
    let source = eval.edit.buffers.get(buffer)?;
    let (start, lines_backed) = backtrack_with_wrap_estimate(source, origin, rows, wrap, reach);
    Some((start, lines_backed.max(1)))
}

/// Estimates how many rows the text of a wrapped line from `start` to `origin`
/// fills, with some room for rows that end early.
pub(super) fn rows_in_front(
    eval: &mut Context,
    frame: FrameId,
    window: WindowId,
    buffer: BufferId,
    start: LispCharPos1,
    origin: LispCharPos1,
) -> usize {
    const MAX_ROWS: usize = 256;
    let wrap = crate::emacs_core::window_cmds::window_line_wrap(
        eval,
        Some(Value::make_window(window.0)),
        buffer,
        MotionEngine::DisplayIterator,
    );
    if origin <= start || matches!(wrap, LineWrap::Truncate) {
        return 0;
    }
    let Some(wrap) = WrapEstimate::capture(eval, frame, window, buffer) else {
        return 0;
    };
    let Some(source) = eval.edit.buffers.get(buffer) else {
        return 0;
    };
    let start = source.lisp_pos_to_emacs_byte_pos(start);
    let origin = source.lisp_pos_to_emacs_byte_pos(origin);
    let rows = wrap.full_rows(source, start, origin, MAX_ROWS);
    rows + rows.div_ceil(8)
}

/// Estimates how many rows source text fills in a window that wraps lines.
/// This is only a starting-point heuristic; the canonical row walk below still
/// establishes the exact visual row count.
#[derive(Clone, Copy)]
struct WrapEstimate {
    columns: usize,
    invisibility_spec: Value,
}

impl WrapEstimate {
    fn capture(
        eval: &mut Context,
        frame: FrameId,
        window: WindowId,
        buffer: BufferId,
    ) -> Option<Self> {
        let columns = {
            let frames = eval.frame_manager();
            let frame = frames.get(frame)?;
            let char_w = frame.char_width.max(1.0);
            (frame.find_window(window)?.bounds().width / char_w).floor() as usize
        };
        let invisibility_spec = read_invisibility_spec(eval, Some(buffer)).ok()?;
        (columns >= 4).then_some(Self {
            columns,
            invisibility_spec,
        })
    }

    /// Whole rows filled by the source in `[start, end)`, at most `max_rows`.
    fn full_rows(
        self,
        buffer: &Buffer,
        start: EmacsBytePos,
        end: EmacsBytePos,
        max_rows: usize,
    ) -> usize {
        self.visible_len(buffer, start, end, max_rows) / self.columns
    }

    /// Rows of the source line `[start, end)`, at most `max_rows`.
    fn line_rows(
        self,
        buffer: &Buffer,
        start: EmacsBytePos,
        end: EmacsBytePos,
        max_rows: usize,
    ) -> usize {
        self.visible_len(buffer, start, end, max_rows)
            .max(1)
            .div_ceil(self.columns)
    }

    /// Length of the source in `[start, end)` that is not invisible, counted up
    /// to `max_rows` rows. A folded section belongs to the line it hangs from,
    /// so one source line can hide any amount of text without filling a row.
    fn visible_len(
        self,
        buffer: &Buffer,
        start: EmacsBytePos,
        end: EmacsBytePos,
        max_rows: usize,
    ) -> usize {
        static INVISIBLE_PROPERTY: WellKnown = WellKnown::Invisible;
        let property = Value::symbol(INVISIBLE_PROPERTY);
        let enough = max_rows.saturating_mul(self.columns);
        let len = end.get().saturating_sub(start.get());
        let has_text = buffer.text_props_has_property_anywhere(property);
        let has_overlay = buffer.overlays().may_contain_property(property);
        if len <= self.columns || (!has_text && !has_overlay) {
            return len.min(enough);
        }
        let hides = |value: Value| {
            text_prop_means_invisible(value, self.invisibility_spec) != Invisibility::Visible
        };
        let mut visible = 0usize;
        let mut position = start;
        while position < end && visible < enough {
            let hidden_until = has_text
                .then(|| {
                    buffer
                        .text_props_get_property_at_emacs_byte_pos(position, property)
                        .is_some_and(hides)
                        .then(|| {
                            buffer
                                .text_props_next_single_change_after_emacs_byte_pos_bounded(
                                    position, property, end,
                                )
                                .unwrap_or(end)
                        })
                })
                .flatten()
                .or_else(|| {
                    let overlays = has_overlay.then(|| buffer.overlays())?;
                    overlays
                        .iter_overlays_at_emacs_byte_pos(position)
                        .filter(|&overlay| {
                            overlays
                                .overlay_get_named(overlay, property)
                                .is_some_and(hides)
                        })
                        .filter_map(|overlay| overlays.overlay_end_emacs_byte_pos(overlay))
                        .max()
                });
            if let Some(next) = hidden_until.filter(|&next| next > position) {
                position = next;
                continue;
            }
            let limit = position
                .add_len(EmacsByteLen::new(enough - visible))
                .min(end);
            let mut next = limit;
            if has_text {
                next = buffer
                    .text_props_next_single_change_after_emacs_byte_pos_bounded(
                        position, property, limit,
                    )
                    .map_or(next, |change| next.min(change));
            }
            if has_overlay {
                next = buffer
                    .overlays()
                    .next_boundary_after_emacs_byte_pos(position)
                    .map_or(next, |boundary| next.min(boundary));
            }
            if next <= position {
                break;
            }
            visible += next.get() - position.get();
            position = next;
        }
        visible.min(enough)
    }
}

/// Backtrack through source lines until the estimated visual row count covers
/// `target_rows`, returning `(start, source_lines_backed)`. When `wrap` is
/// `None` (truncated lines), every source line contributes 1 visual row.
fn backtrack_with_wrap_estimate(
    buffer: &Buffer,
    start: LispCharPos1,
    target_rows: usize,
    wrap: Option<WrapEstimate>,
    reach: LineStartReach,
) -> (LispCharPos1, usize) {
    let begv = buffer.accessible_emacs_byte_region().start();
    let origin_byte = buffer.lisp_pos_to_emacs_byte_pos(start);
    let mut position = source_line_start(buffer, origin_byte, reach);
    // One row past the target, for the row that is taken off again.
    let mut estimated_rows = wrap.map_or(0, |wrap| {
        wrap.full_rows(buffer, position, origin_byte, target_rows.saturating_add(1))
            .saturating_sub(1)
    });
    let mut lines_backed = 0usize;
    while estimated_rows < target_rows && position > begv && lines_backed < target_rows {
        let prev_end = position.saturating_sub_len(EmacsByteLen::new(1));
        let prev_start = source_line_start(buffer, prev_end, reach);
        let line_rows = wrap.map_or(1, |wrap| {
            wrap.line_rows(buffer, prev_start, prev_end, target_rows)
        });
        estimated_rows = estimated_rows.saturating_add(line_rows);
        position = prev_start;
        lines_backed += 1;
    }
    (
        buffer.emacs_byte_pos_to_lisp_char_pos(position),
        lines_backed,
    )
}

fn failed(message: &str) -> Flow {
    signal(LispCondition::Error, vec![Value::string(message)])
}

/// A row query is speculative: it never installs a presentation or moves a
/// window marker. All motion consumers share its identity/freshness checks.
pub(super) fn query(
    eval: &mut Context,
    frame: FrameId,
    window: WindowId,
    buffer: BufferId,
    start: LispCharPos1,
    count: NonZeroUsize,
) -> Result<Option<WindowDisplaySnapshot>, Flow> {
    query_scope(
        eval,
        frame,
        window,
        buffer,
        WindowLayoutQueryScope::Rows { start, count },
    )
}

pub(super) fn query_rows_until(
    eval: &mut Context,
    frame: FrameId,
    window: WindowId,
    buffer: BufferId,
    start: LispCharPos1,
    count: NonZeroUsize,
    stop_after: LispCharPos1,
) -> Result<Option<WindowDisplaySnapshot>, Flow> {
    query_scope(
        eval,
        frame,
        window,
        buffer,
        WindowLayoutQueryScope::RowsUntil {
            start,
            count,
            stop_after,
        },
    )
}

pub(super) fn query_row_geometry(
    eval: &mut Context,
    frame: FrameId,
    window: WindowId,
    buffer: BufferId,
    start: LispCharPos1,
    count: NonZeroUsize,
) -> Result<Option<WindowDisplaySnapshot>, Flow> {
    query_scope(
        eval,
        frame,
        window,
        buffer,
        WindowLayoutQueryScope::RowGeometry { start, count },
    )
}

pub(super) fn query_row_geometry_until(
    eval: &mut Context,
    frame: FrameId,
    window: WindowId,
    buffer: BufferId,
    start: LispCharPos1,
    count: NonZeroUsize,
    stop_after: LispCharPos1,
) -> Result<Option<WindowDisplaySnapshot>, Flow> {
    query_scope(
        eval,
        frame,
        window,
        buffer,
        WindowLayoutQueryScope::RowGeometryUntil {
            start,
            count,
            stop_after,
        },
    )
}

pub(super) fn query_pixels_geometry(
    eval: &mut Context,
    frame: FrameId,
    window: WindowId,
    buffer: BufferId,
    start: LispCharPos1,
    height: NonZeroUsize,
) -> Result<Option<WindowDisplaySnapshot>, Flow> {
    query_scope(
        eval,
        frame,
        window,
        buffer,
        WindowLayoutQueryScope::PixelsGeometry { start, height },
    )
}

pub(super) fn query_pixels_geometry_until(
    eval: &mut Context,
    frame: FrameId,
    window: WindowId,
    buffer: BufferId,
    start: LispCharPos1,
    height: NonZeroUsize,
    stop_after: LispCharPos1,
    retain: bool,
) -> Result<Option<WindowDisplaySnapshot>, Flow> {
    query_scope(
        eval,
        frame,
        window,
        buffer,
        WindowLayoutQueryScope::PixelsGeometryUntil {
            start,
            height,
            stop_after,
            retain,
        },
    )
}

pub(super) fn query_scope(
    eval: &mut Context,
    frame: FrameId,
    window: WindowId,
    buffer: BufferId,
    scope: WindowLayoutQueryScope,
) -> Result<Option<WindowDisplaySnapshot>, Flow> {
    eval.maybe_quit()?;
    if let Some(answer) = plan_answer(eval, frame, window, buffer, scope) {
        return Ok(Some(answer));
    }
    let snapshot = match eval.query_window_layout_scope(frame, window, scope)? {
        WindowLayoutQueryOutcome::Ready(query) => query
            .into_geometry()
            .ok_or_else(|| failed("Display motion query produced no rows"))?,
        WindowLayoutQueryOutcome::Unavailable => return Ok(None),
        WindowLayoutQueryOutcome::LayoutBusy => {
            return Err(failed(
                "Window layout query reentered an active layout callback",
            ));
        }
        WindowLayoutQueryOutcome::Failed(error) => {
            return Err(failed(error.message()));
        }
    };
    if motion_window(eval, Some(window), buffer) != Some((frame, window)) {
        return Err(failed("Window changed during display motion"));
    }
    if snapshot.layout_freshness.as_ref().is_some_and(|freshness| {
        Some(freshness)
            != eval
                .window_display_snapshot_freshness(frame, window, buffer)
                .as_ref()
    }) {
        return Err(failed("Display motion query returned stale rows"));
    }
    if snapshot.layout_freshness.is_some()
        && let Some(answers) = eval
            .frame_manager_mut()
            .get_mut(frame)
            .and_then(|frame| frame.plan_answers.as_mut())
    {
        answers.push((scope, snapshot.clone()));
    }
    Ok(Some(snapshot))
}

/// The answer to `scope` from the plan being measured, when it still holds.
fn plan_answer(
    eval: &Context,
    frame: FrameId,
    window: WindowId,
    buffer: BufferId,
    scope: WindowLayoutQueryScope,
) -> Option<WindowDisplaySnapshot> {
    let frames = eval.frame_manager();
    let (_, answer) = frames
        .get(frame)?
        .plan_answers
        .as_ref()?
        .iter()
        .rev()
        .find(|(asked, answer)| *asked == scope && answer.window_id == window)?;
    (answer.layout_freshness == eval.window_display_snapshot_freshness(frame, window, buffer))
        .then(|| answer.clone())
}

pub(super) fn resolve_with_snapshot(
    eval: &mut Context,
    frame: FrameId,
    window: WindowId,
    request: MotionRequest,
) -> Result<Option<(MeasuredMotion, WindowDisplaySnapshot)>, Flow> {
    resolve_with_snapshot_min_rows(eval, frame, window, request, None)
}

pub(super) fn resolve_with_snapshot_min_rows(
    eval: &mut Context,
    frame: FrameId,
    window: WindowId,
    request: MotionRequest,
    min_rows: Option<NonZeroUsize>,
) -> Result<Option<(MeasuredMotion, WindowDisplaySnapshot)>, Flow> {
    let Some((_, initial_wrap)) = motion_parameters(eval, request) else {
        return Ok(None);
    };
    let wrap = (request.rows < 0 && !matches!(initial_wrap, LineWrap::Truncate))
        .then(|| WrapEstimate::capture(eval, frame, window, request.buffer))
        .flatten();
    let reach = line_start_reach(eval, frame, window, request.buffer);
    let Some(buffer) = eval.edit.buffers.get(request.buffer) else {
        return Ok(None);
    };
    // The rows up to `request.origin` are all that such a motion looks at,
    // unless it has to leave a replacement there.
    let mut ends_at_origin = request.rows < 0 || request.rows == 0 && min_rows.is_none();
    let needed_backward = if request.rows < 0 {
        request.rows.unsigned_abs() as usize
    } else {
        0
    };
    let (mut start, mut backtrack_lines) = if request.rows < 0 {
        backtrack_with_wrap_estimate(buffer, request.origin, needed_backward.min(64), wrap, reach)
    } else if request.rows == 0 && min_rows.is_none() {
        (backtrack(buffer, request.origin, 1, reach), 1)
    } else {
        (backtrack(buffer, request.origin, 0, reach), 0)
    };
    // For backward motion (`request.rows < 0`), `RowsUntil` stops the walk
    // immediately after the row covering `request.origin`, so a generous safety
    // cap avoids the 24 -> 48 doubling retry on moderately wrapped lines
    // without laying out a single row past `origin`.
    let initial_rows = if request.rows < 0 {
        needed_backward
            .saturating_mul(2)
            .saturating_add(2)
            .clamp(4, 128)
    } else {
        let base = request.rows.unsigned_abs().saturating_add(2).clamp(4, 64) as usize;
        min_rows
            .map_or(base, |min| base.max(min.get()))
            .saturating_add(rows_in_front(
                eval,
                frame,
                window,
                request.buffer,
                start,
                request.origin,
            ))
    };
    let mut count = NonZeroUsize::new(initial_rows).expect("nonzero initial row budget");
    let mut needs_points = request.goal_x.is_some();
    let mut progress_guard = super::MeasurementProgressGuard::new();
    let mut widened_to_begv = false;
    loop {
        let Some(snapshot) = (if ends_at_origin {
            if needs_points {
                query_rows_until(
                    eval,
                    frame,
                    window,
                    request.buffer,
                    start,
                    count,
                    request.origin,
                )?
            } else {
                query_row_geometry_until(
                    eval,
                    frame,
                    window,
                    request.buffer,
                    start,
                    count,
                    request.origin,
                )?
            }
        } else if needs_points {
            query(eval, frame, window, request.buffer, start, count)?
        } else {
            query_row_geometry(eval, frame, window, request.buffer, start, count)?
        }) else {
            return Ok(None);
        };
        let (accessible, wrap_opt) = motion_parameters_opt_wrap(eval, request)
            .ok_or_else(|| failed("Buffer changed during display motion"))?;
        let (motion, resolved_wrap) =
            vertical_motion_on_rows_with_lazy_wrap(eval, &snapshot, request, accessible, wrap_opt);
        match motion {
            RowMotion::Complete(motion) | RowMotion::AccessibleBoundary(motion) => {
                return Ok(Some((motion, snapshot)));
            }
            RowMotion::NeedsPoints | RowMotion::NeedsGoalColumnRow { .. } if !needs_points => {
                needs_points = true;
                continue;
            }
            RowMotion::NeedsPoints
            | RowMotion::NeedsGoalColumnRow { .. }
            | RowMotion::NeedsMoreRows
            | RowMotion::NeedsWrapInfo => {}
        }
        let rows = snapshot_text_rows(&snapshot);
        // The rows also end where a string in front of the origin has a
        // newline.
        let cut_in_string = rows.last().is_some_and(|row| {
            row.end_source.is_overlay_string() && row.end_buffer_pos == Some(request.origin)
        });
        if ends_at_origin && (request.rows == 0 || cut_in_string) {
            ends_at_origin = false;
            continue;
        }
        // GNU backs up through source lines and measures forward. Expand
        // geometrically only when the measured rows prove the region too short.
        if rows.is_empty() {
            tracing::debug!(
                "Display motion measurement produced no source rows for origin {:?}",
                request.origin
            );
            let motion = MeasuredMotion {
                target: request
                    .origin
                    .clamp(accessible.start_lisp(), accessible.end_lisp()),
                moved: 0,
            };
            return Ok(Some((motion, snapshot)));
        }
        let origin_idx = match snapshot_row_index_for_origin(
            &rows,
            request.origin,
            accessible.end_lisp(),
            Some(resolved_wrap),
        ) {
            OriginRowLookup::Found(idx) => Some(idx),
            OriginRowLookup::NeedsWrapInfo | OriginRowLookup::Missing => None,
        };
        let incomplete_at_end = matches!(
            snapshot.eob_overlay_motion,
            crate::window::EobOverlayMotionCoverage::Incomplete { anchor }
                if anchor == accessible.end_lisp()
        );
        let incomplete_eob_tail = request.rows > 0
            && request.goal_x.is_none()
            && incomplete_at_end
            && origin_idx.is_some();
        let stamp = super::MeasurementProgressStamp::from_rows(start, &rows);
        let last_end = stamp.last_end();
        let stopped_without_exhausting_budget =
            ends_at_origin && rows.len() < count.get() && !incomplete_eob_tail;
        let made_no_progress = progress_guard.observe(stamp) == super::MeasurementProgress::Stalled
            && !incomplete_eob_tail;

        if request.rows < 0
            && let Some(origin_idx) = origin_idx
            && start > accessible.start_lisp()
        {
            let covered_rows = origin_idx.max(1);
            let missing_rows = needed_backward.saturating_sub(origin_idx).max(1);
            let extra_lines = missing_rows
                .saturating_mul(backtrack_lines.max(1))
                .div_ceil(covered_rows)
                .clamp(1, 128);
            let reach = line_start_reach(eval, frame, window, request.buffer);
            let buffer = eval
                .edit
                .buffers
                .get(request.buffer)
                .expect("validated source buffer");
            start = backtrack(buffer, start, extra_lines, reach);
            backtrack_lines = backtrack_lines.saturating_add(extra_lines);
        } else if (last_end == Some(accessible.end_lisp()) && !incomplete_at_end)
            || stopped_without_exhausting_budget
            || made_no_progress
        {
            // More rows cannot expose an origin missing from complete source
            // coverage, or after `RowsUntil`/`RowGeometryUntil` already stopped
            // before exhausting `count`. Widen to BEGV once before degrading
            // without signalling an internal Lisp error.
            // Note: on forward queries (`request.rows >= 0`) in huge buffers,
            // widening to BEGV and geometrically doubling `count` can lay out
            // up to ~2x the buffer before settling; this path is only entered
            // on unexpected coverage gaps (e.g. a backtrack landing inside a
            // newline-spanning display replacement).
            if !widened_to_begv && start > accessible.start_lisp() {
                start = accessible.start_lisp();
                widened_to_begv = true;
                progress_guard.reset();
                continue;
            }
            debug_assert!(
                false,
                "Display motion origin {:?} is outside measured source coverage (start={:?}, rows={}, last_end={:?})",
                request.origin,
                start,
                rows.len(),
                last_end,
            );
            tracing::error!(
                "Display motion origin {:?} is outside measured source coverage (start={:?}, rows={}, last_end={:?}); degrading without signalling",
                request.origin,
                start,
                rows.len(),
                last_end,
            );
            let motion =
                degraded_motion_from_rows(&snapshot, &rows, request, accessible, resolved_wrap);
            return Ok(Some((motion, snapshot)));
        }
        // The answer to a larger query can stand in for this one. Asking for
        // fewer rows than it had gives the same rows again.
        let Some(next_count) = count
            .get()
            .max(rows.len())
            .checked_mul(2)
            .and_then(NonZeroUsize::new)
        else {
            debug_assert!(
                false,
                "Display motion measurement exceeded row address space for origin {:?}",
                request.origin
            );
            tracing::error!(
                "Display motion measurement exceeded row address space for origin {:?}; degrading without signalling",
                request.origin
            );
            let motion =
                degraded_motion_from_rows(&snapshot, &rows, request, accessible, resolved_wrap);
            return Ok(Some((motion, snapshot)));
        };
        count = next_count;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neovm_edit::buffer::{CharPos0, EmacsByteRange};

    /// GNU `get_small_narrowing_begv` (src/xdisp.c:3784-3791): the line start of
    /// a long line lies on a multiple of the reach, one to two reaches back.
    #[test]
    fn source_line_start_of_a_long_line_stays_within_reach() {
        let mut eval = crate::test_utils::unit_context();
        let buf_id = eval.edit.buffers.create_buffer("long-line-reach");
        let buf = eval.edit.buffers.get_mut(buf_id).expect("buffer");
        buf.insert(&format!("ab\u{e9}\n{}", "\u{e9}".repeat(1000)));
        let reach = LineStartReach::rows(100, true);
        let line_start = |chars: usize, reach| {
            let pos = buf.char_pos_to_emacs_byte_pos_clamped(CharPos0::new(4 + chars));
            buf.emacs_byte_pos_to_char_pos_clamped(source_line_start(buf, pos, reach))
                .get()
                - 4
        };
        for (chars, expected) in [(0, 0), (299, 0), (599, 0), (600, 300), (999, 600)] {
            assert_eq!(
                line_start(chars, reach),
                expected,
                "{chars} chars into the line"
            );
            assert_eq!(line_start(chars, LineStartReach::WHOLE_LINE), 0);
        }
    }

    #[test]
    fn a_folded_section_fills_no_rows_of_the_line_it_hangs_from() {
        let mut eval = crate::test_utils::unit_context();
        let buf_id = eval.edit.buffers.create_buffer("folded-rows");
        let buf = eval.edit.buffers.get_mut(buf_id).expect("buffer");
        let body = "\u{e9}xyz\n".repeat(1000);
        buf.insert(&format!("head{body}\nhead{body}\nlast\n"));
        let begv = EmacsBytePos::new(0);
        let section = 4 + body.len() + 1;
        let body_of = |section: usize| {
            let start = section + 4;
            EmacsByteRange::new(
                EmacsBytePos::new(start),
                EmacsBytePos::new(start + body.len()),
            )
        };
        let invisible = Value::symbol("invisible");
        buf.text_props_put_property_in_emacs_byte_range(
            body_of(0),
            invisible,
            Value::symbol("fold"),
        );
        let overlay = body_of(section);
        let overlay = Value::make_overlay(neovm_value::heap_types::OverlayDataInit {
            serial: neovm_value::heap_types::OverlaySerialSource::Preserved(
                neovm_value::heap_types::OverlaySerial::from_u64(1).unwrap(),
            ),
            plist: Value::list(vec![invisible, Value::symbol("fold")]),
            buffer: Some(buf_id),
            start: overlay.start().get(),
            end: overlay.end().get(),
            front_advance: false,
            rear_advance: false,
        });
        buf.overlays_mut().insert_overlay(overlay);

        let folded = WrapEstimate {
            columns: 10,
            invisibility_spec: Value::T,
        };
        let unfolded = WrapEstimate {
            invisibility_spec: Value::NIL,
            ..folded
        };
        for line in [begv, EmacsBytePos::new(section)] {
            let end = EmacsBytePos::new(line.get() + section - 1);
            assert_eq!(folded.line_rows(buf, line, end, 5000), 1);
            assert_eq!(
                unfolded.line_rows(buf, line, end, 5000),
                (section - 1).div_ceil(10)
            );
            assert_eq!(unfolded.line_rows(buf, line, end, 7), 7);
        }

        let last = buf.emacs_byte_pos_to_lisp_char_pos(EmacsBytePos::new(2 * section));
        let reach = LineStartReach::WHOLE_LINE;
        assert_eq!(
            backtrack_with_wrap_estimate(buf, last, 2, Some(folded), reach),
            (LispCharPos1::ONE, 2)
        );
    }

    /// Equivalence parity pin for `source_line_start`'s presence-gated branches
    /// (all-absent fast return, overlay-only, and text-only). Passes on the
    /// parent commit too, pinning behavioral equivalence across the RC4c gate.
    #[test]
    fn source_line_start_skips_unrelated_overlays_and_retreats_for_display_and_invisible_914() {
        let mut eval = crate::test_utils::unit_context();
        let buf_id = eval.edit.buffers.create_buffer("src-line-start-914");
        let buf = eval.edit.buffers.get_mut(buf_id).expect("buffer");
        buf.insert("line0\nline1\nline2\n");
        // Face-only overlay covering the newline between line1 and line2 must
        // not cause retreat past line2's start (byte 12).
        let face_ov = Value::make_overlay(neovm_value::heap_types::OverlayDataInit {
            serial: neovm_value::heap_types::OverlaySerialSource::Preserved(
                neovm_value::heap_types::OverlaySerial::from_u64(1).unwrap(),
            ),
            plist: Value::list(vec![Value::symbol("face"), Value::symbol("bold")]),
            buffer: Some(buf_id),
            start: 6,
            end: 14,
            front_advance: false,
            rear_advance: false,
        });
        buf.overlays_mut().insert_overlay(face_ov);
        assert_eq!(
            source_line_start(buf, EmacsBytePos::new(14), LineStartReach::WHOLE_LINE),
            EmacsBytePos::new(12)
        );

        // Overlay carrying `invisible` across byte 11 (line1's newline) retreats to line1's start (byte 6).
        let inv_ov = Value::make_overlay(neovm_value::heap_types::OverlayDataInit {
            serial: neovm_value::heap_types::OverlaySerialSource::Preserved(
                neovm_value::heap_types::OverlaySerial::from_u64(2).unwrap(),
            ),
            plist: Value::list(vec![Value::symbol("invisible"), Value::T]),
            buffer: Some(buf_id),
            start: 8,
            end: 14,
            front_advance: false,
            rear_advance: false,
        });
        buf.overlays_mut().insert_overlay(inv_ov);
        assert_eq!(
            source_line_start(buf, EmacsBytePos::new(14), LineStartReach::WHOLE_LINE),
            EmacsBytePos::new(6)
        );

        // Text property `display` across byte 5 (line0's newline) retreats all the way to byte 0.
        buf.text_props_put_property_in_emacs_byte_range(
            EmacsByteRange::new(EmacsBytePos::new(3), EmacsBytePos::new(8)),
            Value::symbol("display"),
            Value::string("X"),
        );
        assert_eq!(
            source_line_start(buf, EmacsBytePos::new(14), LineStartReach::WHOLE_LINE),
            EmacsBytePos::new(0)
        );
    }
}
