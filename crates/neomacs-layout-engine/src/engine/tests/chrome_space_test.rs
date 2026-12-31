//! Height of a mode line with a `space` display property.
use super::right_edge_test::Screen;
use super::*;

fn mode_line_row(screen: &mut Screen, format: &str) -> (f32, f32) {
    screen.lisp(&format!("(setq mode-line-format {format})"));
    screen.redisplay();
    let window = screen
        .eval
        .frame_manager()
        .get(screen.frame)
        .unwrap()
        .selected_window;
    let engine = screen.engine.borrow();
    let row = engine
        .last_frame_display_state
        .as_ref()
        .unwrap()
        .window_matrices
        .iter()
        .find(|entry| entry.window_id.get() == window.0 as i64)
        .unwrap()
        .matrix
        .rows
        .iter()
        .find(|row| row.enabled && row.role == GlyphRowRole::ModeLine)
        .expect("a mode line")
        .clone();
    (row.height_px, row.ascent_px)
}

fn with_space(space: &str) -> String {
    format!("(list (propertize \" \" 'display '(space :width 5 {space})) \"ab\")")
}

#[test]
fn a_space_in_a_mode_line_has_its_ascent_and_counts_lines_of_the_frame() {
    let mut screen = Screen::framed("text\n", 400);
    let line = screen.number("(frame-char-height)") as f32;
    for scale in ["1.0", "2.0"] {
        screen.lisp(&format!(
            "(internal-set-lisp-face-attribute 'mode-line :height {scale} (selected-frame))"
        ));
        let (height, ascent) = mode_line_row(&mut screen, "\"ab\"");
        let descent = height - ascent;
        // The parts above and below the baseline are those of the font.
        for (space, tall) in [
            (":height (90)", 90.0),
            (":height 5", (5.0 * line).trunc()),
            (":relative-height 3", (3.0 * height).trunc()),
        ] {
            let above = (tall * ascent / height).trunc();
            assert_eq!(
                mode_line_row(&mut screen, &with_space(space)),
                (above + (tall - above).max(descent), above),
                "{scale} {space}"
            );
        }
        for (space, above) in [
            (":height (90) :ascent 100", 90.0),
            (":height (90) :ascent 50", 45.0),
            (":height (90) :ascent (70)", 70.0),
            (":height (90) :ascent (170)", 90.0),
        ] {
            assert_eq!(
                mode_line_row(&mut screen, &with_space(space)),
                (above + descent.max(90.0 - above), above),
                "{scale} {space}"
            );
        }
        assert_eq!(
            mode_line_row(
                &mut screen,
                "(list (propertize \" \" 'display '(space :width 5 :height (4))))"
            ),
            (height, ascent),
            "the rest of the line has the height of its face, {scale}"
        );
    }
}
