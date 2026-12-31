//! Reads the text of buffers while the process ends because of a fault.

use super::buffer::{BUFFER_SLOT_SAVED_SIZE, Buffer, BufferManager};
use neovm_value::heap_types::LispString;

/// A buffer with an auto-save file.
pub struct AutoSavedBuffer<'a> {
    buffer: &'a Buffer,
    /// The file that the buffer visits.
    pub visited: Option<&'a LispString>,
    pub auto_save: &'a LispString,
    pub multibyte: bool,
    /// Whether the auto-save file lacks the newest changes.
    pub outdated: bool,
}

impl AutoSavedBuffer<'_> {
    /// Give WRITE the whole text as it is in memory, in one or two pieces.
    ///
    /// # Safety
    /// As for [`for_each_auto_saved_buffer`].
    pub unsafe fn text<E>(&self, write: impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
        // SAFETY: the caller's promise.
        unsafe { self.buffer.text.text_of_stopped_editor(write) }
    }
}

/// Call VISIT for every buffer with an auto-save file.
///
/// This allocates nothing and takes no lock, so it can run while the thread
/// that owns the buffers is stopped at any place, also in the middle of an
/// edit.
///
/// # Safety
/// BUFFERS points to a live manager, and the thread that owns it runs no more
/// code until this returns.
pub unsafe fn for_each_auto_saved_buffer(
    buffers: *const BufferManager,
    mut visit: impl FnMut(AutoSavedBuffer<'_>),
) {
    // SAFETY: the caller's promise.
    let buffers = unsafe { &*buffers };
    for buffer in buffers.live_buffers_by_id() {
        let Some(auto_save) = buffer.auto_save_file_name_lisp_string() else {
            continue;
        };
        if buffer.base_buffer().is_some() {
            continue;
        }
        // A negative size turns auto-saving off.
        let wanted = buffer.slots[BUFFER_SLOT_SAVED_SIZE.index()]
            .as_fixnum()
            .is_some_and(|size| size >= 0);
        // SAFETY: the caller's promise.
        let (modified, saved) = unsafe { buffer.text.ticks_of_stopped_editor() };
        visit(AutoSavedBuffer {
            buffer,
            multibyte: buffer.get_multibyte(),
            visited: buffer.file_name_lisp_string(),
            auto_save,
            outdated: wanted && saved < modified && buffer.autosave_modified_tick < modified,
        });
    }
}
