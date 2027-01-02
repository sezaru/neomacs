use super::*;
use crate::face::Face;
use crate::font::{ResolvedFontId, ResolvedGlyphId};
use crate::glyph_matrix::{Glyph, GlyphMatrix, GlyphRow};
use crate::types::{Color, DisplayWindowId, Rect};

const TEXT: i64 = 1;
const MINI: i64 = 2;

fn row(text: &str, y: f32, face: u32) -> MatrixRow {
    let mut row = GlyphRow::new(GlyphRowRole::Text);
    row.enabled = true;
    row.pixel_y = y;
    row.height_px = 16.0;
    row.glyphs[1] = text
        .chars()
        .enumerate()
        .map(|(index, ch)| Glyph::char(ch, FaceId::new(face), index))
        .collect();
    MatrixRow::new(row)
}

fn window(id: i64, bounds: Rect, rows: Vec<MatrixRow>) -> WindowMatrixEntry {
    let mut matrix = GlyphMatrix::new(rows.len(), 80);
    matrix.rows = rows;
    WindowMatrixEntry {
        window_id: DisplayWindowId::new(id),
        matrix: matrix.seal(),
        pixel_bounds: bounds,
        text_pixel_bounds: bounds,
        text_clip_bounds: None,
        selected: false,
    }
}

fn state(windows: Vec<WindowMatrixEntry>, face_color: Color) -> FrameDisplayState {
    let mut state = FrameDisplayState::new(80, 24, 8.0, 16.0);
    state.window_matrices = windows;
    for id in [0, 40] {
        let mut face = Face::new(FaceId::new(id));
        face.foreground = face_color;
        state.faces.insert(face.id, face);
    }
    state
}

fn frame() -> FrameDisplayState {
    state(
        vec![
            window(
                TEXT,
                Rect::new(0.0, 0.0, 640.0, 320.0),
                vec![row("text", 0.0, 40)],
            ),
            window(
                MINI,
                Rect::new(0.0, 320.0, 640.0, 64.0),
                vec![row("old", 0.0, 40)],
            ),
        ],
        Color::rgb(1.0, 0.0, 0.0),
    )
}

fn update(bounds: Rect, rows: Vec<MatrixRow>, first_row: usize) -> MiniWindowUpdate {
    MiniWindowUpdate::from_state(
        state(vec![window(MINI, bounds, rows)], Color::rgb(0.0, 0.0, 1.0)),
        first_row,
    )
    .expect("one window")
}

fn shown_text(entry: &WindowMatrixEntry) -> Vec<String> {
    entry
        .matrix
        .rows
        .iter()
        .filter(|row| row.enabled)
        .map(|row| {
            row.glyphs[1]
                .iter()
                .filter_map(|glyph| match glyph.glyph_type {
                    crate::glyph_matrix::GlyphType::Char { ch } => Some(ch),
                    _ => None,
                })
                .collect()
        })
        .collect()
}

#[test]
fn new_rows_replace_only_the_mini_window() {
    let mut frame = frame();
    let bounds = frame.window_matrices[1].pixel_bounds;
    assert!(frame.replace_mini_window(&update(bounds, vec![row("new", 0.0, 40)], 0), true));

    assert_eq!(shown_text(&frame.window_matrices[0]), ["text"]);
    assert_eq!(shown_text(&frame.window_matrices[1]), ["new"]);
    assert_eq!(
        frame.window_matrices[0].matrix.row_damage(0),
        RowDamage::Reused
    );
    assert_eq!(
        frame.window_matrices[1].matrix.row_damage(0),
        RowDamage::New
    );
}

#[test]
fn a_face_number_of_the_update_does_not_recolor_the_frame() {
    let mut frame = frame();
    let bounds = frame.window_matrices[1].pixel_bounds;
    for text in ["first", "second"] {
        assert!(frame.replace_mini_window(&update(bounds, vec![row(text, 0.0, 40)], 0), true));
    }
    let color = |entry: &WindowMatrixEntry| {
        frame.faces[&entry.matrix.rows[0].glyphs[1][0].face_id].foreground
    };
    assert_eq!(color(&frame.window_matrices[0]), Color::rgb(1.0, 0.0, 0.0));
    assert_eq!(color(&frame.window_matrices[1]), Color::rgb(0.0, 0.0, 1.0));
    assert_eq!(frame.faces.len(), 3);
}

