use super::{DecoratedCell, has_lines, is_fill_without_lines};
use neomacs_display_protocol::face::{Face, FaceAttributes, UnderlinePosition, UnderlineStyle};
use neomacs_display_protocol::frame_glyphs::{DecorationKind, GlyphRole};
use neomacs_display_protocol::{Color, FaceId, FrameGlyph, FrameGlyphBuffer};

fn face(style: UnderlineStyle) -> Face {
    let mut face = Face::new(FaceId::new(4));
    face.underline_style = style;
    face.foreground = Color::RED;
    face.font_ascent = 12;
    face.font_descent = 4;
    face.underline_placement = UnderlinePosition::FontMetric {
        offset_from_baseline: 2,
    };
    face.underline_thickness = 1;
    face
}

fn cell(x: f32, width: f32) -> DecoratedCell {
    DecoratedCell {
        x,
        width,
        row_top: 100.0,
        row_height: 20.0,
        baseline: 114.0,
    }
}

/// Rectangles in device pixels: left, top, width, height.
fn lines(cell: DecoratedCell, face: &Face, scale: f32) -> Vec<[i32; 4]> {
    let mut lines = Vec::new();
    cell.draw_lines(face, scale, |rect, color| {
        assert_eq!(*color, Color::RED);
        lines.push([rect.x, rect.y, rect.width, rect.height].map(|value| {
            let pixels = value * scale;
            assert!((pixels - pixels.round()).abs() < 0.01, "{pixels}");
            pixels.round() as i32
        }));
    });
    lines
}

#[test]
fn a_wave_goes_on_from_one_cell_to_the_next() {
    let face = face(UnderlineStyle::Wave);
    let mut wave = lines(cell(10.0, 3.0), &face, 1.0);
    wave.extend(lines(cell(13.0, 3.0), &face, 1.0));
    assert_eq!(
        wave,
        [
            [10, 116, 1, 1],
            [11, 115, 1, 1],
            [12, 114, 1, 1],
            [13, 115, 1, 1],
            [14, 116, 1, 1],
            [15, 115, 1, 1],
        ]
    );
}

#[test]
fn the_second_line_lies_above_the_first() {
    let face = face(UnderlineStyle::Double);
    assert_eq!(
        lines(cell(10.0, 8.0), &face, 1.0),
        [[10, 116, 8, 1], [10, 114, 8, 1]]
    );
}

#[test]
fn dots_and_dashes_are_counted_from_the_frame_edge() {
    assert_eq!(
        lines(cell(9.0, 5.0), &face(UnderlineStyle::Dotted), 1.0),
        [[10, 116, 1, 1], [12, 116, 1, 1]]
    );
    assert_eq!(
        lines(cell(8.0, 10.0), &face(UnderlineStyle::Dashed), 1.0),
        [[8, 116, 1, 1], [12, 116, 3, 1]]
    );
}

#[test]
fn an_underline_stays_inside_the_row() {
    let mut face = face(UnderlineStyle::Line);
    face.underline_placement = UnderlinePosition::FontMetric {
        offset_from_baseline: 5,
    };
    face.underline_thickness = 4;
    assert_eq!(lines(cell(0.0, 8.0), &face, 1.0), [[0, 119, 8, 1]]);
    face.underline_placement = UnderlinePosition::FontMetric {
        offset_from_baseline: 9,
    };
    assert_eq!(lines(cell(0.0, 8.0), &face, 1.0), [[0, 119, 8, 1]]);
}

#[test]
fn a_descent_line_sits_at_the_bottom_of_the_row() {
    let mut face = face(UnderlineStyle::Line);
    face.underline_placement = UnderlinePosition::DescentLine { pixels_above: 0 };
    assert_eq!(lines(cell(0.0, 8.0), &face, 1.0), [[0, 119, 8, 1]]);
    face.underline_placement = UnderlinePosition::DescentLine { pixels_above: 3 };
    assert_eq!(lines(cell(0.0, 8.0), &face, 1.0), [[0, 116, 8, 1]]);
}

#[test]
fn overline_and_strike_through_are_one_pixel_thick() {
    let mut face = face(UnderlineStyle::None);
    face.underline_thickness = 3;
    assert!(!has_lines(&face));
    face.attributes = FaceAttributes::OVERLINE | FaceAttributes::STRIKE_THROUGH;
    assert!(has_lines(&face));
    assert_eq!(
        lines(cell(10.0, 8.0), &face, 1.0),
        [[10, 100, 8, 1], [10, 109, 8, 1]]
    );
}

#[test]
fn lines_lie_on_device_pixels_at_fractional_scales() {
    let mut face = face(UnderlineStyle::Line);
    face.attributes = FaceAttributes::OVERLINE | FaceAttributes::STRIKE_THROUGH;
    for scale in [1.2, 1.25, 1.5, 1.75, 2.0] {
        let mut previous_right = None;
        let mut left = 3.3;
        for _ in 0..40 {
            let row = lines(cell(left, 7.7), &face, scale);
            assert_eq!(row.len(), 3);
            assert!(
                row.iter().all(|line| line[3] == scale.round() as i32),
                "{row:?}"
            );
            assert!(previous_right.is_none_or(|right| right == row[0][0]));
            previous_right = Some(row[0][0] + row[0][2]);
            left += 7.7;
        }
    }
}

#[test]
fn only_the_fill_goes_without_the_lines_of_a_text_that_does_not_extend() {
    let mut frame = FrameGlyphBuffer::new();
    frame.add_stretch(0.0, 0.0, 80.0, 16.0, Color::RED, FaceId::new(4), false);
    let text = frame.glyphs[0].clone();
    let mut fill = text.clone();
    if let FrameGlyph::Stretch { glyph_role, .. } = &mut fill {
        *glyph_role = GlyphRole::Decoration(DecorationKind::LineEndFill);
    }
    let mut face = face(UnderlineStyle::Line);
    face.attributes = FaceAttributes::EXTEND;
    assert!(!is_fill_without_lines(&fill, &face));
    face.attributes |= FaceAttributes::EXTEND_BACKGROUND_ONLY;
    assert!(is_fill_without_lines(&fill, &face));
    assert!(!is_fill_without_lines(&text, &face));
}
