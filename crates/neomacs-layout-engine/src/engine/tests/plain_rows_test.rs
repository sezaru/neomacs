//! Row queries answered from the font metrics must report exactly the rows of
//! the canonical layout, over random text, faces, overlays and settings.

use super::*;
use neomacs_display_protocol::{GraphicalBackend, GraphicalDisplayIdentity};
use neovm_core::buffer::LispCharPos1;
use neovm_core::window::{
    DisplayRowSnapshot, FrameDisplayIdentity, WindowDisplaySnapshot, WindowLayoutQueryScope,
};
use std::num::NonZeroUsize;

pub(super) struct Lcg(u64);

impl Lcg {
    pub(super) fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub(super) fn below(&mut self, n: usize) -> usize {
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
    "\t",
    "x)",
    "\t\t",
    "=>",
    "of",
    "naïve—«Ø»",
];

const FACES: [&str; 9] = [
    "bold",
    "'(:height 1.5)",
    "'(:height 0.7 :slant italic)",
    "'(:background \"#123456\" :extend t)",
    "'(bold (:foreground \"red\"))",
    "'(:overline t)",
    "'(:background \"#223344\" :height 1.2 :extend t)",
    "'(:underline t)",
    "'(:box (:line-width (-1 . -1) :color \"red\"))",
];

fn face(rng: &mut Lcg) -> String {
    let face = FACES[rng.below(FACES.len())];
    if face.starts_with('\'') {
        face.to_owned()
    } else {
        format!("'{face}")
    }
}

/// Lines that wrap, some of which fill their last row.
pub(super) fn wrapping_source(rng: &mut Lcg, lines: usize) -> String {
    (0..lines)
        .map(|_| {
            let chars = [3, 40, 97, 98, 99, 100, 196, 300, 900][rng.below(9)];
            let longest_word = [1, 8, 20, 150][rng.below(4)];
            let mut line = String::new();
            while line.len() < chars {
                line.extend((0..1 + rng.below(longest_word)).map(|_| 'x'));
                line.extend((0..[1, 1, 1, 3][rng.below(4)]).map(|_| ' '));
            }
            line.truncate(chars);
            line.push('\n');
            line
        })
        .collect()
}

fn source(rng: &mut Lcg, lines: usize, plain: bool) -> String {
    let mut text: String = (0..lines)
        .map(|_| {
            let words = [0, 1, 4, 9, if plain { 9 } else { 60 }][rng.below(5)];
            let mut line = (0..words)
                .map(|_| WORDS[rng.below(WORDS.len())])
                .collect::<Vec<_>>()
                .join(" ");
            if !plain && rng.below(12) == 0 {
                line.push_str(["e\u{301}", "\u{5d0}\u{5d1} a", "日本", "a\u{a0}b"][rng.below(4)]);
            }
            line.push('\n');
            line
        })
        .collect();
    if rng.below(2) == 0 {
        text.push_str("no final newline");
    }
    text
}

pub(super) fn rows(rows: &[DisplayRowSnapshot]) -> Vec<String> {
    rows.iter()
        .map(|row| {
            format!(
                "{} y{} h{}+{} x{}..{} c{}..{} {:?}..{:?} {:?} {:?} {:?}",
                row.row,
                row.y,
                row.height,
                row.extra_line_spacing,
                row.start_x,
                row.end_x,
                row.start_col,
                row.end_col,
                row.start_buffer_pos
                    .map(crate::coords::lisp_char_pos_to_layout_i64),
                row.end_buffer_pos
                    .map(crate::coords::lisp_char_pos_to_layout_i64),
                row.end_source,
                row.leading_skip,
                row.truncated_end_buffer_pos
                    .map(crate::coords::lisp_char_pos_to_layout_i64),
            )
        })
        .collect()
}

pub(super) fn assert_same(
    measured: Vec<String>,
    expected: Vec<String>,
    context: &str,
    scope: WindowLayoutQueryScope,
) {
    if let Some(at) = (0..measured.len().max(expected.len()))
        .find(|&index| measured.get(index) != expected.get(index))
    {
        let around = |list: &[String]| {
            list[at.saturating_sub(2).min(list.len())..]
                .iter()
                .take(5)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n  ")
        };
        panic!(
            "{context}: {scope:?}\nmeasured\n  {}\nlaid out\n  {}",
            around(&measured),
            around(&expected)
        );
    }
}

/// The places a column can lead to on the rows up to `last`.
fn points(snapshot: &WindowDisplaySnapshot, last: Option<i64>) -> Vec<String> {
    let mut points: Vec<_> = snapshot
        .iter_points()
        .filter(|point| Some(point.row) <= last && point.role.is_goal_stop(true))
        .collect();
    points.sort_by_key(|point| (point.row, point.x, point.buffer_pos));
    points
        .iter()
        .map(|point| {
            format!(
                "{} {} x{} y{} c{} {:?}",
                point.row,
                crate::coords::lisp_char_pos_to_layout_i64(point.buffer_pos),
                point.x,
                point.y,
                point.col,
                point.role
            )
        })
        .collect()
}

/// Whether the fonts come from the system's font matching, the only one that
/// picks a font without knowing the character.
fn system_fonts(seed: u64) -> bool {
    cfg!(target_os = "linux") && !seed.is_multiple_of(5)
}

fn fonts(seed: u64) -> crate::font::metrics::test_catalog::TestFontCatalog {
    let catalog = crate::font::metrics::test_catalog::standard_catalog();
    #[cfg(target_os = "linux")]
    if system_fonts(seed) {
        return catalog.to_native_fontconfig();
    }
    catalog.clone()
}

pub(super) struct Session {
    pub(super) eval: Context,
    pub(super) frame: neovm_core::window::FrameId,
    buffer: BufferId,
    pub(super) engine: LayoutEngine,
    pub(super) rng: Lcg,
    queries: usize,
}

impl Session {
    pub(super) fn new(seed: u64, lines: usize, plain: bool, setup: &str) -> Self {
        let mut rng = Lcg(seed);
        let text = source(&mut rng, lines, plain);
        Self::with_text(rng, seed, text, setup)
    }

