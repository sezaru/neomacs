//! Underlines, overlines and strike-through of character cells and stretches.

use super::super::vertex::RectVertex;
use super::WgpuRenderer;
use super::pointer_override::{PointerOverrideResolver, clip_new_rect_vertices};
use neomacs_display_protocol::face::{Face, FaceAttributes, UnderlinePosition, UnderlineStyle};
use neomacs_display_protocol::frame_glyphs::{DecorationKind, GlyphRole, GlyphRowRole};
use neomacs_display_protocol::types::{Color, Rect};
use neomacs_display_protocol::{FaceId, FrameGlyph, FrameGlyphBuffer, PresentedPrimitiveKind};

/// Rows of the wave below the baseline, one per column.
const WAVE: [f32; 4] = [0.0, 1.0, 2.0, 1.0];

pub(super) fn has_lines(face: &Face) -> bool {
    face.underline_style != UnderlineStyle::None
        || face
            .attributes
            .intersects(FaceAttributes::OVERLINE | FaceAttributes::STRIKE_THROUGH)
}

/// Is `glyph` the fill after a text whose lines, box and stipple end with it?
pub(super) fn is_fill_without_lines(glyph: &FrameGlyph, face: &Face) -> bool {
    face.attributes
        .contains(FaceAttributes::EXTEND_BACKGROUND_ONLY)
        && matches!(
            glyph,
            FrameGlyph::Stretch {
                glyph_role: GlyphRole::Decoration(DecorationKind::LineEndFill),
                ..
            }
        )
}

/// A cell whose face may ask for lines, in logical pixels.
#[derive(Clone, Copy, Debug)]
pub(super) struct DecoratedCell {
    pub(super) x: f32,
    pub(super) width: f32,
    pub(super) row_top: f32,
    pub(super) row_height: f32,
    pub(super) baseline: f32,
}

impl DecoratedCell {
    /// Emit the lines as rectangles whose edges lie on device pixels, so that
    /// no line is blurred or changes its thickness from one row to the next.
    pub(super) fn draw_lines(self, face: &Face, scale: f32, mut fill: impl FnMut(Rect, &Color)) {
        let snap = |value: f32| (value * scale).round();
        let left = snap(self.x);
        let right = snap(self.x + self.width);
        if right <= left {
            return;
        }
        let unit = scale.round().max(1.0);
        let top = snap(self.row_top);
        let bottom = snap(self.row_top + self.row_height).max(top + unit);
        let baseline = snap(self.baseline);
        let mut fill = |x0: f32, y0: f32, x1: f32, y1: f32, color: &Color| {
            fill(
                Rect::new(x0 / scale, y0 / scale, (x1 - x0) / scale, (y1 - y0) / scale),
                color,
            );
        };

        let color = face.underline_color.unwrap_or(face.foreground);
        match face.underline_style {
            UnderlineStyle::None => {}
            UnderlineStyle::Wave => {
                for_each_segment(left, right, unit, |column, x0, x1| {
                    let y = baseline + WAVE[column.rem_euclid(4) as usize] * unit;
                    fill(x0, y, x1, y + unit, &color);
                });
            }
            style => {
                let mut thickness = snap(face.underline_thickness.max(1) as f32).max(1.0);
                let mut y = match face.underline_placement {
                    UnderlinePosition::FontMetric {
                        offset_from_baseline,
                    } => baseline + snap(offset_from_baseline.max(1) as f32),
                    UnderlinePosition::DescentLine { pixels_above: 0 } => {
                        (bottom - thickness).max(baseline + unit)
                    }
                    UnderlinePosition::DescentLine { pixels_above } => {
                        bottom - thickness - snap(pixels_above as f32)
                    }
                };
                if bottom <= y {
                    y = bottom - unit;
                }
                thickness = thickness.min(bottom - y);
                match style {
                    UnderlineStyle::Dotted | UnderlineStyle::Dashed => {
                        let segment = if style == UnderlineStyle::Dotted {
                            thickness
                        } else {
                            thickness * 3.0
                        };
                        for_each_segment(left, right, segment, |index, x0, x1| {
                            if index % 2 == 0 {
                                fill(x0, y, x1, y + thickness, &color);
                            }
                        });
                    }
                    _ => {
                        fill(left, y, right, y + thickness, &color);
                        if style == UnderlineStyle::Double {
                            let y = y - thickness - unit;
                            fill(left, y, right, y + thickness, &color);
                        }
                    }
                }
            }
        }

        if face.attributes.contains(FaceAttributes::OVERLINE) {
            let color = face.overline_color.unwrap_or(face.foreground);
            fill(left, top, right, top + unit, &color);
        }
        if face.attributes.contains(FaceAttributes::STRIKE_THROUGH) {
            let color = face.strike_through_color.unwrap_or(face.foreground);
            let glyph_height = face.font_ascent + face.font_descent;
            let y = baseline + snap(((glyph_height - 1) / 2 - face.font_ascent) as f32);
            fill(left, y, right, y + unit, &color);
        }
    }
}

