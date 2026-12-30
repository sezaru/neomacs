//! How many screen lines a window has room for.

use super::*;
use crate::window::Window;
use std::num::NonZeroUsize;

/// GNU `displayed_window_lines` (src/window.c): the lines above the one that
/// starts a window height below START, and as many lines of the default height
/// as the space below that line has room for. `None` when no graphical row
/// producer exists.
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
        let budget = usize::try_from(height + 1).ok().and_then(NonZeroUsize::new);
        let Some(budget) = budget.filter(|_| height > 0) else {
            return Ok(None);
        };
        let Some(snapshot) =
            measurement::query_pixels_geometry(eval, frame, window, buffer, start, budget)?
        else {
            return Ok(None);
        };
        let hidden_top = eval
            .frame_manager()
            .get(frame)
            .and_then(|frame| match frame.find_window(window) {
                Some(Window::Leaf { vscroll, .. }) => Some(-i64::from(*vscroll)),
                _ => None,
            })
            .unwrap_or(0);
        let rows = snapshot_text_rows(&snapshot);
        let Some(first) = rows.first() else {
            return Ok(None);
        };
        let Some(index) = rows.iter().rposition(|row| row.y - first.y <= height) else {
            return Ok(None);
        };
        let row = rows.at(index);
        let empty = height - (row.y + row.height - first.y - hidden_top);
        let line_height = measurement::default_line_height_px(eval, frame) as i64;
        Ok(Some(
            index as i64
                + if empty > 0 {
                    (empty + line_height - 1) / line_height
                } else {
                    i64::from(empty == 0)
                },
        ))
    })
}
