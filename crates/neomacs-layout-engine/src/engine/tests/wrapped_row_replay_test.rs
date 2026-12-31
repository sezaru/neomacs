//! Row reuse in windows whose lines wrap, carry fringe marks, a line prefix or
//! overlays. Random edits, overlay changes and scrolls are laid out from the
//! retained rows, and every frame must equal a full layout of the same state.

use super::face_overlay_replay_test::{
    assert_matches_full_layout, assert_matches_full_layout_from,
};
use super::*;

#[path = "mixed_display_replay_test.rs"]
mod mixed_display_replay_test;

struct Lcg(u64);

impl Lcg {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) % n.max(1) as u64) as usize
    }
}

const WORDS: [&str; 10] = [
    "a",
    "word",
    "wrapping",
    "(defun",
    "中文字符",
    "x)",
    "\t",
    "supercalifragilistic",
    "=>",
    "of",
];

fn wrapped_source(rng: &mut Lcg, lines: usize) -> String {
    (0..lines)
        .map(|_| {
            let words = [0, 3, 12, 30, 60][rng.below(5)];
            let mut line = (0..words)
                .map(|_| WORDS[rng.below(WORDS.len())])
                .collect::<Vec<_>>()
                .join(" ");
            line.push('\n');
            line
        })
        .collect()
}

struct Session {
    eval: Context,
    frame: neovm_core::window::FrameId,
    engine: LayoutEngine,
    rng: Lcg,
    scroll_margin: usize,
    /// Also ask about the window between a change and its frame.
    queries: bool,
    /// Where the window started since the text changed.
    starts: Vec<usize>,
    /// Queries answered from the retained rows without a walk.
    reused_queries: usize,
    /// Frames laid out with some retained row, out of all frames.
    replayed: usize,
    frames: usize,
}

