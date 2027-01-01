//! `scroll-margin` in a window that is scrolled by part of a line. GNU leaves
//! the margins to vscroll there (`try_window`, src/xdisp.c:21717), or a smooth
//! scroll that ends with point in the margin would be taken back.

use super::*;

struct Fixture {
    eval: Context,
    engine: LayoutEngine,
    frame: neovm_core::window::FrameId,
    window: neovm_core::window::WindowId,
}

impl Fixture {
    /// Lines of three rows each in a window with a margin of one line.
    fn new() -> Self {
        let line = format!("{}\n", "x".repeat(200));
        let (mut eval, frame, _buffer, window) = incr_editing_frame(&line.repeat(200), 640, 400);
        // Only a graphical frame scrolls by part of a line.
        eval.frame_manager_mut()
            .get_mut(frame)
            .unwrap()
            .set_window_system(Some(Value::symbol("neo")));
        eval.eval_str("(setq scroll-margin 1 scroll-conservatively 101)")
            .unwrap();
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        engine.layout_frame_rust(&mut eval, frame);
        Self {
            eval,
            engine,
            frame,
            window,
        }
    }

    fn run(&mut self, lisp: &str) -> i64 {
        self.eval.eval_str(lisp).unwrap().as_fixnum().unwrap()
    }

    fn redisplay(&mut self) -> i64 {
        self.engine.layout_frame_rust(&mut self.eval, self.frame);
        self.run("(window-start)")
    }

    /// The text rows on the screen.
    fn text_rows(&self) -> Vec<neovm_core::window::DisplayRowSnapshot> {
        self.eval
            .frame_manager()
            .get(self.frame)
            .unwrap()
            .redisplay_snapshot(self.window)
            .unwrap()
            .rows
            .iter()
            .filter(|row| row.start_buffer_pos.is_some())
            .cloned()
            .collect()
    }

    fn row_starts(&self) -> Vec<i64> {
        self.text_rows()
            .iter()
            .map(|row| row.start_buffer_pos.unwrap().as_i64())
            .collect()
    }

    /// The start of the last row that is whole below an offset of VSCROLL.
    fn last_whole_row(&mut self, vscroll: i64) -> i64 {
        let height = self.run("(window-body-height nil t)");
        let rows = self.text_rows();
        let row = (height + vscroll) / rows[1].height - 1;
        rows[row as usize].start_buffer_pos.unwrap().as_i64()
    }

    /// Scrolls as a wheel step does: the window starts VSCROLL pixels below
    /// the top of START, with point at POINT.
    fn scroll_to(&mut self, start: i64, vscroll: i64, point: i64) -> i64 {
        self.run(&format!(
            "(progn (goto-char {point}) (set-window-start nil {start} t) \
             (set-window-vscroll nil {vscroll} t t) 0)"
        ));
        let start = self.redisplay();
        assert_eq!(self.run("(window-vscroll nil t)"), vscroll);
        start
    }
}

#[test]
fn a_partly_scrolled_line_suspends_the_scroll_margins() {
    let mut fixture = Fixture::new();
    fixture.scroll_to(60 * 201 + 1, 0, 65 * 201 + 1);
    let rows = fixture.row_starts();
    let start = rows[2];
    fixture.scroll_to(start, 5, rows[8]);
    let rows = fixture.row_starts();
    let last = fixture.last_whole_row(5);

    for (point, place) in [(rows[1], "first whole"), (last, "last whole")] {
        assert_eq!(
            fixture.scroll_to(start, 5, point),
            start,
            "point on the {place} row"
        );
    }

    assert!(
        fixture.scroll_to(start, 0, start) < start,
        "a window that starts at a whole row keeps the margin"
    );
}

/// GNU `cursor_row_fully_visible_p` fails for a row that vscroll cuts off.
#[test]
fn point_on_a_cut_off_first_row_scrolls() {
    let mut fixture = Fixture::new();
    fixture.scroll_to(60 * 201 + 1, 0, 65 * 201 + 1);
    let rows = fixture.row_starts();
    assert_eq!(fixture.scroll_to(rows[2], 5, rows[2]), rows[1]);
}

#[test]
fn another_offset_alone_does_not_bring_the_margins_back() {
    let mut fixture = Fixture::new();
    fixture.scroll_to(60 * 201 + 1, 0, 65 * 201 + 1);
    let rows = fixture.row_starts();
    let start = rows[2];
    fixture.scroll_to(start, 5, rows[3]);
    fixture.run("(progn (set-window-vscroll nil 9 t t) 0)");
    assert_eq!(fixture.redisplay(), start);
}

#[test]
fn text_arriving_below_does_not_bring_the_margins_back() {
    let mut fixture = Fixture::new();
    fixture.scroll_to(60 * 201 + 1, 0, 65 * 201 + 1);
    let rows = fixture.row_starts();
    let start = rows[2];
    fixture.scroll_to(start, 5, rows[3]);
    fixture.run("(progn (save-excursion (goto-char (point-max)) (insert \"more\\n\")) 0)");
    assert_eq!(fixture.redisplay(), start);
}

/// GNU `try_cursor_movement` looks at the margins whatever the offset.
#[test]
fn moving_point_into_the_margin_scrolls_a_partly_scrolled_window() {
    let mut fixture = Fixture::new();
    fixture.scroll_to(60 * 201 + 1, 0, 65 * 201 + 1);
    let rows = fixture.row_starts();
    let start = rows[2];
    assert_eq!(fixture.scroll_to(start, 5, rows[8]), start);
    let rows = fixture.row_starts();
    let last = fixture.last_whole_row(5);
    fixture.run(&format!("(progn (goto-char {last}) 0)"));
    assert_eq!(fixture.redisplay(), rows[1]);
}
