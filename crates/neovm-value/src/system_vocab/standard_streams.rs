//! The standard output and the standard error of the program.
//!
//! Output to a file or a pipe is written in blocks, output to a terminal at
//! once.  A write that failed is reported when the program ends, and makes its
//! exit status 1.

use std::io::{ErrorKind, IsTerminal, Write};
use std::sync::{Mutex, MutexGuard, Once, PoisonError};

use super::errno::Errno;

const BLOCK: usize = 4096;

/// What a write does to the program when nobody reads the pipe any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClosedPipe {
    /// Death by `SIGPIPE`, for a batch session.
    EndsTheProgram,
    LosesTheText,
}

impl ClosedPipe {
    pub const fn for_session(noninteractive: bool) -> Self {
        if noninteractive {
            Self::EndsTheProgram
        } else {
            Self::LosesTheText
        }
    }
}

struct Streams {
    pending_output: Vec<u8>,
    output_is_terminal: Option<bool>,
    output_failure: Option<Errno>,
    error_failed: bool,
}

static STREAMS: Mutex<Streams> = Mutex::new(Streams {
    pending_output: Vec::new(),
    output_is_terminal: None,
    output_failure: None,
    error_failed: false,
});

fn streams() -> MutexGuard<'static, Streams> {
    static AT_EXIT: Once = Once::new();
    AT_EXIT.call_once(|| {
        // SAFETY: the handler takes no argument and does not unwind.
        unsafe { libc::atexit(finish_at_exit) };
    });
    STREAMS.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Streams {
    fn flush_output(&mut self) {
        if self.pending_output.is_empty() {
            return;
        }
        let result = write_all_to_output(&self.pending_output);
        self.pending_output.clear();
        if let Err(error) = result {
            if error.kind() == ErrorKind::BrokenPipe {
                die_of_closed_pipe();
            }
            self.output_failure
                .get_or_insert_with(|| Errno::from_io(&error));
        }
    }
}

/// Write BYTES to the standard output of a batch session.
pub fn write_standard_output(bytes: &[u8]) {
    let mut streams = streams();
    streams.pending_output.extend_from_slice(bytes);
    if streams.pending_output.len() >= BLOCK
        || *streams
            .output_is_terminal
            .get_or_insert_with(|| std::io::stdout().is_terminal())
    {
        streams.flush_output();
    }
}

pub fn flush_standard_output() {
    streams().flush_output();
}

/// Write BYTES to the standard error, which nothing collects.
pub fn write_standard_error(bytes: &[u8], closed_pipe: ClosedPipe) {
    if let Err(error) = std::io::stderr().write_all(bytes) {
        if error.kind() == ErrorKind::BrokenPipe && closed_pipe == ClosedPipe::EndsTheProgram {
            die_of_closed_pipe();
        }
        streams().error_failed = true;
    }
}

#[cfg(unix)]
fn write_all_to_output(bytes: &[u8]) -> std::io::Result<()> {
    use std::os::fd::FromRawFd;

    // SAFETY: `ManuallyDrop` leaves the descriptor open.
    let mut output =
        std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(libc::STDOUT_FILENO) });
    output.write_all(bytes)
}

#[cfg(not(unix))]
fn write_all_to_output(bytes: &[u8]) -> std::io::Result<()> {
    let mut output = std::io::stdout().lock();
    output.write_all(bytes)?;
    output.flush()
}

/// The Rust runtime ignores `SIGPIPE`, which ends a batch session of Emacs.
fn die_of_closed_pipe() -> ! {
    #[cfg(unix)]
    // SAFETY: only this thread's mask and the disposition of one signal change.
    unsafe {
        let mut closed_pipe: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut closed_pipe);
        libc::sigaddset(&mut closed_pipe, libc::SIGPIPE);
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
        libc::pthread_sigmask(libc::SIG_UNBLOCK, &closed_pipe, std::ptr::null_mut());
        libc::raise(libc::SIGPIPE);
    }
    // SAFETY: ends the program without its exit handlers.
    unsafe { libc::_exit(1) }
}

extern "C" fn finish_at_exit() {
    let Ok(mut streams) = STREAMS.try_lock() else {
        return;
    };
    streams.flush_output();
    if let Some(failure) = streams.output_failure {
        let program = std::env::args_os().next().unwrap_or_else(|| "emacs".into());
        let mut line = program.as_encoded_bytes().to_vec();
        line.extend_from_slice(b": Write error to standard output: ");
        line.extend_from_slice(failure.message().as_bytes());
        line.push(b'\n');
        let _ = std::io::stderr().write_all(&line);
    }
    if streams.output_failure.is_some() || streams.error_failed {
        // SAFETY: ends the program without the remaining exit handlers.
        unsafe { libc::_exit(1) };
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "tests/standard_streams_test.rs"]
mod tests;
