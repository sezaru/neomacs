//! Lisp events for buttons and wheels: click counts, and clicks told from
//! drags.

use super::Context;
use super::data::command_loop::{ClickSource, LastMouseClick, MouseEventPayload, MousePressState};
use super::keyboard::{Modifiers, mouse_button_slot};
use super::mouse_posn::replace_parts;
use neovm_edit::emacs_core::display_metrics::WindowId;
use neovm_value::display_vocab::FrameId;
use neovm_value::keyboard_pure::MouseButton;
use neovm_value::value::{Value, eq_value, list_to_vec};
use std::time::{Duration, Instant};

/// Where a button or a wheel was used.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PointerPlace {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) frame_id: u64,
}

/// How far a wheel or a finger went, in lines or in pixels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WheelTurn {
    pub(crate) delta_x: f32,
    pub(crate) delta_y: f32,
    pub(crate) lines: i64,
    pub(crate) in_pixels: bool,
}

impl WheelTurn {
    /// `None` for a turn that goes nowhere.
    fn direction(self) -> Option<&'static str> {
        let (dx, dy) = (self.delta_x, self.delta_y);
        if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) {
            return None;
        }
        Some(if dx.abs() > dy.abs() {
            if dx > 0.0 {
                "wheel-left"
            } else {
                "wheel-right"
            }
        } else if dy > 0.0 {
            "wheel-up"
        } else {
            "wheel-down"
        })
    }
}

/// `base` with the modifier that the click count gives it.
fn multiple(count: u32, base: &str) -> String {
    match count {
        0 | 1 => base.to_string(),
        2 => format!("double-{base}"),
        _ => format!("triple-{base}"),
    }
}

fn within(a: (f32, f32), b: (f32, f32), test: impl Fn(i64) -> bool) -> bool {
    test((a.0.floor() - b.0.floor()) as i64) && test((a.1.floor() - b.1.floor()) as i64)
}

impl Context {
    /// `double-click-fuzz`: how far the pointer may move between the clicks of
    /// a double click, and between a press and a release that make a click.
    fn double_click_fuzz(&self) -> i64 {
        self.eval_symbol("double-click-fuzz")
            .ok()
            .and_then(|value| value.as_fixnum())
            .unwrap_or(3)
    }

    /// `position` with the milliseconds at which the event happened. Only the
    /// differences mean something.
    pub(super) fn at_the_time_of_the_event(&self, position: Value) -> Value {
        let history = &self.command_loop.keyboard.kboard.pointer_history;
        let Some(first) = history.first else {
            return position;
        };
        let at = history.at.unwrap_or_else(Instant::now);
        let milliseconds = at.saturating_duration_since(first).as_millis() as i64;
        replace_parts(position, [(3, Value::fixnum(milliseconds + 1))])
    }

    /// Count this press or wheel turn with the ones before it.
    fn count_click(&mut self, source: ClickSource, at: PointerPlace) -> u32 {
        let now = self
            .command_loop
            .keyboard
            .kboard
            .pointer_history
            .at
            .unwrap_or_else(Instant::now);
        let limit = self
            .eval_symbol("double-click-time")
            .unwrap_or(Value::fixnum(500));
        let in_time = |since: Duration| {
            limit.is_t()
                || limit
                    .as_fixnum()
                    .is_some_and(|limit| (since.as_millis() as i128) < i128::from(limit))
        };
        let on_terminal = self
            .frames
            .get(FrameId(at.frame_id))
            .is_some_and(|frame| frame.effective_window_system().is_none());
        let fuzz = self.double_click_fuzz() / if on_terminal { 8 } else { 1 };
        let last = &mut self.command_loop.keyboard.kboard.pointer_history.last_click;
        let click_count = match *last {
            Some(prev)
                if prev.source == source
                    && prev.frame_id == at.frame_id
                    && within((prev.x, prev.y), (at.x, at.y), |by| by.abs() <= fuzz)
                    && in_time(now.saturating_duration_since(prev.timestamp)) =>
            {
                prev.click_count.saturating_add(1)
            }
            _ => 1,
        };
        *last = Some(LastMouseClick {
            source,
            x: at.x,
            y: at.y,
            frame_id: at.frame_id,
            timestamp: now,
            click_count,
        });
        click_count
    }

