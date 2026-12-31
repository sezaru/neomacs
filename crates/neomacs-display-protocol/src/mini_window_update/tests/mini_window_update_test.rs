use super::*;
use crate::face::Face;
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
        matrix,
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
