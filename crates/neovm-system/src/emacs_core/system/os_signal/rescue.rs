//! Auto-saves when a fault or a panic ends the process, or a request to end it
//! that the editor does not react to.
//!
//! The thread that runs Lisp may be stopped anywhere, so no Lisp runs here.  A
//! thread that waits from the start writes the texts, because a signal handler
//! has little stack and may interrupt any library function.

use std::ffi::CStr;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, AtomicU32, AtomicUsize, Ordering};

use neovm_edit::buffer::BufferManager;
use neovm_edit::buffer::rescue::{AutoSavedBuffer, for_each_auto_saved_buffer};
use neovm_eval::emacs_core::eval::Context;
use neovm_value::heap_types::LispString;
use neovm_value::intern::WellKnown;

/// The editor whose texts are saved, and the thread that runs it.
static EDITOR: AtomicPtr<Context> = AtomicPtr::new(std::ptr::null_mut());
static EDITOR_THREAD: AtomicUsize = AtomicUsize::new(0);
/// Where a byte wakes the thread that writes.
static REQUEST: AtomicI32 = AtomicI32::new(-1);
/// Some thread is ending the process.
static ENDING: AtomicBool = AtomicBool::new(false);
/// The texts are on disk, or nothing can be done for them.
static DONE: AtomicBool = AtomicBool::new(false);
/// Gives the terminal back in the state in which it was taken.
static RESTORE_TERMINAL: OnceLock<fn()> = OnceLock::new();

/// Somebody asked the editor to end, and it had enough time to notice that.
static OVERDUE: AtomicBool = AtomicBool::new(false);
/// How many files are open that would lose text if the process ended now.
static FILES_BEING_WRITTEN: AtomicU32 = AtomicU32::new(0);

const SAVE_TEXTS: u8 = 0;
const TEXTS_ARE_SAVED: u8 = 1;
const EDITOR_SHOULD_END: u8 = 2;

/// How many times the editor may be found not to have noticed a request to end.
/// Unlike a deadline, this leaves out the time in which the process was
/// stopped.
const LOOKS: u32 = 5;
static BETWEEN_LOOKS_MS: AtomicI32 = AtomicI32::new(1000);

/// How long Lisp has to save by itself when another thread had the fault.
const LISP_PATIENCE_MS: u32 = 3000;
/// How long the texts may take to write.
const WRITE_PATIENCE_MS: u32 = 15000;

/// While this lives, a fault saves the texts of its editor.
pub struct SavedOnFault(());

impl SavedOnFault {
    /// Must be called by the thread that runs Lisp.  `None` inside another
    /// one of these.
    pub fn enter(editor: &mut Context) -> Option<Self> {
        if !EDITOR.load(Ordering::Acquire).is_null() || !start_writer() {
            return None;
        }
        EDITOR_THREAD.store(this_thread(), Ordering::Release);
        EDITOR.store(editor, Ordering::Release);
        if super::sys::pending_termination().is_some() {
            watch_for_end();
        }
        Some(Self(()))
    }
}

/// While this lives, a request to end the editor waits, however long that
/// takes: the file on disk is not complete.
#[doc(hidden)]
pub struct FileBeingWritten(());

impl FileBeingWritten {
    pub fn begin() -> Self {
        FILES_BEING_WRITTEN.fetch_add(1, Ordering::AcqRel);
        Self(())
    }
}

