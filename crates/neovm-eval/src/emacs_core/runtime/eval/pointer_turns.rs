//! What the pointer does besides clicking: entering a window.

use super::Context;
use neomacs_display_protocol::frame_time::EventTime;
use neovm_edit::emacs_core::display_metrics::WindowId;
use neovm_value::value::{Value, list_to_vec};

impl Context {
    /// The `select-window` event that `mouse-autoselect-window` asks for when
    /// the pointer enters another window.
    pub(super) fn window_entered_event(
        &mut self,
        (x, y): (f32, f32),
        frame_id: u64,
        time: EventTime,
    ) -> Option<Value> {
        let is_set = |name| self.eval_symbol(name).is_ok_and(|value| value.is_truthy());
        if !is_set("mouse-autoselect-window") {
            return None;
        }
        let selected = self.frames.selected_frame()?;
        let selected_window = selected.selected_window;
        if selected.minibuffer_window == Some(selected_window)
            || (selected.id.0 != frame_id && frame_id != 0 && !is_set("focus-follows-mouse"))
        {
            return None;
        }
        let window = list_to_vec(&Self::make_mouse_position(x, y, frame_id, time, self))?
            .first()?
            .as_window_id()
            .map(WindowId);
        let mouse = &mut self.command_loop.keyboard.kboard.mouse;
        let entered = std::mem::replace(&mut mouse.window, window) != window;
        let window = window.filter(|window| entered && *window != selected_window)?;
        self.make_lispy_select_window_event(window)
    }
}
