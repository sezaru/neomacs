//! A window that goes back to a buffer it showed shortly before.
use super::face_overlay_replay_test::assert_matches_full_layout;
use super::*;
use neovm_core::window::WindowLayoutQueryOutcome as Outcome;
use std::cell::RefCell;
use std::rc::Rc;

struct Screen {
    eval: Context,
    frame: neovm_core::window::FrameId,
    engine: Rc<RefCell<LayoutEngine>>,
}

impl Screen {
    fn new() -> Self {
        let text: String = (0..200)
            .map(|n| format!("line {n} {}\n", "word ".repeat(n * 7 % 23)))
            .collect();
        let (mut eval, frame, _, _) = incr_editing_frame(&text, 480, 320);
        realize_test_gui_frame(&mut eval, frame);
        eval.eval_str(
            "(progn
               (rename-buffer \"one\")
               (put-text-property 30 40 'face 'bold)
               (put-text-property 60 70 'invisible t)
               (overlay-put (make-overlay 90 95) 'after-string \"added\")
               (save-current-buffer
                 (set-buffer (get-buffer-create \"two\"))
                 (insert \"other\\ntext\\n\"))
               (goto-char 20))",
        )
        .unwrap();
        let mut screen = Self {
            eval,
            frame,
            engine: Rc::new(RefCell::new(
                crate::font::metrics::test_catalog::layout_engine(),
            )),
        };
        screen.redisplay();
        screen
    }

    fn redisplay(&mut self) -> crate::incremental_layout::LayoutStats {
        let mut engine = self.engine.borrow_mut();
        engine.layout_frame_rust(&mut self.eval, self.frame);
        engine.last_layout_stats().clone()
    }

    /// Show another buffer, evaluate FORM in the first one and go back to it.
    fn away_and_back(&mut self, form: &str) {
        self.eval
            .eval_str("(set-window-buffer nil \"two\")")
            .unwrap();
        self.redisplay();
        self.eval
            .eval_str(&format!(
                "(progn (save-current-buffer (set-buffer \"one\") {form})
                        (set-window-buffer nil \"one\") (set-buffer \"one\"))"
            ))
            .expect(form);
    }

    fn assert_fresh(&mut self, form: &str) {
        assert_matches_full_layout(
            &mut self.eval,
            &mut self.engine.borrow_mut(),
            self.frame,
            form,
        );
        self.redisplay();
    }
}

#[test]
fn a_buffer_that_comes_back_shows_the_rows_it_had() {
    let mut screen = Screen::new();
    for form in ["nil", "(goto-char 100)", "(buffer-string)", "nil"] {
        screen.away_and_back(form);
        let stats = screen.redisplay();
        assert_eq!(stats.prepared_windows, 1, "{form}: {stats:?}");
        assert_eq!(stats.relaid_body_rows, 0, "{form}: {stats:?}");
        screen.assert_fresh(form);
    }
}

#[test]
fn a_buffer_that_changed_meanwhile_is_laid_out_again() {
    let mut screen = Screen::new();
    for form in [
        "(save-excursion (goto-char 50) (insert \"new\"))",
        "(save-excursion (goto-char 50) (delete-region 50 51) (insert \"N\"))",
        "(put-text-property 100 120 'face 'italic)",
        "(overlay-put (make-overlay 10 20) 'face 'bold)",
        "(overlay-put (car (overlays-in 90 95)) 'after-string \"other\")",
        "(setq truncate-lines t)",
        "(setq truncate-lines nil tab-width 3)",
        "(setq display-line-numbers t)",
        "(setq display-line-numbers nil)",
        "(narrow-to-region 1 200)",
        "(widen)",
        "(internal-set-lisp-face-attribute 'bold :height 2.0)",
        "(goto-char (point-max))",
        "(goto-char (point-min))",
    ] {
        screen.away_and_back(form);
        screen.redisplay();
        screen.assert_fresh(form);
    }
}

#[test]
fn conditional_displays_are_asked_again() {
    let mut screen = Screen::new();
    screen
        .eval
        .eval_str(
            "(progn (defvar switched-back-flag nil)
                    (put-text-property 80 84 'display '(when switched-back-flag \"shown\")))",
        )
        .unwrap();
    screen.redisplay();
    for form in [
        "(setq switched-back-flag t)",
        "nil",
        "(setq switched-back-flag nil)",
    ] {
        screen.away_and_back(form);
        assert_eq!(screen.redisplay().prepared_windows, 0, "{form}");
        screen.assert_fresh(form);
    }
}

#[test]
fn questions_before_the_redisplay_use_the_rows_too() {
    let mut screen = Screen::new();
    let engine = Rc::clone(&screen.engine);
    screen
        .eval
        .install_window_layout_query(move |eval, frame, window, scope| {
            match engine
                .borrow_mut()
                .query_window_layout(eval, frame, window, scope)
            {
                Ok(query) => Outcome::Ready(query),
                Err(error) => Outcome::Failed(error),
            }
        })
        .expect("install the layout-query handler");
    let ask = |screen: &mut Screen| {
        let answers = screen
            .eval
            .eval_str(
                "(mapcar #'(lambda (p) (pos-visible-in-window-p p nil t))
                         (list (point) 35 92 150 300))",
            )
            .unwrap();
        neovm_core::emacs_core::print::print_value(&answers)
    };
    let expected = ask(&mut screen);
    for (form, pages) in [("nil", 5), ("(put-text-property 100 102 'face 'italic)", 0)] {
        screen.away_and_back(form);
        let before = screen.engine.borrow().returned_page_queries;
        assert_eq!(ask(&mut screen), expected, "{form}");
        assert_eq!(
            screen.engine.borrow().returned_page_queries - before,
            pages,
            "{form}"
        );
        screen.redisplay();
        screen.assert_fresh(form);
    }
}