    pub(super) fn with_text(rng: Lcg, seed: u64, text: String, setup: &str) -> Self {
        let (mut eval, frame, buffer, _) = incr_editing_frame(&text, 800, 600);
        realize_test_gui_frame(&mut eval, frame);
        install_test_gnu_line_number_face_inheritance(&mut eval);
        let display = GraphicalDisplayIdentity::anonymous_connection(GraphicalBackend::Wayland);
        eval.frame_manager_mut()
            .get_mut(frame)
            .expect("frame")
            .set_display_identity(FrameDisplayIdentity::Graphical(display.clone()));
        eval.eval_str(&format!(
            "(progn (put 'display-table 'char-table-extra-slots 18) (goto-char 1) {setup})"
        ))
        .expect("setup");
        if splits(seed) {
            // Rows of a window that starts below and beside another one.
            for direction in [
                neovm_core::window::SplitDirection::Vertical,
                neovm_core::window::SplitDirection::Horizontal,
            ] {
                let window = eval.frame_manager().get(frame).unwrap().selected_window;
                eval.frame_manager_mut()
                    .split_window(
                        frame,
                        window,
                        direction,
                        buffer,
                        None,
                        neovm_core::window::SplitPlacement::BeforeTarget,
                    )
                    .expect("split");
            }
        }
        let mut engine = crate::LayoutEngine::new_without_font_metrics();
        engine.install_font_metrics(fonts(seed).metrics_service());
        engine.set_display_identity(display);
        engine.layout_frame_rust(&mut eval, frame);
        Self {
            eval,
            frame,
            buffer,
            engine,
            rng,
            queries: 0,
        }
    }

    pub(super) fn eval(&mut self, form: &str) -> i64 {
        self.eval
            .eval_str(form)
            .unwrap_or_else(|error| panic!("{form}: {error:?}"))
            .as_fixnum()
            .unwrap_or(0)
    }

    pub(super) fn pos(&mut self) -> usize {
        let begin = self.eval("(point-min)") as usize;
        let end = self.eval("(point-max)") as usize;
        begin + self.rng.below(end + 1 - begin)
    }

