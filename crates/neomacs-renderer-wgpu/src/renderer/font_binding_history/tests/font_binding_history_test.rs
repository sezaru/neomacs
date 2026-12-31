use super::*;
use neomacs_display_protocol::font::{CharFontTable, ResolvedFontTable, ResolvedGlyphId};
use neomacs_display_protocol::{Face, FrameFaceMap};

#[derive(Default)]
struct Tables {
    faces: FrameFaceMap,
    fonts: ResolvedFontTable,
    chars: CharFontTable,
    clusters: ShapedClusterTable,
}

impl Tables {
    fn with_glyphs(glyphs: &[(char, u32)]) -> Self {
        let mut tables = Self::default();
        for (ch, glyph) in glyphs {
            tables.chars.entry(FaceId::new(7)).or_default().insert(
                *ch,
                ResolvedCharGlyph {
                    resolved_font_id: ResolvedFontId(1),
                    glyph_id: ResolvedGlyphId::new(*glyph),
                    advance_px: 8.0,
                },
            );
        }
        tables
    }

    fn with_primary_font(font: u32) -> Self {
        let mut face = Face::new(FaceId::new(7));
        face.default_resolved_font_id = Some(ResolvedFontId(font));
        let mut tables = Self::default();
        tables.faces.insert(face.id, face);
        tables
    }

    fn bindings(&self) -> FrameFontBindings<'_> {
        FrameFontBindings {
            catalog_generation: Default::default(),
            desktop_font_render_options: None,
            faces: &self.faces,
            fonts: &self.fonts,
            char_fonts: &self.chars,
            shaped_clusters: &self.clusters,
        }
    }
}

#[test]
fn other_characters_leave_the_rows_drawn_so_far_alone() {
    let mut history = FontBindingHistory::default();
    assert!(history.learn(Tables::with_glyphs(&[('a', 1), ('8', 2)]).bindings()));
    let drawn = history.stamp();
    assert!(history.learn(Tables::with_glyphs(&[('a', 1), ('9', 3)]).bindings()));
    assert!(drawn.holds_under(history.stamp(), true));
    assert!(!drawn.holds_under(history.stamp(), false));
    assert!(history.learn(Tables::with_glyphs(&[('8', 2)]).bindings()));
    assert_eq!(history.stamp().known, 3);
}

#[test]
fn another_glyph_for_a_known_character_is_a_contradiction() {
    let mut history = FontBindingHistory::default();
    assert!(history.learn(Tables::with_glyphs(&[('a', 1)]).bindings()));
    assert!(!history.learn(Tables::with_glyphs(&[('a', 2)]).bindings()));
}

#[test]
fn another_primary_font_of_a_face_is_a_contradiction() {
    let mut history = FontBindingHistory::default();
    assert!(history.learn(Tables::with_primary_font(1).bindings()));
    assert!(!history.learn(Tables::with_primary_font(2).bindings()));
}

#[test]
fn a_history_that_grew_too_long_starts_again() {
    let mut history = FontBindingHistory::default();
    let glyphs = |from: u32| {
        let glyphs: Vec<_> = (from..from + MAX_BINDINGS as u32)
            .map(|code| (char::from_u32(0x2_0000 + code).unwrap(), code))
            .collect();
        Tables::with_glyphs(&glyphs)
    };
    assert!(history.learn(glyphs(0).bindings()));
    assert!(!history.learn(glyphs(1).bindings()));
}
