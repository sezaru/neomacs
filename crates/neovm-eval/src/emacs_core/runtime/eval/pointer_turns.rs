//! What the pointer does besides clicking: entering a window, and scrolling
//! by less than a line.

use super::Context;
use super::data::mouse_clicks::WheelDirection;
use neomacs_display_protocol::frame_time::EventTime;
use neovm_edit::emacs_core::display_metrics::WindowId;
use neovm_value::display_vocab::FrameId;
use neovm_value::value::{Value, list_to_vec};

/// What the steps of a touchpad add up to.
#[derive(Clone, Copy, Debug)]
pub(super) struct WheelTurn {
    pub(super) direction: WheelDirection,
    pub(super) delta: (f32, f32),
    pub(super) lines: i64,
}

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

    /// With `mwheel-coalesce-scroll-events`, Lisp hears of whole lines only.
    /// `None` while there is nothing to report.
    pub(super) fn add_up_wheel_turn(
        &mut self,
        delta: (f32, f32),
        lines: u32,
        frame_id: u64,
    ) -> Option<WheelTurn> {
        let coalesce = self
            .eval_symbol("mwheel-coalesce-scroll-events")
            .is_ok_and(|value| value.is_truthy());
        let line = self.scroll_distance_of_a_line(frame_id);
        let scrolled = &mut self.command_loop.keyboard.kboard.mouse.scrolled;
        if !coalesce {
            *scrolled = (0.0, 0.0);
            return Some(WheelTurn {
                direction: WheelDirection::of_delta(delta.0, delta.1),
                delta,
                lines: i64::from(lines),
            });
        }
        scrolled.0 += delta.0;
        scrolled.1 += delta.1;
        let delta = *scrolled;
        let vertical = scrolled.1.abs() >= line;
        let along = if vertical {
            &mut scrolled.1
        } else if scrolled.0.abs() >= line {
            &mut scrolled.0
        } else {
            return None;
        };
        let lines = (*along / line).trunc();
        *along -= lines * line;
        Some(WheelTurn {
            direction: match (vertical, lines > 0.0) {
                (true, true) => WheelDirection::Up,
                (true, false) => WheelDirection::Down,
                (false, true) => WheelDirection::Left,
                (false, false) => WheelDirection::Right,
            },
            delta,
            lines: lines.abs() as i64,
        })
    }

    /// GTK takes a scroll distance of 1.0 for a line, which the events report
    /// as 100; NS takes the height of a line.
    fn scroll_distance_of_a_line(&self, frame_id: u64) -> f32 {
        if cfg!(target_os = "macos") {
            self.frames
                .get(FrameId(frame_id))
                .map_or(16.0, |frame| frame.char_height)
                .max(1.0)
        } else {
            100.0
        }
    }
}