#[test]
fn a_frame_that_was_never_drawn_keeps_its_damage() {
    let mut frame = frame();
    let bounds = frame.window_matrices[1].pixel_bounds;
    assert!(frame.replace_mini_window(&update(bounds, vec![row("new", 0.0, 40)], 0), false));
    assert_eq!(
        frame.window_matrices[0].matrix.row_damage(0),
        RowDamage::New
    );
}

#[test]
fn a_mini_window_that_became_shorter_keeps_its_bottom() {
    let mut frame = frame();
    let shorter = Rect::new(0.0, 368.0, 640.0, 16.0);
    assert!(frame.replace_mini_window(&update(shorter, vec![row("new", 0.0, 40)], 0), true));
    assert_eq!(frame.window_matrices[1].pixel_bounds, shorter);

    let elsewhere = Rect::new(0.0, 352.0, 640.0, 16.0);
    assert!(!frame.replace_mini_window(&update(elsewhere, vec![row("no", 0.0, 40)], 0), true));
    assert_eq!(shown_text(&frame.window_matrices[1]), ["new"]);
}

#[test]
fn the_regions_of_a_window_that_became_shorter_follow_its_rows() {
    use crate::frame_glyphs::{PresentedCellOrigin, PresentedWindowRegions, WindowInfo};
    use crate::presented_pointer::{PresentedResizeAxis, PresentedResizeEdge};
    use crate::{
        FrameRect, PresentedHitIndex, PresentedHitRegion, PresentedRegionKind,
        PresentedResizeHandle, PresentedTextPosition,
    };

    let id = DisplayWindowId::new(MINI);
    let rect = |rect: Rect| FrameRect::new(rect.x, rect.y, rect.width, rect.height).unwrap();
    let mut frame = frame();
    let outer = frame.window_matrices[1].pixel_bounds;
    let text = Rect::new(8.0, outer.y, 624.0, outer.height);
    let fringe = |x: f32| Rect::new(x, outer.y, 8.0, outer.height);
    frame.window_matrices[1].text_pixel_bounds = text;
    let regions = PresentedWindowRegions {
        outer,
        text_body: text,
        left_fringe: Some(fringe(0.0)),
        right_fringe: Some(fringe(632.0)),
        ..PresentedWindowRegions::default()
    };
    frame.window_infos.push(WindowInfo {
        window_id: id,
        buffer_id: 1,
        window_start: 1,
        window_end: 1,
        buffer_size: 1,
        buffer_modiff: crate::presentation_origin::BufferModiff::default(),
        bounds: outer,
        geometry: PresentedWindowGeometry::Complete {
            cell_origin: PresentedCellOrigin::default(),
            regions,
        },
        line_number_field: None,
        mode_line_height: 0.0,
        header_line_height: 0.0,
        tab_line_height: 0.0,
        selected: true,
        is_minibuffer: true,
        char_height: 16.0,
        buffer_name: String::new(),
        buffer_file_name: String::new(),
        modified: false,
    });
    let kinds = [
        PresentedRegionKind::TextBody,
        PresentedRegionKind::LeftFringe,
        PresentedRegionKind::RightFringe,
    ];
    frame.presented_hit_index = PresentedHitIndex::from_parts(
        frame.presentation_id,
        kinds
            .iter()
            .map(|&kind| {
                PresentedHitRegion::new(Some(id), kind, rect(regions.region(kind).unwrap()), 0)
            })
            .collect(),
        vec![PresentedTextPosition::new(
            id,
            FrameRect::new(8.0, outer.y, 8.0, 16.0).unwrap(),
            1,
            0,
            0,
        )],
    )
    .and_then(|index| {
        index.with_resize_handles(vec![PresentedResizeHandle::new(
            id,
            PresentedResizeAxis::Vertical,
            PresentedResizeEdge::Leading,
            FrameRect::new(0.0, outer.y, 640.0, 4.0).unwrap(),
        )])
    })
    .unwrap();
    frame.validate_spatial_projections().unwrap();

    let shorter = Rect::new(0.0, 368.0, 640.0, 16.0);
    let mut update = update(shorter, vec![row("new", 0.0, 40)], 0);
    update.entry.text_pixel_bounds = Rect::new(8.0, 368.0, 624.0, 16.0);
    assert!(frame.replace_mini_window(&update, true));

    frame.validate_spatial_projections().unwrap();
    assert_eq!(frame.window_infos[0].bounds, shorter);
    let shown: Vec<_> = frame
        .presented_hit_index
        .regions()
        .iter()
        .map(|region| (region.kind(), region.bounds()))
        .collect();
    let expected = |x, width| FrameRect::new(x, 368.0, width, 16.0).unwrap();
    assert_eq!(
        shown,
        [
            (kinds[0], expected(8.0, 624.0)),
            (kinds[1], expected(0.0, 8.0)),
            (kinds[2], expected(632.0, 8.0)),
        ]
    );
    assert!(frame.presented_hit_index.resize_handles().is_empty());
}

