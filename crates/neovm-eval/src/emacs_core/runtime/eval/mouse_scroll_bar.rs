//! Scroll bars under the pointer. They behave like those of GTK: a click beside
//! the thumb brings it there, the thumb can be dragged, and the middle button or
//! Shift scrolls by a page.

use super::Context;
use super::data::mouse_clicks::{ButtonGesture, ClickCount, event_timestamp};
use super::data::posn_object_extent::window_part_of_region;
use super::data::window_state::WindowPart;
use super::keyboard::{Modifiers, PresentedCoordMatch, PresentedHitLookup};
use neomacs_display_protocol::FrameRect;
use neomacs_display_protocol::frame_time::EventTime;
use neovm_edit::emacs_core::display_metrics::WindowId;
use neovm_value::keyboard_pure::MouseButton;
use neovm_value::value::Value;

/// The part of a buffer that a window shows, and the thumb that stands for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VerticalScrollBarMetrics {
    pub position: i64,
    pub portion: i64,
    pub whole: i64,
    pub thumb_start: f32,
    pub thumb_size: f32,
}

impl VerticalScrollBarMetrics {
    /// Mirrors GNU `set_vertical_scroll_bar` (xdisp.c): whole = ZV - BEGV,
    /// start = window_start - BEGV, end = Z - window_end_pos - BEGV.
    pub fn new(
        window_start: i64,
        window_end: i64,
        buffer_begv: i64,
        buffer_size: i64,
        track_height: f32,
    ) -> Self {
        let whole = (buffer_size - buffer_begv).max(1);
        let position = (window_start - 1 - buffer_begv).max(0);
        let end = if window_end > 0 {
            (window_end - 1 - buffer_begv).max(position)
        } else {
            position
        };
        let portion = (end - position).max(1);
        let effective_whole = whole.max(portion);

        let thumb_start = (position as f32 / effective_whole as f32) * track_height;
        let thumb_size = (portion as f32 / effective_whole as f32) * track_height;
        let min_thumb = 20.0f32.min(track_height * 0.2);
        let thumb_size = thumb_size.max(min_thumb).min(track_height);
        let thumb_start = thumb_start
            .max(0.0)
            .min((track_height - thumb_size).max(0.0));

        Self {
            position,
            portion,
            whole: effective_whole,
            thumb_start,
            thumb_size,
        }
    }
}

/// The range of the positions that the events report, as with GTK.
const RANGE: i64 = 10_000_000;

/// A scroll bar that a button holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScrollBarGrab {
    button: MouseButton,
    window: WindowId,
    /// Where the thumb's upper edge is when the thumb is at the top, and how far
    /// it can go down.
    top: f32,
    travel: f32,
    /// From the thumb's upper edge to the pointer. `None`: the thumb is not held.
    held_at: Option<f32>,
    whole: i64,
    last: i64,
    /// The window was scrolled, so the release has to tell the end of it.
    scrolled: bool,
}

impl ScrollBarGrab {
    /// The position that the thumb has when the pointer is at `y`.
    fn position(&self, y: f32) -> Option<i64> {
        let along = if self.travel > 0.0 {
            ((y - self.held_at? - self.top) / self.travel).clamp(0.0, 1.0)
        } else {
            0.0
        };
        Some((f64::from(along) * self.whole as f64) as i64)
    }
}

/// Whether a press was meant for a scroll bar.
pub(super) enum ScrollBarPress {
    Elsewhere,
    Taken(Option<Value>),
}

impl Context {
    pub(super) fn scroll_bar_is_held(&self) -> bool {
        self.scroll_bar_grab().is_some()
    }

    fn scroll_bar_grab(&self) -> Option<&ScrollBarGrab> {
        self.command_loop.keyboard.kboard.mouse.scroll_bar.as_ref()
    }

