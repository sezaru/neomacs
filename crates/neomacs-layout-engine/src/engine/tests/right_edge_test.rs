//! What becomes of a glyph that reaches the right edge of the window.
use super::*;
use neomacs_display_protocol::glyph_matrix::{GlyphRow, TextRowGeometry};
use neovm_core::window::WindowLayoutQueryOutcome as Outcome;
use std::cell::RefCell;
use std::rc::Rc;

pub(super) struct Screen {
    pub(super) eval: Context,
    pub(super) frame: neovm_core::window::FrameId,
    pub(super) engine: Rc<RefCell<LayoutEngine>>,
    column: i64,
}

impl Screen {
    /// A window whose text is `columns` columns and `rest` pixels wide.
    fn new(text: &str, columns: i64, rest: i64) -> Self {
        let mut screen = Self::framed(text, 700);
        screen.lisp("(setq truncate-lines t)");
        let spare = screen.number("(window-body-width nil t)") - columns * screen.column - rest;
        assert!(spare >= 0, "{spare}");
        screen.lisp(&format!("(set-window-fringes nil 8 (+ 8 {spare}))"));
        screen.redisplay();
        assert_eq!(
            screen.number("(window-body-width nil t)"),
            columns * screen.column + rest
        );
        screen
    }

    pub(super) fn framed(text: &str, width: u32) -> Self {
        let (mut eval, frame, _, _) = incr_editing_frame(text, width, 320);
        realize_test_gui_frame(&mut eval, frame);
        Self::of(eval, frame)
    }

    fn of(mut eval: Context, frame: neovm_core::window::FrameId) -> Self {
        eval.set_variable("noninteractive", Value::NIL);
        let engine = Rc::new(RefCell::new(
            crate::font::metrics::test_catalog::layout_engine(),
        ));
        let asked = Rc::clone(&engine);
        eval.install_window_layout_query(move |eval, frame, window, scope| {
            match asked
                .borrow_mut()
                .query_window_layout(eval, frame, window, scope)
            {
                Ok(query) => Outcome::Ready(query),
                Err(error) => Outcome::Failed(error),
            }
        })
        .expect("install the layout-query handler");
        eval.eval_str("(setq auto-hscroll-mode nil mode-line-format nil)")
            .unwrap();
        eval.eval_str(
            "(progn (fset 'cadr (lambda (list) (car (cdr list))))
                    (setq auto-hscroll-mode nil mode-line-format nil))",
        )
        .unwrap();
        let mut screen = Self {
            eval,
            frame,
            engine,
            column: 0,
        };
        screen.redisplay();
        screen.column = screen.number("(frame-char-width)");
        screen
    }

    pub(super) fn lisp(&mut self, form: &str) -> String {
        let value = self.eval.eval_str(form).expect(form);
        neovm_core::emacs_core::print::print_value(&value)
    }

    pub(super) fn number(&mut self, form: &str) -> i64 {
        self.lisp(form).parse().expect(form)
    }

    pub(super) fn redisplay(&mut self) {
        self.engine
            .borrow_mut()
            .layout_frame_rust(&mut self.eval, self.frame);
        self.eval.settle_gnu_redisplay_marks_for_test();
    }

    fn row(&self, index: usize) -> GlyphRow {
        self.rows().swap_remove(index)
    }

    fn rows(&self) -> Vec<GlyphRow> {
        let window = self
            .eval
            .frame_manager()
            .get(self.frame)
            .unwrap()
            .selected_window;
        self.engine
            .borrow()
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
            .filter(|row| row.enabled && row.role == GlyphRowRole::Text)
            .map(|row| row.as_ref().clone())
            .collect()
    }
}

/// Does an arrow at the end of the row say that its line goes on?
fn marked_as_cut(row: &GlyphRow) -> bool {
    if row.reversed_p {
        row.left_fringe_bitmap.is_some()
    } else {
        row.right_fringe_bitmap.is_some()
    }
}

