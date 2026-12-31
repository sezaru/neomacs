//! Messages of one line of printable ASCII.
//!
//! A command that reports its progress sends hundreds of them. After the first
//! one has been laid out, the rows of the next follow from its characters.

use super::{LayoutEngine, plain_rows};
use neomacs_display_protocol::glyph_matrix::FrameDisplayState;
use neomacs_display_protocol::mini_window_update::{MiniWindowUpdate, PlainLine};
use neovm_core::emacs_core::Context;
use neovm_core::emacs_core::eval::RedisplayMiniGeometryRequest;
use neovm_core::window::display::WindowDisplayContextExt;
use neovm_core::window::{WindowDisplaySnapshotFreshness, WindowLayoutQuery};

/// A message that a mini-window is about to show.
pub(super) struct PlainMessage {
    text: String,
    inputs: WindowDisplaySnapshotFreshness,
}

impl PlainMessage {
    /// The message of REQUEST, unless it takes a layout to know how it looks.
    pub(super) fn read(evaluator: &Context, request: RedisplayMiniGeometryRequest) -> Option<Self> {
        let window = evaluator
            .frame_manager()
            .get(request.frame)?
            .find_window(request.window)?;
        let buffer = evaluator.buffer_manager().get(request.buffer)?;
        Some(Self {
            text: plain_rows::plain_line_text(evaluator, buffer, window)?,
            inputs: evaluator.window_display_snapshot_freshness(
                request.frame,
                request.window,
                request.buffer,
            )?,
        })
    }
}

/// What the layout of a whole mini-window has found.
pub(super) struct MiniWindowWalk {
    pub(super) query: WindowLayoutQuery,
    pub(super) rows: Option<FrameDisplayState>,
    pub(super) height: Option<f32>,
    /// No Lisp code took part.
    pub(super) pure: bool,
}

/// The last message that was laid out, with the height it needs.
pub(super) struct ShownPlainMessage {
    line: PlainLine,
    inputs: WindowDisplaySnapshotFreshness,
    height: f32,
}

impl LayoutEngine {
    /// The rows of MESSAGE and its height, if they follow from the last message
    /// and are at most MAX_HEIGHT tall.
    pub(super) fn follow_plain_message(
        &self,
        message: &PlainMessage,
        max_height: f32,
    ) -> Option<(MiniWindowUpdate, f32)> {
        let shown = self.plain_message.as_ref()?;
        let same_fonts = self.fonts.visible().is_none_or(|fonts| {
            fonts.font_catalog_generation() == shown.line.font_catalog_generation()
        });
        if !same_fonts
            || shown.height > max_height
            || !shown.inputs.same_but_for_text(&message.inputs)
        {
            return None;
        }
        Some((shown.line.with_text(&message.text)?, shown.height))
    }

    /// Let the next messages follow from MESSAGE, which UPDATE shows.
    pub(super) fn remember_plain_message(
        &mut self,
        message: PlainMessage,
        update: &MiniWindowUpdate,
        height: f32,
    ) {
        let Some(mut line) = PlainLine::new(update, &message.text) else {
            return;
        };
        if let Some(known) = &self.plain_message
            && known.inputs.same_but_for_text(&message.inputs)
        {
            line.adopt_characters(&known.line);
        }
        self.plain_message = Some(ShownPlainMessage {
            line,
            inputs: message.inputs,
            height,
        });
    }
}
