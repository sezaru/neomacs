//! A panic in native code ends the computation that ran into it, not the
//! editor.
//!
//! The boundaries that catch the errors of Lisp code (the command loop, timers,
//! process callbacks, hooks, safe calls, redisplay) catch panics as well. The
//! evaluator is unwound as for a nonlocal exit, the buffers are auto-saved, and
//! the panic goes on as a Lisp error.

use super::lifecycle::dynamic_module_panic_message;
use super::{Context, ModuleBoundarySnapshot};
use neovm_value::error::{Flow, LispCondition, signal};
use neovm_value::value::Value;
use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

/// Panics in a row at one place after which a loop that restarts by itself
/// ends the editor.
const PANIC_LIMIT: u32 = 3;

/// Panics with input or this much time in between are not in a row.
const PANIC_INTERVAL: Duration = Duration::from_secs(5);

/// Whether the code that runs again after the panic could panic at once
/// without anything new to do.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterPanic {
    Restarts,
    Returns,
}

/// What the evaluator goes back to after a panic.
pub(crate) struct PanicBoundary {
    evaluator: ModuleBoundarySnapshot,
    recursive_depth: usize,
}

/// The panics of one thread that contains them.
struct ThreadPanics {
    thread: ThreadId,
    site: String,
    input_events: i64,
    last: Option<Instant>,
    in_a_row: u32,
    /// The buffers are being saved because of a panic. Stays set when the
    /// editor gives up, so that no boundary further out catches that.
    saving: bool,
    /// The input event count at which redisplay gave up.
    redisplay_suspended_at: Option<i64>,
}

static PANICS: Mutex<Vec<ThreadPanics>> = Mutex::new(Vec::new());

fn all_panics() -> MutexGuard<'static, Vec<ThreadPanics>> {
    PANICS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Read the entry of this thread; `None` when it does not contain panics.
fn with_thread_panics<R>(read: impl FnOnce(&mut ThreadPanics) -> R) -> Option<R> {
    let thread = std::thread::current().id();
    all_panics()
        .iter_mut()
        .find(|panics| panics.thread == thread)
        .map(read)
}

/// From now on the evaluator of this thread survives a panic. Without this a
/// panic unwinds to whoever started the evaluator.
pub fn contain_panics_on_this_thread() {
    let thread = std::thread::current().id();
    let mut all = all_panics();
    if all.iter().all(|panics| panics.thread != thread) {
        all.push(ThreadPanics {
            thread,
            site: String::new(),
            input_events: 0,
            last: None,
            in_a_row: 0,
            saving: false,
            redisplay_suspended_at: None,
        });
    }
}

/// Whether a boundary further out catches a panic of this thread and unwinds
/// the evaluator.
pub(super) fn panics_are_contained() -> bool {
    with_thread_panics(|panics| !panics.saving).unwrap_or(false)
}

impl ThreadPanics {
    fn note(&mut self, site: &str, input_events: i64) {
        let now = Instant::now();
        let in_a_row = self.site == site
            && self.input_events == input_events
            && self
                .last
                .is_some_and(|last| now.duration_since(last) < PANIC_INTERVAL);
        if !in_a_row {
            self.site = site.to_owned();
            self.input_events = input_events;
            self.in_a_row = 0;
        }
        self.last = Some(now);
        self.in_a_row += 1;
    }
}

impl Context {
    /// Run `body`. A panic in it becomes a Lisp error.
    pub fn contain_panic<T>(
        &mut self,
        body: impl FnOnce(&mut Self) -> Result<T, Flow>,
    ) -> Result<T, Flow> {
        self.catch_panic(AfterPanic::Returns, body)
            .unwrap_or_else(|message| Err(panic_error(message)))
    }

    /// `contain_panic` for a loop that starts over after an error. It does not
    /// start over for ever when each turn panics.
    pub fn contain_panic_of_loop<T>(
        &mut self,
        body: impl FnOnce(&mut Self) -> Result<T, Flow>,
    ) -> Result<T, Flow> {
        self.catch_panic(AfterPanic::Restarts, body)
            .unwrap_or_else(|message| Err(panic_error(message)))
    }

