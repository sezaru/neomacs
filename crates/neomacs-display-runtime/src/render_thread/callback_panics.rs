//! A panic in a callback of the event loop.
//!
//! The evaluator with the unsaved text runs on another thread and needs this
//! one. What the callback was doing is lost, and the GPU state it may have left
//! half done is built again. Only a loop that keeps panicking ends, in the
//! orderly way that lets the evaluator save.

use super::RenderApp;
use super::frame_sched::SubmissionResult;
use neomacs_display_protocol::frame_time::{EventTime, observe_platform_now};
use std::any::Any;
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

const PERIOD: Duration = Duration::from_secs(10);

/// The callback panics within one period that the event loop outlives.
const LIMIT: usize = 8;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum AfterCallbackPanic {
    RebuildGpu,
    Continue,
    GiveUp,
}

#[derive(Default)]
pub(super) struct CallbackPanics {
    recent: VecDeque<EventTime>,
    gpu_rebuilt: Option<EventTime>,
}

impl CallbackPanics {
    /// Drawing the same frame again would mostly panic again, so that does not
    /// rebuild the GPU state each time, and it never ends the loop: the window
    /// keeps what it shows until the evaluator sends something else.
    pub(super) fn in_drawing(&mut self, now: EventTime) -> AfterCallbackPanic {
        if self
            .gpu_rebuilt
            .is_some_and(|at| now.saturating_since(at) < PERIOD)
        {
            return AfterCallbackPanic::Continue;
        }
        self.gpu_rebuilt = Some(now);
        AfterCallbackPanic::RebuildGpu
    }

    pub(super) fn in_callback(&mut self, now: EventTime) -> AfterCallbackPanic {
        while self
            .recent
            .front()
            .is_some_and(|at| now.saturating_since(*at) >= PERIOD)
        {
            self.recent.pop_front();
        }
        if self.recent.len() == LIMIT {
            return AfterCallbackPanic::GiveUp;
        }
        self.recent.push_back(now);
        self.in_drawing(now)
    }
}

/// What a panic said, for an error message.
pub(super) fn panic_message(payload: &(dyn Any + Send)) -> String {
    let said = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied());
    said.unwrap_or("panic without a message").to_owned()
}

impl RenderApp {
    /// Run a callback of the event loop. The error is for a loop that cannot
    /// go on.
    pub(super) fn run_callback(&mut self, callback: impl FnOnce(&mut Self)) -> Result<(), String> {
        let Err(payload) = catch_unwind(AssertUnwindSafe(|| callback(&mut *self))) else {
            return Ok(());
        };
        let message = panic_message(&*payload);
        if self.gpu.is_none() {
            return Err(message);
        }
        let after = self.callback_panics.in_callback(observe_platform_now());
        tracing::error!(%message, ?after, "panic in an event loop callback");
        match after {
            AfterCallbackPanic::GiveUp => return Err(message),
            AfterCallbackPanic::RebuildGpu => self.device_lost.mark_lost_now(),
            AfterCallbackPanic::Continue => {}
        }
        Ok(())
    }

    /// Draw a frame. One that cannot be drawn is left out.
    pub(super) fn draw_or_leave_out(
        &mut self,
        draw: impl FnOnce(&mut Self) -> SubmissionResult,
    ) -> SubmissionResult {
        let payload = match catch_unwind(AssertUnwindSafe(|| draw(&mut *self))) {
            Ok(result) => return result,
            Err(payload) => payload,
        };
        let message = panic_message(&*payload);
        let after = self.callback_panics.in_drawing(observe_platform_now());
        tracing::error!(%message, ?after, "panic while drawing a frame");
        if after == AfterCallbackPanic::RebuildGpu {
            self.device_lost.mark_lost_now();
        }
        SubmissionResult::AwaitingContent
    }
}

#[cfg(test)]
#[path = "tests/callback_panics_test.rs"]
mod tests;
