//! Reads and writes that may block for as long as another process likes, such
//! as those of a FIFO, a device, or standard input.  `C-g` and termination
//! signals end them.

use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::Path;
use std::sync::Mutex;

use neovm_eval::emacs_core::eval::Context;
use neovm_value::error::Flow;

use crate::emacs_core::os_signal;

/// Serve quits and signals, then wait a moment for FD to become ready for
/// EVENTS and perform OPERATION on it.  `None` means that it was not ready.
/// Without FD this only waits.
fn attempt<T>(
    eval: &mut Context,
    fd: Option<BorrowedFd<'_>>,
    events: libc::c_short,
    operation: impl FnOnce() -> io::Result<T>,
) -> Result<Option<io::Result<T>>, Flow> {
    eval.maybe_quit()?;
    let wake = os_signal::install().self_pipe_read_fd();
    // In a batch session only a signal can interrupt, and that wakes the poll.
    let timeout = if fd.is_some() && eval.noninteractive() {
        1000
    } else {
        50
    };
    let mut fds = [
        libc::pollfd {
            fd: fd.map_or(-1, |fd| fd.as_raw_fd()),
            events,
            revents: 0,
        },
        libc::pollfd {
            fd: wake.unwrap_or(-1),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    let result = eval.with_reclaim_suspended_for_os_wait("fileio::interruptible", |_| {
        // SAFETY: an initialized pollfd array with its exact length.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
        (ready > 0 && fds[0].revents != 0).then(operation)
    });
    if let Some(wake) = wake.filter(|_| fds[1].revents != 0) {
        os_signal::drain_wake_pipe(wake);
    }
    Ok(result.filter(|result| {
        !result.as_ref().is_err_and(|error| {
            matches!(
                error.kind(),
                io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
            )
        })
    }))
}

/// `read(2)`.
pub fn read(
    eval: &mut Context,
    fd: BorrowedFd<'_>,
    buffer: &mut [u8],
) -> Result<io::Result<usize>, Flow> {
    loop {
        let result = attempt(eval, Some(fd), libc::POLLIN, || {
            // SAFETY: BUFFER is writable for its whole length.
            let count =
                unsafe { libc::read(fd.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len()) };
            usize::try_from(count).map_err(|_| io::Error::last_os_error())
        })?;
        if let Some(result) = result {
            return Ok(result);
        }
    }
}

/// Append up to LIMIT bytes of FILE to CONTENTS.
pub(super) fn read_to_end(
    eval: &mut Context,
    file: &File,
    limit: Option<u64>,
    contents: &mut Vec<u8>,
) -> Result<io::Result<()>, Flow> {
    let mut left = limit.unwrap_or(u64::MAX);
    let mut chunk = vec![0; 64 * 1024];
    while left > 0 {
        let wanted = usize::try_from(left).map_or(chunk.len(), |left| left.min(chunk.len()));
        match read(eval, file.as_fd(), &mut chunk[..wanted])? {
            Ok(0) => break,
            Ok(count) => {
                contents.extend_from_slice(&chunk[..count]);
                left -= count as u64;
            }
            Err(error) => return Ok(Err(error)),
        }
    }
    Ok(Ok(()))
}

pub(super) fn is_fifo(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|metadata| metadata.file_type().is_fifo())
}

/// Open PATH for reading.  A FIFO waits here for a writer.
pub(super) fn open_for_reading(eval: &mut Context, path: &Path) -> Result<io::Result<File>, Flow> {
    // Elsewhere poll(2) reports a FIFO without a writer as ended.
    if !cfg!(target_os = "linux") || !is_fifo(path) {
        return Ok(File::open(path));
    }
    #[expect(
        clippy::disallowed_methods,
        reason = "GNU file or process primitive: opens the user-named source for reading; not the artifact seam."
    )]
    let opened = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path);
    let file = match opened {
        Ok(file) => file,
        Err(error) => return Ok(Err(error)),
    };
    while attempt(eval, Some(file.as_fd()), libc::POLLIN, || Ok(()))?.is_none() {}
    Ok(Ok(file))
}

/// Write CONTENTS to PATH if that is a FIFO, waiting for a reader and for room
/// in the pipe; otherwise `None`.  An opened FIFO comes with the error that
/// writing had.
pub(super) fn write_fifo(
    eval: &mut Context,
    path: &Path,
    contents: &[u8],
) -> Result<Option<io::Result<(File, Option<io::Error>)>>, Flow> {
    use std::io::Write;

    if !is_fifo(path) {
        return Ok(None);
    }
    let file = loop {
        #[expect(
            clippy::disallowed_methods,
            reason = "GNU file or process primitive: writes, copies, or moves the user-named destination with GNU semantics; not the artifact seam."
        )]
        let opened = File::options()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path);
        match opened {
            Ok(file) => break file,
            Err(error) if error.raw_os_error() == Some(libc::ENXIO) => {
                attempt(eval, None, 0, || Ok(()))?;
            }
            Err(error) => return Ok(Some(Err(error))),
        }
    };
    let mut written = 0;
    while written < contents.len() {
        match attempt(eval, Some(file.as_fd()), libc::POLLOUT, || {
            (&file).write(&contents[written..])
        })? {
            Some(Ok(count)) => written += count,
            Some(Err(error)) => return Ok(Some(Ok((file, Some(error))))),
            None => {}
        }
    }
    Ok(Some(Ok((file, None))))
}

/// Input that was read together with an earlier line.
static UNREAD_INPUT: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// The next line of standard input without its line end; `None` at the end.
pub fn read_stdin_line(eval: &mut Context) -> Result<io::Result<Option<Vec<u8>>>, Flow> {
    let mut line = std::mem::take(&mut *UNREAD_INPUT.lock().unwrap_or_else(|e| e.into_inner()));
    let mut searched = 0;
    loop {
        if let Some(end) = line[searched..].iter().position(|byte| *byte == b'\n') {
            let end = searched + end;
            let rest = line.split_off(end + 1);
            *UNREAD_INPUT.lock().unwrap_or_else(|e| e.into_inner()) = rest;
            line.truncate(end);
            return Ok(Ok(Some(line)));
        }
        searched = line.len();
        let mut chunk = [0; 4096];
        // SAFETY: standard input outlives this call.
        let stdin = unsafe { BorrowedFd::borrow_raw(libc::STDIN_FILENO) };
        match read(eval, stdin, &mut chunk)? {
            Ok(0) => return Ok(Ok((!line.is_empty()).then_some(line))),
            Ok(count) => line.extend_from_slice(&chunk[..count]),
            Err(error) => return Ok(Err(error)),
        }
    }
}

/// Keeps a terminal from showing what is typed.
pub struct HiddenTyping {
    before: libc::termios,
}

impl HiddenTyping {
    /// `None` if standard input is not a terminal.
    pub fn start() -> Option<Self> {
        let mut before = std::mem::MaybeUninit::uninit();
        // SAFETY: tcgetattr fills the structure when it returns 0.
        let before = unsafe {
            if libc::tcgetattr(libc::STDIN_FILENO, before.as_mut_ptr()) != 0 {
                return None;
            }
            before.assume_init()
        };
        let mut hidden = before;
        hidden.c_lflag &= !libc::ECHO;
        // SAFETY: plain call with an initialized structure.
        unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSADRAIN, &hidden) };
        Some(Self { before })
    }
}

impl Drop for HiddenTyping {
    fn drop(&mut self) {
        // SAFETY: plain call with an initialized structure.
        unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSADRAIN, &self.before) };
    }
}
