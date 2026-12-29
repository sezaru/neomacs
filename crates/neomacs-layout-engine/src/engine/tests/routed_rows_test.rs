//! Rows drawn by the whole-row route must equal the rows the buffer pipeline
//! draws, over random text, faces, properties, overlays and settings.

use super::plain_rows_test::Lcg;
use super::*;
use crate::buffer_source::row_route::{ROUTED_ROW_COUNT, ROUTED_WORD_BREAK_ROW_COUNT, RowRouteOff};
use neomacs_display_protocol::{GraphicalBackend, GraphicalDisplayIdentity};
use neovm_core::window::{FrameDisplayIdentity, WindowLayoutQueryScope};
use std::sync::atomic::Ordering::Relaxed;

const WORDS: [&str; 12] = [
    "a",
    "word",
    "wrapping",
    "(defun",
    "中文字符",
    "x)",
    "\t",
    "supercalifragilisticexpialidocious",
    "end",
    " ",
    "=>",
    "of",
];

fn source(rng: &mut Lcg) -> String {
    let mut text: String = (0..40)
        .map(|_| {
            let words = [0, 3, 12, 30, 90][rng.below(5)];
            let separator = [" ", " ", " ", ""][rng.below(4)];
            let mut line = (0..words)
                .map(|_| WORDS[rng.below(WORDS.len())])
                .collect::<Vec<_>>()
                .join(separator);
            line.push_str(["", "", " ", "\t ", "   "][rng.below(5)]);
            line.push('\n');
            line
        })
        .collect();
    if rng.below(2) == 0 {
        text.push_str("no final newline ");
    }
    text
}

const PROPERTIES: [&str; 14] = [
    "'face 'bold",
    "'face 'bold",
    "'face '(:height 1.5)",
    "'face '(:height 0.7 :slant italic)",
    "'face '(:background \"#123456\" :extend t)",
    "'face '(:foreground \"red\")",
    "'face '(:box t)",
    "'invisible t",
    "'display \"replaced text\"",
    "'display '(space :width 3)",
    "'help-echo \"nothing to see\"",
    "'mouse-face 'highlight",
    "'line-height 1.5",
    "'wrap-prefix \"  > \"",
];

const SETTINGS: [&str; 14] = [
    "(setq word-wrap nil)",
    "(setq word-wrap t)",
    "(setq word-wrap t show-trailing-whitespace t)",
    "(setq word-wrap nil)",
    "(setq word-wrap nil show-trailing-whitespace t)",
    "(setq word-wrap t truncate-lines t)",
    "(setq word-wrap t display-line-numbers t)",
    "(setq word-wrap t display-line-numbers 'relative tab-width 3)",
    "(setq word-wrap t wrap-prefix \"    \" line-prefix \"  \")",
    "(setq word-wrap t line-spacing 3)",
    "(setq word-wrap t \
           buffer-display-table (make-char-table 'display-table) \
           header-line-format \"header\")",
    "(setq word-wrap t face-remapping-alist '((default :height 1.3)))",
    "(progn (setq word-wrap t buffer-display-table (make-char-table 'display-table)) \
            (aset buffer-display-table ?w [?W ?\\s ?w]))",
    "(progn (setq buffer-display-table (make-char-table 'display-table)) \
            (aset buffer-display-table ?\\n [?$ ?\\n]))",
];

fn eval(eval: &mut Context, form: &str) -> i64 {
    eval.eval_str(form)
        .unwrap_or_else(|error| panic!("{form}: {error:?}"))
        .as_fixnum()
        .unwrap_or(0)
}

