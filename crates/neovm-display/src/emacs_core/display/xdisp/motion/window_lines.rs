//! How many screen lines a window has room for.

use super::*;
use std::num::NonZeroUsize;

/// GNU `displayed_window_lines` (src/window.c): the whole lines from START, and
/// what empty lines of the default height add below the end of the buffer.
/// `None` when no graphical row producer exists.
pub(crate) fn displayed(
    eval: &mut Context,
    frame: FrameId,
    window: WindowId,
    buffer: BufferId,
    start: LispCharPos1,
) -> Result<Option<i64>, Flow> {
    if eval.noninteractive()
        || eval
            .frame_manager()
            .get(frame)
            .is_none_or(|frame| frame.initial || frame.effective_window_system().is_none())
    {
        return Ok(None);
    }
    let target = paging::MeasurementTarget::Fixed {
        frame,
        window,
        buffer,
    };
    paging::measure_stable_plan(eval, target, |eval| {
        let height = crate::emacs_core::window_cmds::builtin_window_body_height(
            eval,
            &[Value::make_window(window.0), Value::T],
        )?
        .as_fixnum()
        .unwrap_or(0);
        let Some(budget) = usize::try_from(height).ok().and_then(NonZeroUsize::new) else {
            return Ok(None);
        };
        let Some(snapshot) =
            measurement::query_pixels_geometry(eval, frame, window, buffer, start, budget)?
        else {
            return Ok(None);
        };
        let Some(end) = eval
            .edit
            .buffers
            .get(buffer)
            .map(|buffer| buffer.accessible_char_region().end_lisp())
        else {
            return Ok(None);
        };
        let rows = snapshot_text_rows(&snapshot);
        let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
            return Ok(None);
        };
        let bottom = |row: &DisplayRowSnapshot| row.y + row.height - first.y;
        let whole = rows.iter().filter(|row| bottom(row) <= height).count() as i64;
        let empty = height - bottom(last);
        Ok(Some(if empty > 0 && last.reaches_accessible_end(end) {
            let line_height = measurement::default_line_height_px(eval, frame) as i64;
            whole - 1 + (empty + line_height - 1) / line_height
        } else {
            whole
        }))
    })
}
