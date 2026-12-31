//! Line numbers of the rows that are kept from an earlier frame.
//!
//! Every relative line number depends on point, and a new line above a row
//! changes its absolute one, yet the text next to them stays. A retained
//! window remembers the line that each row belongs to, so kept rows only get
//! new digits. The old and the new line of point show their number in another
//! face and are laid out again.

use super::{EditReplayPositions, LookDamage, RetainedWindowKey, RetainedWindowMatrix};
use crate::display_row::source_render::fit_padding_to_extent;
use crate::display_row::walk_state::{LineNumberFieldLayout, LineNumberTextPrefix};
use crate::neovm_bridge::{LayoutBufferView, RustBufferAccess};
use crate::scroll_policy::LineText;
use neomacs_display_protocol::face::Face;
use neomacs_display_protocol::glyph_matrix::{
    Glyph, GlyphArea, GlyphMatrix, GlyphRow, GlyphType, MatrixRow,
};
use neomacs_display_protocol::types::FaceId;
use neovm_core::buffer::Buffer;

/// The line that holds point. Its number is counted from the start of the
/// buffer, whatever part of it is accessible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PointLine {
    number: i64,
    start: i64,
    /// Position of its newline, or the end of the accessible text.
    end: i64,
}

impl PointLine {
    fn at<B: LayoutBufferView>(access: &RustBufferAccess<'_, B>, point: i64) -> Self {
        let byte = access.charpos_to_bytepos(point);
        let (begv, zv) = (access.begv(), access.zv());
        let start = access
            .last_newline_before(begv, byte)
            .map_or(begv, |newline| newline + 1);
        let (end, newlines) = access.after_nth_newline(byte, zv, 1);
        Self {
            number: access.count_lines(0, byte),
            start: access.bytepos_to_charpos(start),
            end: access.bytepos_to_charpos(end) - newlines as i64,
        }
    }
}

/// The advances of the digits seen so far in each face of a line number.
#[derive(Clone, Debug, Default, PartialEq)]
struct DigitWidths(Vec<(FaceId, [Option<f32>; 10])>);

impl DigitWidths {
    fn of(&self, face: FaceId) -> Option<&[Option<f32>; 10]> {
        let (_, widths) = self.0.iter().find(|(known, _)| *known == face)?;
        Some(widths)
    }

    fn note(&mut self, glyph: &Glyph) {
        let Some(digit) = digit_of(glyph) else {
            return;
        };
        let index = self
            .0
            .iter()
            .position(|(face, _)| *face == glyph.face_id)
            .unwrap_or_else(|| {
                self.0.push((glyph.face_id, [None; 10]));
                self.0.len() - 1
            });
        self.0[index].1[digit] = Some(glyph.pixel_width);
    }

    fn know(&self, face: FaceId, number: i64) -> bool {
        self.of(face).is_some_and(|widths| {
            number
                .unsigned_abs()
                .to_string()
                .bytes()
                .all(|digit| widths[usize::from(digit - b'0')].is_some())
        })
    }
}

