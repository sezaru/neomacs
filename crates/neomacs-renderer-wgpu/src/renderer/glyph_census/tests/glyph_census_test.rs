use neomacs_display_protocol::frame_glyphs::{FrameGlyphBuffer, GlyphRowRole};
use neomacs_display_protocol::types::{Color, DisplayWindowId, FaceId};

use super::GlyphCensus;

#[test]
fn the_census_finds_the_rare_glyphs_in_frame_order() {
    let mut frame = FrameGlyphBuffer::new();
    let window = DisplayWindowId::new(1);
    frame.add_background(0.0, 0.0, 80.0, 48.0, Color::BLACK);
    frame.set_draw_context(window, GlyphRowRole::Text, None);
    frame.add_char('a', 0.0, 0.0, 8.0, 16.0, 12.0, false);
    frame.add_stretch(8.0, 0.0, 72.0, 16.0, Color::BLACK, FaceId::new(0), false);
    frame.set_draw_context(window, GlyphRowRole::ModeLine, None);
    frame.add_char('b', 0.0, 32.0, 8.0, 16.0, 12.0, false);
    frame.add_stretch(8.0, 32.0, 72.0, 16.0, Color::BLACK, FaceId::new(0), false);

    let census = GlyphCensus::of(&frame);

    assert_eq!(
        census,
        GlyphCensus {
            non_chars: vec![0, 2, 4],
            chrome_chars: vec![3],
            chars: 2,
            composed_chars: 0,
            has_inline_media: false,
        }
    );
    assert_eq!(
        census
            .non_chars(&frame)
            .map(|(index, _)| index)
            .collect::<Vec<_>>(),
        [0, 2, 4]
    );
}