    pub(super) fn press_scroll_bar(
        &mut self,
        button: MouseButton,
        modifiers: &Modifiers,
        at: (f32, f32),
        frame_id: u64,
        time: EventTime,
    ) -> ScrollBarPress {
        if !matches!(
            button,
            MouseButton::Left | MouseButton::Middle | MouseButton::Right
        ) {
            return ScrollBarPress::Elsewhere;
        }
        if self.scroll_bar_is_held() {
            return ScrollBarPress::Taken(None);
        }
        let Some((window, bounds, metrics)) = self.vertical_scroll_bar_at(at, frame_id) else {
            return ScrollBarPress::Elsewhere;
        };
        let from_thumb = at.1 - bounds.y() - metrics.thumb_start;
        let on_thumb = (0.0..metrics.thumb_size).contains(&from_thumb);
        let page = button == MouseButton::Middle || modifiers.shift;
        let shown = (metrics.portion as f64 / metrics.whole as f64 * RANGE as f64) as i64;
        let mut grab = ScrollBarGrab {
            button,
            window,
            top: bounds.y(),
            travel: bounds.height() - metrics.thumb_size,
            held_at: match button {
                MouseButton::Right => None,
                _ if on_thumb => Some(from_thumb),
                _ if page => None,
                _ => Some(metrics.thumb_size / 2.0),
            },
            whole: RANGE - shown.clamp(1, RANGE),
            last: 0,
            scrolled: false,
        };
        let mut event = None;
        if on_thumb || button == MouseButton::Right {
            grab.last = grab.position(at.1).unwrap_or(0);
        } else {
            let (part, position, whole) = match grab.position(at.1) {
                Some(position) => ("handle", position, grab.whole),
                None if from_thumb < 0.0 => ("above-handle", 0, 0),
                None => ("below-handle", 0, 0),
            };
            grab.last = position;
            grab.scrolled = true;
            event = Some((part, position, whole));
        }
        self.command_loop.keyboard.kboard.mouse.scroll_bar = Some(grab);
        ScrollBarPress::Taken(event.map(|(part, position, whole)| {
            self.scroll_bar_event(window, (position, whole), part, time)
        }))
    }

    /// The pointer moved while a scroll bar is held. `None`: nothing to scroll.
    pub(super) fn drag_scroll_bar(&mut self, y: f32, time: EventTime) -> Option<Value> {
        let grab = self
            .command_loop
            .keyboard
            .kboard
            .mouse
            .scroll_bar
            .as_mut()?;
        let position = grab.position(y)?;
        if position == grab.last {
            return None;
        }
        grab.last = position;
        grab.scrolled = true;
        let (window, whole) = (grab.window, grab.whole);
        self.frames
            .find_window_frame_id(window)
            .is_some()
            .then(|| self.scroll_bar_event(window, (position, whole), "handle", time))
    }

    /// Let go of the scroll bar that `button` holds.
    pub(super) fn release_scroll_bar(
        &mut self,
        button: MouseButton,
        time: EventTime,
    ) -> ScrollBarPress {
        let held = &mut self.command_loop.keyboard.kboard.mouse.scroll_bar;
        let Some(grab) = held.take_if(|grab| grab.button == button) else {
            return ScrollBarPress::Elsewhere;
        };
        let live = self.frames.find_window_frame_id(grab.window).is_some();
        ScrollBarPress::Taken(
            (grab.scrolled && live)
                .then(|| self.scroll_bar_event(grab.window, (0, 0), "end-scroll", time)),
        )
    }

    fn vertical_scroll_bar_at(
        &self,
        (x, y): (f32, f32),
        frame_id: u64,
    ) -> Option<(WindowId, FrameRect, VerticalScrollBarMetrics)> {
        let frame = self.frames.get(self.event_frame_id(frame_id)?)?;
        let coordinates = PresentedCoordMatch::ExactF32(x, y);
        let PresentedHitLookup::LiveWindow { hit, window_id, .. } =
            Self::lookup_presented_hit(frame, coordinates, self)
        else {
            return None;
        };
        if window_part_of_region(hit.region().kind()) != Some(WindowPart::VerticalScrollBar) {
            return None;
        }
        let bounds = hit.region().bounds();
        let window = frame.find_window(window_id)?;
        let buffer = self.edit.buffers.get(window.buffer_id()?)?;
        let end = buffer.total_char_end_pos().to_lisp();
        let metrics = VerticalScrollBarMetrics::new(
            window.window_start()?.as_i64(),
            window.window_end_charpos(end)?.as_i64(),
            buffer.point_min_char_pos().get() as i64,
            buffer.point_max_char_pos().get() as i64,
            bounds.height(),
        );
        Some((window_id, bounds, metrics))
    }

    /// Emacs takes every event of a scroll bar for a click with `mouse-1`.
    fn scroll_bar_event(
        &mut self,
        window: WindowId,
        (position, whole): (i64, i64),
        part: &'static str,
        time: EventTime,
    ) -> Value {
        let position = Value::list(vec![
            Value::make_window(window.0),
            Value::symbol("vertical-scroll-bar"),
            Value::cons(Value::fixnum(position), Value::fixnum(whole)),
            event_timestamp(time),
            Value::symbol(part),
        ]);
        self.make_mouse_event(
            MouseButton::Left,
            &Modifiers::none(),
            ButtonGesture::Click(position),
            ClickCount::SINGLE,
        )
    }
}
