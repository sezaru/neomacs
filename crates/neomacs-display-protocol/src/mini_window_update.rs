//! New rows for the mini-window of a frame that is already on the screen.
//!
//! GNU `echo_area_display` (`src/xdisp.c`) draws a message at once: it fills
//! the mini-window's matrix and updates that one window. The rest of the
//! frame keeps what the last redisplay drew, even when the running command
//! has already changed the buffers it shows.

use crate::face::FrameFaceMap;
use crate::font::{
    CharFontTable, FontCatalogGeneration, ResolvedCharGlyph, ResolvedFontTable, ShapedClusterTable,
};
use crate::frame_glyphs::{GlyphRowRole, PresentedWindowGeometry};
use crate::glyph_matrix::{
    FaceFillItem, FrameDisplayState, Glyph, GlyphProvenance, GlyphType, MatrixRow, RowDamage,
    WindowMatrixEntry,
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
        let mut matrix = entry.matrix.edit();
        let scrolled = matrix.scroll_to_row(first_row);
        let top = entry.pixel_bounds.y;
        state.face_fills.retain_mut(|fill| {
            fill.bounds.y -= scrolled;
            fill.bounds.y >= top
        });
        let height = entry.pixel_bounds.height;
        for row in &mut matrix.rows {
            if row.enabled {
                let row = MatrixRow::make_mut(row);
                if row.pixel_y >= height {
                    row.enabled = false;
                } else {
                    row.map_face_ids(update_face_id);
                }
            }
        }
        matrix.ensure_hashes();
        drop(matrix);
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

    #[must_use]
    pub fn char_fonts(&self) -> &CharFontTable {
        &self.char_fonts
    }

    #[must_use]
    pub fn fonts(&self) -> &ResolvedFontTable {
        &self.fonts
    }
}

/// Printable ASCII, the characters a [`PlainLine`] may hold.
fn plain_character(ch: char) -> Option<usize> {
    (' '..='~').contains(&ch).then_some(ch as usize)
}

/// How a character of a [`PlainLine`] looks.
#[derive(Clone, Copy, Debug)]
struct PlainGlyph {
    width: f32,
    font: Option<ResolvedCharGlyph>,
}

/// A mini-window that shows one line of printable ASCII in one face. The next
/// line of that kind differs from it only in its characters, so it needs no
/// layout once each of them has been seen.
///
/// The caller has to know that nothing else changed what the window shows, and
/// that no rule displays some of these characters in another way.
#[derive(Clone, Debug)]
pub struct PlainLine {
    /// What shows the line, without `char_fonts`.
    update: MiniWindowUpdate,
    /// The fonts of the blanks behind the line.
    end_fonts: CharFontTable,
    row: usize,
    start: usize,
    len: usize,
    seen: [Option<PlainGlyph>; 128],
}

impl PlainLine {
    /// UPDATE as such a line, if TEXT is all it shows.
    #[must_use]
    pub fn new(update: &MiniWindowUpdate, text: &str) -> Option<Self> {
        if !update.shaped_clusters.is_empty() {
            return None;
        }
        let mut rows = update.entry.matrix.rows.iter().enumerate();
        let (index, row) = rows.find(|(_, row)| row.enabled)?;
        if rows.any(|(_, row)| row.enabled)
            || row.role != GlyphRowRole::Text
            || row.reversed_p
            || row.continued
            || !row.pointer_appearances().is_empty()
        {
            return None;
        }
        let [left, glyphs, right] = &row.glyphs;
        let len = text.len();
        let (line, end) = glyphs.split_at_checked(len)?;
        let first = line.first()?;
        let start = first.provenance.buffer_charpos()?;
        let font = |face: FaceId, ch| update.char_fonts.get(&face)?.get(&ch).copied();
        let mut seen: [Option<PlainGlyph>; 128] = [None; 128];
        for (offset, (glyph, ch)) in line.iter().zip(text.chars()).enumerate() {
            let known = &mut seen[plain_character(ch)?];
            let expected = Glyph {
                pixel_width: known.map_or(glyph.pixel_width, |known| known.width),
                provenance: GlyphProvenance::buffer(start + offset),
                glyph_type: GlyphType::Char { ch },
                ..first.clone()
            };
            if *glyph != expected {
                return None;
            }
            *known = Some(PlainGlyph {
                width: glyph.pixel_width,
                font: font(first.face_id, ch),
            });
        }
        let blank = |glyph: &Glyph| glyph.glyph_type == GlyphType::Char { ch: ' ' };
        if !left.is_empty() || !right.is_empty() || !end.iter().all(blank) {
            return None;
        }
        let mut end_fonts = CharFontTable::default();
        for glyph in end {
            if let Some(font) = font(glyph.face_id, ' ') {
                end_fonts
                    .entry(glyph.face_id)
                    .or_default()
                    .insert(' ', font);
            }
        }
        let known = |face: FaceId, ch| {
            face == first.face_id && plain_character(ch).is_some_and(|index| seen[index].is_some())
                || end_fonts
                    .get(&face)
                    .is_some_and(|fonts| fonts.contains_key(&ch))
        };
        let complete = update
            .char_fonts
            .iter()
            .all(|(face, fonts)| fonts.keys().all(|ch| known(*face, *ch)));
        complete.then(|| Self {
            update: MiniWindowUpdate {
                char_fonts: CharFontTable::default(),
                ..update.clone()
            },
            end_fonts,
            row: index,
            start,
            len,
            seen,
        })
    }

