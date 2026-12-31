//! Random sessions that mix display specs, prefixes, folds, composed text and
//! window settings, each frame compared with a full layout of the same state.

use super::*;

pub(super) fn string(session: &mut Session) -> String {
    [
        "\"shown\"",
        "\"\"",
        "\"two\\nlines\"",
        "\"tab\\tbed \"",
        "\"\\n\"",
        "\"a long string that is wider than what it stands for\"",
        "(propertize \"tall\" 'face '(:height 1.6))",
        "(propertize \"boxed\" 'face '(:box t))",
        "(concat (propertize \"b\" 'face 'bold) \"-\" (propertize \"\\n\" 'face '(:height 2.0)) \"z\")",
        "(propertize \"at\" 'cursor t)",
        "(propertize \" \" 'display '(space :width 5))",
        "(propertize \"x\" 'display '((left-fringe wrapped-row-mark)))",
        "(propertize \"x\" 'display '((margin left-margin) \"M\"))",
        "(propertize \"文\" 'face '(:background \"#fedcba\"))",
    ][session.rng.below(14)]
    .to_owned()
}

pub(super) fn spec(session: &mut Session) -> String {
    match session.rng.below(16) {
        0..=4 => string(session),
        choice => [
            "'(space :width 4)",
            "'(space :align-to 20)",
            "'(space :width (30) :height 2)",
            "'(space :relative-width 2)",
            "'(height 1.4)",
            "'(raise 0.4)",
            "'((left-fringe wrapped-row-mark))",
            "'(right-fringe wrapped-row-mark bold)",
            "'((margin left-margin) \"M\")",
            "'((margin right-margin) \"right\")",
            "nil",
        ][choice - 5]
            .to_owned(),
    }
}

pub(super) fn prefix(session: &mut Session) -> String {
    [
        "\"> \"",
        "\"        \"",
        "'(space :width 3)",
        "(propertize \"| \" 'face '(:height 1.4))",
        "(propertize \"  \" 'display '(space :width 1))",
        "nil",
    ][session.rng.below(6)]
    .to_owned()
}

pub(super) fn region(session: &mut Session) -> (usize, String) {
    let at = session.position();
    let length = [1, 1, 2, 5, 30, 200][session.rng.below(6)];
    (at, format!("(min (point-max) (+ {at} {length}))"))
}

pub(super) fn text_property(session: &mut Session) -> String {
    let (at, end) = region(session);
    let property = match session.rng.below(10) {
        0..=3 => format!("'display {}", spec(session)),
        4 => format!("'line-prefix {}", prefix(session)),
        5 => format!("'wrap-prefix {}", prefix(session)),
        6 => "'invisible 'fold".to_owned(),
        7 => "'invisible 'gone".to_owned(),
        8 => "'invisible nil".to_owned(),
        _ => format!(
            "'face '{}",
            [
                "bold",
                "(:height 0.7)",
                "(:height 2.0)",
                "(:background \"#445566\" :extend t)",
                "nil"
            ][session.rng.below(5)]
        ),
    };
    let lines = if session.rng.below(3) == 0 {
        // The lines that hold the region, as Org's indentation does it.
        format!(
            "(put-text-property (progn (goto-char {at}) (line-beginning-position)) \
               (progn (goto-char {end}) (line-beginning-position 2)) {property})"
        )
    } else {
        format!("(put-text-property {at} {end} {property})")
    };
    format!("(save-excursion {lines})")
}

pub(super) fn overlay(session: &mut Session) -> String {
    let (at, end) = region(session);
    let end = if session.rng.below(4) == 0 {
        at.to_string()
    } else {
        end
    };
    let property = match session.rng.below(12) {
        0..=2 => format!("'before-string {}", string(session)),
        3..=5 => format!("'after-string {}", string(session)),
        6 => format!("'display {}", spec(session)),
        7 => format!("'line-prefix {}", prefix(session)),
        8 => format!("'wrap-prefix {}", prefix(session)),
        9 => "'invisible 'fold".to_owned(),
        10 => "'invisible 'gone".to_owned(),
        _ => "'face '(:height 1.3 :background \"#665544\")".to_owned(),
    };
    let one = format!("(nth {} others)", session.rng.below(5));
    match session.rng.below(6) {
        0 => format!("(if {one} (delete-overlay {one}))"),
        1 => format!("(if {one} (move-overlay {one} {at} {end}))"),
        2 => format!("(if {one} (overlay-put {one} {property}))"),
        _ => format!(
            "(progn (setq others (cons (make-overlay {at} {end}) others)) \
               (overlay-put (car others) {property}) \
               (if (nthcdr 9 others) (delete-overlay (nth 9 others))))"
        ),
    }
}