fn shown_width(row: &GlyphRow) -> f32 {
    row.glyphs[GlyphArea::Text.index()]
        .iter()
        .filter(|glyph| !glyph.padding)
        .map(|glyph| glyph.pixel_width)
        .sum()
}

#[test]
fn a_cut_line_keeps_the_glyph_that_reaches_the_edge() {
    let ascii = "a".repeat(120);
    let wide = "漢".repeat(80);
    let odd_wide = format!("a{wide}");
    let hebrew = "א".repeat(120);
    let tabs = "ab\t".repeat(40);
    let mixed = format!("{}é{}", "a漢".repeat(8), "b\tc".repeat(30));
    for text in [ascii, wide, odd_wide, hebrew, tabs, mixed] {
        for rest in [0, 1, 3, 5] {
            for hscroll in [0, 3] {
                let mut screen = Screen::new(&format!("{text}\nshort\n"), 41, rest);
                screen.lisp(&format!(
                    "(progn (goto-char 10) (set-window-hscroll nil {hscroll}))"
                ));
                screen.redisplay();
                let row = screen.row(0);
                let context = format!("{:?} {rest} {hscroll}", &text.chars().next());
                let edge = (41 * screen.column + rest) as f32;
                let last = row.glyphs[GlyphArea::Text.index()]
                    .iter()
                    .filter(|glyph| !glyph.padding)
                    .map(|glyph| glyph.pixel_width);
                let last = if row.reversed_p {
                    last.clone().next()
                } else {
                    last.last()
                }
                .unwrap();
                let width = shown_width(&row) + row.pixel_x;
                assert!(width >= edge, "{context}: {width} < {edge}");
                assert!(width - last < edge, "{context}: {width} - {last} >= {edge}");
                assert!(marked_as_cut(&row), "{context}");
                if row.reversed_p {
                    let bounds = Rect::new(8.0, 0.0, edge, 16.0);
                    let start = TextRowGeometry::new(&row, bounds, screen.column as f32);
                    assert_eq!(
                        start.origin_x() + shown_width(&row),
                        8.0 + edge,
                        "{context}"
                    );
                }
                assert!(!marked_as_cut(&screen.row(1)), "{context}");
            }
        }
    }
}

/// The place of point and the cursor agree in Emacs, also where the window is
/// scrolled by a part of the line's first character.
#[test]
fn a_line_scrolled_by_a_part_of_a_glyph_is_drawn_that_far_to_the_left() {
    for (letter, form) in [
        ("漢", "nil"),
        ("W", "(put-text-property 1 60 'face '(:height 1.5))"),
        ("b", "(put-text-property 1 2 'display '(space :width 10))"),
    ] {
        let mut screen = Screen::new(&format!("{}\n", letter.repeat(60)), 41, 0);
        screen.lisp(form);
        for hscroll in [1, 2, 3, 4, 7, 11] {
            screen.lisp(&format!(
                "(progn (goto-char 20) (set-window-hscroll nil {hscroll}))"
            ));
            screen.redisplay();
            assert_eq!(
                screen.lisp("(aref (window-cursor-info) 1)"),
                screen.lisp("(car (pos-visible-in-window-p 20 nil t))"),
                "{letter} {hscroll}"
            );
        }
    }
}

/// Position, area, and pixels into the glyph for the place at X.
fn place(screen: &mut Screen, x: i64) -> String {
    screen.lisp(&format!(
        "(let ((p (posn-at-x-y {x} (/ (frame-char-height) 2))))
           (list (nth 1 p) (nth 5 p) (car (nth 8 p))))"
    ))
}

