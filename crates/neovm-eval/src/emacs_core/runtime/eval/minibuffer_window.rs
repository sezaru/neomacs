//! The minibuffer's window: GNU's `minibuf_window` and the active-minibuffer
//! window queries (`src/minibuf.c`, `src/window.c:103`).
//!
//! GNU keeps `minibuf_window` as one C global that `choose_minibuf_frame`,
//! `move_minibuffers_onto_frame` and `set-minibuffer-window` repoint; Neomacs
//! derives the same window from the active minibuffer session and the
//! selected frame.  These are `Context` methods on the minibuffer-window
//! domain, kept out of the `eval` facade like the other domain children
//! (`use super::*` keeps the parent's view of `Context` and its imports).

use super::*;
use crate::emacs_core::eval::data::minibuffer_entry::MinibufferManagerExt;

impl Context {
    #[cfg_attr(feature = "test-support", visibility::make(pub))]
    pub(crate) fn minibuffer_is_active(&self) -> bool {
        self.minibuffers.is_active()
    }

    pub fn active_minibuffer_window_id(&self) -> Option<WindowId> {
        if let Some(wid) = *self.active_minibuffer_window {
            return Some(wid);
        }
        let state = self.minibuffers.current()?;

        for frame_id in self.frames.frame_list() {
            let Some(frame) = self.frames.get(frame_id) else {
                continue;
            };
            if let Some(minibuffer_wid) = frame.minibuffer_window
                && let Some(window) = frame.find_window(minibuffer_wid)
                && window.buffer_id() == Some(state.buffer_id())
            {
                return Some(minibuffer_wid);
            }
        }
        None
    }

    pub fn minibuffer_window_is_active(&self, window_id: WindowId) -> bool {
        self.active_minibuffer_window_id() == Some(window_id)
    }

    /// GNU `echo_area_window`: the only window that shows a message, which is
    /// the mini-window of the selected frame. A frame without one uses that of
    /// its parent.
    pub fn echo_area_window_id(&self) -> Option<WindowId> {
        let mut frame = self.frames.selected_frame()?;
        while frame.minibuffer_window.is_none() {
            frame = self
                .frames
                .get(frame.parent_frame.as_frame_id().map(FrameId)?)?;
        }
        frame.minibuffer_window
    }

    /// GNU's `minibuf_window` (`src/window.c:103`): the window that displays
    /// minibuffer contents.
    ///
    /// GNU keeps this as one global slot. `choose_minibuf_frame` points it at
    /// the selected frame's minibuffer window when a minibuffer starts or
    /// exits (`src/minibuf.c:115-131`), `move_minibuffers_onto_frame` follows
    /// frame switches, and `set-minibuffer-window` can point it at any live
    /// minibuffer window (`src/minibuf.c:240-252`). Neomacs has no such slot:
    /// while a minibuffer session is active its display window is the active
    /// minibuffer window, and otherwise the target is the selected frame's
    /// minibuffer window.
    ///
    /// Known gaps, both pre-existing: an explicit `set-minibuffer-window`
    /// target is not remembered (that builtin notes the missing slot), and a
    /// selected frame without a minibuffer window (a child or tooltip frame)
    /// does not inherit the previous target the way GNU's global does.
    #[doc(hidden)]
    pub fn minibuf_window_id(&self) -> Option<WindowId> {
        self.active_minibuffer_window_id().or_else(|| {
            self.frames
                .selected_frame()
                .and_then(|frame| frame.minibuffer_window)
        })
    }

