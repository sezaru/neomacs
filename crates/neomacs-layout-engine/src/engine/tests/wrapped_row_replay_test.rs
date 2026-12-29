//! Row reuse in windows whose lines wrap, carry fringe marks or have a line
//! prefix. Random edits, highlight moves and scrolls are laid out from the
//! retained rows, and every frame must equal a full layout of the same state.

use super::face_overlay_replay_test::assert_matches_full_layout;
use super::*;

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
                (setq highlight (make-overlay 1 2))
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
            replayed: 0,
            frames: 0,
        }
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

    fn step(&mut self, label: &str, form: &str) {
        self.eval
            .eval_str(form)
            .unwrap_or_else(|error| panic!("{label}: {form}: {error:?}"));
        self.engine.layout_frame_rust(&mut self.eval, self.frame);
        let stats = self.engine.last_layout_stats();
        self.frames += 1;
        self.replayed += usize::from(stats.edit_windows > 0 || stats.scroll_windows > 0);
        let label = format!("{label}: {form}: {stats:?}");
        assert_matches_full_layout(&mut self.eval, &mut self.engine, self.frame, &label);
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
                "(progn (goto-char {at}) \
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

    fn scroll(&mut self) -> String {
        let lines = [1, 2, 3, 10][self.rng.below(4)];
        let back = ["", "-"][self.rng.below(2)];
        format!(
            "(progn (goto-char (window-start)) (forward-line {back}{lines}) \
               (set-window-start nil (point)) (forward-line 3))"
        )
    }
}

fn random_session(setup: &str, minimum_replayed_percent: usize) {
    for seed in [3u64, 11, 77, 2024] {
        let mut session = Session::new(seed, setup);
        for step in 0..40 {
            let form = match session.rng.below(10) {
                0..=5 => session.edit(),
                6 | 7 => session.highlight(),
                _ => session.scroll(),
            };
            session.step(&format!("{setup} seed {seed} step {step}"), &form);
        }
        assert!(
            session.replayed * 100 >= session.frames * minimum_replayed_percent,
            "{setup} seed {seed}: only {} of {} frames reused rows",
            session.replayed,
            session.frames
        );
    }
}

#[test]
fn random_changes_in_wrapped_lines_match_a_full_layout() {
    random_session("(setq word-wrap nil)", 50);
}

#[test]
fn random_changes_in_word_wrapped_lines_match_a_full_layout() {
    random_session("(setq word-wrap t)", 50);
}

#[test]
fn random_changes_in_wrapped_lines_with_prefixes_match_a_full_layout() {
    random_session(
        "(setq word-wrap t line-prefix \"> \" wrap-prefix \"    \")",
        50,
    );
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