#[test]
fn places_on_a_cut_glyph_are_those_of_emacs() {
    let mut screen = Screen::new(&format!("{}\nshort\n", "a".repeat(300)), 41, 5);
    let column = screen.column;
    let edge = 41 * column + 5;
    assert_eq!(place(&mut screen, edge - 1), "(42 42 4)");
    assert_eq!(
        place(&mut screen, edge - 6),
        format!("(41 41 {})", column - 1)
    );
    for (position, x) in [(41, 40), (42, 41), (43, 42), (44, 42)] {
        assert_eq!(
            screen.lisp(&format!("(pos-visible-in-window-p {position} nil t)")),
            format!("({} 0)", x * column),
            "{position}"
        );
    }
    assert_eq!(
        screen.number("(car (car (window-lines-pixel-dimensions nil 0 1)))"),
        42 * column
    );
    assert_eq!(screen.number("(window-end nil t)"), 308);
    for (position, x) in [(41, 40), (42, 41)] {
        screen.lisp(&format!("(goto-char {position})"));
        screen.redisplay();
        assert_eq!(
            screen.lisp("(aref (window-cursor-info) 1)"),
            (x * column).to_string(),
            "{position}"
        );
    }
}

#[test]
fn a_line_that_ends_with_the_cut_glyph_is_marked_too() {
    for (letters, rest, truncated) in [
        (41, 5, false),
        (42, 5, true),
        (43, 5, true),
        (40, 0, false),
        (41, 0, false),
        (42, 0, true),
    ] {
        let text = format!("{}\nshort\n", "a".repeat(letters));
        let mut screen = Screen::new(&text, 41, rest);
        assert_eq!(marked_as_cut(&screen.row(0)), truncated, "{letters}");
        let columns = 41 + usize::from(rest > 0);
        let shown = letters.min(columns) as i64 * screen.column;
        assert_eq!(shown_width(&screen.row(0)).min(shown as f32), shown as f32);
        // The space that stands for the newline counts.
        assert_eq!(
            screen.number("(car (car (window-lines-pixel-dimensions nil 0 1)))"),
            columns as i64 * screen.column,
            "{letters}"
        );
        if letters > columns {
            continue;
        }
        screen.lisp(&format!("(goto-char {})", letters + 1));
        screen.redisplay();
        assert_eq!(
            screen.lisp("(aref (window-cursor-info) 1)"),
            shown.to_string(),
            "{letters}"
        );
    }
}