fn digit_of(glyph: &Glyph) -> Option<usize> {
    match glyph.glyph_type {
        GlyphType::Char { ch } => ch.to_digit(10).map(|digit| digit as usize),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ShownRow {
    /// Its first character.
    start: usize,
    line: i64,
    /// The face of its number, `None` when it shows none.
    face: Option<FaceId>,
}

/// The lines that the rows of a window showed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ShownLineNumbers {
    rows: Vec<ShownRow>,
    last_end: i64,
    columns: usize,
    point: PointLine,
    digits: DigitWidths,
}

impl ShownLineNumbers {
    /// `previous` are the line numbers of the last frame, when its faces are
    /// still the same.
    pub(crate) fn capture(
        matrix: &GlyphMatrix,
        columns: usize,
        point: i64,
        buffer: &Buffer,
        previous: Option<&Self>,
    ) -> Option<Self> {
        let access = RustBufferAccess::new(buffer);
        let mut lines = LineCounter::new(&access);
        let mut digits = previous.map_or_else(DigitWidths::default, |shown| shown.digits.clone());
        let mut rows: Vec<ShownRow> = Vec::with_capacity(matrix.rows.len());
        let mut last_end = 0;
        for row in &matrix.rows {
            if !row.enabled || RetainedWindowMatrix::is_chrome_role(row.role) {
                continue;
            }
            let number = row.glyphs[GlyphArea::Text.index()].iter().take(columns);
            number.clone().for_each(|glyph| digits.note(glyph));
            let start = row.start_charpos;
            if rows.last().is_some_and(|above| start < above.start) {
                return None;
            }
            rows.push(ShownRow {
                start,
                line: lines.line_at(start as i64),
                face: number
                    .clone()
                    .find(|glyph| digit_of(glyph).is_some())
                    .map(|glyph| glyph.face_id),
            });
            last_end = row.end_charpos as i64;
        }
        Some(Self {
            rows,
            last_end,
            columns,
            point: PointLine::at(&access, point),
            digits,
        })
    }

    fn line_at(&self, start: usize) -> Option<i64> {
        let index = self.rows.partition_point(|row| row.start < start);
        self.rows
            .get(index)
            .filter(|row| row.start == start)
            .map(|row| row.line)
    }

    /// Whether the rows still show the right numbers, in an unchanged text.
    pub(crate) fn fit_point(&self, buffer: &Buffer, key: &RetainedWindowKey) -> bool {
        PointLine::at(&RustBufferAccess::new(buffer), key.point) == self.point
    }

    /// Whether every row stays as tall when point is at `point`, although other
    /// lines then show their number in the face of point's line.
    pub(crate) fn keep_heights_for_point<'face>(
        &self,
        buffer: &Buffer,
        point: i64,
        face_of: impl Fn(FaceId) -> Option<&'face Face>,
    ) -> bool {
        let now = PointLine::at(&RustBufferAccess::new(buffer), point);
        if (now.number, now.start) == (self.point.number, self.point.start) {
            return true;
        }
        let height = |face: &'face Face| {
            (
                face.font_ascent,
                face.font_descent,
                face.font_size.to_bits(),
                &face.font_family,
            )
        };
        let (mut of_point, mut of_others) = (None, None);
        for row in &self.rows {
            let Some(id) = row.face else {
                continue;
            };
            let Some(face) = face_of(id) else {
                return false;
            };
            let known = if row.line == self.point.number {
                &mut of_point
            } else {
                &mut of_others
            };
            if known.is_some_and(|known| known != height(face)) {
                return false;
            }
            *known = Some(height(face));
        }
        of_point.is_some() && of_point == of_others
    }

    /// How the line of point changed since these rows were laid out, in
    /// positions of the new text. Numbers count from point if `relative`.
    pub(crate) fn point_line_change(
        &self,
        buffer: &Buffer,
        point: i64,
        window_start: i64,
        relative: bool,
        edit: Option<EditReplayPositions>,
    ) -> PointLineChange {
        let now = PointLine::at(&RustBufferAccess::new(buffer), point);
        let was = self.point;
        // Without an edit no position is inside of one.
        let edit = edit.unwrap_or(EditReplayPositions::new(-1, -1, 0));
        let moved = |old: i64| {
            if old < edit.start() {
                old
            } else {
                old.max(edit.end_old()) + edit.delta()
            }
        };
        let touched = (edit.start()..=edit.end_old()).contains(&was.start);
        if !touched && moved(was.start) == now.start && was.number == now.number {
            return PointLineChange::None;
        }
        // After an edit the lines below it may have other numbers. Those are
        // not known here.
        if relative
            && edit.delta() == 0
            && self.rows.iter().any(|row| {
                row.line != was.number
                    && row.line != now.number
                    && row
                        .face
                        .is_some_and(|face| !self.digits.know(face, row.line - now.number))
            })
        {
            return PointLineChange::UnknownDigits;
        }
        let was_start = was.start.min(moved(was.start));
        let shown = window_start..=moved(self.last_end);
        let rows = [(was_start, moved(was.end)), (now.start, now.end)]
            .into_iter()
            .filter(|(start, end)| end >= shown.start() && start <= shown.end())
            .map(|(start, end)| LookDamage::new(start, end, false))
            .reduce(LookDamage::union);
        PointLineChange::Rows(rows)
    }
}

/// What moving point does to the line numbers of the rows that stay.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PointLineChange {
    /// The same line has the same number.
    None,
    /// These rows show their number in another face.
    Rows(Option<LookDamage>),
    /// Some row needs a digit of unknown width.
    UnknownDigits,
}

/// Counts lines from the start of the buffer, cheaply for ascending positions.
struct LineCounter<'a, 'buffer, B: LayoutBufferView> {
    access: &'a RustBufferAccess<'buffer, B>,
    byte: i64,
    line: i64,
}