    /// Run `body`. If it panics, unwind the evaluator, save the buffers and
    /// return what the panic said.
    fn catch_panic<R>(
        &mut self,
        after: AfterPanic,
        body: impl FnOnce(&mut Self) -> R,
    ) -> Result<R, String> {
        let boundary = self.panic_boundary();
        catch_unwind(AssertUnwindSafe(|| body(&mut *self)))
            .map_err(|payload| self.recover_from_panic(&boundary, after, payload))
    }

    pub(crate) fn panic_boundary(&self) -> PanicBoundary {
        PanicBoundary {
            evaluator: self.module_boundary_snapshot(),
            recursive_depth: self.command_loop.recursive_depth,
        }
    }

    /// The error that stands for a panic caught by a caller which took
    /// `boundary` before.
    pub(crate) fn panic_to_error(
        &mut self,
        boundary: &PanicBoundary,
        payload: Box<dyn Any + Send>,
    ) -> Flow {
        panic_error(self.recover_from_panic(boundary, AfterPanic::Returns, payload))
    }

    #[cold]
    fn recover_from_panic(
        &mut self,
        boundary: &PanicBoundary,
        after: AfterPanic,
        payload: Box<dyn Any + Send>,
    ) -> String {
        if !panics_are_contained() || self.module_panic_recovery_blocked() {
            resume_unwind(payload);
        }
        let _ = catch_unwind(AssertUnwindSafe(|| {
            self.edit.buffers.settle_positions_after_panic();
        }));
        self.restore_module_boundary(&boundary.evaluator);
        self.command_loop.recursive_depth = boundary.recursive_depth;
        self.save_after_panic(after, payload)
    }

    fn save_after_panic(&mut self, after: AfterPanic, payload: Box<dyn Any + Send>) -> String {
        let mut message = format!(
            "neomacs internal error: {}",
            dynamic_module_panic_message(&*payload)
        );
        let site = neovm_value::logging::last_panic_site();
        if let Some(site) = &site {
            message.push_str(&format!(" ({site})"));
        }
        let input_events = self.num_nonmacro_input_events();
        let in_a_row = with_thread_panics(|panics| {
            panics.note(site.as_deref().unwrap_or(&message), input_events);
            panics.saving = true;
            panics.in_a_row
        });
        let _ = super::auto_save_hooks::do_auto_save(self, Value::T, Value::NIL);
        if after == AfterPanic::Restarts && in_a_row >= Some(PANIC_LIMIT) {
            resume_unwind(payload);
        }
        self.add_to_log(&message);
        with_thread_panics(|panics| panics.saving = false);
        message
    }

    /// Run a redisplay. One that panics is tried once more after `forget` has
    /// dropped what the display knew; if that panics too, nothing is displayed
    /// until there is input.
    pub(super) fn contain_redisplay_panic<R>(
        &mut self,
        not_displayed: R,
        redisplay: impl Fn(&mut Self) -> R,
        forget: impl FnOnce(&mut Self),
    ) -> R {
        let suspended_at = with_thread_panics(|panics| panics.redisplay_suspended_at).flatten();
        if suspended_at.is_some_and(|at| at == self.num_nonmacro_input_events()) {
            return not_displayed;
        }
        if let Ok(done) = self.catch_panic(AfterPanic::Returns, &redisplay) {
            return done;
        }
        forget(self);
        if let Ok(done) = self.catch_panic(AfterPanic::Returns, &redisplay) {
            return done;
        }
        let input_events = self.num_nonmacro_input_events();
        with_thread_panics(|panics| panics.redisplay_suspended_at = Some(input_events));
        not_displayed
    }
}

fn panic_error(message: String) -> Flow {
    signal(LispCondition::Error, vec![Value::string(message)])
}