impl Drop for FileBeingWritten {
    fn drop(&mut self) {
        FILES_BEING_WRITTEN.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(super) fn restore_terminal_with(restore: fn()) {
    let _ = RESTORE_TERMINAL.set(restore);
}

impl Drop for SavedOnFault {
    fn drop(&mut self) {
        if std::thread::panicking() {
            // A panic that the editor could not contain, as one in a garbage
            // collection, ends the process as well.
            // SAFETY: this is the thread of the editor, and `enter` got it.
            unsafe { save_texts(EDITOR.load(Ordering::Acquire)) };
        }
        EDITOR.store(std::ptr::null_mut(), Ordering::Release);
    }
}

fn this_thread() -> usize {
    // SAFETY: always succeeds.
    unsafe { libc::pthread_self() as usize }
}

fn start_writer() -> bool {
    static STARTED: OnceLock<bool> = OnceLock::new();
    *STARTED.get_or_init(|| {
        let Ok((read, write)) = crate::emacs_core::cloexec_pipe::cloexec_pipe() else {
            return false;
        };
        // The signals of the process belong to other threads.
        // SAFETY: initialized local signal sets.
        let mask = unsafe {
            let mut all: libc::sigset_t = std::mem::zeroed();
            let mut before: libc::sigset_t = std::mem::zeroed();
            libc::sigfillset(&mut all);
            libc::pthread_sigmask(libc::SIG_SETMASK, &all, &mut before);
            before
        };
        let started = std::thread::Builder::new()
            .name("neomacs-rescue".to_owned())
            .stack_size(256 * 1024)
            .spawn(move || serve(read))
            .is_ok();
        // SAFETY: the mask of this thread as it was.
        unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, &mask, std::ptr::null_mut()) };
        if started {
            REQUEST.store(
                std::os::fd::IntoRawFd::into_raw_fd(write),
                Ordering::Release,
            );
        }
        started
    })
}