impl<'a, 'buffer, B: LayoutBufferView> LineCounter<'a, 'buffer, B> {
    fn new(access: &'a RustBufferAccess<'buffer, B>) -> Self {
        Self {
            access,
            byte: 0,
            line: 0,
        }
    }

    fn line_at(&mut self, position: i64) -> i64 {
        let byte = self.access.charpos_to_bytepos(position);
        if byte < self.byte {
            (self.byte, self.line) = (0, 0);
        }
        self.line += self.access.count_lines(self.byte, byte);
        self.byte = byte;
        self.line
    }
}

/// What the kept rows of a replay showed as line numbers.
#[derive(Clone, Debug)]
pub(crate) struct KeptLineNumbers {
    pub(super) shown: std::sync::Arc<ShownLineNumbers>,
    /// The text that changed since then.
    pub(super) edit: Option<EditReplayPositions>,
}

impl KeptLineNumbers {
    pub(crate) fn fit(&self, field: LineNumberFieldLayout) -> bool {
        usize::try_from(field.columns()) == Ok(self.shown.columns)
    }

    /// Give the kept rows their new numbers. `prefix` makes the number of a
    /// line, both counted from the start of the buffer, for a line of point.
    /// Returns the matrix rows that changed, or `None` when a row shows
    /// something else than expected or needs another face.
    pub(crate) fn renumber<B: LayoutBufferView>(
        &self,
        rows: &mut [(usize, MatrixRow)],
        access: &RustBufferAccess<'_, B>,
        point: i64,
        field: LineNumberFieldLayout,
        prefix: impl Fn(i64, i64) -> LineNumberTextPrefix,
    ) -> Option<Vec<usize>> {
        let columns = self.shown.columns;
        let point_line = PointLine::at(access, point).number;
        let end = access.bytepos_to_charpos(access.zv());
        let mut lines = LineCounter::new(access);
        let mut changed = Vec::new();
        for (index, row) in rows {
            if RetainedWindowMatrix::is_chrome_role(row.role) {
                continue;
            }
            let start = row.start_charpos as i64;
            let old_start = match self.edit {
                Some(edit) if start >= edit.start() => {
                    (start >= edit.end_new()).then_some(start - edit.delta())?
                }
                _ => start,
            };
            let was_line = self.shown.line_at(usize::try_from(old_start).ok()?)?;
            let line = lines.line_at(start);
            let Some(shown) = row.glyphs[GlyphArea::Text.index()].get(..columns) else {
                if row.displays_text {
                    return None;
                }
                continue;
            };
            let blank = shown
                .iter()
                .all(|glyph| matches!(glyph.glyph_type, GlyphType::Char { ch: ' ' }));
            if blank {
                let was_current = was_line == self.shown.point.number;
                if (row.displays_text || start == end) && was_current != (line == point_line) {
                    return None;
                }
                continue;
            }
            let was = prefix(was_line, self.shown.point.number);
            let now = prefix(line, point_line);
            if was.face() != now.face() || !shows(shown, &was.padded_text()) {
                return None;
            }
            let text = now.padded_text();
            if shows(shown, &text) {
                continue;
            }
            let mut renumbered = GlyphRow::clone(row);
            let glyphs = &mut renumbered.glyphs[GlyphArea::Text.index()][..columns];
            if !self.write_number(glyphs, &text, field) {
                return None;
            }
            if renumbered.hash != 0 {
                renumbered.hash = renumbered.compute_hash();
            }
            *row = MatrixRow::new(renumbered);
            changed.push(*index);
        }
        Some(changed)
    }

    fn write_number(&self, glyphs: &mut [Glyph], text: &str, field: LineNumberFieldLayout) -> bool {
        if text.chars().count() != glyphs.len() || glyphs.iter().any(|glyph| glyph.padding) {
            return false;
        }
        for (glyph, ch) in glyphs.iter_mut().zip(text.chars()) {
            glyph.glyph_type = GlyphType::Char { ch };
            if let Some(digit) = digit_of(glyph) {
                let widths = self.shown.digits.of(glyph.face_id);
                let Some(width) = widths.and_then(|widths| widths[digit]) else {
                    return false;
                };
                glyph.pixel_width = width;
            }
        }
        fit_padding_to_extent(glyphs, field.extent().get())
    }
}

fn shows(glyphs: &[Glyph], text: &str) -> bool {
    let mut text = text.chars();
    glyphs
        .iter()
        .all(|glyph| matches!(glyph.glyph_type, GlyphType::Char { ch } if text.next() == Some(ch)))
        && text.next().is_none()
}
