//! Where a frame's rarer glyphs are, so that a layer that needs only those does
//! not walk every character of the frame.

use neomacs_display_protocol::frame_glyphs::{FrameGlyph, FrameGlyphBuffer};

#[derive(Debug, Default, PartialEq)]
pub(super) struct GlyphCensus {
    /// Indices of everything that is not a character, in frame order.
    pub(super) non_chars: Vec<usize>,
    /// Indices of the characters in chrome rows, in frame order.
    pub(super) chrome_chars: Vec<usize>,
    pub(super) chars: usize,
    pub(super) composed_chars: usize,
    /// Whether the frame has an image, a video, a web view or a surface.
    pub(super) has_inline_media: bool,
}

impl GlyphCensus {
    pub(super) fn of(frame: &FrameGlyphBuffer) -> Self {
        let mut census = Self::default();
        for (index, glyph) in frame.glyphs.iter().enumerate() {
            if let FrameGlyph::Char {
                composed, row_role, ..
            } = glyph
            {
                census.chars += 1;
                census.composed_chars += usize::from(composed.is_some());
                if row_role.is_chrome() {
                    census.chrome_chars.push(index);
                }
                continue;
            }
            census.non_chars.push(index);
            census.has_inline_media |= matches!(
                glyph,
                FrameGlyph::Image { .. }
                    | FrameGlyph::Video { .. }
                    | FrameGlyph::Xwidget { .. }
                    | FrameGlyph::Surface { .. }
            );
        }
        census
    }

    pub(super) fn non_chars<'a>(
        &'a self,
        frame: &'a FrameGlyphBuffer,
    ) -> impl Iterator<Item = (usize, &'a FrameGlyph)> {
        self.non_chars
            .iter()
            .filter_map(|&index| Some((index, frame.glyphs.get(index)?)))
    }

    pub(super) fn chrome_chars<'a>(
        &'a self,
        frame: &'a FrameGlyphBuffer,
    ) -> impl Iterator<Item = (usize, &'a FrameGlyph)> {
        self.chrome_chars
            .iter()
            .filter_map(|&index| Some((index, frame.glyphs.get(index)?)))
    }
}

#[cfg(test)]
#[path = "glyph_census/tests/glyph_census_test.rs"]
mod tests;
