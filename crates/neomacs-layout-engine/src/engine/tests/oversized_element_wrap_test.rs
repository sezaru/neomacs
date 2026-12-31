use super::*;

/// The rows of a window as wide as its frame. A graphical one has no fringes,
/// scroll bars or glyphs that mark a continued line.
fn bare_rows(
    text: &str,
    width: u32,
    graphical: bool,
    setup: &str,
) -> Vec<neomacs_display_protocol::glyph_matrix::GlyphRow> {
    let (mut eval, frame_id, buffer, window) = incr_editing_frame(text, width, 1600);
    eval.buffer_manager_mut().set_current(buffer);
    eval.eval_str(setup).unwrap();
    if graphical {
        let frame = eval.frame_manager_mut().get_mut(frame_id).unwrap();
        frame.set_window_system(Some(Value::symbol("neo")));
        frame.set_parameter(Value::symbol("no-special-glyphs"), Value::T);
        let display = frame
            .find_window_mut(window)
            .unwrap()
            .display_mut()
            .unwrap();
        display.left_fringe_width = 0;
        display.right_fringe_width = 0;
        display.scroll_bar_width = 0;
        display.vertical_scroll_bar_type = Value::NIL;
        display.scroll_bar_height = 0;
        display.horizontal_scroll_bar_type = Value::NIL;
    }
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame_id);
    engine
        .last_frame_display_state
        .as_ref()
        .unwrap()
        .window_matrices
        .iter()
        .find(|entry| entry.window_id.get() == window.0 as i64)
        .expect("selected window matrix")
        .matrix
        .rows
        .iter()
        .filter(|row| row.enabled && row.role == GlyphRowRole::Text)
        .map(|row| row.as_ref().clone())
        .collect()
}

/// The text of the rows of a window of 12 pixels, one and a half columns.
fn narrow_rows(text: &str, setup: &str) -> Vec<String> {
    narrow_rows_on(text, setup, true)
}

fn narrow_rows_on(text: &str, setup: &str, graphical: bool) -> Vec<String> {
    let width = if graphical { 12 } else { 16 };
    let mut text: Vec<_> = bare_rows(text, width, graphical, setup)
        .iter()
        .map(|row| glyphs_logical_text(&row.glyphs[1]).trim_end().to_owned())
        .collect();
    while text.last().is_some_and(String::is_empty) {
        text.pop();
    }
    text
}

#[test]
fn a_character_wider_than_its_window_gets_a_row_of_its_own() {
    assert_eq!(narrow_rows("漢字ab", ""), ["漢", "字", "a", "b"]);
    assert_eq!(narrow_rows("a漢b", ""), ["a", "漢", "b"]);
}

#[test]
fn the_text_of_a_string_wider_than_its_window_goes_on() {
    assert_eq!(
        narrow_rows("xy", "(put-text-property 1 2 'display \"漢字a\")"),
        ["漢", "字", "a", "y"]
    );
    assert_eq!(
        narrow_rows(
            "xy",
            "(overlay-put (make-overlay 1 2) 'before-string \"漢字\")"
        ),
        ["漢", "字", "x", "y"]
    );
}

#[test]
fn a_prefix_does_not_count_as_text_of_the_row() {
    assert_eq!(
        narrow_rows("漢字a", "(put-text-property 1 4 'line-prefix \">\")"),
        [">漢", "字", "a"]
    );
    assert_eq!(
        narrow_rows("漢字a", "(put-text-property 1 4 'wrap-prefix \">\")"),
        ["漢", ">字", ">a"]
    );
    assert_eq!(
        narrow_rows(
            "xy",
            "(progn (put-text-property 1 3 'wrap-prefix \">\") \
             (put-text-property 1 2 'display \"漢字\"))"
        ),
        ["漢", ">字", ">y"]
    );
}

#[test]
fn a_wide_character_leaves_its_row_with_word_wrap() {
    assert_eq!(
        narrow_rows("漢 字b漢a", "(setq word-wrap t)"),
        ["漢", "", "字", "b", "漢", "a"]
    );
}

