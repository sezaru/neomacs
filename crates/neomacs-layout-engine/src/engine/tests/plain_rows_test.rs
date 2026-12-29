//! Row queries answered from the font metrics must report exactly the rows of
//! the canonical layout, over random text, faces, overlays and settings.

use super::*;
use neomacs_display_protocol::{GraphicalBackend, GraphicalDisplayIdentity};
use neovm_core::buffer::LispCharPos1;
use neovm_core::window::{FrameDisplayIdentity, WindowDisplaySnapshot, WindowLayoutQueryScope};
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

const WORDS: [&str; 9] = [
    "a", "word", "wrapping", "(defun", "\t", "x)", "\t\t", "=>", "of",
];

const FACES: [&str; 8] = [
    "bold",
    "'(:height 1.5)",
    "'(:height 0.7 :slant italic)",
    "'(:background \"#123456\" :extend t)",
    "'(bold (:foreground \"red\"))",
    "'(:overline t)",
    "'(:background \"#223344\" :height 1.2 :extend t)",
    "'(:underline t)",
];

fn face(rng: &mut Lcg) -> String {
    let face = FACES[rng.below(FACES.len())];
    if face.starts_with('\'') {
        face.to_owned()
    } else {
        format!("'{face}")
    }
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
                line.push('é');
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

fn rows(snapshot: &WindowDisplaySnapshot) -> Vec<String> {
    snapshot
        .rows
        .iter()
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
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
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
        let (geometry, full) = if self.rng.below(3) == 0 {
            let end = LispCharPos1::new(
                crate::coords::lisp_char_pos_to_layout_i64(start) + 2 + self.rng.below(200) as i64,
            );
            let width = [None, Some(900), Some(300)][self.rng.below(3)];
            let height = NonZeroUsize::new([0, 0, 30, 100][self.rng.below(4)]);
            let buffer = self.buffer;
            (
                WindowLayoutQueryScope::TextExtentGeometry {
                    buffer,
                    start,
                    end,
                    width,
                    height,
                },
                WindowLayoutQueryScope::TextExtent {
                    buffer,
                    start,
                    end,
                    width,
                    height,
                },
            )
        } else if self.rng.below(2) == 0 {
            (
                WindowLayoutQueryScope::RowGeometry { start, count },
                WindowLayoutQueryScope::Rows { start, count },
            )
        } else {
            let stop_after = LispCharPos1::new(
                crate::coords::lisp_char_pos_to_layout_i64(start) + 1 + self.rng.below(80) as i64,
            );
            (
                WindowLayoutQueryScope::RowGeometryUntil {
                    start,
                    count,
                    stop_after,
                },
                WindowLayoutQueryScope::RowsUntil {
                    start,
                    count,
                    stop_after,
                },
            )
        };
        let window = self
            .eval
            .frame_manager()
            .get(self.frame)
            .expect("frame")
            .selected_window;
        let mut ask = |scope| {
            self.engine
                .query_window_layout(&mut self.eval, self.frame, window, scope)
                .expect("row query")
        };
        let measured = ask(geometry);
        let laid_out = ask(full);
        self.queries += 1;
        let measured = measured.geometry().expect("measured rows");
        let complete = match geometry {
            WindowLayoutQueryScope::RowGeometry { .. } => measured.rows.len() == count.get(),
            WindowLayoutQueryScope::RowGeometryUntil { stop_after, .. } => {
                measured.rows.len() == count.get()
                    || measured.rows.last().and_then(|row| row.end_buffer_pos) >= Some(stop_after)
            }
            _ => false,
        };
        let measured = rows(measured);
        let mut laid_out = rows(laid_out.geometry().expect("laid out rows"));
        // The full layout may hold more rows than it was asked for.
        if complete {
            laid_out.truncate(measured.len());
        }
        assert_eq!(measured, laid_out, "{context}: {geometry:?}");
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

const SETTINGS: [&str; 16] = [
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
];

#[test]
fn rows_of_plain_lines_match_the_full_layout() {
    for seed in 0..SETTINGS.len() as u64 * 3 {
        let setup = SETTINGS[seed as usize % SETTINGS.len()];
        let mut session = Session::new(seed, 30, true, setup);
        session.run(seed, 12);
        let hits = session.engine.plain_row_hits;
        assert!(
            splits(seed) || hits * 5 >= session.queries,
            "seed {seed}: {hits} of {} queries needed no layout ({setup})",
            session.queries
        );
    }
}

#[test]
fn rows_of_other_lines_match_the_full_layout() {
    let hazards = [
        "(progn (set (make-local-variable 'buffer-display-table) (make-char-table 'display-table))
                (aset buffer-display-table 10 [?$ 10]))",
        "(put-text-property 20 24 'display \"two\\nlines\")",
        "(put-text-property 30 90 'invisible t)",
        "(overlay-put (make-overlay 40 60) 'before-string \"> \")",
        "(overlay-put (make-overlay 40 60) 'after-string \"\\n\")",
        "(overlay-put (make-overlay 40 40) 'after-string \"empty\")",
        "(put-text-property 1 80 'line-prefix \"  | \")",
        "(set (make-local-variable 'line-spacing) 4)",
        "(put-text-property 20 60 'line-height 1.4)",
        "(setq display-line-numbers 'visual)",
        "(set (make-local-variable 'face-remapping-alist) '((default (:height 1.6))))",
        "(set (make-local-variable 'buffer-display-table) (make-char-table 'display-table))
         (aset buffer-display-table ?a [?a ?a])",
        "(set (make-local-variable 'selective-display) 4)",
        "(put-text-property 10 30 'face '(:box t))",
    ];
    for seed in 0..hazards.len() as u64 * 2 {
        let setup = hazards[seed as usize % hazards.len()];
        Session::new(seed, 30, seed % 2 == 0, setup).run(seed, 8);
    }
}