    fn check(&mut self, context: &str) {
        let start = self.pos();
        let start = self.eval(&format!(
            "(save-excursion (goto-char (max (point-min) {start})) (beginning-of-line) (point))"
        ));
        let start = LispCharPos1::new(start);
        let count = NonZeroUsize::new(1 + self.rng.below(12)).expect("nonzero");
        let near = |rng: &mut Lcg, chars| {
            LispCharPos1::new(
                crate::coords::lisp_char_pos_to_layout_i64(start) + 1 + rng.below(chars) as i64,
            )
        };
        let scope = match self.rng.below(6) {
            0 | 1 => WindowLayoutQueryScope::TextExtentGeometry {
                buffer: self.buffer,
                start,
                end: {
                    let end = near(&mut self.rng, 200);
                    let line_start = self.eval(&format!(
                        "(save-excursion (goto-char {}) (line-beginning-position))",
                        crate::coords::lisp_char_pos_to_layout_i64(end) + 1
                    ));
                    let line_start = LispCharPos1::new(line_start);
                    if self.rng.below(2) == 0 && line_start > start {
                        line_start
                    } else {
                        end
                    }
                },
                width: [None, Some(900), Some(300)][self.rng.below(3)],
                height: NonZeroUsize::new([0, 0, 30, 100][self.rng.below(4)]),
            },
            2 => WindowLayoutQueryScope::RowGeometry { start, count },
            3 => WindowLayoutQueryScope::Rows { start, count },
            4 => WindowLayoutQueryScope::RowGeometryUntil {
                start,
                count,
                stop_after: near(&mut self.rng, 80),
            },
            _ => WindowLayoutQueryScope::RowsUntil {
                start,
                count,
                stop_after: near(&mut self.rng, 80),
            },
        };
        let window = self
            .eval
            .frame_manager()
            .get(self.frame)
            .expect("frame")
            .selected_window;
        let mut ask = |plain_rows_off| {
            self.engine.plain_rows_off = plain_rows_off;
            self.engine
                .query_window_layout(&mut self.eval, self.frame, window, scope)
                .expect("row query")
        };
        let measured = ask(false);
        let laid_out = ask(true);
        self.queries += 1;
        let measured = measured.geometry().expect("measured rows");
        let laid_out = laid_out.geometry().expect("laid out rows");
        let complete = match scope {
            WindowLayoutQueryScope::RowGeometry { .. } | WindowLayoutQueryScope::Rows { .. } => {
                measured.rows.len() == count.get()
            }
            WindowLayoutQueryScope::RowGeometryUntil { stop_after, .. }
            | WindowLayoutQueryScope::RowsUntil { stop_after, .. } => {
                measured.rows.len() == count.get()
                    || measured
                        .rows
                        .last()
                        .and_then(|row| row.truncated_end_buffer_pos.or(row.end_buffer_pos))
                        >= Some(stop_after)
            }
            _ => false,
        };
        let wanted_end = match scope {
            WindowLayoutQueryScope::RowGeometryUntil { stop_after, .. }
            | WindowLayoutQueryScope::RowsUntil { stop_after, .. } => Some(stop_after),
            _ => Some(LispCharPos1::new(i64::MAX - 1)),
        };
        // The full layout may hold more rows than it was asked for.
        let count = if complete {
            measured.rows.len()
        } else {
            usize::MAX
        };
        let mut expected = laid_out.rows.clone();
        expected.truncate(count);
        // The full layout reads no more of a cut line than the query needs.
        if let Some((row, measured)) = expected.last_mut().zip(measured.rows.last())
            && row.truncated_end_buffer_pos < measured.truncated_end_buffer_pos
            && row.truncated_end_buffer_pos >= wanted_end
        {
            row.truncated_end_buffer_pos = measured.truncated_end_buffer_pos;
        }
        assert_same(rows(&measured.rows), rows(&expected), context, scope);
        if measured.content_kind.has_points() {
            let last = measured.rows.last().map(|row| row.row);
            let expected = points(laid_out, last);
            assert_same(points(measured, last), expected, context, scope);
            // Whether an empty last row is among these depends on `count`.
            let shared = measured.body_rows.len().min(laid_out.body_rows.len());
            assert!(
                shared + 1 >= measured.body_rows.len(),
                "{context}: {scope:?}"
            );
            assert_eq!(measured.body_rows[..shared], laid_out.body_rows[..shared]);
            assert_eq!(measured.line_number_cols, laid_out.line_number_cols);
            if measured.line_number_cols > 0 {
                assert_eq!(
                    measured.line_number_row_capacity,
                    laid_out.line_number_row_capacity
                );
            }
            assert_eq!(measured.buffer_modiff, laid_out.buffer_modiff);
        }
    }

