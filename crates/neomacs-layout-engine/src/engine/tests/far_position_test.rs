//! A position that the query calls out of reach is below every row of the
//! window, whatever the text above it looks like.

use super::plain_rows_test::Session;
use neovm_core::buffer::LispCharPos1;
use neovm_core::window::WindowLayoutQueryScope;

const SETUPS: [&str; 10] = [
    "",
    "(setq truncate-lines t)",
    "(put-text-property 200 2600 'invisible t)",
    "(overlay-put (make-overlay 100 3000) 'display \"fold\")",
    "(overlay-put (make-overlay 40 1200) 'invisible t)",
    "(put-text-property 1 (point-max) 'face '(:height 0.3))",
    "(set (make-local-variable 'selective-display) 1)",
    "(put-text-property 1 (point-max) 'line-height 0.2)",
    "(progn (goto-char 1) \
            (while (< (point) (point-max)) \
              (put-text-property (point) (line-end-position) 'face '(:height 0.3)) \
              (forward-line 1)))",
    "(setq face-remapping-alist '((default :height 0.4)))",
];

#[test]
fn a_position_out_of_reach_is_below_the_last_row() {
    let mut hits = 0;
    for seed in 0..SETUPS.len() as u64 * 3 {
        let setup = SETUPS[seed as usize % SETUPS.len()];
        let mut session = Session::new(seed, 400, false, setup);
        for step in 0..8 {
            let change = session.change();
            let start = session.pos();
            session.eval(&format!(
                "(progn (set-window-start nil (max (point-min) (- {start} 4000)) t) 0)"
            ));
            let window = session
                .eval
                .frame_manager()
                .get(session.frame)
                .unwrap()
                .selected_window;
            for _ in 0..4 {
                let target = session.pos();
                let target = LispCharPos1::new(target as i64);
                let before = session.engine.far_position_hits;
                session
                    .engine
                    .query_window_layout(
                        &mut session.eval,
                        session.frame,
                        window,
                        WindowLayoutQueryScope::Position { target },
                    )
                    .expect("position query");
                if session.engine.far_position_hits == before {
                    continue;
                }
                hits += 1;
                let rows = session
                    .engine
                    .query_window_layout(
                        &mut session.eval,
                        session.frame,
                        window,
                        WindowLayoutQueryScope::Viewport,
                    )
                    .expect("viewport query");
                let shown_end = rows
                    .geometry()
                    .expect("rows")
                    .rows
                    .iter()
                    .filter_map(|row| row.end_buffer_pos)
                    .max();
                assert!(
                    shown_end < Some(target),
                    "seed {seed} step {step} after {change} ({setup}): {target:?} is in the \
                     window, which ends at {shown_end:?}"
                );
            }
        }
    }
    assert!(hits > 50, "only {hits} positions were out of reach");
}
