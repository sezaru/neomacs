//! Position queries that need no rows because the position is out of reach.
//!
//! GNU's `pos_visible_p` moves over the window's lines to learn that a position
//! further down is not among them. Modes ask that about the end of the buffer
//! on every command, to keep the end in view or to load more text. Every
//! displayed newline ends a row, and a row is at least as tall as the font of
//! its newline, so the newlines of one window's worth of text answer the
//! question.

use super::LayoutEngine;
use super::plain_rows::display_table_keeps;
use crate::display_property::DisplayPropertyTarget;
use crate::neovm_bridge::{
    BorrowedLayoutBuffer, LayoutCharPropertyLookup, LayoutVar, RustBufferAccess,
    resolve_single_layout_var,
};
use neovm_core::emacs_core::{Context, Value};
use neovm_core::window::{
    FrameId, Window, WindowDisplaySnapshot, WindowId, WindowLayoutQuery, WindowLayoutQueryScope,
};

/// A text in the window may use a font smaller than any opened so far.
const SMALLER_FONT_ALLOWANCE: f32 = 2.0;

/// How much text is worth reading instead of laying out the window.
const SCAN_LIMIT_BYTES: usize = 1 << 20;

impl LayoutEngine {
    pub(super) fn try_far_position(
        &mut self,
        evaluator: &Context,
        frame_id: FrameId,
        window_id: WindowId,
        scope: WindowLayoutQueryScope,
    ) -> Option<WindowLayoutQuery> {
        let WindowLayoutQueryScope::Position { target } = scope else {
            return None;
        };
        let frame = evaluator.frame_manager().get(frame_id)?;
        if frame.minibuffer_window == Some(window_id) {
            return None;
        }
        let font_height = frame.layout_inputs().smallest_opened_font_height?.max(1) as f32;
        let Window::Leaf {
            buffer_id,
            window_start,
            bounds,
            vscroll,
            display,
            ..
        } = frame.find_window(window_id)?
        else {
            return None;
        };
        let buffer = evaluator.buffer_manager().get(*buffer_id)?;
        let vars = evaluator.variables();
        let unset = |var| resolve_single_layout_var(buffer, vars, var).is_none_or(|v| v.is_nil());
        let newline = 0x0A..=0x0A;
        if !unset(LayoutVar::SelectiveDisplay)
            || !display_table_keeps(
                buffer,
                display.display_table,
                vars,
                evaluator.symbol_mode(),
                newline,
            )
        {
            return None;
        }
        let accessible = buffer.accessible_emacs_byte_region();
        let start = accessible.clamp(buffer.lisp_pos_to_emacs_byte_pos(*window_start));
        let target_byte = accessible.clamp(buffer.lisp_pos_to_emacs_byte_pos(target));
        let height = bounds.height + vscroll.unsigned_abs() as f32;
        if target_byte.get().saturating_sub(start.get()) < (height / frame.char_height) as usize {
            return None;
        }
        // A composition ends at a newline at the latest.
        let view = BorrowedLayoutBuffer::for_window_with_symbols(
            buffer,
            vars,
            buffer.emacs_byte_pos_to_char_pos_clamped(start),
            0,
            DisplayPropertyTarget::Graphical,
            evaluator.symbol_mode(),
        )
        .without_automatic_compositions();
        let line_height = LayoutCharPropertyLookup::new(
            &view,
            Value::from_sym_id(crate::fixed_symbols::LINE_HEIGHT.id()),
        );
        let face = LayoutCharPropertyLookup::new(&view, Value::symbol(crate::fixed_symbols::FACE));
        let default_height = unset(LayoutVar::FaceRemappingAlist)
            .then_some(frame.char_height)
            .filter(|height| *height >= font_height);
        let mut remaining = height;
        RustBufferAccess::new(&view).find_preserved_newline_within(
            start.get() as i64,
            target_byte.get().min(start.get() + SCAN_LIMIT_BYTES) as i64,
            |newline| {
                // It can make the row lower than its font.
                if line_height
                    .overlay_or_text_value_at(&view, newline, Some(window_id.0))
                    .is_some_and(|value| value.is_truthy())
                {
                    return false;
                }
                let plain = default_height.filter(|_| {
                    face.overlay_or_text_value_at(&view, newline, Some(window_id.0))
                        .is_none()
                });
                remaining -= plain.unwrap_or(font_height / SMALLER_FONT_ALLOWANCE);
                remaining < 0.0
            },
        )?;
        #[cfg(test)]
        {
            self.far_position_hits += 1;
        }
        Some(WindowLayoutQuery::new(
            *window_start,
            Some(WindowDisplaySnapshot::gui_row_geometry_only(
                window_id,
                Vec::new(),
            )),
        ))
    }
}