    pub(super) fn change(&mut self) -> String {
        let (a, b) = (self.pos(), self.pos());
        let (start, end) = (a.min(b), a.max(b).min(a.min(b) + 120));
        let face = face(&mut self.rng);
        let form = match self.rng.below(12) {
            0..=2 => format!("(put-text-property {start} {end} 'face {face})"),
            3 | 4 => format!("(overlay-put (make-overlay {start} {end}) 'face {face})"),
            5 => format!(
                "(let ((o (make-overlay {start} {end})))
                   (overlay-put o 'priority {}) (overlay-put o 'face {face}))",
                self.rng.below(5) as i64 - 2
            ),
            6 => format!(
                "(let ((o (make-overlay {start} {end})))
                   (overlay-put o 'window (selected-window)) (overlay-put o 'face {face}))"
            ),
            7 => format!("(progn (goto-char {start}) (insert \"new\\ttext\\nline \"))"),
            8 => format!("(delete-region {start} (min (+ {start} 9) {end}))"),
            9 => format!("(progn (widen) (narrow-to-region {start} {end}))"),
            10 => "(widen)".to_owned(),
            _ => format!("(progn (goto-char {start}) (insert \"\\n\"))"),
        };
        self.eval(&form);
        form
    }

    fn run(&mut self, seed: u64, steps: usize) {
        for step in 0..steps {
            let change = self.change();
            for _ in 0..4 {
                self.check(&format!("seed {seed} step {step} after {change}"));
            }
        }
    }
}

/// Half as wide, few of the lines fit in one row.
fn splits(seed: u64) -> bool {
    seed.is_multiple_of(3)
}

/// Hide some characters, most of them without a trace.
const HIDDEN_TEXT: &str = "(let ((n 1))
       (setq buffer-invisibility-spec '(gone (folded)))
       (while (< n (- (point-max) 12))
         (put-text-property n (+ n 1 (% n 11)) 'invisible
                            (aref [gone kept folded gone (kept gone)] (% n 5)))
         (setq n (+ n 7 (% n 31)))))";

