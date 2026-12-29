//! A jump far below the window must land where laying out the old window first
//! and measuring from its rows would have put it.

use super::plain_rows_test::Lcg;
use super::*;
use std::sync::atomic::Ordering::Relaxed;

const SETTINGS: [&str; 7] = [
    "(setq word-wrap t)",
    "(setq word-wrap nil)",
    "(setq truncate-lines t)",
    "(setq word-wrap t scroll-conservatively 10 scroll-margin 1)",
    "(setq word-wrap nil scroll-conservatively 101 scroll-margin 3)",
    "(setq word-wrap t scroll-step 4)",
    "(setq truncate-lines t scroll-conservatively 10 display-line-numbers t)",
];

fn text(rng: &mut Lcg) -> String {
    (0..500)
        .map(|_| {
            let words = [0, 2, 9, 9, 40][rng.below(5)];
            let mut line = (0..words)
                .map(|_| ["a", "word", "wrapping", "(defun", "end\t"][rng.below(5)])
                .collect::<Vec<_>>()
                .join(" ");
            line.push('\n');
            line
        })
        .collect()
}

#[test]
fn a_far_jump_lands_where_the_rows_of_the_old_window_put_it() {
    let mut decided = 0;
    for seed in 0..70 {
        let mut rng = Lcg::new(seed);
        let setup = SETTINGS[seed as usize % SETTINGS.len()];
        let text = text(&mut rng);
        let (mut ev, frame, _, window) =
            incr_editing_frame(&text, [420, 800][rng.below(2)], [300, 610][rng.below(2)]);
        let max = text.chars().count();
        let from = 1 + rng.below(max / 2);
        let distance = [60, 1500, 4000, 12_000][rng.below(4)];
        let to = (from + rng.below(distance)).min(max);
        let folds: String = (0..rng.below(6))
            .map(|_| {
                let start = 1 + rng.below(max);
                let end = (start + rng.below(600)).min(max);
                format!("(put-text-property {start} {end} 'invisible t)")
            })
            .collect();
        ev.eval_str(&format!("(progn {setup} {folds})")).unwrap();
        let mut land = |from_rows: bool| {
            FORWARD_JUMPS_FROM_ROWS.store(from_rows, Relaxed);
            let mut engine = crate::font::metrics::test_catalog::layout_engine();
            ev.eval_str(&format!(
                "(progn (goto-char {from}) (beginning-of-line) (set-window-start nil (point)))"
            ))
            .unwrap();
            engine.layout_frame_rust(&mut ev, frame);
            ev.eval_str(&format!("(goto-char {to})")).unwrap();
            engine.layout_frame_rust(&mut ev, frame);
            let start = ev.eval_str("(window-start)").unwrap().as_fixnum().unwrap();
            (start, engine.last_frame_window_layout_attempts(window))
        };
        let (measured, slow) = land(true);
        let (start, attempts) = land(false);
        FORWARD_JUMPS_FROM_ROWS.store(false, Relaxed);
        assert_eq!(
            start, measured,
            "seed {seed}: {setup} {folds} from {from} to {to}, {slow} and {attempts} layouts"
        );
        decided += usize::from(attempts < slow);
    }
    assert!(decided > 15, "only {decided} jumps were decided at once");
}
