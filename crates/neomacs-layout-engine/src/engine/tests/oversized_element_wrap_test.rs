use super::*;

/// The text of the rows of a window of 12 pixels, one and a half columns.
fn narrow_rows(text: &str, setup: &str) -> Vec<String> {
    narrow_rows_on(text, setup, true)
}

fn narrow_rows_on(text: &str, setup: &str, graphical: bool) -> Vec<String> {
    let width = if graphical { 12 } else { 16 };
    let (_, _, _, rows, _, _) =
        layout_main_text_rows_with_width_and_frame_kind(text, width, graphical, |eval, buffer| {
            eval.buffer_manager_mut().set_current(buffer);
            eval.eval_str("(setq left-fringe-width 0 right-fringe-width 0)")
                .unwrap();
            eval.eval_str(setup).unwrap();
        });
    let mut text: Vec<_> = rows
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
    let rows = narrow_rows_on("漢字a", "", false).concat();
    for ch in ['漢', '字', 'a'] {
        assert_eq!(rows.matches(ch).count(), 1, "{rows:?}");
    }
}

