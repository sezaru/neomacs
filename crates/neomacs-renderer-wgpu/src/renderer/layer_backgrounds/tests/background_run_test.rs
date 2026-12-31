use super::*;

fn run(x: f32, y: f32, width: f32, clip: Option<Rect>, color: Color) -> BackgroundRun {
    let cell = Rect::new(x, y, width, 20.0);
    BackgroundRun::new(FacePaint::new(FaceId::new(3), cell, clip), 0.0, color)
}

#[test]
fn neighbors_with_one_background_become_one_rectangle() {
    let mut line = run(0.0, 40.0, 9.6, None, Color::BLACK);
    let mut x = 9.6f32;
    for _ in 0..200 {
        assert!(line.absorb(&run(x, 40.0, 9.6, None, Color::BLACK)));
        x += 9.6;
    }
    assert_eq!(line.rect, Rect::new(0.0, 40.0, x, 20.0));
}

#[test]
fn a_gap_a_row_a_color_or_a_clip_ends_a_run() {
    let clip = Some(Rect::new(0.0, 40.0, 100.0, 10.0));
    let mut line = run(0.0, 40.0, 8.0, None, Color::BLACK);
    for next in [
        run(9.0, 40.0, 8.0, None, Color::BLACK),
        run(8.0, 60.0, 8.0, None, Color::BLACK),
        run(8.0, 40.0, 8.0, None, Color::WHITE),
        run(8.0, 40.0, 8.0, clip, Color::BLACK),
    ] {
        assert!(!line.absorb(&next));
    }
    assert_eq!(line, run(0.0, 40.0, 8.0, None, Color::BLACK));
}

#[test]
fn an_animated_line_moves_its_clip_along() {
    let cell = Rect::new(0.0, 40.0, 8.0, 20.0);
    let clip = Rect::new(0.0, 40.0, 100.0, 10.0);
    let paint = FacePaint::new(FaceId::new(3), cell, Some(clip));
    let moved = BackgroundRun::new(paint, 5.0, Color::BLACK);
    assert_eq!(moved.rect.y, 45.0);
    assert_eq!(moved.clip.map(|clip| clip.y), Some(45.0));
}
