//! New rows for the mini-window of a frame that is already on the screen.
//!
//! GNU `echo_area_display` (`src/xdisp.c`) draws a message at once: it fills
//! the mini-window's matrix and updates that one window. The rest of the
//! frame keeps what the last redisplay drew, even when the running command
//! has already changed the buffers it shows.

use crate::face::FrameFaceMap;
use crate::font::{CharFontTable, FontCatalogGeneration, ResolvedFontTable, ShapedClusterTable};
use crate::frame_glyphs::GlyphRowRole;
use crate::glyph_matrix::{
    FaceFillItem, FrameDisplayState, MatrixRow, RowDamage, WindowMatrixEntry,
};
use crate::types::FaceId;

/// The faces of an update are numbered from here. A frame numbers its own
/// faces from zero and starts again when a face definition changes, so an
/// update made after such a change could otherwise recolor the frame.
const FIRST_FACE_ID: u32 = 1 << 30;

/// Complete contents of one mini-window, with every face and font they use.
#[derive(Clone, Debug)]
pub struct MiniWindowUpdate {
    entry: WindowMatrixEntry,
    face_fills: Vec<FaceFillItem>,
    faces: FrameFaceMap,
    fonts: ResolvedFontTable,
    char_fonts: CharFontTable,
    shaped_clusters: ShapedClusterTable,
    font_catalog_generation: FontCatalogGeneration,
}

impl MiniWindowUpdate {
    /// Take the window out of STATE, which holds this window alone, and let it
    /// begin with row FIRST_ROW.
    #[must_use]
    pub fn from_state(mut state: FrameDisplayState, first_row: usize) -> Option<Self> {
        let mut entry = state.window_matrices.pop()?;
        let scrolled = entry.matrix.scroll_to_row(first_row);
        let top = entry.pixel_bounds.y;
        state.face_fills.retain_mut(|fill| {
            fill.bounds.y -= scrolled;
            fill.bounds.y >= top
        });
        let height = entry.pixel_bounds.height;
        for row in &mut entry.matrix.rows {
            if row.enabled {
                let row = MatrixRow::make_mut(row);
                if row.pixel_y >= height {
                    row.enabled = false;
                } else {
                    row.map_face_ids(update_face_id);
                }
            }
        }
        entry.matrix.ensure_hashes();
        for fill in &mut state.face_fills {
            fill.face_id = update_face_id(fill.face_id);
        }
        Some(Self {
            entry,
            face_fills: state.face_fills,
            faces: state
                .faces
                .into_iter()
                .map(|(id, mut face)| {
                    let id = update_face_id(id);
                    face.id = id;
                    (id, face)
                })
                .collect(),
            fonts: state.fonts,
            char_fonts: rekeyed(state.char_fonts),
            shaped_clusters: rekeyed(state.shaped_clusters),
            font_catalog_generation: state.font_catalog_generation,
        })
    }

    #[must_use]
    pub fn entry(&self) -> &WindowMatrixEntry {
        &self.entry
    }
}

/// The default face keeps its number: renderers size it by the frame font.
fn update_face_id(id: FaceId) -> FaceId {
    if id.get() == 0 {
        id
    } else {
        FaceId::new(FIRST_FACE_ID | id.get())
    }
}

fn rekeyed<V, S: std::hash::BuildHasher + Default>(
    table: std::collections::HashMap<FaceId, V, S>,
) -> std::collections::HashMap<FaceId, V, S> {
    table
        .into_iter()
        .map(|(id, value)| (update_face_id(id), value))
        .collect()
}

impl FrameDisplayState {
    /// Show UPDATE in place of the mini-window's rows. ON_SCREEN tells that
    /// this frame has been drawn, so that no other row needs drawing again.
    ///
    /// Returns false, and changes nothing, when the frame shows no such
    /// window or shows it somewhere else. A mini-window that has become
    /// shorter since the frame was laid out is fine: it keeps its bottom.
    pub(crate) fn replace_mini_window(
        &mut self,
        update: &MiniWindowUpdate,
        on_screen: bool,
    ) -> bool {
        let window = update.entry.window_id;
        let Some(index) = self
            .window_matrices
            .iter()
            .position(|entry| entry.window_id == window)
        else {
            return false;
        };
        let (old, new) = (
            self.window_matrices[index].pixel_bounds,
            update.entry.pixel_bounds,
        );
        if self.font_catalog_generation != update.font_catalog_generation
            || old.x != new.x
            || old.width != new.width
            || old.bottom() != new.bottom()
            || old.y > new.y
        {
            return false;
        }
        if on_screen {
            self.mark_drawn();
        }
        self.window_matrices[index] = update.entry.clone();
        self.face_fills.retain(|fill| fill.window_id != window);
        self.face_fills.extend(update.face_fills.iter().cloned());
        self.cursors.retain(|cursor| cursor.window_id != window);
        if self
            .phys_cursor
            .as_ref()
            .is_some_and(|cursor| cursor.window_id == window)
        {
            self.phys_cursor = None;
        }
        self.presented_pointer_source.forget_window(window);

        self.faces.retain(|id, _| id.get() < FIRST_FACE_ID);
        self.char_fonts.retain(|id, _| id.get() < FIRST_FACE_ID);
        self.shaped_clusters
            .retain(|id, _| id.get() < FIRST_FACE_ID);
        for (id, face) in &update.faces {
            self.faces.entry(*id).or_insert_with(|| face.clone());
        }
        for (id, font) in &update.fonts {
            self.fonts.entry(*id).or_insert_with(|| font.clone());
        }
        for (id, glyphs) in &update.char_fonts {
            self.char_fonts
                .entry(*id)
                .or_default()
                .extend(glyphs.iter().map(|(ch, glyph)| (*ch, glyph.clone())));
        }
        for (id, clusters) in &update.shaped_clusters {
            self.shaped_clusters.entry(*id).or_default().extend(
                clusters
                    .iter()
                    .map(|(text, glyphs)| (text.clone(), glyphs.clone())),
            );
        }
        true
    }

    /// Describe this frame as a repetition of itself: its text rows are
    /// already drawn, and its transitions have already started.
    fn mark_drawn(&mut self) {
        for entry in &mut self.window_matrices {
            for index in 0..entry.matrix.rows.len() {
                if entry.matrix.rows[index].role == GlyphRowRole::Text {
                    entry.matrix.set_row_damage(index, RowDamage::Reused);
                }
            }
        }
        self.transition_hints.clear();
    }
}

#[cfg(test)]
#[path = "mini_window_update/tests/mini_window_update_test.rs"]
mod tests;