    /// GNU `move_minibuffers_onto_frame`: the open minibuffers go along to the
    /// frame that is selected, if `minibuffer-follows-selected-frame` is t or
    /// their frame is deleted. Answers `None` when nothing moved.
    pub fn move_minibuffers_onto_frame(
        &mut self,
        old: FrameId,
        new: FrameId,
        for_deletion: bool,
    ) -> Option<()> {
        if !self.minibuffer_is_active() || !(for_deletion || self.minibuffers_follow_frame()) {
            return None;
        }
        let from = self.frames.get(old)?.minibuffer_window?;
        let from_frame = self.frames.find_window_frame_id(from)?;
        if for_deletion && from_frame != old {
            return None;
        }
        let to = self.minibuffer_destination(self.frames.get(new)?.minibuffer_window?)?;
        let to_frame = to.frame.0;
        if from == to.window {
            return None;
        }
        let depth = self.minibuffers.innermost_depth();
        let live = |buffer| self.edit.buffers.is_live_minibuffer(buffer, depth);
        let (buffer, start, point) = match self.frames.get(from_frame)?.find_window(from)? {
            crate::emacs_core::eval::data::window_state::Window::Leaf {
                buffer_id,
                window_start,
                point,
                ..
            } => (*buffer_id, *window_start, *point),
            _ => return None,
        };
        let shown = self
            .frames
            .get(to_frame)?
            .find_window(to.window)?
            .buffer_id()?;
        if !live(buffer) || live(shown) {
            return None;
        }
        let empty = self
            .edit
            .buffers
            .minibuffer_at(neovm_edit::buffer::MinibufferDepth::new(0))
            .map_or(shown, |minibuffer| minibuffer.buffer());
        self.show_in_mini_window(to_frame, to.window, buffer, start, point);
        self.show_in_mini_window(
            from_frame,
            from,
            empty,
            LispCharPos1::ONE,
            LispCharPos1::ONE,
        );
        for binding in self.specpdl.iter_mut() {
            let SpecBinding::NativeUnwind { action } = binding else {
                continue;
            };
            let saved = match action {
                NativeUnwindAction::MinibufferSession { state } => &mut state.active_window_state,
                NativeUnwindAction::MinibufferBuffer { state } => &mut state.saved,
                _ => continue,
            };
            if let Some(saved) = saved {
                saved.follow_minibuffers(from, to);
            }
        }
        if *self.active_minibuffer_window == Some(from) {
            *self.active_minibuffer_window = Some(to.window);
        }
        for window in [from, to.window] {
            self.gnu_mark_window_mode_line(window);
            self.mark_chrome_dirty_window(window);
        }
        Some(())
    }

    fn minibuffers_follow_frame(&mut self) -> bool {
        super::default_toplevel_value(self, &[Value::symbol("minibuffer-follows-selected-frame")])
            .is_ok_and(|value| value == Value::T)
    }

    /// What a saved minibuffer entry needs to know of the mini-window WINDOW.
    #[doc(hidden)]
    pub fn minibuffer_destination(
        &self,
        window: WindowId,
    ) -> Option<crate::emacs_core::reader::MinibufferDestination> {
        let owner = self.frames.find_window_frame_id(window)?;
        let frame = self.frames.get(owner)?;
        let selected_window = if frame.selected_window != window {
            frame.selected_window
        } else {
            frame
                .window_list()
                .into_iter()
                .rfind(|other| *other != window)
                .unwrap_or(window)
        };
        Some(crate::emacs_core::reader::MinibufferDestination {
            window,
            frame: crate::emacs_core::reader::MinibufferOwnerFrame(owner),
            selected_window,
        })
    }

    fn show_in_mini_window(
        &mut self,
        frame: FrameId,
        window: WindowId,
        buffer: BufferId,
        start: LispCharPos1,
        point: LispCharPos1,
    ) {
        use crate::emacs_core::eval::data::window_markers;
        let mut buffers = neovm_edit::buffer::BufferManagerMut::new(&mut self.edit.buffers);
        let Some(window) = self
            .frames
            .get_mut(frame)
            .and_then(|frame| frame.find_window_mut(window))
        else {
            return;
        };
        window.set_buffer(buffer);
        window_markers::attach_window_position_markers(&mut buffers, window);
        window_markers::set_window_start_with_marker(&mut buffers, window, start);
        window_markers::set_window_point_with_marker(&mut buffers, window, point);
    }

    /// Window that invoked the currently active minibuffer.
    ///
    /// GNU keeps this window's mode/header line active while the minibuffer
    /// owns input selection (`minibuffer-selected-window`).
    pub fn minibuffer_selected_window_id(&self) -> Option<WindowId> {
        // GNU window.c returns the saved caller only while a minibuffer is
        // selected, at positive minibuffer depth, and the caller is live.
        // Keep the saved identity for nested reads/window-configuration
        // restoration; deletion invalidates the query, not the session.
        if !self.minibuffer_is_active() {
            return None;
        }
        let selected_frame = self.frames.selected_frame()?;
        if selected_frame.minibuffer_window != Some(selected_frame.selected_window) {
            return None;
        }
        let caller = (*self.minibuffer_selected_window)?;
        super::display_query_hooks::window_domain_frame_of(
            crate::emacs_core::eval::data::window_state::WindowDomain::Live,
            &self.frames,
            caller,
        )?;
        Some(caller)
    }