impl Session {
    fn new(seed: u64, setup: &str) -> Self {
        let mut rng = Lcg(seed);
        let text = wrapped_source(&mut rng, 60);
        let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
        realize_test_gui_frame(&mut eval, frame);
        eval.eval_str(&format!(
            "(progn (setq truncate-lines nil bidi-paragraph-direction 'left-to-right)
                (define-fringe-bitmap 'wrapped-row-mark [255 129 129 255])
                (setq highlight (make-overlay 1 2) others nil)
                (overlay-put highlight 'priority -50)
                (overlay-put highlight 'face '(:background \"#123456\" :extend t))
                (goto-char 1)
                {setup})"
        ))
        .expect("setup");
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        engine.layout_frame_rust(&mut eval, frame);
        Self {
            eval,
            frame,
            engine,
            rng,
            scroll_margin: 0,
            queries: false,
            starts: Vec::new(),
            reused_queries: 0,
            replayed: 0,
            frames: 0,
        }
        .with_scroll_margin()
    }

    fn with_scroll_margin(mut self) -> Self {
        self.scroll_margin = self.number("scroll-margin");
        self
    }

    fn number(&mut self, form: &str) -> usize {
        self.eval
            .eval_str(form)
            .expect("number")
            .as_fixnum()
            .expect("fixnum") as usize
    }

    /// A buffer position in or just around the window.
    fn position(&mut self) -> usize {
        let start = self.number("(window-start)");
        let end = self.number("(window-end nil t)");
        let max = self.number("(point-max)");
        (start + self.rng.below(end - start + 20))
            .saturating_sub(5)
            .clamp(1, max)
    }

    /// A walk that starts inside a line lines tabs up with the row, the
    /// retained rows line them up with the line.
    fn starts_before_a_tab_of_its_line(&mut self) -> bool {
        self.number(
            "(save-excursion
               (goto-char (window-start))
               (if (or (bolp) (null (search-forward \"\\t\" (line-end-position) t))) 0 1))",
        ) == 1
    }

    fn step(&mut self, label: &str, form: &str) {
        self.eval
            .eval_str(form)
            .unwrap_or_else(|error| panic!("{label}: {form}: {error:?}"));
        if self.queries && !self.starts_before_a_tab_of_its_line() {
            self.query(&format!("{label}: {form}"));
        }
        let start = self.number("(window-start)");
        self.engine.layout_frame_rust(&mut self.eval, self.frame);
        let stats = self.engine.last_layout_stats();
        self.frames += 1;
        self.replayed += usize::from(stats.edit_windows > 0 || stats.scroll_windows > 0);
        let label = format!("{label}: {form}: {stats:?}");
        let (edited, cursor_only) = (stats.edit_windows > 0, stats.cursor_only_windows > 0);
        // A start that Lisp chose holds for one frame, and a window whose text
        // did not change may keep a start at the end of the buffer.
        let margin = self.scroll_margin;
        let moved = self.number("(window-start)") != start;
        if form.contains("set-window-start") || (cursor_only && start >= self.number("(point-max)"))
        {
            self.number("(progn (set-window-start nil (window-start)) 0)");
        } else if margin > 0 {
            // GNU's `try_cursor_movement`, `try_scrolling` and `try_window`
            // measure the margins in different ways, so a second layout may
            // scroll again.
            if edited && !moved {
                self.assert_point_clears_scroll_margins(&label);
            }
            self.number("(setq scroll-margin 0)");
        }
        assert_matches_full_layout_from(
            &mut self.eval,
            &mut self.engine,
            self.frame,
            &label,
            moved,
        );
        self.number(&format!("(setq scroll-margin {margin})"));
    }

    fn assert_point_clears_scroll_margins(&mut self, label: &str) {
        let start = self.number("(window-start)");
        let trace = selected_window_layout_trace(&self.eval, &self.engine, self.frame);
        let text: Vec<_> = trace
            .matrix_rows
            .iter()
            .filter(|row| row.enabled && !row.mode_line)
            .collect();
        let row = trace.phys_cursor.as_ref().expect("cursor").row as usize;
        assert!(
            (start == 1 || row >= self.scroll_margin)
                && (text.iter().any(|row| row.ends_at_zv) || row + self.scroll_margin < text.len()),
            "{label}: point is in row {row} of {}",
            text.len()
        );
    }

    /// Ask about the window as Lisp left it, before a frame shows it.
    fn query(&mut self, label: &str) {
        use neovm_core::window::WindowLayoutQueryScope as Scope;
        let window = self
            .eval
            .frame_manager()
            .get(self.frame)
            .expect("frame")
            .selected_window;
        let start = self.number("(window-start)");
        let last = self.number("(point-max)");
        let target = neovm_core::buffer::LispCharPos1::new(match self.rng.below(5) {
            0 => last,
            1 => self.number("(point)"),
            _ => (start + self.rng.below(2000)).min(last),
        } as i64);
        let scope = match self.rng.below(4) {
            0 => Scope::Viewport,
            1 => Scope::CoordinateY {
                y: self.rng.below(600) as i64,
            },
            _ => Scope::Position { target },
        };
        let answer = |engine: &mut LayoutEngine, eval: &mut Context, frame| {
            engine
                .query_window_layout(eval, frame, window, scope)
                .unwrap_or_else(|error| panic!("{label}: {scope:?}: {error:?}"))
        };
        let actual = answer(&mut self.engine, &mut self.eval, self.frame);
        self.reused_queries +=
            usize::from(self.engine.query_body_cache_state == QueryBodyCacheState::Reused);
        let mut fresh = crate::font::metrics::test_catalog::layout_engine();
        let expected = answer(&mut fresh, &mut self.eval, self.frame);
        let (actual_rows, expected_rows) = (
            actual.geometry().expect("rows"),
            expected.geometry().expect("rows"),
        );
        if matches!(scope, Scope::Position { .. }) {
            // A full walk stops at the target, and may leave its row unfinished.
            let place = |snapshot: &neovm_core::window::WindowDisplaySnapshot| {
                snapshot.point_for_buffer_pos(target).map(|point| {
                    let row = snapshot.rows.iter().find(|row| row.row == point.row);
                    (point, row.map(|row| row.y))
                })
            };
            assert_eq!(
                place(actual_rows),
                place(expected_rows),
                "{label}: {scope:?}"
            );
            return;
        }
        // A query walk draws no mode line and leaves out the marks of wrapped
        // and truncated rows. A blank last row may be left out where the window
        // cuts it off.
        let height = self.number("(window-body-height nil t)") as i64;
        let text_rows = |snapshot: &neovm_core::window::WindowDisplaySnapshot| {
            snapshot
                .rows
                .iter()
                .filter(|row| {
                    row.start_buffer_pos.is_some()
                        && (row.start_buffer_pos != row.end_buffer_pos
                            || row.y + row.height <= height)
                })
                .map(|row| {
                    let mut row = row.clone();
                    row.fringe = Default::default();
                    row
                })
                .collect::<Vec<_>>()
        };
        let (rows, expected_text_rows) = (text_rows(actual_rows), text_rows(expected_rows));
        for (row, expected) in rows.iter().zip(&expected_text_rows) {
            assert_eq!(row, expected, "{label}: {scope:?}: row");
            assert_eq!(
                actual_rows.iter_row_points(row.row).collect::<Vec<_>>(),
                expected_rows.iter_row_points(row.row).collect::<Vec<_>>(),
                "{label}: {scope:?}: points of row {}",
                row.row
            );
        }
        if let Scope::CoordinateY { y } = scope {
            // Such a walk ends below the row at Y, sooner or later.
            let bottom = rows.last().map_or(0, |row| row.y + row.height);
            assert!(
                bottom > y || rows.len() >= expected_text_rows.len(),
                "{label}: {scope:?}: rows end at {bottom}"
            );
            return;
        }
        assert_eq!(actual.end(), expected.end(), "{label}: {scope:?}: end");
        assert_eq!(
            rows.len(),
            expected_text_rows.len(),
            "{label}: {scope:?}: rows"
        );
        // A window has room for more blank rows once a smaller font is open.
        assert!(
            actual_rows
                .body_rows
                .iter()
                .zip(&expected_rows.body_rows)
                .all(|(row, expected)| row == expected),
            "{label}: {scope:?}: body rows"
        );
    }

    fn edit(&mut self) -> String {
        let at = self.position();
        let text = ["x", " ", "\\n", "\\t", "中", "two words ", "a\\nb\\n"][self.rng.below(7)];
        match self.rng.below(6) {
            0..=2 => format!("(progn (goto-char {at}) (insert \"{text}\"))"),
            3 => format!(
                "(progn (goto-char {at}) (delete-region {at} (min (point-max) (+ {at} {}))))",
                1 + self.rng.below(12)
            ),
            4 => format!(
                "(put-text-property {at} (min (point-max) (+ {at} {})) 'face \
                   '{})",
                1 + self.rng.below(200),
                ["bold", "(:box t)", "(:height 1.5)", "nil"][self.rng.below(4)]
            ),
            _ => format!(
                "(progn (goto-char (max 1 (1- {at}))) \
                   (put-text-property {at} (min (point-max) (+ {at} 3)) 'display \
                     '{}))",
                [
                    "\"<shown>\"",
                    "(space :width 4)",
                    "nil",
                    "((left-fringe wrapped-row-mark))"
                ][self.rng.below(4)]
            ),
        }
    }

    fn highlight(&mut self) -> String {
        let at = self.position();
        format!(
            "(progn (goto-char {at}) \
               (move-overlay highlight (line-beginning-position) (line-beginning-position 2)))"
        )
    }

    fn overlay_properties(&mut self) -> &'static str {
        [
            "'face 'bold",
            "'face '(:background \"#abcdef\")",
            "'face '(:height 1.5 :box t)",
            "'before-string \"<\"",
            "'before-string \"above\\n\"",
            "'after-string \">\"",
            "'after-string \" one\\ntwo \"",
            "'display \"replaced\"",
            "'invisible t",
            "'priority 3",
        ][self.rng.below(10)]
    }

    /// Change one of a few overlays, or make the whole set again.
    fn overlays(&mut self) -> String {
        let at = self.position();
        let length = [0, 1, 5, 40, 300][self.rng.below(5)];
        let end = format!("(min (point-max) (+ {at} {length}))");
        let one = format!("(nth {} others)", self.rng.below(4));
        let properties = self.overlay_properties();
        match self.rng.below(8) {
            0..=2 => format!(
                "(progn (setq others (cons (make-overlay {at} {end} nil {}) others)) \
                   (overlay-put (car others) {properties}) \
                   (if (nthcdr 9 others) (delete-overlay (nth 9 others))))",
                ["nil", "t"][self.rng.below(2)]
            ),
            3 => format!("(if {one} (delete-overlay {one}))"),
            4 => format!("(if {one} (move-overlay {one} {at} {end}))"),
            5 => format!(
                "(if (and {one} (overlay-start {one})) \
                   (move-overlay {one} (overlay-start {one}) (max {at} (overlay-start {one}))))"
            ),
            6 => format!("(if {one} (overlay-put {one} {properties}))"),
            _ => "(setq others (mapcar (lambda (old) \
                     (let ((new (make-overlay (or (overlay-start old) 1) (or (overlay-end old) 1))) \
                           (rest (overlay-properties old))) \
                       (while rest (overlay-put new (car rest) (car (cdr rest))) \
                         (setq rest (cdr (cdr rest)))) \
                       (delete-overlay old) new)) \
                   (reverse others)))"
                .to_string(),
        }
    }

    fn move_point(&mut self) -> String {
        match self.rng.below(4) {
            0 => format!("(goto-char {})", self.position()),
            1 => "(forward-line -1)".to_string(),
            _ => "(forward-line 1)".to_string(),
        }
    }

    fn scroll(&mut self) -> String {
        let lines = [1, 2, 3, 10][self.rng.below(4)];
        let back = ["", "-"][self.rng.below(2)];
        format!(
            "(progn (goto-char (window-start)) (forward-line {back}{lines}) \
               (set-window-start nil (point)) (forward-line 3))"
        )
    }

    /// Scroll to any row of the window, or back to an earlier window start.
    fn scroll_rows(&mut self) -> String {
        let start = self.number("(window-start)");
        let rows: Vec<usize> = selected_window_layout_trace(&self.eval, &self.engine, self.frame)
            .output_rows
            .iter()
            .filter_map(|row| row.start_buffer_pos)
            .map(|position| position.as_i64() as usize)
            .filter(|position| *position > start)
            .collect();
        let to = if self.rng.below(5) < 2 {
            self.starts.pop()
        } else {
            None
        };
        let to = to.or_else(|| {
            let reach = [4, 12, 40][self.rng.below(3)];
            let row = self.rng.below(rows.len().min(reach));
            self.starts.push(start);
            rows.get(row).copied()
        });
        let to = to.unwrap_or(start);
        format!("(progn (set-window-start nil {to}) (goto-char {to}) (vertical-motion 3))")
    }

    /// Take lines from the bottom of the window, or give them back.
    fn bottom(&mut self) -> String {
        let height = [37, 80, 200, 400][self.rng.below(4)];
        format!(
            "(progn (if (eq (next-window nil 'none) (selected-window)) {} \
                     (delete-other-windows-internal)) nil)",
            window_below(height)
        )
    }

    /// Move the window, point and the highlighted line by some lines.
    fn page(&mut self) -> String {
        let lines = [3, 9, 17][self.rng.below(3)];
        page(&format!("{}{lines}", ["", "-"][self.rng.below(2)]))
    }

    /// Fontify some text in or near the window.
    fn properties(&mut self) -> String {
        let reach = [0, 400, 3000][self.rng.below(3)];
        let at = self.position() + self.rng.below(2 * reach + 1);
        let at = at
            .saturating_sub(reach)
            .clamp(1, self.number("(point-max)"));
        let length = [3, 40, 700][self.rng.below(3)];
        let property = [
            "'face 'bold",
            "'face 'italic",
            "'face '(:height 1.5)",
            "'face '(:box t)",
            "'invisible t",
            "'display \"replaced\"",
            "'fontified t",
            "'wrap-prefix \"  | \"",
        ][self.rng.below(8)];
        format!("(put-text-property {at} (min (point-max) (+ {at} {length})) {property})")
    }

    /// Add or remove `(when FORM . SPEC)` display conditions near the window.
    fn conditions(&mut self) -> String {
        if self.rng.below(4) == 0 {
            return "(progn (remove-text-properties 1 (point-max) '(display nil))
                           (mapc 'delete-overlay (overlays-in 1 (point-max))))"
                .to_owned();
        }
        let end = self.number("(point-max)");
        let at = (self.position() + self.rng.below(400)).clamp(1, end - 1);
        let to = (at + [1, 5, 90][self.rng.below(3)]).min(end);
        let form = [
            "(> (% buffer-position 3) 0)",
            "(= 1 2)",
            "(bufferp object)",
            "(= position buffer-position)",
        ][self.rng.below(4)];
        let spec = format!("'(when {form} . \"shown\")");
        match self.rng.below(3) {
            0 => format!("(put-text-property {at} {to} 'display {spec})"),
            1 => format!("(overlay-put (make-overlay {at} {to}) 'display {spec})"),
            _ => format!(
                "(overlay-put (make-overlay {at} {to}) 'after-string
                   (concat \"<\" (propertize \"hidden\" 'display {spec}) \">\"))"
            ),
        }
    }
}

fn window_below(height: usize) -> String {
    format!(
        "(let ((left (- (window-pixel-height) {height})))
           (set-window-new-pixel nil left)
           (set-window-buffer (split-window-internal nil {height} 'below 0.2)
                              (get-buffer-create \"below\")))"
    )
}

fn page(lines: &str) -> String {
    format!(
        "(let ((at (point)))
           (goto-char (window-start)) (forward-line {lines}) (set-window-start nil (point))
           (goto-char at) (forward-line {lines})
           (move-overlay highlight (line-beginning-position) (line-beginning-position 2)))"
    )
}

#[derive(Clone, Copy)]
enum Step {
    Page,
    ScrollRows,
    Properties,
    PropertiesAndScroll,
    Edit,
    Highlight,
    Scroll,
    Overlays,
    EditAndOverlays,
    EditAndHighlight,
    Move,
    Conditions,
    Bottom,
}

const TEXT: &[Step] = &{
    use Step::*;
    [
        Edit, Edit, Edit, Edit, Edit, Edit, Highlight, Highlight, Scroll, Scroll,
    ]
};

const OVERLAYS: &[Step] = &{
    use Step::*;
    [
        Edit,
        Edit,
        Edit,
        Edit,
        Edit,
        Edit,
        Highlight,
        Highlight,
        Scroll,
        Scroll,
        Overlays,
        Overlays,
        Overlays,
        EditAndOverlays,
        EditAndHighlight,
        EditAndHighlight,
    ]
};

const MOVES: &[Step] = &{
    use Step::*;
    [
        Edit,
        Edit,
        Edit,
        Highlight,
        Highlight,
        Scroll,
        Scroll,
        Move,
        Move,
        EditAndHighlight,
    ]
};

const SCROLLS: &[Step] = &{
    use Step::*;
    [
        ScrollRows,
        ScrollRows,
        ScrollRows,
        ScrollRows,
        PropertiesAndScroll,
        PropertiesAndScroll,
        Properties,
        Highlight,
        Overlays,
        Move,
    ]
};

const PAGES: &[Step] = &{
    use Step::*;
    [
        Page, Page, Page, Page, Page, Highlight, Move, Overlays, Properties,
    ]
};

fn random_session(setup: &str, steps: &[Step], minimum_replayed_percent: usize) {
    let (replayed, _, frames) = random_sessions(setup, steps, false);
    assert!(
        replayed * 100 >= frames * minimum_replayed_percent,
        "{setup}: only {replayed} of {frames} frames reused rows"
    );
}

fn random_queries(setup: &str, steps: &[Step], minimum_replayed_percent: usize) {
    let (_, replayed, frames) = random_sessions(setup, steps, true);
    assert!(
        replayed * 100 >= frames * minimum_replayed_percent,
        "{setup}: only {replayed} of {frames} queries reused rows"
    );
}

/// The frames and the queries that reused rows, and the number of either.
fn random_sessions(setup: &str, steps: &[Step], queries: bool) -> (usize, usize, usize) {
    let (mut replayed, mut replayed_queries, mut frames) = (0, 0, 0);
    for seed in [3u64, 26, 48, 64, 77, 1042] {
        let mut session = Session::new(seed, setup);
        session.queries = queries;
        for step in 0..40 {
            let form = match steps[session.rng.below(steps.len())] {
                Step::Edit => session.edit(),
                Step::Highlight => session.highlight(),
                Step::Scroll => session.scroll(),
                Step::Overlays => session.overlays(),
                Step::EditAndOverlays => {
                    format!("(progn {} {})", session.edit(), session.overlays())
                }
                Step::EditAndHighlight => {
                    format!("(progn {} {})", session.edit(), session.highlight())
                }
                Step::Move => session.move_point(),
                Step::Page => session.page(),
                Step::ScrollRows => session.scroll_rows(),
                Step::Properties => session.properties(),
                Step::Conditions => session.conditions(),
                Step::Bottom => session.bottom(),
                Step::PropertiesAndScroll => {
                    format!("(progn {} {})", session.properties(), session.scroll_rows())
                }
            };
            session.step(&format!("{setup} seed {seed} step {step}"), &form);
        }
        replayed += session.replayed;
        replayed_queries += session.engine.query_replays + session.reused_queries;
        frames += session.frames;
    }
    (replayed, replayed_queries, frames)
}

#[test]
fn random_changes_in_wrapped_lines_match_a_full_layout() {
    random_session("(setq word-wrap nil)", TEXT, 25);
}

#[test]
fn random_changes_in_word_wrapped_lines_match_a_full_layout() {
    random_session("(setq word-wrap t)", TEXT, 25);
}

#[test]
fn random_changes_in_wrapped_lines_with_prefixes_match_a_full_layout() {
    random_session(
        "(setq word-wrap t line-prefix \"> \" wrap-prefix \"    \")",
        TEXT,
        25,
    );
}

#[test]
fn random_scrolls_to_continued_rows_match_a_full_layout() {
    for setup in [
        "(setq word-wrap nil)",
        "(setq word-wrap t)",
        "(setq word-wrap t line-prefix \"> \" wrap-prefix \"    \")",
        "(setq word-wrap t display-line-numbers t)",
    ] {
        random_session(setup, SCROLLS, 30);
    }
}

#[test]
fn queries_after_scrolls_to_continued_rows_match_a_full_layout() {
    for setup in ["(setq word-wrap nil)", "(setq word-wrap t)"] {
        random_queries(setup, SCROLLS, 25);
    }
}

/// The rows and columns are those of `window-cursor-info` in GNU Emacs.
#[test]
fn the_cursor_at_the_end_of_the_buffer_is_behind_all_rows_of_its_strings() {
    for (text, string, row, col) in [
        ("three", "above\\n", 3, 0),
        ("three", "a\\nb", 3, 1),
        ("three", "x\\ny\\n", 4, 0),
        ("three", "\\n\\nz", 4, 1),
        ("three", "ab", 2, 7),
        ("three\\n", "above\\n", 4, 0),
        ("three\\n", "a\\nb", 4, 1),
        ("three\\n", "\\n\\nz", 5, 1),
    ] {
        for property in ["before-string", "after-string"] {
            for truncate in ["nil", "t"] {
                let mut session = Session::new(3, &format!("(setq truncate-lines {truncate})"));
                let form = format!(
                    "(progn (erase-buffer) (insert \"one\\ntwo\\n{text}\")
                       (overlay-put (make-overlay (point-max) (point-max)) '{property} \"{string}\")
                       (goto-char (point-max)))"
                );
                session.eval.eval_str(&form).expect("text");
                session
                    .engine
                    .layout_frame_rust(&mut session.eval, session.frame);
                let trace =
                    selected_window_layout_trace(&session.eval, &session.engine, session.frame);
                let cursor = trace.phys_cursor.as_ref().expect("cursor");
                assert_eq!(
                    (cursor.row as usize, cursor.col as usize),
                    (row, col),
                    "{form}, truncate-lines {truncate}"
                );
            }
        }
    }
}

const STRINGS_WITH_A_CURSOR: &str = "(save-excursion
       (while (= 0 (forward-line 3))
         (put-text-property (point) (min (point-max) (+ 2 (point)))
                            'display (concat \" \" (propertize \"tag\" 'cursor t)))))";

#[test]
fn queries_after_scrolls_past_strings_with_a_cursor_match_a_full_layout() {
    random_queries(
        &format!("(progn (setq word-wrap t) {STRINGS_WITH_A_CURSOR})"),
        SCROLLS,
        25,
    );
}

#[test]
fn random_scrolls_past_strings_with_a_cursor_match_a_full_layout() {
    for setup in [
        "(setq word-wrap t)",
        "(setq truncate-lines t auto-hscroll-mode nil)",
    ] {
        random_session(
            &format!("(progn {setup} {STRINGS_WITH_A_CURSOR})"),
            SCROLLS,
            10,
        );
    }
}

#[test]
fn random_changes_in_truncated_lines_match_a_full_layout() {
    random_session("(setq truncate-lines t auto-hscroll-mode nil)", TEXT, 20);
}

#[test]
fn random_overlay_changes_in_wrapped_lines_match_a_full_layout() {
    random_session("(setq word-wrap nil)", OVERLAYS, 25);
}

#[test]
fn random_overlay_changes_in_word_wrapped_lines_match_a_full_layout() {
    random_session("(setq word-wrap t)", OVERLAYS, 25);
}

#[test]
fn random_overlay_changes_in_truncated_lines_match_a_full_layout() {
    random_session(
        "(setq truncate-lines t auto-hscroll-mode nil)",
        OVERLAYS,
        10,
    );
}

const CONDITIONS: &[Step] = &{
    use Step::*;
    [
        Conditions, Conditions, Edit, Edit, Scroll, ScrollRows, Highlight, Move,
    ]
};

#[test]
fn random_display_conditions_match_a_full_layout() {
    for setup in ["(setq word-wrap t)", "(setq truncate-lines t)"] {
        random_session(setup, CONDITIONS, 5);
    }
}

#[test]
fn queries_after_display_conditions_match_a_full_layout() {
    for setup in ["(setq word-wrap t)", "(setq truncate-lines t)"] {
        random_queries(setup, CONDITIONS, 5);
    }
}

#[test]
fn random_changes_at_the_end_of_the_buffer_match_a_full_layout() {
    random_session(
        "(goto-char (point-max)) (forward-line -12) (set-window-start nil (point))",
        OVERLAYS,
        10,
    );
}

const RELATIVE: &str = "display-line-numbers 'relative display-line-numbers-current-absolute t";

#[test]
fn random_changes_with_relative_line_numbers_match_a_full_layout() {
    random_session(&format!("(setq word-wrap t {RELATIVE})"), MOVES, 25);
}

#[test]
fn random_changes_in_truncated_lines_with_relative_line_numbers_match_a_full_layout() {
    random_session(
        &format!("(setq truncate-lines t auto-hscroll-mode nil {RELATIVE})"),
        MOVES,
        15,
    );
}

#[test]
fn random_overlay_changes_with_relative_line_numbers_match_a_full_layout() {
    random_session(&format!("(setq word-wrap t {RELATIVE})"), OVERLAYS, 20);
}

#[test]
fn random_changes_with_relative_line_numbers_in_other_faces_match_a_full_layout() {
    random_session(
        &format!(
            "(setq word-wrap nil display-line-numbers-major-tick 5 {RELATIVE} \
               display-line-numbers-current-absolute nil) \
             (internal-set-lisp-face-attribute 'line-number-current-line :weight 'bold) \
             (internal-set-lisp-face-attribute 'line-number-current-line :height 1.3) \
             (internal-set-lisp-face-attribute 'line-number :height 0.8)"
        ),
        MOVES,
        15,
    );
}

#[test]
fn random_changes_with_absolute_line_numbers_match_a_full_layout() {
    random_session("(setq word-wrap t display-line-numbers t)", MOVES, 25);
}

#[test]
fn random_pages_with_a_highlighted_line_match_a_full_layout() {
    for setup in [
        "(setq word-wrap nil)",
        "(setq word-wrap t make-cursor-line-fully-visible nil)",
        "(setq truncate-lines t auto-hscroll-mode nil)",
        "(setq truncate-lines t auto-hscroll-mode nil scroll-margin 3)",
    ] {
        random_session(setup, PAGES, 20);
    }
}

#[test]
fn a_page_with_a_highlighted_line_keeps_the_rows_between_its_two_places() {
    let mut session = Session::new(
        5,
        "(setq truncate-lines t auto-hscroll-mode nil)
         (erase-buffer) (let ((i 0)) (while (< (setq i (1+ i)) 200) (insert (format \"line %d\\n\" i))))
         (goto-char (point-min)) (forward-line 40) (set-window-start nil (point))",
    );
    session.step(
        "highlight",
        "(progn (forward-line 8) (move-overlay highlight (point) (line-beginning-position 2)))",
    );
    for (lines, kept) in [("12", 6), ("-12", 6)] {
        let form = page(lines);
        session.eval.eval_str(&form).unwrap();
        session
            .engine
            .layout_frame_rust(&mut session.eval, session.frame);
        let stats = session.engine.last_layout_stats().clone();
        assert!(
            stats.scroll_windows == 1 && stats.reused_rows + stats.reused_shifted_rows >= kept,
            "{lines}: {stats:?}"
        );
        assert_matches_full_layout(&mut session.eval, &mut session.engine, session.frame, &form);
    }
}

/// Point may stay on a last row that is cut off, or be scrolled fully into view.
fn random_changes_around_a_cut_off_last_row(wrap: &str) {
    for visible in ["t", "nil"] {
        for policy in ["", "scroll-conservatively 101"] {
            let setup = format!("(setq {wrap} make-cursor-line-fully-visible {visible} {policy})");
            random_session(&setup, MOVES, 8);
            random_session(&setup, SCROLLS, 8);
        }
    }
}

#[test]
fn random_changes_around_a_cut_off_last_row_match_a_full_layout() {
    random_changes_around_a_cut_off_last_row("word-wrap t");
}

#[test]
fn random_changes_in_truncated_lines_around_a_cut_off_last_row_match_a_full_layout() {
    random_changes_around_a_cut_off_last_row("truncate-lines t auto-hscroll-mode nil");
}

/// Edits and point motion can put point in a margin, where the window scrolls.
fn random_changes_with_a_scroll_margin(wrap: &str) {
    for policy in ["", "scroll-conservatively 101", "scroll-step 1"] {
        random_session(
            &format!("(setq {wrap} scroll-margin 4 {policy})"),
            MOVES,
            10,
        );
    }
}

#[test]
fn random_changes_in_wrapped_lines_with_a_scroll_margin_match_a_full_layout() {
    random_changes_with_a_scroll_margin("word-wrap t");
}

#[test]
fn random_changes_in_truncated_lines_with_a_scroll_margin_match_a_full_layout() {
    random_changes_with_a_scroll_margin("truncate-lines t auto-hscroll-mode nil");
}

#[test]
fn random_overlay_changes_with_a_scroll_margin_match_a_full_layout() {
    random_session("(setq word-wrap t scroll-margin 2)", OVERLAYS, 10);
}

#[test]
fn random_changes_with_a_scroll_margin_at_the_end_of_the_buffer_match_a_full_layout() {
    random_session(
        "(setq scroll-margin 1 scroll-conservatively 101) \
           (goto-char (point-max)) (forward-line -12) (set-window-start nil (point))",
        OVERLAYS,
        10,
    );
}

#[test]
fn queries_after_changes_in_wrapped_lines_match_a_full_layout() {
    random_queries("(setq word-wrap nil)", OVERLAYS, 25);
}

#[test]
fn queries_after_changes_in_truncated_lines_match_a_full_layout() {
    random_queries(
        "(setq truncate-lines t auto-hscroll-mode nil)",
        OVERLAYS,
        25,
    );
}

#[test]
fn queries_after_changes_with_line_numbers_match_a_full_layout() {
    random_queries(
        "(setq word-wrap t display-line-numbers 'relative)",
        MOVES,
        25,
    );
}

#[test]
fn queries_after_scrolls_with_line_numbers_match_a_full_layout() {
    use Step::*;
    const SCROLLS: &[Step] = &[Move, Scroll, ScrollRows, Page];
    for setup in [
        "(setq truncate-lines t auto-hscroll-mode nil display-line-numbers 'relative)",
        "(setq word-wrap t display-line-numbers t)",
        "(setq word-wrap t display-line-numbers 'relative display-line-numbers-width 3)",
        "(setq word-wrap t display-line-numbers 'visual)",
        "(setq word-wrap t display-line-numbers 'relative display-line-numbers-major-tick 4)
         (internal-set-lisp-face-attribute 'line-number-major-tick :height 1.5)",
        "(setq word-wrap t display-line-numbers 'relative)
         (internal-set-lisp-face-attribute 'line-number-current-line :height 1.5)",
    ] {
        random_queries(setup, SCROLLS, 0);
    }
    random_queries(
        "(setq truncate-lines t auto-hscroll-mode nil display-line-numbers 'relative)",
        SCROLLS,
        50,
    );
}

#[test]
fn queries_after_changes_with_a_scroll_margin_match_a_full_layout() {
    random_queries("(setq word-wrap t scroll-margin 2)", MOVES, 25);
}

#[test]
fn scrolling_back_above_a_fold_keeps_the_height_of_its_first_newline() {
    for (offset, spec) in [(0, "fold"), (4, "fold"), (0, "nil")] {
        let mut session = Session::new(5, "(setq truncate-lines t auto-hscroll-mode nil)");
        session.step(
            "fold below a tall newline",
            &format!(
                "(progn (goto-char 1) (forward-line 20)
                   (setq fold-start (point))
                   (setq buffer-invisibility-spec '((fold . t)))
                   (put-text-property (1- fold-start) fold-start 'face '(:height 3.0))
                   (forward-line 3)
                   (put-text-property (+ fold-start {offset}) (point) 'invisible '{spec})
                   (forward-line 5)
                   (set-window-start nil fold-start t))"
            ),
        );
        session.step(
            "scroll back",
            "(progn (save-excursion (goto-char fold-start) (forward-line -4)
               (set-window-start nil (point) t)))",
        );
    }
}

#[test]
fn typing_in_a_wrapped_line_walks_that_line_only() {
    let mut session = Session::new(5, "(setq word-wrap t)");
    let at = session.number(
        "(progn (goto-char 1) (search-forward \"word\") (forward-line 6) (end-of-line) (point))",
    );
    session.step("place point", &format!("(goto-char {at})"));
    let form = "(insert \"y\")";
    session.eval.eval_str(form).unwrap();
    session
        .engine
        .layout_frame_rust(&mut session.eval, session.frame);
    let stats = session.engine.last_layout_stats().clone();
    assert!(
        stats.edit_windows == 1 && stats.reused_rows + stats.reused_shifted_rows > 15,
        "{stats:?}"
    );
    assert_matches_full_layout(&mut session.eval, &mut session.engine, session.frame, form);
}

/// GNU keeps a window start that shows only the last lines of the buffer.
#[test]
fn a_window_start_near_the_end_of_the_buffer_stays() {
    for lines in 1..5 {
        let mut session = Session::new(48, "(setq word-wrap t)");
        let start = session.number(&format!(
            "(progn (goto-char (point-max)) (forward-line -{lines}) \
               (set-window-start nil (point)) (goto-char (point-max)) (window-start))"
        ));
        for pass in ["first", "again", "from scratch"] {
            if pass == "from scratch" {
                session.engine = crate::font::metrics::test_catalog::layout_engine();
            }
            session
                .engine
                .layout_frame_rust(&mut session.eval, session.frame);
            assert_eq!(
                session.number("(window-start)"),
                start,
                "{lines} lines before the end, laid out {pass}"
            );
        }
    }
}

/// Two faces that differ only in `:extend` are drawn alike, and only one of
/// them fills its lines to the edge.
#[test]
fn a_highlight_to_the_edge_leaves_the_same_colors_on_other_lines_alone() {
    for word_wrap in ["nil", "t"] {
        let (mut eval, frame, _, _) =
            incr_editing_frame(&"some words on a line\n".repeat(8), 800, 600);
        realize_test_gui_frame(&mut eval, frame);
        eval.eval_str(&format!(
            "(progn (setq word-wrap {word_wrap})
                (overlay-put (make-overlay 1 106) 'face '(:background \"#abcdef\"))
                (setq highlight (make-overlay 22 43))
                (overlay-put highlight 'priority -50)
                (overlay-put highlight 'face '(:background \"#123456\" :extend t)))"
        ))
        .expect("setup");
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        engine.layout_frame_rust(&mut eval, frame);
        let filled: Vec<bool> = selected_window_layout_trace(&eval, &engine, frame)
            .matrix_rows
            .iter()
            .take(7)
            .map(|row| {
                row.glyph_areas[1]
                    .last()
                    .is_some_and(|glyph| format!("{:?}", glyph.kind).starts_with("Stretch"))
            })
            .collect();
        assert_eq!(
            filled,
            [false, true, false, false, false, false, false],
            "word-wrap {word_wrap}"
        );
    }
}

/// A row that starts inside of a string keeps the space of the line numbers.
#[test]
fn rows_that_continue_a_string_are_indented_by_the_line_numbers() {
    let string = "0123456789".repeat(12);
    for word_wrap in ["nil", "t"] {
        for property in [
            "(put-text-property 6 8 'display",
            "(overlay-put (make-overlay 6 8) 'display",
            "(overlay-put (make-overlay 6 8) 'before-string",
            "(overlay-put (make-overlay 6 8) 'after-string",
        ] {
            let (mut eval, frame, _, _) =
                incr_editing_frame(&"some words on a line\n".repeat(8), 800, 600);
            realize_test_gui_frame(&mut eval, frame);
            eval.eval_str(&format!(
                "(progn (setq word-wrap {word_wrap} display-line-numbers t) \
                   {property} \"{string}\"))"
            ))
            .expect("setup");
            let mut engine = crate::font::metrics::test_catalog::layout_engine();
            engine.layout_frame_rust(&mut eval, frame);
            let trace = selected_window_layout_trace(&eval, &engine, frame);
            let text: String = trace.matrix_rows[1].glyph_areas[1]
                .iter()
                .take(5)
                .map(|glyph| {
                    format!("{:?}", glyph.kind)
                        .replace("Char('", "")
                        .replace("')", "")
                })
                .collect();
            let (space, digit) = text.split_at(4);
            assert!(
                space == "    " && digit.starts_with(|ch: char| ch.is_ascii_digit()),
                "{property}, word-wrap {word_wrap}: {text:?}"
            );
            assert_eq!(trace.output_rows[1].start_col, 4, "{property}");
        }
    }
}

#[test]
fn the_cursor_stays_in_the_last_row_when_the_line_above_changes() {
    let mut session = Session::new(
        3,
        "(progn (goto-char (point-max)) (insert \"\\nlast line\\n\") \
           (forward-line -1) (set-window-start nil (point)) (goto-char (point-max)))",
    );
    session.step("start", "nil");
    session.step(
        "change",
        "(put-text-property (- (point-max) 6) (point-max) 'face nil)",
    );
}

/// GNU shows the cursor behind a string at the end of the buffer.
#[test]
fn the_cursor_at_the_end_of_the_buffer_is_behind_the_strings_there() {
    let mut wrong = Vec::new();
    for (text, end) in [("abc\n", 2), ("abc\n\n", 2), ("\n", 2), ("abc\ndef", 5)] {
        for property in ["before-string", "after-string"] {
            for start in ["(point-max)", "(line-beginning-position)"] {
                for numbers in ["nil", "t"] {
                    let (mut eval, frame, _, window) = incr_editing_frame(text, 800, 600);
                    realize_test_gui_frame(&mut eval, frame);
                    eval.eval_str(&format!(
                        "(progn (goto-char (point-max)) (setq display-line-numbers {numbers}) \
                           (overlay-put (make-overlay {start} (point-max)) '{property} \"<>\"))"
                    ))
                    .expect("setup");
                    let mut engine = crate::font::metrics::test_catalog::layout_engine();
                    engine.layout_frame_rust(&mut eval, frame);
                    let cursor = eval
                        .frame_manager()
                        .get(frame)
                        .and_then(|frame| frame.redisplay_snapshot(window))
                        .and_then(|snapshot| snapshot.phys_cursor.as_ref())
                        .map(|cursor| (cursor.x / 8, cursor.row));
                    let gutter = if numbers == "t" { 4 } else { 0 };
                    let row = text.matches('\n').count() as i64;
                    if cursor != Some((end + gutter, row)) {
                        wrong.push(format!("{text:?} {property} {start} {numbers}: {cursor:?}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Text that a process adds to the end of a buffer that shows its end.
fn appended_text(rng: &mut Lcg) -> String {
    let count = 1 + rng.below(3);
    (0..count)
        .map(|_| {
            let words = [0, 1, 4, 30, 90][rng.below(5)];
            let line = (0..words)
                .map(|_| WORDS[rng.below(WORDS.len())])
                .collect::<Vec<_>>()
                .join(" ");
            line + ["\n", "\n", ""][rng.below(3)]
        })
        .collect::<String>()
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

/// Where 40 appended texts leave the window, with the rows kept from one to the
/// next or with a full layout of each.
fn places_after_appended_text(
    seed: u64,
    setup: &str,
    keeps_rows: bool,
) -> Vec<(String, [usize; 3])> {
    let mut session = Session::new(seed, &format!("{setup} (goto-char (point-max))"));
    let mut places = Vec::new();
    for step in 0..40 {
        let text = appended_text(&mut session.rng);
        let form = format!("(progn (goto-char (point-max)) (insert \"{text}\") 0)");
        session.number(&form);
        if !keeps_rows {
            session.engine = crate::font::metrics::test_catalog::layout_engine();
        }
        session
            .engine
            .layout_frame_rust(&mut session.eval, session.frame);
        let label = format!(
            "{setup} seed {seed} step {step}: {form}: {:?}",
            session.engine.last_layout_stats()
        );
        let place = ["(window-start)", "(point)", "(window-vscroll nil t)"]
            .map(|form| session.number(form));
        if keeps_rows {
            assert_matches_full_layout_from(
                &mut session.eval,
                &mut session.engine,
                session.frame,
                &label,
                true,
            );
        }
        places.push((label, place));
    }
    places
}

/// Every appended text moves the window as a full layout of it does.
fn appended_text_scrolls_like_a_full_layout(setup: &str) {
    for seed in [5u64, 91, 407] {
        let kept = places_after_appended_text(seed, setup, true);
        let full = places_after_appended_text(seed, setup, false);
        for ((label, kept), (_, full)) in kept.iter().zip(&full) {
            assert_eq!(kept, full, "{label}");
        }
    }
}

#[test]
fn text_appended_at_point_scrolls_like_a_full_layout() {
    for setup in [
        "(setq word-wrap nil)",
        "(setq word-wrap t)",
        "(setq word-wrap t scroll-conservatively 101)",
        "(setq word-wrap t scroll-step 1)",
        "(setq word-wrap t scroll-margin 2 scroll-conservatively 101)",
        "(setq word-wrap t make-cursor-line-fully-visible nil)",
        "(setq truncate-lines t auto-hscroll-mode nil)",
        "(setq truncate-lines t auto-hscroll-mode nil scroll-conservatively 101)",
    ] {
        appended_text_scrolls_like_a_full_layout(setup);
    }
}

#[test]
fn appending_a_line_below_the_window_keeps_the_rows_that_stay() {
    for policy in [
        "scroll-conservatively 101",
        "scroll-conservatively 101 scroll-margin 1",
    ] {
        let mut session = Session::new(
            5,
            &format!(
                "(setq truncate-lines t auto-hscroll-mode nil {policy})
                 (erase-buffer)
                 (let ((i 0)) (while (< (setq i (1+ i)) 200) (insert (format \"line %d\\n\" i))))"
            ),
        );
        let rows = session.engine.last_layout_stats().relaid_body_rows;
        for line in 0..rows {
            session.number("(progn (insert \"one more\\n\") 0)");
            session
                .engine
                .layout_frame_rust(&mut session.eval, session.frame);
            let stats = session.engine.last_layout_stats().clone();
            assert_eq!(stats.full_windows, 0, "{policy} line {line}: {stats:?}");
        }
    }
}

/// Emacs 31.2 with lines of 18 pixels lets point reach row 53, 52 and 49 of a
/// text area of 992 pixels with margins of 1, 2 and 5 lines, and row 51, 50 and
/// 47 of 970 pixels: a row that is cut off does not count.
#[test]
fn moving_down_stops_above_a_scroll_margin_of_whole_rows() {
    let text: String = (0..300).map(|line| format!("line {line}\n")).collect();
    for height in [560, 565, 571] {
        let (mut eval, frame, _, _) = incr_editing_frame(&text, 640, height);
        realize_test_gui_frame(&mut eval, frame);
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        let number = |eval: &mut Context, form: &str| {
            eval.eval_str(form)
                .expect(form)
                .as_fixnum()
                .expect("fixnum")
        };
        for margin in [1, 2, 5] {
            number(
                &mut eval,
                &format!(
                    "(progn (setq truncate-lines t scroll-conservatively 101 scroll-margin {margin})
                            (set-window-start nil 1) (goto-char 1))"
                ),
            );
            engine.layout_frame_rust(&mut eval, frame);
            let mut lowest = 0;
            for _ in 0..80 {
                number(&mut eval, "(forward-line 1)");
                engine.layout_frame_rust(&mut eval, frame);
                let row = number(
                    &mut eval,
                    "(let ((rows 0) (at (point)))
                       (save-excursion
                         (goto-char (window-start))
                         (while (< (point) at) (forward-line 1) (setq rows (1+ rows))))
                       rows)",
                );
                lowest = lowest.max(row);
            }
            let whole_rows = number(&mut eval, "(window-body-height nil t)")
                / selected_window_layout_trace(&eval, &engine, frame).output_rows[0].height;
            assert_eq!(
                lowest,
                whole_rows - 1 - margin,
                "height {height} margin {margin}"
            );
        }
    }
}

/// A change in another window makes a redisplay check a window start inside a
/// line against the rows of that line. Where the start is one of them, the
/// rows on the screen stay.
#[test]
fn a_change_in_another_window_keeps_the_rows_below_a_start_inside_a_line() {
    let text = format!(
        "{}\n{}",
        "a long paragraph that wraps ".repeat(200),
        "tail\n".repeat(50)
    );
    let (mut eval, frame, _, selected) = incr_editing_frame(&text, 800, 600);
    realize_test_gui_frame(&mut eval, frame);
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    eval.eval_str("(setq truncate-lines nil)").expect("wrap");
    eval.eval_str(&window_below(200)).expect("two windows");
    engine.layout_frame_rust(&mut eval, frame);
    eval.eval_str(
        "(progn (goto-char 1) (vertical-motion 3) (set-window-start nil (point))
                (vertical-motion 4))",
    )
    .expect("start inside the line");
    engine.layout_frame_rust(&mut eval, frame);
    engine.layout_frame_rust(&mut eval, frame);
    let start = eval.eval_str("(window-start)").expect("window start");
    for change in [
        "(save-current-buffer (set-buffer \"below\") (insert \"x\"))",
        "(progn (forward-char 3) (save-current-buffer (set-buffer \"below\") (insert \"x\")))",
        "(progn (vertical-motion 2) (save-current-buffer (set-buffer \"below\") (insert \"x\")))",
    ] {
        eval.eval_str(change).expect(change);
        engine.layout_frame_rust(&mut eval, frame);
        let class = engine
            .last_layout_stats()
            .window_classes
            .get(&DisplayWindowId::new(selected.0 as i64))
            .copied();
        assert_ne!(class, Some(LayoutClass::Full), "{change}");
        assert!(class.is_some(), "{change}");
        assert_eq!(
            eval.eval_str("(window-start)").expect("window start"),
            start,
            "{change}"
        );
        assert_matches_full_layout(&mut eval, &mut engine, frame, change);
    }
}

const BOTTOMS: &[Step] = &{
    use Step::*;
    [
        Bottom, Bottom, Bottom, Bottom, Edit, Highlight, Move, ScrollRows, Page, Overlays,
        Properties,
    ]
};

#[test]
fn random_changes_with_a_bottom_that_moves_match_a_full_layout() {
    for setup in [
        "(setq word-wrap nil)",
        "(setq word-wrap t)",
        "(setq word-wrap t line-prefix \"> \" wrap-prefix \"    \")",
        "(setq truncate-lines t auto-hscroll-mode nil)",
        "(setq truncate-lines t auto-hscroll-mode nil scroll-margin 3)",
        "(goto-char (point-max)) (forward-line -12) (set-window-start nil (point))",
        &format!("(setq word-wrap t {RELATIVE})"),
        &format!("(setq truncate-lines t auto-hscroll-mode nil {RELATIVE})"),
    ] {
        random_session(setup, BOTTOMS, 25);
    }
}

/// The echo area or a window below takes lines from a window and gives them
/// back. The rows above stay where they are.
#[test]
fn a_window_whose_bottom_moves_keeps_its_rows() {
    for setup in [
        "(setq word-wrap t)",
        "(setq truncate-lines t auto-hscroll-mode nil)",
        &format!("(setq truncate-lines t auto-hscroll-mode nil {RELATIVE})"),
    ] {
        let mut session = Session::new(5, setup);
        session.number("(progn (forward-line 3) (setq shown (selected-window)) 0)");
        session.step("point", "nil");
        let window = session
            .eval
            .frame_manager()
            .get(session.frame)
            .expect("frame")
            .selected_window;
        let below = window_below(150);
        for form in [
            below.clone(),
            "(delete-other-windows-internal)".to_owned(),
            format!("(progn {below} (select-window (next-window nil 'none)))"),
            "(progn (select-window shown) (delete-other-windows-internal))".to_owned(),
        ] {
            session
                .eval
                .eval_str(&form)
                .unwrap_or_else(|error| panic!("{form}: {error:?}"));
            session
                .engine
                .layout_frame_rust(&mut session.eval, session.frame);
            let stats = session.engine.last_layout_stats().clone();
            assert_eq!(
                stats
                    .window_classes
                    .get(&DisplayWindowId::new(window.0 as i64)),
                Some(&LayoutClass::Scroll),
                "{setup}: {form}: {stats:?}"
            );
            assert!(
                stats.reused_rows + stats.reused_shifted_rows >= 20,
                "{setup}: {form}: {stats:?}"
            );
            assert_matches_full_layout(
                &mut session.eval,
                &mut session.engine,
                session.frame,
                &format!("{setup}: {form}"),
            );
        }
    }
}

/// Prompts as programs draw them at the end of a buffer, behind the text they
/// insert.
const PROMPTS: &[&str] = &[
    "(overlay-put prompt 'display \" > \")",
    "(overlay-put prompt 'display \" Me \\n > \")",
    "(progn (overlay-put prompt 'before-string \" Me \\n\") (overlay-put prompt 'display \" > \"))",
    "(progn (overlay-put prompt 'display \" > \") (overlay-put prompt 'after-string \"ghost\"))",
    "(progn (overlay-put prompt 'display \" > \")
            (overlay-put prompt 'face '(:height 1.4)))",
    "(put-text-property (- (point-max) 5) (point-max) 'display \" > \")",
    "(overlay-put prompt 'invisible t)",
    "(overlay-put prompt 'display (propertize \" > \" 'cursor t))",
    "(progn (overlay-put prompt 'display \" > \")
            (overlay-put prompt 'after-string (propertize \"ghost\" 'cursor t)))",
    "(overlay-put prompt 'face 'bold)",
];

#[test]
fn text_inserted_above_a_prompt_keeps_its_rows() {
    for (seed, prompt) in PROMPTS.iter().enumerate() {
        for policy in ["", "scroll-margin 1", "cursor-type nil"] {
            let mut session = Session::new(
                seed as u64 + 3,
                &format!(
                    "(setq truncate-lines t auto-hscroll-mode nil scroll-conservatively 101 {policy})
                     (erase-buffer)
                     (let ((i 0)) (while (< (setq i (1+ i)) 100) (insert (format \"line %d\\n\" i))))
                     (insert \"start\\n\\nabcd>\")
                     (setq prompt (make-overlay (- (point-max) 5) (point-max))
                           output (copy-marker (- (point-max) 7) t))
                     {prompt}
                     (goto-char (point-max))"
                ),
            );
            let mut full = 0;
            for step in 0..12 {
                let text = if step % 3 == 2 { "\\n\\nword" } else { " word" };
                session.number(&format!(
                    "(save-excursion (goto-char output) (insert \"{text}\") 0)"
                ));
                session
                    .engine
                    .layout_frame_rust(&mut session.eval, session.frame);
                let stats = session.engine.last_layout_stats().clone();
                full += stats.full_windows;
                assert_matches_full_layout_from(
                    &mut session.eval,
                    &mut session.engine,
                    session.frame,
                    &format!("{prompt} {policy} step {step}: {stats:?}"),
                    step % 3 == 2,
                );
            }
            // Kept rows do not say where the cursor is when a string takes it.
            if !prompt.contains("'cursor") {
                assert_eq!(full, 0, "{prompt} {policy}");
            }
        }
    }
}

#[test]
fn text_inserted_in_the_last_line_keeps_the_empty_row_below() {
    for policy in ["", "scroll-margin 1", "cursor-type nil"] {
        let mut session = Session::new(
            17,
            &format!(
                "(setq truncate-lines t auto-hscroll-mode nil scroll-conservatively 101 {policy})
                 (erase-buffer)
                 (let ((i 0)) (while (< (setq i (1+ i)) 100) (insert (format \"line %d\\n\" i))))
                 (goto-char (point-max))"
            ),
        );
        let mut full = 0;
        for step in 0..12 {
            session.number("(save-excursion (goto-char (1- (point-max))) (insert \" word\") 0)");
            session
                .engine
                .layout_frame_rust(&mut session.eval, session.frame);
            let stats = session.engine.last_layout_stats().clone();
            full += stats.full_windows;
            assert_matches_full_layout_from(
                &mut session.eval,
                &mut session.engine,
                session.frame,
                &format!("{policy} step {step}: {stats:?}"),
                false,
            );
        }
        assert_eq!(full, 0, "{policy}");
    }
}