/// Columns and rows of the last places of the first line, and the columns that
/// its rows take.
fn wrapped(line: &str, words: bool, prefix: &str) -> (Vec<(i64, i64)>, Vec<i64>) {
    let mut screen = Screen::new("\n", 41, 0);
    screen.lisp(&format!(
        "(progn (setq truncate-lines nil word-wrap {} wrap-prefix {prefix})
                (erase-buffer) (insert {line} \"\\nnext\\n\") (goto-char 1))",
        if words { "t" } else { "nil" }
    ));
    screen.redisplay();
    let end = screen.number("(line-end-position)");
    let column = screen.column;
    let height = screen.number("(cdr (car (window-lines-pixel-dimensions nil 0 1)))");
    let places = (end - 3..=end)
        .map(|position| {
            let mut part = |part: &str| {
                screen.number(&format!(
                    "({part} (pos-visible-in-window-p {position} nil t))"
                ))
            };
            (part("car") / column, part("cadr") / height)
        })
        .collect();
    let rows = 1 + screen.number(&format!(
        "(/ (cadr (pos-visible-in-window-p {end} nil t)) {height})"
    ));
    let widths = (0..rows)
        .map(|row| {
            let width = screen.number(&format!(
                "(car (car (window-lines-pixel-dimensions nil {row} {})))",
                row + 1
            ));
            assert!(
                width % column == 0 || width == 41 * column - 1,
                "{line}: {width}"
            );
            (width + column - 1) / column
        })
        .collect();
    (places, widths)
}

#[test]
fn spaces_in_a_wrapped_line_end_where_emacs_ends_them() {
    let space = |spec: &str| format!("(propertize \"S\" 'display '(space {spec}))");
    let behind = |spec: &str| format!("(make-string 45 ?x) {} \"cd\"", space(spec));
    let beyond = format!("\"ab\" {} \"cd\"", space(":align-to 60"));
    let wide = format!("\"ab\" {} \"cd\"", space(":width 200"));
    let right = format!("\"ab\" {} \"cd\"", space(":align-to right"));
    // Text, the prefix of the other rows, places, row widths.
    let cases: [(&str, &str, [(i64, i64); 3], [i64; 2]); 10] = [
        (&beyond, "nil", [(2, 0), (1, 1), (2, 1)], [41, 3]),
        (&wide, "nil", [(2, 0), (1, 1), (2, 1)], [41, 3]),
        (&right, "nil", [(2, 0), (1, 1), (2, 1)], [41, 3]),
        (
            &behind(":align-to 20"),
            "nil",
            [(4, 1), (5, 1), (6, 1)],
            [41, 7],
        ),
        (
            &behind(":align-to 50"),
            "nil",
            [(4, 1), (10, 1), (11, 1)],
            [41, 12],
        ),
        (&beyond, "\"== \"", [(2, 0), (4, 1), (5, 1)], [41, 6]),
        (&wide, "\"== \"", [(2, 0), (4, 1), (5, 1)], [41, 6]),
        (&right, "\"== \"", [(2, 0), (4, 1), (5, 1)], [41, 6]),
        (
            &behind(":align-to 20"),
            "\"== \"",
            [(7, 1), (8, 1), (9, 1)],
            [41, 10],
        ),
        (
            &behind(":align-to 50"),
            "\"== \"",
            [(7, 1), (10, 1), (11, 1)],
            [41, 12],
        ),
    ];
    for (line, prefix, expected, expected_widths) in cases {
        for words in [false, true] {
            let (places, widths) = wrapped(line, words, prefix);
            let context = format!("{line} {words} {prefix}");
            // Emacs puts the place behind a space at the edge on either row.
            let places = [places[0], places[2], places[3]];
            assert_eq!(places, expected, "{context}");
            assert_eq!(widths, expected_widths, "{context}");
        }
    }
}

#[test]
fn a_tab_that_reaches_the_edge_goes_on_in_the_next_row() {
    let tab = |letters: usize| format!("(make-string {letters} ?x) \"\\tcd\\te\"");
    let words = "(make-string 30 ?x) \" yyyyyyyy\\tcd\\te\"";
    let cases: [(&str, bool, &str, [(i64, i64); 3], [i64; 2]); 14] = [
        (&tab(38), false, "nil", [(1, 1), (7, 1), (8, 1)], [41, 9]),
        (&tab(40), false, "nil", [(9, 1), (15, 1), (16, 1)], [41, 17]),
        (&tab(41), false, "nil", [(9, 1), (15, 1), (16, 1)], [41, 17]),
        (&tab(42), false, "nil", [(9, 1), (15, 1), (16, 1)], [41, 17]),
        (words, false, "nil", [(1, 1), (7, 1), (8, 1)], [41, 9]),
        (
            &tab(38),
            false,
            "\"== \"",
            [(4, 1), (10, 1), (11, 1)],
            [41, 12],
        ),
        (
            &tab(40),
            false,
            "\"== \"",
            [(12, 1), (18, 1), (19, 1)],
            [41, 20],
        ),
        (
            &tab(41),
            false,
            "\"== \"",
            [(12, 1), (18, 1), (19, 1)],
            [41, 20],
        ),
        (&tab(38), true, "nil", [(2, 1), (8, 1), (9, 1)], [40, 10]),
        (&tab(40), true, "nil", [(9, 1), (15, 1), (16, 1)], [41, 17]),
        (&tab(41), true, "nil", [(9, 1), (15, 1), (16, 1)], [41, 17]),
        (words, true, "nil", [(2, 1), (8, 1), (9, 1)], [40, 10]),
        (
            &tab(40),
            true,
            "\"== \"",
            [(12, 1), (18, 1), (19, 1)],
            [41, 20],
        ),
        (words, true, "\"== \"", [(5, 1), (11, 1), (12, 1)], [40, 13]),
    ];
    for (line, words, prefix, expected, expected_widths) in cases {
        let (places, widths) = wrapped(line, words, prefix);
        let context = format!("{line} {words} {prefix}");
        assert_eq!(places[1..], expected, "{context}");
        assert_eq!(widths[1..], expected_widths[1..], "{context}");
    }
}

#[test]
fn a_line_that_goes_on_past_the_edge_is_as_wide_as_the_window() {
    let mut screen = Screen::new("", 41, 5);
    screen.lisp(
        "(progn
           (fset 'size
             (lambda (limit)
               (let* ((size (window-text-pixel-size nil 1 t limit))
                      (width (car size))
                      (column (frame-char-width))
                      (edge (window-body-width nil t)))
                 (cons (cond ((= width edge) 'edge)
                             ((= width (- edge column)) 'mark)
                             ((= 0 (% width column)) (/ width column))
                             (t width))
                       (/ (cdr size) (frame-char-height))))))
           (fset 'sizes
             (lambda (&rest lines)
               (mapcar (lambda (line)
                         (erase-buffer)
                         (insert line \"\nab\n\")
                         (list (size nil) (size 100000) (size (* 10 (frame-char-width)))))
                       lines))))",
    );
    let sizes = "(sizes (make-string 100 ?x) (make-string 41 ?x) (make-string 20 ?x)
                   (concat (make-string 30 ?x) \" \" (make-string 20 ?y))
                   (concat (make-string 40 ?x) \"\tcd\"))";
    let wrapped = "(((edge . 4) (100 . 2) (10 . 11)) ((41 . 2) (41 . 2) (10 . 6)) \
                   ((20 . 2) (20 . 2) (10 . 3)) ((edge . 3) (51 . 2) (10 . 7)) \
                   ((edge . 3) (50 . 2) (10 . 6)))";
    let cut = "(((edge . 2) (100 . 2) (10 . 2)) ((41 . 2) (41 . 2) (10 . 2)) \
               ((20 . 2) (20 . 2) (10 . 2)) ((edge . 2) (51 . 2) (10 . 2)) \
               ((edge . 2) (50 . 2) (10 . 2)))";
    for (how, expected) in [
        ("truncate-lines nil word-wrap nil", wrapped),
        ("truncate-lines nil word-wrap t", wrapped),
        ("truncate-lines t word-wrap nil", cut),
    ] {
        screen.lisp(&format!("(setq {how})"));
        assert_eq!(screen.lisp(sizes), expected, "{how}");
    }
    // Without a right fringe the mark of such a line takes the last column.
    screen.lisp("(set-window-fringes nil (+ (car (window-fringes)) (cadr (window-fringes))) 0)");
    for (how, expected) in [
        (
            "truncate-lines nil",
            wrapped
                .replace("edge", "mark")
                .replace("((41 . 2) (41", "((mark . 3) (41"),
        ),
        ("truncate-lines t", cut.replace("edge", "mark")),
    ] {
        screen.lisp(&format!("(setq {how})"));
        let mut found = screen.lisp(sizes);
        if how == "truncate-lines t" {
            // The mark is there already for a line that just fits.
            found = found.replace("((mark . 2) (41", "((41 . 2) (41");
        }
        assert_eq!(found, expected, "no fringe, {how}");
    }
    // What is scrolled out at the left belongs to the line as well.
    screen.lisp("(progn (erase-buffer) (insert (make-string 100 ?x)) (set-window-hscroll nil 12))");
    let past = "(/ (- (window-body-width nil t) (car (window-text-pixel-size)))
                   (frame-char-width))";
    assert_eq!(screen.number(past), 1 - 12);
}

/// Starts of the rows that are drawn, and the glyphs that end them where a line
/// goes on.
fn drawn_rows(screen: &mut Screen, rows: usize) -> (Vec<i64>, String) {
    screen.redisplay();
    let edge = screen.number("(window-body-width nil t)") as f32;
    let mut marks = String::new();
    let starts = screen
        .rows()
        .iter()
        .take(rows)
        .map(|row| {
            let last = row.glyphs[GlyphArea::Text.index()]
                .iter()
                .rfind(|glyph| !glyph.padding);
            marks.push(match last.map(|glyph| &glyph.glyph_type) {
                Some(GlyphType::Char { ch }) if matches!(ch, '\\' | '$') => {
                    assert_eq!(shown_width(row), edge);
                    *ch
                }
                _ => '.',
            });
            row.start_charpos as i64 + 1
        })
        .collect();
    (starts, marks)
}

/// Emacs keeps a column for the mark as soon as one of the fringes is missing.
#[test]
fn a_missing_fringe_costs_the_wrapped_lines_a_column() {
    let text = format!(
        "plain\n{}\n{}\n{}\n{}\nend\n",
        "a".repeat(49),
        "b".repeat(50),
        "c".repeat(51),
        "g".repeat(48) + "\tT",
    );
    let column = Screen::framed("\n", 700).column;
    // Columns and fringes of the window, whether the frame has no marks, row
    // starts and marks of Emacs, and the column behind the tab.
    let cases = [
        (
            50,
            (0, 0),
            false,
            vec![1, 7, 57, 106, 108, 157, 160, 208, 211],
            "..\\.\\.\\..",
            7,
        ),
        (
            49,
            (8, 0),
            false,
            vec![1, 7, 55, 57, 105, 108, 156, 160, 208, 211],
            ".\\.\\.\\.\\..",
            8,
        ),
        (
            49,
            (0, 8),
            false,
            vec![1, 7, 55, 57, 105, 108, 156, 160, 208, 211],
            "..........",
            8,
        ),
        (
            49,
            (0, 8),
            true,
            vec![1, 7, 57, 106, 108, 157, 160, 208, 211],
            ".........",
            7,
        ),
        (
            49,
            (8, 8),
            false,
            vec![1, 7, 57, 106, 108, 157, 160, 208, 211],
            ".........",
            7,
        ),
    ];
    for (columns, (left, right), unmarked, starts, marks, behind_tab) in cases {
        let context = format!("{columns} {left} {right} {unmarked}");
        let mut screen = Screen::framed(&text, (columns * column + left + right) as u32);
        screen.lisp(&format!(
            "(progn (set-window-scroll-bars nil 0 nil 0 nil)
                    (set-window-fringes nil {left} {right})
                    (modify-frame-parameters nil '((no-special-glyphs . {}))))",
            if unmarked { "t" } else { "nil" }
        ));
        let drawn = drawn_rows(&mut screen, starts.len());
        assert_eq!(
            screen.number("(window-body-width nil t)"),
            columns * column,
            "{context}"
        );
        assert_eq!(drawn, (starts.clone(), marks.to_string()), "{context}");
        assert_eq!(
            screen.number("(car (pos-visible-in-window-p 209 nil t))"),
            behind_tab * column,
            "{context}"
        );
        // Emacs itself steps over a tab that starts a row.
        for (row, start) in starts
            .iter()
            .enumerate()
            .filter(|(_, start)| **start != 208)
        {
            assert_eq!(
                screen.number(&format!(
                    "(progn (goto-char 1) (vertical-motion {row}) (point))"
                )),
                *start,
                "{context} {row}"
            );
        }
    }
}

#[test]
fn the_divider_beside_a_window_takes_no_columns_of_text() {
    let text = format!(
        "plain\n{}\n{}\n{}\nend\n",
        "a".repeat(49),
        "b".repeat(50),
        "c".repeat(51),
    );
    let column = Screen::framed("\n", 700).column;
    let divider = 5;
    // Fringes, row starts and marks of Emacs in a window of 50 columns and 3
    // pixels.
    let cases = [
        ((8, 8), vec![1, 7, 54, 57, 104, 108, 155, 160], "........"),
        (
            (8, 0),
            vec![1, 7, 54, 57, 104, 108, 155, 160],
            ".\\.\\.\\..",
        ),
        (
            (0, 0),
            vec![1, 7, 55, 57, 105, 108, 156, 160],
            ".\\.\\.\\..",
        ),
    ];
    for ((left, right), starts, marks) in cases {
        let context = format!("{left} {right}");
        let mut screen = Screen::framed(&text, 100 * column as u32);
        screen.lisp(
            "(progn (setq truncate-partial-width-windows nil)
                    (modify-frame-parameters nil '((right-divider-width . 5))))",
        );
        let frames = screen.eval.frame_manager_mut();
        let window = frames.get(screen.frame).unwrap().selected_window;
        let buffer = frames
            .get(screen.frame)
            .unwrap()
            .find_window(window)
            .unwrap()
            .buffer_id()
            .unwrap();
        frames
            .split_window(
                screen.frame,
                window,
                neovm_core::window::SplitDirection::Horizontal,
                buffer,
                // The size of the new window.
                Some(50 * column - 3),
                neovm_core::window::SplitPlacement::AfterTarget,
            )
            .unwrap();
        screen.lisp(&format!(
            "(progn (set-window-scroll-bars nil 0 nil 0 nil)
                    (set-window-fringes nil {left} {right}))"
        ));
        let drawn = drawn_rows(&mut screen, starts.len());
        let text_width = 50 * column + 3 - divider - left - right;
        assert_eq!(
            screen.number("(window-body-width nil t)"),
            text_width,
            "{context}"
        );
        assert_eq!(drawn, (starts.clone(), marks.to_string()), "{context}");
        for (row, start) in starts.iter().enumerate() {
            assert_eq!(
                screen.number(&format!(
                    "(progn (goto-char 1) (vertical-motion {row}) (point))"
                )),
                *start,
                "{context} {row}"
            );
        }
        let areas = [
            left + text_width - 1,
            left + text_width,
            left + text_width + right - 1,
            left + text_width + right,
            left + text_width + right + divider - 1,
        ]
        .map(|x| {
            screen.lisp(&format!(
                "(let ((area (nth 1 (posn-at-x-y {x} (/ (frame-char-height) 2) nil t))))
                   (if (symbolp area) area))"
            ))
        });
        let fringe = if right > 0 {
            "right-fringe"
        } else {
            "right-divider"
        };
        let last = if right > 0 { "right-fringe" } else { "nil" };
        assert_eq!(
            areas,
            ["nil", fringe, last, "right-divider", "right-divider"],
            "{context}"
        );
    }
}

/// The text behind the rest of a tab stands where it stood while the row that
/// the tab begins in was in the window.
#[test]
fn a_window_that_starts_at_the_rest_of_a_tab_has_the_text_behind_it_in_place() {
    for (letters, rest) in [(40, 0), (41, 0), (81, 0), (82, 0), (40, 5), (41, 5)] {
        let mut screen = Screen::new("\n", 41, rest);
        screen.lisp(&format!(
            "(progn (setq truncate-lines nil word-wrap nil)
                    (erase-buffer) (insert (make-string {letters} ?x) \"\\tcd\\te\\n\") (goto-char 1))"
        ));
        screen.redisplay();
        let places = |screen: &mut Screen| {
            screen.lisp(&format!(
                "(mapcar #'(lambda (p) (car (pos-visible-in-window-p p nil t))) '({} {} {}))",
                letters + 2,
                letters + 3,
                letters + 5
            ))
        };
        let whole = places(&mut screen);
        screen.lisp(&format!(
            "(progn (goto-char {start}) (set-window-start nil {start}))",
            start = letters + 1
        ));
        screen.redisplay();
        assert_eq!(screen.number("(window-start)"), letters as i64 + 1);
        assert_eq!(places(&mut screen), whole, "{letters} {rest}");
    }
}

/// The row starts are those of GNU Emacs 31.2 in frames of 20 columns.
#[test]
fn a_child_frame_of_a_terminal_can_do_without_the_marks_at_the_edge() {
    let text = format!(
        "{}\n{}\n{}\n{} bbbbbb\nend\n",
        "a".repeat(19),
        "a".repeat(20),
        "a".repeat(21),
        "a".repeat(13),
    );
    let marked = [1, 21, 40, 42, 61, 64, 78, 85, 89];
    let unmarked = [1, 21, 42, 62, 64, 85, 89, 89, 89];
    for (child, without, expected) in [
        (true, true, unmarked),
        (true, false, marked),
        (false, true, marked),
        (false, false, marked),
    ] {
        let (mut eval, frame, _, _) = incr_editing_frame(&text, 160, 320);
        if child {
            let buffer = eval.buffer_manager().current_buffer().unwrap().id();
            let parent = eval
                .frame_manager_mut()
                .create_frame("parent", 640, 480, buffer);
            eval.frame_manager_mut()
                .get_mut(frame)
                .expect("frame")
                .parent_frame = Value::make_frame(parent.0);
            assert!(eval.frame_manager_mut().select_frame(frame));
        }
        eval.frame_manager_mut()
            .get_mut(frame)
            .expect("frame")
            .set_parameter(
                Value::symbol("no-special-glyphs"),
                if without { Value::T } else { Value::NIL },
            );
        let mut screen = Screen::of(eval, frame);
        screen.lisp("(setq truncate-lines nil word-wrap t)");
        assert_eq!(screen.number("(window-body-width)"), 20);
        let rows: Vec<i64> = (0..9)
            .map(|row| {
                screen.number(&format!(
                    "(progn (goto-char 1) (vertical-motion {row}) (point))"
                ))
            })
            .collect();
        assert_eq!(rows, expected, "child {child}, no marks {without}");
        screen.redisplay();
        let shown: Vec<i64> = screen
            .rows()
            .iter()
            .take(5)
            .map(|row| row.start_charpos as i64 + 1)
            .collect();
        assert_eq!(shown, expected[..5], "child {child}, no marks {without}");
    }
}

/// The rows are those of GNU Emacs 31.2 in a terminal of 20 columns; a `#` is
/// a column of the stretch.
#[test]
fn a_stretch_that_reaches_the_edge_of_a_terminal_ends_where_emacs_ends_it() {
    let cut = ["(space :align-to right)", "(space :width 200)"];
    let fitting = [
        ("(space :align-to (- right 1))", "ab#################"),
        ("(space :align-to (- right 2))", "ab################"),
    ];
    let mut cases = Vec::new();
    for spec in cut {
        for after in ["", "x"] {
            cases.push((true, spec, after, "ab#################$".to_string()));
        }
        cases.push((false, spec, "", "ab#################".to_string()));
        cases.push((false, spec, "x", "ab#################\\".to_string()));
    }
    for (spec, row) in fitting {
        for truncated in [true, false] {
            cases.push((truncated, spec, "", row.to_string()));
        }
    }
    cases.push((true, fitting[0].0, "x", "ab#################$".to_string()));
    cases.push((
        false,
        fitting[0].0,
        "x",
        "ab#################\\".to_string(),
    ));
    cases.push((true, fitting[1].0, "x", "ab################x".to_string()));
    cases.push((false, fitting[1].0, "x", "ab################x".to_string()));

    for (truncated, spec, after, expected) in cases {
        for in_string in [false, true] {
            let context = format!("{truncated} {spec} {after:?} {in_string}");
            let (eval, frame, _, _) = incr_editing_frame("z\nend\n", 160, 320);
            let mut screen = Screen::of(eval, frame);
            screen.lisp(if truncated {
                "(setq truncate-lines t)"
            } else {
                "(setq truncate-lines nil)"
            });
            let line =
                format!("(concat \"ab\" (propertize \" \" 'display '{spec}) \"{after}\\n\")");
            screen.lisp(&if in_string {
                format!("(overlay-put (make-overlay 1 1) 'before-string {line})")
            } else {
                format!("(progn (goto-char 1) (insert {line}))")
            });
            assert_eq!(screen.number("(window-body-width)"), 20, "{context}");
            screen.redisplay();
            let column = screen.column as f32;
            let shown: String = screen.row(0).glyphs[GlyphArea::Text.index()]
                .iter()
                .map(|glyph| match glyph.glyph_type {
                    GlyphType::Char { ch } => ch.to_string(),
                    GlyphType::Stretch { .. } => "#".repeat(
                        crate::display_row::builder::glyph_column_width(glyph, column),
                    ),
                    ref other => panic!("{context}: {other:?}"),
                })
                .collect();
            assert_eq!(shown.trim_end(), expected, "{context}");
        }
    }
}