    pub(super) fn mouse_press_event(
        &mut self,
        button: MouseButton,
        modifiers: &Modifiers,
        at: PointerPlace,
    ) -> Value {
        let position = Self::make_mouse_position(at.x, at.y, at.frame_id, self);
        self.mouse_press_event_at(button, modifiers, at, position)
    }

    pub(super) fn mouse_press_event_at(
        &mut self,
        button: MouseButton,
        modifiers: &Modifiers,
        at: PointerPlace,
        position: Value,
    ) -> Value {
        let click_count = self.count_click(ClickSource::Button(button), at);
        self.command_loop.keyboard.kboard.button_down[mouse_button_slot(button)] =
            Some(MousePressState {
                x: at.x,
                y: at.y,
                frame_id: at.frame_id,
                click_count,
                position,
                strayed: false,
            });
        let payload = if click_count >= 2 {
            MouseEventPayload::WithClickCount {
                position,
                count: click_count,
            }
        } else {
            MouseEventPayload::Position(position)
        };
        let prefix = multiple(click_count, "down-mouse");
        Self::make_mouse_event(self, &button, modifiers, &prefix, payload)
    }

    pub(super) fn button_is_down(&self, button: MouseButton) -> bool {
        self.command_loop.keyboard.kboard.button_down[mouse_button_slot(button)].is_some()
    }

    /// The pointer moved while a button may be down.
    pub(super) fn note_pointer_moved(&mut self, at: PointerPlace) {
        let fuzz = self.double_click_fuzz();
        for press in self
            .command_loop
            .keyboard
            .kboard
            .button_down
            .iter_mut()
            .flatten()
        {
            press.strayed |= press.frame_id != at.frame_id
                || !within((press.x, press.y), (at.x, at.y), |by| by.abs() < fuzz);
        }
    }

    /// `None` when the button was not pressed before, as after a press that a
    /// menu took.
    pub(super) fn mouse_release_event(
        &mut self,
        button: MouseButton,
        modifiers: &Modifiers,
        at: PointerPlace,
    ) -> Option<Value> {
        if !self.button_is_down(button) {
            return None;
        }
        let position = Self::make_mouse_position(at.x, at.y, at.frame_id, self);
        self.mouse_release_event_at(button, modifiers, at, position)
    }

    pub(super) fn mouse_release_event_at(
        &mut self,
        button: MouseButton,
        modifiers: &Modifiers,
        at: PointerPlace,
        mut position: Value,
    ) -> Option<Value> {
        let press =
            self.command_loop.keyboard.kboard.button_down[mouse_button_slot(button)].take()?;
        let fuzz = self.double_click_fuzz();
        let start = list_to_vec(&press.position).unwrap_or_default();
        let end = list_to_vec(&position).unwrap_or_default();
        let same = |index: usize| match (start.get(index), end.get(index)) {
            (Some(a), Some(b)) => eq_value(a, b),
            (None, None) => true,
            _ => false,
        };
        let same_window = same(0);
        // A pointer that came back to where the button went down has dragged
        // when the text scrolled under it on the way.
        let scrolled = press.strayed && same_window && !same(1);
        let drag = press.frame_id != at.frame_id
            || scrolled
            || !within((press.x, press.y), (at.x, at.y), |by| by.abs() < fuzz);

        let last = &mut self.command_loop.keyboard.kboard.pointer_history.last_click;
        if drag {
            *last = None;
        } else if let Some(last) = last {
            last.source = ClickSource::Button(button);
            last.x = at.x;
            last.y = at.y;
        }

        let payload = if drag {
            MouseEventPayload::Drag {
                start: press.position,
                end: position,
            }
        } else {
            // Another window under a pointer that did not move means that the
            // windows changed in between: the click belongs to the old one.
            if !same_window
                && start
                    .get(1)
                    .is_some_and(|point| point.as_fixnum().is_some())
                && start
                    .first()
                    .and_then(|window| window.as_window_id())
                    .is_some_and(|window| {
                        self.frames
                            .get(FrameId(press.frame_id))
                            .is_some_and(|frame| frame.find_window(WindowId(window)).is_some())
                    })
            {
                position = press.position;
            }
            if press.click_count >= 2 {
                MouseEventPayload::WithClickCount {
                    position,
                    count: press.click_count,
                }
            } else {
                MouseEventPayload::Position(position)
            }
        };
        let base = if drag { "drag-mouse" } else { "mouse" };
        let prefix = multiple(press.click_count, base);
        Some(Self::make_mouse_event(
            self, &button, modifiers, &prefix, payload,
        ))
    }

