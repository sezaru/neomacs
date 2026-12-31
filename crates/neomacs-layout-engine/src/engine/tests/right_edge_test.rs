//! What becomes of a glyph that reaches the right edge of the window.
use super::*;
use neomacs_display_protocol::glyph_matrix::{GlyphRow, TextRowGeometry};
use neovm_core::window::WindowLayoutQueryOutcome as Outcome;
use std::cell::RefCell;
use std::rc::Rc;

struct Screen {
    eval: Context,
    frame: neovm_core::window::FrameId,
    engine: Rc<RefCell<LayoutEngine>>,
    column: i64,
}

impl Screen {
    /// A window whose text is `columns` columns and `rest` pixels wide.
    fn new(text: &str, columns: i64, rest: i64) -> Self {
        let width = 700;
        let (mut eval, frame, _, _) = incr_editing_frame(text, width, 320);
        realize_test_gui_frame(&mut eval, frame);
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
        eval.eval_str("(setq truncate-lines t auto-hscroll-mode nil mode-line-format nil)")
            .unwrap();
        let mut screen = Self {
            eval,
            frame,
            engine,
            column: 0,
        };
        screen.redisplay();
        screen.column = screen.number("(frame-char-width)");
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

    fn lisp(&mut self, form: &str) -> String {
        let value = self.eval.eval_str(form).expect(form);
        neovm_core::emacs_core::print::print_value(&value)
    }

    fn number(&mut self, form: &str) -> i64 {
        self.lisp(form).parse().expect(form)
    }

    fn redisplay(&mut self) {
        self.engine
            .borrow_mut()
            .layout_frame_rust(&mut self.eval, self.frame);
    }

    fn row(&self, index: usize) -> GlyphRow {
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
            .nth(index)
            .unwrap()
            .as_ref()
            .clone()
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
    let control = "\u{1}".repeat(80);
    let mixed = format!("{}é{}", "a漢".repeat(8), "b\tc".repeat(30));
    for text in [ascii, wide, odd_wide, hebrew, tabs, control, mixed] {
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
                let width = shown_width(&row);
                assert!(width >= edge, "{context}: {width} < {edge}");
                assert!(width - last < edge, "{context}: {width} - {last} >= {edge}");
                assert!(marked_as_cut(&row), "{context}");
                if row.reversed_p {
                    let bounds = Rect::new(8.0, 0.0, edge, 16.0);
                    let start = TextRowGeometry::new(&row, bounds, screen.column as f32);
                    assert_eq!(start.origin_x() + width, 8.0 + edge, "{context}");
                }
                assert!(!marked_as_cut(&screen.row(1)), "{context}");
            }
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
        assert_eq!(
            screen.number("(car (car (window-lines-pixel-dimensions nil 0 1)))"),
            shown,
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