    #[must_use]
    pub fn font_catalog_generation(&self) -> FontCatalogGeneration {
        self.update.font_catalog_generation
    }

    /// Adopt the characters that OTHER, a line in the same window, has seen.
    pub fn adopt_characters(&mut self, other: &Self) {
        for (known, seen) in self.seen.iter_mut().zip(other.seen) {
            *known = known.or(seen);
        }
        for (id, font) in &other.update.fonts {
            self.update.fonts.entry(*id).or_insert_with(|| font.clone());
        }
    }

    /// The update that shows TEXT, or nothing if it does not follow from this
    /// line: a character has not been seen, or the text could reach the edge.
    #[must_use]
    pub fn with_text(&self, text: &str) -> Option<MiniWindowUpdate> {
        let shown = &self.update.entry.matrix.rows[self.row];
        let (line, end) = shown.glyphs[1].split_at(self.len);
        let mut width = 0.0;
        let mut glyphs = Vec::with_capacity(text.len() + end.len());
        let mut char_fonts = self.end_fonts.clone();
        let mut fonts = char_fonts.remove(&line[0].face_id).unwrap_or_default();
        for (offset, ch) in text.chars().enumerate() {
            let known = self.seen[plain_character(ch)?]?;
            if let Some(font) = known.font {
                fonts.insert(ch, font);
            }
            let glyph = Glyph {
                glyph_type: GlyphType::Char { ch },
                provenance: GlyphProvenance::buffer(self.start + offset),
                pixel_width: known.width,
                ..line[0].clone()
            };
            width += glyph.pixel_width;
            glyphs.push(glyph);
        }
        let room = self.update.entry.text_pixel_bounds.width;
        let widths = self.seen.iter().flatten().map(|known| known.width);
        let widest = widths.fold(1.0, f32::max);
        if glyphs.is_empty()
            || width + widest * (end.len() + 1) as f32 > room
            || glyphs.len() + end.len() >= self.update.entry.matrix.ncols
        {
            return None;
        }
        let moved = |position: usize| {
            if position < self.start + self.len {
                position
            } else {
                position - self.len + text.len()
            }
        };
        glyphs.extend(end.iter().cloned().map(|mut glyph| {
            glyph.provenance = match glyph.provenance {
                GlyphProvenance::Buffer { charpos } => GlyphProvenance::buffer(moved(charpos)),
                other => other,
            };
            glyph
        }));
        if !fonts.is_empty() {
            char_fonts.insert(line[0].face_id, fonts);
        }
        let mut update = MiniWindowUpdate {
            char_fonts,
            ..self.update.clone()
        };
        let mut matrix = update.entry.matrix.edit();
        let row = MatrixRow::make_mut(&mut matrix.rows[self.row]);
        row.glyphs[1] = glyphs;
        row.end_charpos = moved(row.end_charpos);
        row.hash = 0;
        matrix.ensure_hashes();
        drop(matrix);
        Some(update)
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
        let old_text = self.window_matrices[index].text_area_clip_rect();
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
        if old != new || old_text != update.entry.text_area_clip_rect() {
            self.shorten_window_regions(index);
        }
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

    /// Move the regions of a window to where its rows at INDEX are now.
    fn shorten_window_regions(&mut self, index: usize) {
        let entry = &self.window_matrices[index];
        let (window, outer) = (entry.window_id, entry.pixel_bounds);
        let text_body = entry.text_area_clip_rect();
        let mut infos = self.window_infos.iter_mut();
        let Some(info) = infos.find(|info| info.window_id == window) else {
            return;
        };
        info.bounds = outer;
        match &mut info.geometry {
            PresentedWindowGeometry::Complete { regions, .. } => {
                *regions = regions.shortened(outer, text_body);
                self.presented_hit_index.shorten_window(window, regions);
            }
            PresentedWindowGeometry::Skipped { outer: shown, .. } => *shown = outer,
        }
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