    #[cfg(any(test, feature = "test-support"))]
    #[cfg_attr(feature = "test-support", visibility::make(pub))]
    pub(crate) fn activate_minibuffer_window_for_buffer(
        &mut self,
        minibuf_id: BufferId,
        prompt: neovm_value::heap_types::LispString,
        initial_input: Option<neovm_value::heap_types::LispString>,
    ) -> Result<Option<WindowId>, Flow> {
        // The fixture's buffer serves the depth this entry opens, as
        // `get_minibuffer (minibuf_level + 1)` would.
        let minibuffer = self.edit.buffers.install_minibuffer_for_test(
            neovm_edit::buffer::MinibufferDepth::new(self.minibuffers.depth() + 1),
            minibuf_id,
        );
        let command_loop_level = self.command_loop_level();
        let entry_level = {
            let permit = self
                .minibuffers
                .prepare_entry(
                    crate::emacs_core::eval::data::minibuffer_entry::RecursiveMinibufferPolicy::Allow,
                )
                .map_err(
                    crate::emacs_core::eval::data::minibuffer_entry::MinibufferEntryRejection::into_flow,
                )?;
            let entry_level = permit.level();
            let initial = initial_input.map(
                crate::emacs_core::eval::data::minibuffer_entry::MinibufferInitialContents::at_end,
            );
            self.minibuffers.enter_with_permit(
                permit,
                minibuffer,
                command_loop_level,
                &prompt,
                initial.as_ref(),
                None,
            );
            entry_level
        };

        let frame_id = {
            let mut buffers = neovm_edit::buffer::BufferManagerMut::new(&mut self.edit.buffers);
            super::display_query_hooks::ensure_selected_frame_id(&mut self.frames, &mut buffers)
        };
        let Some(frame) = self.frames.get(frame_id) else {
            let _ = self.select_current_buffer(minibuf_id, super::BufferRecording::Recorded);
            return Ok(None);
        };
        let Some(minibuffer_window_id) = frame.minibuffer_window else {
            let _ = self.select_current_buffer(minibuf_id, super::BufferRecording::Recorded);
            return Ok(None);
        };
        let previous_selected_window = frame.selected_window;
        if frame.find_window(minibuffer_window_id).is_some() {
            // GNU minibuf.c:828 publishes set_window_buffer before normal
            // Fselect_window; no Lisp executes until this transition commits.
            self.gnu_mark_window_mode_line(minibuffer_window_id);
            if previous_selected_window != minibuffer_window_id {
                self.gnu_mark_selection(Some(previous_selected_window), minibuffer_window_id, true);
            }
        }

        {
            let mut buffers = neovm_edit::buffer::BufferManagerMut::new(&mut self.edit.buffers);
            super::display_query_hooks::remember_selected_window_point(
                &mut self.frames,
                &mut buffers,
                frame_id,
            );
        }
        if let Some(frame) = self.frames.get_mut(frame_id) {
            if let Some(window) = frame.find_window_mut(minibuffer_window_id) {
                window.set_buffer(minibuf_id);
                if let crate::emacs_core::eval::data::window_state::Window::Leaf {
                    hscroll, ..
                } = window
                {
                    *hscroll = 0;
                }
                window.set_suspend_auto_hscroll(false);
                let mut buffers = neovm_edit::buffer::BufferManagerMut::new(&mut self.edit.buffers);
                crate::emacs_core::eval::data::window_markers::attach_window_position_markers(
                    &mut buffers,
                    window,
                );
            }
            let _ = frame.select_window(minibuffer_window_id);
        }
        let _ = self.select_current_buffer(minibuf_id, super::BufferRecording::Recorded);
        crate::emacs_core::eval::data::minibuffer::MinibufferSelectedWindowUpdate::for_entry(
            entry_level,
            previous_selected_window,
            minibuffer_window_id,
        )
        .apply(&mut self.minibuffer_selected_window);
        *self.active_minibuffer_window = Some(minibuffer_window_id);
        Ok(Some(minibuffer_window_id))
    }
}