fn compare(seed: u64, setup: &str) {
    let mut rng = Lcg::new(seed);
    let text = source(&mut rng);
    let (mut ev, frame, _, _) =
        incr_editing_frame(&text, [420, 800][rng.below(2)], [300, 600][rng.below(2)]);
    realize_test_gui_frame(&mut ev, frame);
    install_test_gnu_line_number_face_inheritance(&mut ev);
    let display = GraphicalDisplayIdentity::anonymous_connection(GraphicalBackend::Wayland);
    ev.frame_manager_mut()
        .get_mut(frame)
        .expect("frame")
        .set_display_identity(FrameDisplayIdentity::Graphical(display.clone()));
    eval(
        &mut ev,
        &format!("(progn (put 'display-table 'char-table-extra-slots 18) (goto-char 1) {setup} 0)"),
    );
    let max = eval(&mut ev, "(point-max)") as usize;
    let mut forms = Vec::new();
    for _ in 0..rng.below(20) {
        let from = 1 + rng.below(max);
        let length = [3, 12, 200][rng.below(3)];
        let to = (from + 1 + rng.below(length)).min(max);
        let property = PROPERTIES[rng.below(PROPERTIES.len())];
        forms.push(match rng.below(4) {
            0 => format!("(overlay-put (make-overlay {from} {to}) {property})"),
            1 => format!(
                "(overlay-put (make-overlay {from} {to}) '{} \"<string>\")",
                ["before-string", "after-string"][rng.below(2)]
            ),
            _ => format!("(put-text-property {from} {to} {property})"),
        });
    }
    let start = eval(
        &mut ev,
        &format!(
            "(progn {} (goto-char {}) (beginning-of-line) (point))",
            forms.join(" "),
            1 + rng.below(max)
        ),
    );
    forms.push(format!(
        "(progn (set-window-start nil {start}) (goto-char (min (point-max) (+ {start} {}))))",
        rng.below(900)
    ));
    eval(&mut ev, forms.last().expect("start"));
    let label = format!("seed {seed}: {setup}\n{}", forms.join("\n"));

    let mut draw = |route: bool| {
        let _off = (!route).then(RowRouteOff::new);
        // The font of a fallback character depends on the ones before it.
        crate::font::fallback_order::clear_fallback_orders();
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        engine.set_display_identity(display.clone());
        engine.layout_frame_rust(&mut ev, frame);
        let trace = selected_window_layout_trace(&ev, &engine, frame);
        let window = ev
            .frame_manager()
            .get(frame)
            .expect("frame")
            .selected_window;
        let queries = [
            WindowLayoutQueryScope::Rows {
                start: neovm_core::buffer::LispCharPos1::new(start),
                count: std::num::NonZeroUsize::new(9).expect("nonzero"),
            },
            WindowLayoutQueryScope::RowGeometry {
                start: neovm_core::buffer::LispCharPos1::new(start),
                count: std::num::NonZeroUsize::new(9).expect("nonzero"),
            },
        ]
        .map(|scope| {
            // Another engine, so that no retained row answers.
            let mut engine = crate::font::metrics::test_catalog::layout_engine();
            engine.set_display_identity(display.clone());
            let answer = engine
                .query_window_layout(&mut ev, frame, window, scope)
                .unwrap_or_else(|error| panic!("{label}: {scope:?}: {error:?}"));
            let geometry = answer.geometry().expect("rows");
            (
                geometry.rows.clone(),
                geometry.iter_points().collect::<Vec<_>>(),
                answer.end(),
            )
        });
        (trace, queries)
    };
    // The first frame opens the fonts, which decides how many rows fit.
    draw(false);
    let (routed, routed_queries) = draw(true);
    let (canonical, canonical_queries) = draw(false);
    for (index, (row, expected)) in routed
        .matrix_rows
        .iter()
        .zip(&canonical.matrix_rows)
        .enumerate()
    {
        assert_eq!(row, expected, "{label}\nmatrix row {index}");
    }
    for (index, (row, expected)) in routed
        .output_rows
        .iter()
        .zip(&canonical.output_rows)
        .enumerate()
    {
        assert_eq!(row, expected, "{label}\noutput row {index}");
    }
    assert_eq!(routed.points, canonical.points, "{label}: points");
    assert_eq!(routed, canonical, "{label}");
    for (routed, canonical) in routed_queries.iter().zip(&canonical_queries) {
        for (index, (row, expected)) in routed.0.iter().zip(&canonical.0).enumerate() {
            assert_eq!(row, expected, "{label}\nquery row {index}");
        }
        assert_eq!(routed.0.len(), canonical.0.len(), "{label}: query rows");
        assert_eq!(routed.2, canonical.2, "{label}: query end");
    }
}

#[test]
fn routed_rows_equal_the_rows_of_the_buffer_pipeline() {
    let sessions = 4;
    let (rows, breaks) = (
        ROUTED_ROW_COUNT.load(Relaxed),
        ROUTED_WORD_BREAK_ROW_COUNT.load(Relaxed),
    );
    for seed in 0..sessions {
        for (index, setup) in SETTINGS.iter().enumerate() {
            compare((1 + seed * SETTINGS.len() + index) as u64, setup);
        }
    }
    let frames = sessions * SETTINGS.len();
    let routed = ROUTED_ROW_COUNT.load(Relaxed) - rows;
    let broken = ROUTED_WORD_BREAK_ROW_COUNT.load(Relaxed) - breaks;
    assert!(
        routed > frames * 6 && broken > frames,
        "{routed} routed rows, {broken} up to a word, in {frames} frames"
    );
}
