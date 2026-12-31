//! Rows taken over from the last frame are those that the canonical walk lays
//! out, whatever changed in the buffer and wherever the window went since.

use super::plain_rows_test::{Lcg, Session, assert_same, rows, wrapping_source};
use neovm_core::buffer::LispCharPos1;
use neovm_core::window::WindowLayoutQueryScope;
use std::num::NonZeroUsize;

const SETUPS: [&str; 18] = [
    "",
    "(setq word-wrap t)",
    "(setq truncate-lines t)",
    "(setq word-wrap t mode-line-format nil)",
    "(setq header-line-format \"header\" word-wrap t)",
    "(put-text-property 300 900 'invisible t)",
    "(let ((n 40))
       (while (< n (point-max))
         (overlay-put (make-overlay n (+ n 30)) 'before-string \"two\\nlines \")
         (setq n (+ n 900))))",
    "(let ((n 40))
       (while (< n (point-max))
         (overlay-put (make-overlay n (+ n 30)) 'after-string \"\\n\")
         (setq n (+ n 700))))",
    "(let ((n 40))
       (while (< n (point-max))
         (put-text-property n (+ n 4) 'display \"two\\nlines\")
         (setq n (+ n 500))))",
    "(progn (setq word-wrap t)
            (put-text-property 1 (point-max) 'line-prefix \"  | \")
            (put-text-property 1 (point-max) 'wrap-prefix \"    \"))",
    "(progn (goto-char 1)
            (while (< (point) (point-max))
              (put-text-property (point) (line-end-position) 'face '(:height 1.3))
              (forward-line 3)))",
    "(set (make-local-variable 'line-spacing) 3)",
    "(set (make-local-variable 'line-spacing) 0.15)",
    "(set (make-local-variable 'face-remapping-alist) '((default (:height 1.2))))",
    "(setq display-line-numbers t)",
    "(set (make-local-variable 'selective-display) 4)",
    "(progn
        (setq word-wrap t)
        (set (make-local-variable 'fontification-functions)
             (list (function (lambda (start)
               (let ((end (min (point-max) (+ start 150))))
                 (put-text-property start end 'fontified t)
                 (put-text-property start (min end (+ start 20)) 'face '(:height 1.5))))))))",
    "(progn (setq word-wrap t) (set-window-margins nil 3 2))",
];

fn session(seed: u64) -> (Session, &'static str) {
    let setup = SETUPS[seed as usize % SETUPS.len()];
    let mut rng = Lcg::new(seed);
    let text = wrapping_source(&mut rng, 90);
    (Session::with_text(rng, seed, text, setup), setup)
}

impl Session {
    fn show(&mut self) {
        let start = self.pos();
        let scrolled = [0, 0, 0, 5][self.rng.below(4)];
        self.eval(&format!(
            "(progn (goto-char (max (point-min) (- {start} 900)))
                    (beginning-of-line)
                    (set-window-start nil (point))
                    (set-window-point nil (point))
                    (set-window-vscroll nil {scrolled} t))"
        ));
        self.engine.layout_frame_rust(&mut self.eval, self.frame);
        self.engine.layout_frame_rust(&mut self.eval, self.frame);
    }

    fn change_or_print(&mut self) -> String {
        let form = match self.rng.below(6) {
            0 => return "nothing".to_owned(),
            1 => return self.change(),
            2 => "(save-excursion (goto-char (point-max)) (insert \"more words \"))",
            3 => "(save-excursion (goto-char (point-max)) (insert \"a line\\nand another\\n\"))",
            4 => {
                "(let ((at (max (point-min) (- (point-max) 40))))
                   (put-text-property at (point-max) 'face 'bold)
                   (overlay-put (make-overlay at (point-max)) 'face '(:height 1.4)))"
            }
            _ => {
                "(let ((at (max (point-min) (- (window-end) 60))))
                   (save-excursion (goto-char at) (insert \"in the \\nmiddle\")))"
            }
        };
        self.eval(form);
        form.to_owned()
    }

    fn compare(&mut self, context: &str) {
        let shown = self.eval("(window-start)");
        let end = self.eval("(point-max)");
        let stop_after = match self.rng.below(3) {
            0 => end,
            _ => (shown + self.rng.below(3000) as i64).min(end),
        };
        let back = [0, 300, 1500, 4000][self.rng.below(4)] + self.rng.below(200) as i64;
        let start = self.eval(&format!(
            "(save-excursion (goto-char (max (point-min) (- {stop_after} {back})))
                             (beginning-of-line) (point))"
        ));
        let scope = WindowLayoutQueryScope::PixelsGeometryUntil {
            start: LispCharPos1::new(start),
            height: NonZeroUsize::new([90, 400, 900, 5000][self.rng.below(4)]).unwrap(),
            stop_after: LispCharPos1::new(stop_after),
            retain: false,
        };
        let window = self
            .eval
            .frame_manager()
            .get(self.frame)
            .expect("frame")
            .selected_window;
        let mut ask = |off| {
            self.engine.kept_rows_off = off;
            self.engine
                .query_window_layout(&mut self.eval, self.frame, window, scope)
                .expect("row query")
        };
        let kept = ask(false);
        let laid_out = ask(true);
        assert_same(
            rows(&kept.geometry().expect("rows").rows),
            rows(&laid_out.geometry().expect("rows").rows),
            context,
            scope,
        );
        assert_eq!(kept.end(), laid_out.end(), "{context}: {scope:?}");
    }
}

#[test]
fn kept_rows_match_the_canonical_walk() {
    let mut hits = [0; SETUPS.len()];
    for seed in 0..SETUPS.len() as u64 * 4 {
        let (mut session, setup) = session(seed);
        for step in 0..12 {
            session.show();
            for _ in 0..2 {
                let change = session.change_or_print();
                for _ in 0..3 {
                    session.compare(&format!("seed {seed} step {step} after {change} ({setup})"));
                }
            }
        }
        hits[seed as usize % SETUPS.len()] += session.engine.kept_rows_hits;
    }
    for (hits, setup) in hits.into_iter().zip(SETUPS) {
        let refused = setup.contains("display-line-numbers") || setup.contains("selective-display");
        let fractional = setup.contains("0.15");
        assert!(
            if refused {
                hits == 0
            } else {
                hits > 8 || fractional
            },
            "{hits} answers from kept rows ({setup})"
        );
    }
}