#[test]
fn a_terminal_window_of_one_column_ends_a_wide_character() {
    // The glyph that marks a continued line covers half of each character.
    let rows = narrow_rows_on("漢字a", "", false);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(rows[2], "a", "{rows:?}");
}

#[test]
fn text_of_many_scripts_ends_in_a_window_narrower_than_its_characters() {
    let text = "العربية\u{ad}ﷺxyz\u{10ffff}bc\u{ad}עברית.𝔘⌨\u{fe0f}\t漢字 \u{200b}!=🇧🇷éfi0नमस्ते|||a\u{300}\u{301}━┃╋█";
    let wanted: Vec<_> = text.chars().filter(|ch| ch.is_ascii_graphic()).collect();
    for setup in [
        "",
        "(put-text-property 1 (point-max) 'face '(:underline t))",
        "(setq word-wrap t)",
    ] {
        let rows = narrow_rows(text, setup).concat();
        let shown: Vec<_> = rows
            .chars()
            .filter(|ch| ch.is_ascii_graphic() && *ch != '\\')
            .collect();
        assert_eq!(shown, wanted, "{setup}");
    }
}

#[test]
fn a_walk_without_progress_ends() {
    use crate::buffer_source::loop_render::WalkProgressGuard;
    let mut guard = WalkProgressGuard::new(5);
    let steps = (0..)
        .take_while(|step| !guard.is_stuck_at(4 + step % 2))
        .count();
    assert_eq!(steps, WalkProgressGuard::MAX_STEPS_WITHOUT_TEXT);
    assert!(!guard.is_stuck_at(6));
    assert!(!guard.is_stuck_at(6));
}

/// The text and the last x position of the rows of a window of 80 columns.
fn rows_with_spaces(text: &str, setup: &str) -> Vec<(String, f32)> {
    bare_rows(text, 640, true, setup)
        .iter()
        .map(|row| {
            let glyphs = &row.glyphs[1];
            let text = glyphs
                .iter()
                .filter(|glyph| matches!(glyph.glyph_type, GlyphType::Char { .. }))
                .cloned()
                .collect::<Vec<_>>();
            let width = glyphs.iter().map(|glyph| glyph.pixel_width).sum();
            (glyphs_logical_text(&text).trim_end().to_owned(), width)
        })
        .collect()
}

#[test]
fn a_space_wider_than_the_rest_of_the_row_ends_at_the_edge() {
    for (spec, width) in [
        ("(space :width 200)", 639.0),
        ("(space :align-to 200)", 639.0),
        ("(space :align-to right)", 640.0),
    ] {
        let rows = rows_with_spaces(
            "abxcd\nab",
            &format!("(put-text-property 3 4 'display '{spec})"),
        );
        assert_eq!(rows[0], ("ab".to_owned(), width), "{spec}");
        assert_eq!(rows[1].0, "cd", "{spec}");
        assert_eq!(rows[2].0, "ab", "{spec}");
    }
    let rows = rows_with_spaces(
        "xcd",
        "(put-text-property 1 2 'display '(space :width 200))",
    );
    assert_eq!(rows[0], (String::new(), 639.0));
    assert_eq!(rows[1].0, "cd");
    let rows = rows_with_spaces(
        "abcd",
        "(overlay-put (make-overlay 3 3) 'before-string \
         (concat (propertize \" \" 'display '(space :width 200)) \"Q\"))",
    );
    assert_eq!(rows[0], ("ab".to_owned(), 639.0));
    assert_eq!(rows[1].0, "Qcd");
}

#[test]
fn a_cropped_space_has_the_columns_that_it_covers() {
    let rows = bare_rows(
        "abxcd",
        640,
        true,
        "(put-text-property 3 4 'display '(space :width 70000))",
    );
    let columns = rows[0].glyphs[1]
        .iter()
        .find_map(|glyph| match glyph.glyph_type {
            GlyphType::Stretch { width_cols } => Some(width_cols),
            _ => None,
        });
    // The space begins at 20 and ends at 639, columns are 10 pixels wide.
    assert_eq!(columns, Some(62));
}