fn serve(request: OwnedFd) {
    let mut byte = 0u8;
    // Counts down while the editor should end.
    let mut looks: Option<u32> = None;
    loop {
        if let Some(left) = looks {
            let mut readable = libc::pollfd {
                fd: request.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: one initialized pollfd.
            let ready =
                unsafe { libc::poll(&mut readable, 1, BETWEEN_LOOKS_MS.load(Ordering::Relaxed)) };
            if ready <= 0 {
                looks = look_after_editor(left);
                continue;
            }
        }
        // SAFETY: one writable byte.
        if unsafe { libc::read(request.as_raw_fd(), (&raw mut byte).cast(), 1) } != 1 {
            return;
        }
        if byte == EDITOR_SHOULD_END {
            looks = Some(LOOKS);
            continue;
        }
        let editor = EDITOR.load(Ordering::Acquire);
        if byte == SAVE_TEXTS && !editor.is_null() {
            // SAFETY: whoever asked keeps the thread of the editor from running
            // or saw it doing nothing for a long time.
            unsafe { save_texts(editor) };
        }
        if let Some(restore) = RESTORE_TERMINAL.get() {
            restore();
        }
        DONE.store(true, Ordering::Release);
    }
}

/// Interrupt the thread of the editor if it has not noticed for the last of
/// LEFT times that it should end.  Returns how many times are left.
fn look_after_editor(left: u32) -> Option<u32> {
    // An editor that noticed may take its time, for its hooks or a question.
    let signal = super::sys::pending_termination()?;
    if EDITOR.load(Ordering::Acquire).is_null() {
        return None;
    }
    if left > 1 {
        return Some(left - 1);
    }
    OVERDUE.store(true, Ordering::Release);
    // SAFETY: the thread lives at least as long as it runs the editor.
    unsafe {
        libc::pthread_kill(
            EDITOR_THREAD.load(Ordering::Acquire) as libc::pthread_t,
            signal,
        )
    };
    Some(LOOKS)
}

/// From now on, see whether the editor notices the request to end.  Safe in a
/// signal handler.
pub(super) fn watch_for_end() {
    let request = REQUEST.load(Ordering::Acquire);
    let work = EDITOR_SHOULD_END;
    if request >= 0 {
        // SAFETY: one readable byte; write(2) may be called in a signal handler.
        unsafe { libc::write(request, (&raw const work).cast(), 1) };
    }
}

/// Whether a signal handler interrupted the editor because it hangs.  It
/// cannot notice the request any more while the handler runs.
pub(super) fn editor_hangs_here() -> bool {
    EDITOR_THREAD.load(Ordering::Acquire) == this_thread()
        && OVERDUE.swap(false, Ordering::AcqRel)
        && !EDITOR.load(Ordering::Acquire).is_null()
        && FILES_BEING_WRITTEN.load(Ordering::Acquire) == 0
}

/// Look every MILLISECONDS instead of every second.
#[cfg(any(test, feature = "test-support"))]
pub(super) fn look_every(milliseconds: i32) {
    BETWEEN_LOOKS_MS.store(milliseconds, Ordering::Relaxed);
}

/// Wait until DONE is set, at most MILLISECONDS.  Safe in a signal handler.
fn wait(milliseconds: u32) -> bool {
    for _ in 0..milliseconds / 5 {
        if DONE.load(Ordering::Acquire) {
            return true;
        }
        let pause = libc::timespec {
            tv_sec: 0,
            tv_nsec: 5_000_000,
        };
        // SAFETY: an initialized time.
        unsafe { libc::nanosleep(&pause, std::ptr::null_mut()) };
    }
    DONE.load(Ordering::Acquire)
}

/// Save the texts before the process ends.  Called by a signal handler;
/// ASK_LISP makes the editor end by itself.
pub(super) fn save_before_death(ask_lisp: impl FnOnce()) {
    let request = REQUEST.load(Ordering::Acquire);
    if EDITOR.load(Ordering::Acquire).is_null() || request < 0 {
        return;
    }
    if ENDING.swap(true, Ordering::AcqRel) {
        wait(LISP_PATIENCE_MS + WRITE_PATIENCE_MS);
        return;
    }
    // An earlier attempt to leave the editor may have saved and been given up.
    DONE.store(false, Ordering::Release);
    let mut work = SAVE_TEXTS;
    if EDITOR_THREAD.load(Ordering::Acquire) != this_thread() {
        ask_lisp();
        if wait(LISP_PATIENCE_MS) {
            work = TEXTS_ARE_SAVED;
            DONE.store(false, Ordering::Release);
        }
    }
    // SAFETY: one readable byte; write(2) may be called in a signal handler.
    if unsafe { libc::write(request, (&raw const work).cast(), 1) } == 1 {
        wait(WRITE_PATIENCE_MS);
    }
}

/// Lisp auto-saved everything as part of its shutdown.
pub(crate) fn note_texts_saved() {
    DONE.store(true, Ordering::Release);
}

/// Write the auto-save files that are out of date, and the list of them.
///
/// # Safety
/// EDITOR is live and its thread runs no more code until this returns.
pub(super) unsafe fn save_texts(editor: *const Context) {
    // SAFETY: a place inside the live editor.
    let buffers: *const BufferManager = unsafe { &raw const (*editor).edit.buffers };
    // SAFETY: the caller's promise.
    unsafe {
        for_each_auto_saved_buffer(buffers, |buffer| {
            if buffer.outdated {
                let _ = save_text(&buffer);
            }
        });
    }
    // SAFETY: the caller's promise.
    let list =
        unsafe { &*editor }.special_variable_value_by_id(WellKnown::AutoSaveListFileName.id());
    let Some(mut list) = list
        .as_ref()
        .and_then(|name| name.as_lisp_string())
        .and_then(open_list)
    else {
        return;
    };
    // SAFETY: the caller's promise.
    unsafe {
        for_each_auto_saved_buffer(buffers, |buffer| {
            let visited = buffer.visited.map(|name| name.as_bytes());
            for piece in [
                visited.unwrap_or_default(),
                b"\n",
                buffer.auto_save.as_bytes(),
                b"\n",
            ] {
                let _ = list.write_all(piece);
            }
        });
    }
}

/// An absolute file name for a system call, on the stack.
struct Path([u8; 4096]);

impl Path {
    fn new(name: &LispString, suffix: &[u8]) -> Option<Self> {
        let name = name.as_bytes();
        if name.first() != Some(&b'/') || name.contains(&0) {
            return None;
        }
        let mut path = [0; 4096];
        let mut length = 0;
        let mut bytes = name.iter().chain(suffix).copied();
        while let Some(byte) = bytes.next() {
            // A raw byte is two bytes long in memory.
            let byte = match byte {
                0xc0 | 0xc1 => (byte & 1) << 6 | bytes.next()? & 0x3f | 0x80,
                byte => byte,
            };
            *path.get_mut(length)? = byte;
            length += 1;
        }
        (length < path.len()).then_some(Self(path))
    }

    fn as_c_str(&self) -> &CStr {
        CStr::from_bytes_until_nul(&self.0).unwrap_or_default()
    }
}

fn open_new(path: &Path, mode: libc::mode_t) -> io::Result<File> {
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC | libc::O_CLOEXEC;
    // SAFETY: a terminated name.
    let fd = unsafe { libc::open(path.as_c_str().as_ptr(), flags, libc::c_uint::from(mode)) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: nobody else owns the new descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// Write TEXT with the coding system of auto-save files, in which only a raw
/// byte differs from the text in memory.
fn write_encoded(file: &mut File, mut text: &[u8]) -> io::Result<()> {
    while let Some(raw) = text.iter().position(|byte| byte & 0xfe == 0xc0) {
        file.write_all(&text[..raw])?;
        let low = text.get(raw + 1).copied().unwrap_or_default();
        file.write_all(&[(text[raw] & 1) << 6 | low & 0x3f | 0x80])?;
        text = text.get(raw + 2..).unwrap_or_default();
    }
    file.write_all(text)
}

fn save_text(buffer: &AutoSavedBuffer<'_>) -> io::Result<()> {
    let too_long = || io::Error::from(io::ErrorKind::InvalidFilename);
    let path = Path::new(buffer.auto_save, b"").ok_or_else(too_long)?;
    // The file gives nobody more access than the visited one.
    let mode = buffer
        .visited
        .and_then(|name| Path::new(name, b""))
        .and_then(|visited| {
            // SAFETY: a terminated name and room for the answer.
            unsafe {
                let mut status: libc::stat = std::mem::zeroed();
                (libc::stat(visited.as_c_str().as_ptr(), &mut status) == 0)
                    .then_some((status.st_mode | 0o600) & 0o777)
            }
        })
        .unwrap_or(0o666);
    // An older auto-save file stays until the new one is complete.
    let beside = Path::new(buffer.auto_save, b".new").ok_or_else(too_long)?;
    let (mut file, moves) = match open_new(&beside, mode) {
        Ok(file) => (file, true),
        Err(_) => (open_new(&path, mode)?, false),
    };
    // SAFETY: the caller of `save_texts` promises it.
    let written = unsafe {
        buffer.text(|piece| {
            if buffer.multibyte {
                write_encoded(&mut file, piece)
            } else {
                file.write_all(piece)
            }
        })
    };
    if moves {
        // SAFETY: terminated names.
        unsafe {
            if written.is_err()
                || libc::rename(beside.as_c_str().as_ptr(), path.as_c_str().as_ptr()) != 0
            {
                libc::unlink(beside.as_c_str().as_ptr());
            }
        }
    }
    written
}

fn open_list(name: &LispString) -> Option<File> {
    let path = Path::new(name, b"")?;
    if let Ok(file) = open_new(&path, 0o666) {
        return Some(file);
    }
    let mut directory = Path(path.0);
    let slash = directory.0.iter().rposition(|byte| *byte == b'/')?;
    directory.0[slash] = 0;
    // SAFETY: a terminated name.
    unsafe { libc::mkdir(directory.as_c_str().as_ptr(), 0o700) };
    open_new(&path, 0o666).ok()
}
