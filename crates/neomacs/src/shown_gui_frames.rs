//! The last presentation submitted for each graphical frame.
//!
//! A message is drawn into the frame that is on the screen, so its newest
//! presentation has to be at hand between two passes. A pass takes the entry
//! of a frame before it lays the frame out: rows shared with nobody are
//! changed in place.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use neomacs_display_protocol::SealedFramePresentation;
use neomacs_display_protocol::mini_window_update::MiniWindowUpdate;
use neomacs_display_runtime::thread_comm::{FrameSender, MiniWindowSubmission};
use neovm_core::emacs_core::Context;
use neovm_core::window::FrameId;

#[derive(Default)]
pub(crate) struct ShownGuiFrames(RefCell<HashMap<FrameId, Arc<SealedFramePresentation>>>);

impl ShownGuiFrames {
    /// Take what FRAME shows, until a layout has produced something newer.
    pub(crate) fn take(&self, frame: FrameId) -> TakenFrame<'_> {
        TakenFrame {
            frames: self,
            frame,
            presentation: self.0.borrow_mut().remove(&frame),
        }
    }

    pub(crate) fn forget_dead_frames(&self, evaluator: &Context) {
        self.0
            .borrow_mut()
            .retain(|&frame, _| evaluator.frame_manager().get(frame).is_some());
    }

    /// Submit FRAME again with UPDATE in its mini-window. Returns whether the
    /// renderer has to be told that a frame is waiting.
    pub(crate) fn update_mini_window(
        &self,
        frame_tx: &FrameSender,
        frame: FrameId,
        update: &MiniWindowUpdate,
    ) -> bool {
        self.0.borrow_mut().get_mut(&frame).is_some_and(|latest| {
            frame_tx.submit_mini_window(latest, update) == Ok(MiniWindowSubmission::Queued)
        })
    }
}

/// Puts back what the frame showed unless something newer replaced it.
pub(crate) struct TakenFrame<'a> {
    frames: &'a ShownGuiFrames,
    frame: FrameId,
    presentation: Option<Arc<SealedFramePresentation>>,
}

impl TakenFrame<'_> {
    pub(crate) fn replace_with(mut self, presentation: Arc<SealedFramePresentation>) {
        self.presentation = None;
        self.frames.0.borrow_mut().insert(self.frame, presentation);
    }
}

impl Drop for TakenFrame<'_> {
    fn drop(&mut self) {
        if let Some(presentation) = self.presentation.take() {
            self.frames
                .0
                .borrow_mut()
                .entry(self.frame)
                .or_insert(presentation);
        }
    }
}