/// Hide the ends of lines together with whole lines.
const HIDDEN_LINES: &str = "(let ((n 40))
       (while (< n (- (point-max) 200))
         (overlay-put (make-overlay n (+ n 90)) 'invisible t)
         (put-text-property (+ n 95) (+ n 99) 'invisible t)
         (setq n (+ n 211))))";

/// Lines with something in front of their rows.
const PREFIXES: &str = "(let ((n 1)
             (prefixes (vector \"  \" nil (propertize \"> \" 'face 'bold) \"\"
                               (propertize \"» \" 'face '(:height 1.3))
                               \"    \" 7)))
       (while (< n (point-max))
         (let ((end (min (point-max) (+ n 41 (% n 90)))))
           (put-text-property n end 'line-prefix (aref prefixes (% n 7)))
           (put-text-property n end 'wrap-prefix (aref prefixes (% (/ n 7) 7)))
           (setq n end))))";

/// The same with blank space, in lines that start with hidden characters.
const SPACE_PREFIXES: &str = "(progn
       (put-text-property 1 (point-max) 'line-prefix '(space :width 3))
       (put-text-property 1 (point-max) 'wrap-prefix '(space :align-to 5))
       (goto-char 1)
       (while (search-forward \"\n\" nil t)
         (if (= (% (point) 3) 0)
             (put-text-property (point) (min (point-max) (+ (point) 4)) 'invisible t)))
       (goto-char 1))";

/// Rows with less room than the first row of their line.
const WIDE_WRAP_PREFIX: &str = "(progn
       (setq word-wrap t)
       (put-text-property 1 (point-max) 'wrap-prefix (make-string 14 ?>)))";

/// Lines with a string in one of the margins, as a log of changes has them.
const MARGINS: &str = "(progn
       (set-window-margins nil 2 14)
       (goto-char 1)
       (while (search-forward \"\n\" nil t)
         (overlay-put (make-overlay (point) (min (point-max) (+ (point) (% (point) 3))))
                      (if (= (% (point) 4) 0) 'after-string 'before-string)
                      (propertize \"o\" 'display
                                  (list (list 'margin (if (= (% (point) 5) 0)
                                                          'left-margin 'right-margin))
                                        (concat (propertize \"Zoë\" 'face 'bold)
                                                \"  2 days\")))))
       (goto-char 1))";

const SETTINGS: [&str; 22] = [
    "",
    "(setq truncate-lines t)",
    "(setq tab-width 4)",
    "(set (make-local-variable 'char-property-alias-alist) '((face font-lock-face)))
     (put-text-property 3 40 'font-lock-face 'bold)",
    "(set (make-local-variable 'face-remapping-alist) '((default (:background \"#101010\"))))",
    "(set (make-local-variable 'fontification-functions) '(ignore))
     (put-text-property 1 (point-max) 'fontified t)",
    "(set-window-fringes nil 0 0)",
    "(setq word-wrap t header-line-format \"header\")",
    "(set-window-margins nil 3 2)",
    "(setq tab-line-format \"tabs\" header-line-format \"header\")",
    "(progn (setq standard-display-table (make-char-table 'display-table))
            (aset standard-display-table 233 [?e]))",
    "(progn (set (make-local-variable 'buffer-display-table) (make-char-table 'display-table))
            (aset buffer-display-table 160 [?>]))",
    "(setq display-line-numbers t)",
    "(setq display-line-numbers 'relative truncate-lines t)",
    "(setq display-line-numbers 'relative display-line-numbers-current-absolute nil
           display-line-numbers-width 5)",
    "(setq display-line-numbers t display-line-numbers-widen t header-line-format \"header\")",
    "(setq header-line-format
           '(:eval (propertize \"header\" 'face
                     (list :height (if (= (% (point) 2) 0) 1.0 2.5)))))",
    "(let ((n 1))
       (subst-char-in-region 1 (point-max) 9 ?x)
       (while (< n (point-max))
         (if (= (char-after n) 10) nil
           (put-text-property n (1+ n) 'display
                              (list 'space :align-to (if (= (% n 3) 0) 12.5 (% n 40)))))
         (setq n (+ n 17))))",
    "(progn
       (put 'plain-link 'mouse-face 'bold)
       (put 'tall-link 'face '(:height 1.3))
       (put-text-property 5 60 'category 'plain-link)
       (put-text-property 70 160 'category 'tall-link)
       (put-text-property 90 100 'face 'bold)
       (put-text-property 110 120 'face nil)
       (put-text-property 200 400 'category 'tall-link))",
    "(let ((n 1))
       (setq truncate-lines t display-line-numbers t)
       (subst-char-in-region 1 (point-max) 9 ?x)
       (while (< n (point-max))
         (if (= (char-after n) 10) nil
           (put-text-property n (1+ n) 'display
                              (list 'space :width (if (= (% n 3) 0) (% n 7)
                                                    (if (= (% n 3) 1) (list (% n 60))
                                                      (cons 2.3 'width))))))
         (setq n (+ n 13))))",
    "(let ((n 1))
       (while (< n (- (point-max) 6))
         (overlay-put (make-overlay n n) 'before-string
                      (propertize \" \" 'display '((left-fringe right-triangle bold))))
         (overlay-put (make-overlay n (+ n 5)) 'after-string
                      (propertize \"xy\" 'display '(right-fringe question-mark)))
         (setq n (+ n 37))))",
    "(progn
       (put 'error-mark 'face '(:height 1.3))
       (put 'error-mark 'priority 110)
       (overlay-put (make-overlay 20 60) 'category 'error-mark)
       (overlay-put (make-overlay 90 120) 'category 'error-mark)
       (overlay-put (make-overlay 200 220) 'category 'plain-mark))",
];

fn with(settings: &str, text: &str) -> String {
    format!("(progn {settings} {text})")
}

fn settings() -> Vec<String> {
    SETTINGS
        .iter()
        .map(|setup| (*setup).to_owned())
        .chain([
            HIDDEN_TEXT.to_owned(),
            with("(setq truncate-lines t)", HIDDEN_TEXT),
            HIDDEN_LINES.to_owned(),
            with(
                "(setq truncate-lines t display-line-numbers t)",
                HIDDEN_LINES,
            ),
            PREFIXES.to_owned(),
            with("(setq truncate-lines t display-line-numbers t)", PREFIXES),
            SPACE_PREFIXES.to_owned(),
            MARGINS.to_owned(),
            with("(setq truncate-lines t)", MARGINS),
        ])
        .collect()
}

#[test]
fn rows_of_plain_lines_match_the_full_layout() {
    let settings = settings();
    let mut counts = vec![(0, 0); settings.len()];
    for seed in 0..settings.len() as u64 * 3 {
        let setting = seed as usize % settings.len();
        let mut session = Session::new(seed, 30, true, &settings[setting]);
        session.run(seed, 12);
        if !splits(seed) && system_fonts(seed) {
            counts[setting].0 += session.engine.plain_row_hits;
            counts[setting].1 += session.queries;
        }
    }
    for ((hits, queries), setup) in counts.into_iter().zip(settings) {
        assert!(
            hits * 10 >= queries,
            "{hits} of {queries} queries needed no layout ({setup})"
        );
    }
}

#[test]
fn rows_of_other_lines_match_the_full_layout() {
    let hazards = [
        "(progn (set (make-local-variable 'buffer-display-table) (make-char-table 'display-table))
                (aset buffer-display-table 10 [?$ 10]))",
        "(put-text-property 20 24 'display \"two\\nlines\")",
        "(progn (setq buffer-invisibility-spec '((folded . t)))
                (put-text-property 30 90 'invisible 'folded))",
        "(overlay-put (make-overlay 40 60) 'before-string \"> \")",
        "(overlay-put (make-overlay 40 60) 'after-string \"\\n\")",
        "(overlay-put (make-overlay 40 40) 'after-string \"empty\")",
        "(progn (set-window-margins nil 0 9)
                (overlay-put (make-overlay 40 60) 'before-string
                             (propertize \"o\" 'display
                                         (list '(margin right-margin)
                                               (propertize \"tall\" 'face '(:height 2.0))))))",
        "(put-text-property 1 80 'line-prefix (propertize \"  | \" 'display '(raise 0.3)))",
        "(overlay-put (make-overlay 1 80) 'line-prefix \"  | \")",
        "(progn (put-text-property 1 (point-max) 'wrap-prefix \"  \")
                (put-text-property 1 (point-max) 'line-prefix \"\tx\"))",
        "(set (make-local-variable 'line-spacing) 4)",
        "(put-text-property 20 60 'line-height 1.4)",
        "(setq display-line-numbers 'visual)",
        "(set (make-local-variable 'face-remapping-alist) '((default (:height 1.6))))",
        "(set (make-local-variable 'buffer-display-table) (make-char-table 'display-table))
         (aset buffer-display-table ?a [?a ?a])",
        "(set (make-local-variable 'selective-display) 4)",
        "(put-text-property 10 30 'face '(:box t))",
        "(put-text-property 10 30 'face '(:box (:line-width (2 . -1))))",
        "(put-text-property 10 30 'face '(:box (:line-width -2)))",
        "(progn (put 'hidden-link 'invisible t) (put-text-property 30 90 'category 'hidden-link))",
        "(put-text-property 20 60 'display '(raise 0.3))",
        "(put-text-property 30 34 'display '(space :width 3))",
        "(progn (put 'hidden-mark 'invisible t)
                (overlay-put (make-overlay 30 90) 'category 'hidden-mark))",
        "(overlay-put (make-overlay 40 60) 'before-string
                      (concat \"x\" (propertize \" \" 'display '(left-fringe question-mark))))",
        "(overlay-put (make-overlay (point-max) (point-max)) 'before-string
                      (propertize \" \" 'display '(left-fringe question-mark)))",
        "(progn (setq composition-function-table (make-char-table nil))
                (aset composition-function-table ?ï (list (vector \"ai\" 1 'ignore))))",
        "(progn (setq glyphless-char-display (make-char-table 'glyphless-char-display))
                (aset glyphless-char-display ?ï 'hex-code))",
    ];
    for seed in 0..hazards.len() as u64 * 2 {
        let setup = hazards[seed as usize % hazards.len()];
        Session::new(seed, 30, seed % 2 == 0, setup).run(seed, 8);
    }
}

#[test]
fn a_string_beside_the_text_keeps_the_height_of_an_empty_last_line() {
    for property in [
        "'before-string (propertize \"o\" 'display '((margin right-margin) \"now\"))",
        "'after-string (propertize \"o\" 'display '((margin left-margin) \"now\"))",
        "'after-string (propertize \" \" 'display '(left-fringe question-mark))",
    ] {
        let setup = format!(
            "(progn (set-window-margins nil 2 9)
                    (overlay-put (make-overlay (point-max) (point-max)) {property}))"
        );
        let mut session = Session::with_text(Lcg(1), 1, "one\ntwo\n".to_owned(), &setup);
        session.engine.plain_rows_off = true;
        let window = session
            .eval
            .frame_manager()
            .get(session.frame)
            .expect("frame")
            .selected_window;
        let scope = WindowLayoutQueryScope::RowGeometry {
            start: LispCharPos1::new(5),
            count: NonZeroUsize::new(2).expect("nonzero"),
        };
        let query = session
            .engine
            .query_window_layout(&mut session.eval, session.frame, window, scope)
            .expect("row query");
        let rows = &query.geometry().expect("laid out rows").rows;
        assert_eq!(rows.len(), 2, "{property}");
        assert_eq!(rows[1].height, rows[0].height, "{property}");
    }
}

#[test]
fn rows_at_the_end_of_the_text_match_the_full_layout() {
    let at_end = [
        "'before-string (propertize \"o\" 'display '((margin right-margin) \"now\"))",
        "'after-string (propertize \"o\" 'display '((margin left-margin) \"now\"))",
        "'before-string (propertize \" \" 'display '(left-fringe question-mark))",
        "'before-string \"> \"",
        "'line-prefix \"> \"",
        "'face '(:height 1.5)",
    ];
    for text in ["one\ntwo words\n", "one\n\n", "\n", "one\ntwo"] {
        for property in at_end {
            let setup = format!(
                "(progn (set-window-margins nil 2 9)
                        (overlay-put (make-overlay (point-max) (point-max)) {property}))"
            );
            let mut session = Session::with_text(Lcg(1), 1, text.to_owned(), &setup);
            for _ in 0..40 {
                session.check(&format!("{property} behind {text:?}"));
            }
        }
    }
}

#[test]
fn rows_of_wrapping_lines_match_the_full_layout() {
    let settings = [
        "",
        "(setq word-wrap t)",
        "(setq word-wrap t display-line-numbers t)",
        "(setq display-line-numbers 'relative)",
        "(progn (setq word-wrap t) (set-window-margins nil 3 2))",
        "(setq truncate-lines t)",
        "(setq truncate-lines t display-line-numbers 'relative)",
        "(progn (setq word-wrap t word-wrap-by-category t))",
        "(progn (setq word-wrap t) (set-window-fringes nil 0 0))",
        "(progn (setq word-wrap t) (set-window-fringes nil 8 0))",
        "(progn (setq word-wrap t)
                (set (make-local-variable 'face-remapping-alist)
                     '((default (:background \"#101010\")))))",
        HIDDEN_TEXT,
        &with("(setq word-wrap t)", HIDDEN_TEXT),
        &with("(setq word-wrap t display-line-numbers t)", HIDDEN_LINES),
        PREFIXES,
        &with("(setq word-wrap t)", PREFIXES),
        &with("(setq word-wrap t)", SPACE_PREFIXES),
        WIDE_WRAP_PREFIX,
    ];
    let mut hits = vec![0; settings.len()];
    let mut queries = 0;
    for seed in 0..settings.len() as u64 * 4 {
        let setting = seed as usize % settings.len();
        let mut rng = Lcg(seed);
        let text = wrapping_source(&mut rng, 25)
            .split_inclusive('\n')
            .map(|line| match rng.below(3) {
                0 => line.replace("xxx", "xéx"),
                _ => line.to_owned(),
            })
            .collect();
        let mut session = Session::with_text(rng, seed, text, settings[setting]);
        session.run(seed, 12);
        hits[setting] += session.engine.plain_row_hits;
        queries += session.queries;
    }
    assert!(
        hits[..7]
            .iter()
            .chain(&hits[11..])
            .all(|hits| hits * settings.len() * 6 >= queries),
        "too few of {queries} queries needed no layout: {hits:?}"
    );
}

#[test]
fn a_row_query_fontifies_the_lines_it_covers() {
    let setup = "(progn
        (setq word-wrap t fontified-from nil)
        (set (make-local-variable 'fontification-functions)
             (list (function (lambda (start)
               (setq fontified-from (cons start fontified-from))
               (let ((end (min (point-max) (+ start 150))))
                 (put-text-property start end 'fontified t)
                 (put-text-property start (min end (+ start 20)) 'face '(:height 1.5))))))))";
    let mut hits = 0;
    for seed in 0..12 {
        let mut session = Session::new(seed, 60, true, setup);
        for step in 0..12 {
            let change = session.change();
            session.eval("(set-text-properties (point-min) (point-max) nil)");
            session.check(&format!("seed {seed} step {step} after {change}"));
        }
        hits += session.engine.plain_row_hits;
    }
    assert!(hits > 0);
}