/// Split `left..right` where multiples of `segment` lie, so that the pattern
/// goes on from one cell to the next.
fn for_each_segment(left: f32, right: f32, segment: f32, mut emit: impl FnMut(i64, f32, f32)) {
    let mut index = (left / segment).floor();
    while index * segment < right {
        let start = (index * segment).max(left);
        let end = ((index + 1.0) * segment).min(right);
        emit(index as i64, start, end);
        index += 1.0;
    }
}

impl WgpuRenderer {
    /// Lines of all characters and stretches in the rows that `wanted` admits.
    /// `place` gives the distance that a glyph at `x`, `y` is moved by.
    pub(super) fn append_decorations(
        &self,
        vertices: &mut Vec<RectVertex>,
        frame: &FrameGlyphBuffer,
        pointer_override: &PointerOverrideResolver,
        wanted: impl Fn(GlyphRowRole) -> bool,
        place: impl Fn(f32, f32) -> (f32, f32),
    ) {
        if !frame.faces.values().any(has_lines) {
            return;
        }
        let mut last_face: Option<(FaceId, Option<&Face>)> = None;
        for (index, glyph) in frame.glyphs.iter().enumerate() {
            let (x, y, width, height, baseline, base_face, role, clip) = match glyph {
                FrameGlyph::Char {
                    x,
                    y,
                    width,
                    height,
                    baseline,
                    face_id,
                    row_role,
                    clip_rect,
                    ..
                } => (
                    *x, *y, *width, *height, *baseline, *face_id, *row_role, clip_rect,
                ),
                FrameGlyph::Stretch {
                    x,
                    y,
                    width,
                    height,
                    baseline_offset,
                    face_id,
                    row_role,
                    clip_rect,
                    ..
                } => (
                    *x,
                    *y,
                    *width,
                    *height,
                    *y + *baseline_offset,
                    *face_id,
                    *row_role,
                    clip_rect,
                ),
                _ => continue,
            };
            let mut decorated = |face_id: FaceId| match last_face {
                Some((last, face)) if last == face_id => face,
                _ => {
                    let face = frame.faces.get(&face_id).filter(|face| has_lines(face));
                    last_face = Some((face_id, face));
                    face
                }
            };
            if (decorated(base_face).is_none()
                && pointer_override
                    .transient_face(PresentedPrimitiveKind::Glyph, index)
                    .is_none())
                || !wanted(role)
            {
                continue;
            }
            let (dx, dy) = place(x, y);
            let cell = DecoratedCell {
                x: x + dx,
                width,
                row_top: y + dy,
                row_height: height,
                baseline: baseline + dy,
            };
            for paint in pointer_override.face_paints(
                index,
                base_face,
                Rect::new(x, y, width, height),
                clip.as_ref(),
            ) {
                let Some(face) =
                    decorated(paint.face_id()).filter(|face| !is_fill_without_lines(glyph, face))
                else {
                    continue;
                };
                let start = vertices.len();
                cell.draw_lines(face, self.scale_factor, |rect, color| {
                    self.add_rect(vertices, rect.x, rect.y, rect.width, rect.height, color);
                });
                let clip = paint
                    .clip()
                    .map(|clip| Rect::new(clip.x + dx, clip.y + dy, clip.width, clip.height));
                clip_new_rect_vertices(vertices, start, clip.as_ref());
            }
        }
    }
}

#[cfg(test)]
#[path = "decorations/tests/decorations_test.rs"]
mod tests;