pub(super) fn composed_edit(session: &mut Session) -> String {
    let at = session.position();
    let text = [
        "e\u{301}",
        "\u{301}",
        "\u{200d}",
        "a\u{308}\u{301}b",
        "\u{1f469}\u{200d}\u{1f680}",
        "\\^A",
        "\u{a0}",
        "\\f",
        "שלום",
        "\\t\\t",
        "fi -> != ",
    ][session.rng.below(11)];
    match session.rng.below(4) {
        0 => format!(
            "(progn (goto-char {at}) (delete-region {at} (min (point-max) (+ {at} {}))))",
            [1, 1, 2, 70][session.rng.below(4)]
        ),
        1 => format!(
            "(progn (goto-char {at}) (delete-region (line-beginning-position) \
               (line-beginning-position {})))",
            1 + session.rng.below(4)
        ),
        _ => format!("(progn (goto-char {at}) (insert \"{text}\"))"),
    }
}

pub(super) fn setting(session: &mut Session) -> String {
    let choices = [
        "(setq buffer-invisibility-spec '((fold . t) gone))",
        "(setq buffer-invisibility-spec '(fold))",
        "(setq buffer-invisibility-spec '((fold . t)))",
        "(setq buffer-invisibility-spec nil)",
        "(setq tab-width 4)",
        "(setq tab-width 8)",
        "(setq line-spacing 3)",
        "(setq line-spacing nil)",
        "(setq show-trailing-whitespace (null show-trailing-whitespace))",
        "(setq display-line-numbers t)",
        "(setq display-line-numbers 'relative)",
        "(setq display-line-numbers nil)",
        "(setq word-wrap (null word-wrap))",
        "(setq header-line-format \"header\")",
        "(setq header-line-format nil)",
        "(set-window-margins nil 3 6)",
        "(set-window-margins nil 0 0)",
        "(set-window-fringes nil 0 0)",
        "(set-window-fringes nil 8 8)",
        "(setq face-remapping-alist '((default :height 1.2)))",
        "(setq face-remapping-alist '((bold :background \"#010203\")))",
        "(setq face-remapping-alist nil)",
        "(setq cursor-type 'bar)",
        "(setq cursor-type t)",
        "(setq ctl-arrow (null ctl-arrow))",
        "(setq line-prefix \"  \")",
        "(setq line-prefix nil)",
        "(widen)",
    ];
    let choice = session.rng.below(choices.len() + 4);
    choices.get(choice).map_or_else(
        || {
            let (a, b) = (session.position(), session.position());
            let max = session.number("(point-max)");
            let (from, to) = (a.min(b), (a.max(b) + session.rng.below(900)).min(max));
            format!("(progn (goto-char {from}) (narrow-to-region {from} {to}))")
        },
        |form| (*form).to_owned(),
    )
}

pub(super) fn columns(session: &mut Session) -> String {
    let at = session.position();
    match session.rng.below(3) {
        0 => format!("(set-window-hscroll nil {})", session.rng.below(40)),
        1 => format!("(progn (goto-char {at}) (end-of-line))"),
        _ => format!("(progn (goto-char {at}) (beginning-of-line))"),
    }
}

pub(super) fn form(session: &mut Session, wide: bool) -> String {
    match session.rng.below(20) {
        0..=2 => session.edit(),
        3..=4 => composed_edit(session),
        5..=8 => text_property(session),
        9..=12 => overlay(session),
        13 => setting(session),
        14 => session.move_point(),
        15 => session.highlight(),
        16 => session.scroll(),
        17 if wide => columns(session),
        17 => session.scroll_rows(),
        18 => session.page(),
        _ => format!(
            "(progn {} {})",
            text_property(session),
            composed_edit(session)
        ),
    }
}

pub(super) const SETUPS: [(&str, bool); 5] = [
    ("(setq word-wrap t)", false),
    ("(setq word-wrap nil)", false),
    ("(setq truncate-lines t)", true),
    ("(setq truncate-lines t auto-hscroll-mode nil)", true),
    (
        "(setq word-wrap t display-line-numbers 'relative make-cursor-line-fully-visible nil)",
        false,
    ),
];

pub(super) const STEPS: usize = 40;

pub(super) const PREPARE: &str = "(progn (setq buffer-invisibility-spec '((fold . t) gone)) \
                         (set-window-margins nil 2 0))";

pub(super) fn start(seed: u64, setup: &str) -> Session {
    let mut session = Session::new(seed, setup);
    session.eval.eval_str(PREPARE).expect("prepare");
    session
}

#[test]
pub(super) fn mixed_displays_match_a_full_layout() {
    for seed in [2, 6, 8, 10, 19, 39] {
        let (setup, wide) = SETUPS[seed as usize % SETUPS.len()];
        let mut session = start(seed, setup);
        for _ in 0..STEPS {
            let form = form(&mut session, wide);
            session.step("mixed", &form);
        }
        assert!(session.replayed > 0, "seed {seed}");
    }
}