    /// The `select-window` event that `mouse-autoselect-window` asks for when
    /// the pointer enters another window.
    pub(super) fn window_entered_event(&mut self, at: PointerPlace) -> Option<Value> {
        let is_set = |name| self.eval_symbol(name).is_ok_and(|value| value.is_truthy());
        if !is_set("mouse-autoselect-window") {
            return None;
        }
        let selected = self.frames.selected_frame()?;
        let selected_window = selected.selected_window;
        if selected.minibuffer_window == Some(selected_window)
            || (selected.id.0 != at.frame_id && at.frame_id != 0 && !is_set("focus-follows-mouse"))
        {
            return None;
        }
        let window = list_to_vec(&Self::make_mouse_position(at.x, at.y, at.frame_id, self))?
            .first()?
            .as_window_id()
            .map(WindowId);
        let history = &mut self.command_loop.keyboard.kboard.pointer_history;
        let entered = std::mem::replace(&mut history.window, window) != window;
        let window = window.filter(|window| entered && *window != selected_window)?;
        self.make_lispy_select_window_event(window)
    }

    /// What a wheel or a finger adds up to, and where it goes: with
    /// `mwheel-coalesce-scroll-events`, whole lines only. `None` while there is
    /// nothing to report.
    pub(super) fn wheel_turn(
        &mut self,
        mut turn: WheelTurn,
        frame_id: u64,
    ) -> Option<(WheelTurn, &'static str)> {
        let direction = turn.direction()?;
        let coalesce = turn.in_pixels
            && self
                .eval_symbol("mwheel-coalesce-scroll-events")
                .is_ok_and(|value| value.is_truthy());
        let line = self.scroll_distance_of_a_line(frame_id);
        let scrolled = &mut self.command_loop.keyboard.kboard.pointer_history.scrolled;
        if !coalesce {
            *scrolled = (0.0, 0.0);
            return Some((turn, direction));
        }
        scrolled.0 += turn.delta_x;
        scrolled.1 += turn.delta_y;
        (turn.delta_x, turn.delta_y) = *scrolled;
        let along = if scrolled.1.abs() >= line {
            &mut scrolled.1
        } else if scrolled.0.abs() >= line {
            &mut scrolled.0
        } else {
            return None;
        };
        let lines = (*along / line).trunc();
        *along -= lines * line;
        turn.lines = lines.abs() as i64;
        let direction = match (turn.delta_y.abs() >= line, lines > 0.0) {
            (true, true) => "wheel-up",
            (true, false) => "wheel-down",
            (false, true) => "wheel-left",
            (false, false) => "wheel-right",
        };
        Some((turn, direction))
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

    pub(super) fn wheel_event(
        &mut self,
        (turn, direction): (WheelTurn, &'static str),
        modifiers: &Modifiers,
        at: PointerPlace,
    ) -> Value {
        let position = Self::make_mouse_position(at.x, at.y, at.frame_id, self);
        let count = self.count_click(ClickSource::Wheel(direction), at);
        let mut head = String::new();
        Self::append_modifier_prefix(modifiers, &mut head);
        head.push_str(&multiple(count, direction));
        let head = self.mouse_click_head(direction, &head);
        let mut event = vec![
            head,
            position,
            Value::fixnum(i64::from(count)),
            Value::fixnum(turn.lines),
        ];
        if turn.in_pixels {
            event.push(Value::cons(
                Value::make_float(f64::from(turn.delta_x)),
                Value::make_float(f64::from(turn.delta_y)),
            ));
        }
        Value::list(event)
    }
}