#[test]
fn a_long_message_begins_with_the_first_row_that_fits() {
    let mut frame = frame();
    let bounds = frame.window_matrices[1].pixel_bounds;
    let rows = (0..7)
        .map(|index| row(&index.to_string(), index as f32 * 16.0, 40))
        .collect();
    assert!(frame.replace_mini_window(&update(bounds, rows, 2), true));
    assert_eq!(shown_text(&frame.window_matrices[1]), ["2", "3", "4", "5"]);
    assert_eq!(frame.window_matrices[1].matrix.rows[0].pixel_y, 0.0);
}

#[test]
fn a_plain_line_gives_each_character_the_width_it_was_seen_with() {
    let bounds = Rect::new(0.0, 320.0, 60.0, 16.0);
    let mut shown = row("abc", 0.0, 40);
    for (glyph, width) in MatrixRow::make_mut(&mut shown).glyphs[1]
        .iter_mut()
        .zip([5.0, 7.0, 9.0])
    {
        glyph.pixel_width = width;
    }
    let mut first = update(bounds, vec![shown], 0);
    let face = first.entry.matrix.rows[0].glyphs[1][0].face_id;
    let font = |ch: char| ResolvedCharGlyph {
        resolved_font_id: ResolvedFontId(1),
        glyph_id: ResolvedGlyphId::new(ch as u32),
        advance_px: 5.0,
    };
    let fonts = |text: &str| -> CharFontTable {
        let fonts = text.chars().map(|ch| (ch, font(ch))).collect();
        [(face, fonts)].into_iter().collect()
    };
    first.char_fonts = fonts("abc");
    let line = PlainLine::new(&first, "abc").unwrap();
    let row = |text| {
        let update = line.with_text(text)?;
        assert_eq!(update.char_fonts, fonts(text));
        let row = &update.entry.matrix.rows[0];
        let glyphs = row.glyphs[1].iter().enumerate().map(|(index, glyph)| {
            assert_eq!(glyph.provenance, GlyphProvenance::buffer(index));
            (glyph.glyph_type.clone(), glyph.pixel_width)
        });
        assert_ne!(row.hash, first.entry.matrix.rows[0].hash);
        Some(glyphs.collect::<Vec<_>>())
    };
    let glyph = |ch, width| (GlyphType::Char { ch }, width);
    assert_eq!(
        row("cabb"),
        Some(vec![
            glyph('c', 9.0),
            glyph('a', 5.0),
            glyph('b', 7.0),
            glyph('b', 7.0),
        ])
    );
    assert_eq!(row("abd"), None, "an unknown character");
    assert_eq!(row("cccccc"), None, "nearly as wide as the window");
    assert!(PlainLine::new(&first, "abx").is_none());
    first.char_fonts = fonts("abcd");
    assert!(
        PlainLine::new(&first, "abc").is_none(),
        "more than the line"
    );
}
