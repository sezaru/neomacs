//! Numbers, symbols and strings printed into a buffer.
//! The expected values are GNU Emacs's for the same forms.

use crate::emacs_core::{Context, format_eval_result};

fn assert_prints(form: &str, expected: &str) {
    crate::test_utils::init_test_tracing();
    let mut eval = Context::new(crate::test_utils::unit_runtime());
    assert_eq!(
        format_eval_result(&eval.eval_str(form)),
        format!("OK {expected}")
    );
}

#[test]
fn the_print_settings_apply() {
    assert_prints(
        r##"(list (let ((print-escape-newlines t)) (prin1 "a\nb" (current-buffer)) (princ "a\nb" (current-buffer)) (buffer-string))
      (let ((print-integers-as-characters t)) (erase-buffer) (prin1 ?a (current-buffer)) (princ ?a (current-buffer)) (princ 300000000 (current-buffer)) (buffer-string))
      (let ((print-circle t)) (erase-buffer) (prin1 "s" (current-buffer)) (princ 3 (current-buffer)) (princ 'x (current-buffer)) (buffer-string))
      (let ((float-output-format "%.3f") (print-gensym t)) (erase-buffer) (princ 1.5 (current-buffer)) (prin1 (make-symbol "u") (current-buffer)) (buffer-string))
      (progn (erase-buffer) (prin1 "a\tb" (current-buffer) '((escape-control-characters . t))) (prin1 ?a (current-buffer) '((integers-as-characters . t))) (prin1 -12 (current-buffer)) (buffer-string)))"##,
        r##"("\"a\\nb\"a
b" "?a?a300000000" "\"s\"3x" "1.500#:u" "\"a\\11b\"?a-12")"##,
    );
}

#[test]
fn a_setting_local_to_the_target_applies() {
    assert_prints(
        r##"(let ((b (current-buffer)))
  (set (make-local-variable 'print-integers-as-characters) t)
  (prin1 ?a b)
  (save-current-buffer (set-buffer (get-buffer-create "other")) (prin1 ?a b) (prin1 ?a (current-buffer)) (prin1 (buffer-string) b))
  (buffer-string))"##,
        r##""?a?a\"97\"""##,
    );
}

#[test]
fn symbols_and_propertized_strings() {
    assert_prints(
        r##"(progn (princ 'a\ b (current-buffer)) (prin1 'a\ b (current-buffer)) (prin1 nil (current-buffer)) (princ t (current-buffer))
  (princ (propertize "p" 'k 'v) (current-buffer)) (prin1 (propertize "p" 'k 'v) (current-buffer)) (buffer-string))"##,
        r##""a ba\\ bniltp#(\"p\" 0 1 (k v))""##,
    );
}

#[test]
fn only_a_plain_string_keeps_print_number_table() {
    assert_prints(
        r##"(let ((print-number-table 99)) (list (progn (princ "a" (current-buffer)) print-number-table) (progn (princ 1 (current-buffer)) print-number-table) (buffer-string)))"##,
        r##"(99 nil "a1")"##,
    );
}

#[test]
fn the_change_hooks_run() {
    assert_prints(
        r##"(let ((log nil))
  (insert "zz") (goto-char 2)
  (set (make-local-variable 'before-change-functions) (list (lambda (b e) (setq log (cons (list b e) log)))))
  (set (make-local-variable 'after-change-functions) (list (lambda (b e l) (setq log (cons (list b e l (buffer-string)) log)))))
  (princ "ab" (current-buffer)) (prin1 17 (current-buffer))
  (list (nreverse log) (point)))"##,
        r##"(((2 2) (2 4 0 "zabz") (4 4) (4 6 0 "zab17z")) 6)"##,
    );
}

#[test]
fn another_buffer_keeps_the_current_one() {
    assert_prints(
        r##"(let ((outer (current-buffer)))
  (insert "123") (goto-char 2)
  (list (save-current-buffer (set-buffer (get-buffer-create "other")) (insert "q") (princ "name" outer) (prin1 5 outer) (list (point) (buffer-string)))
        (point) (buffer-string)))"##,
        r##"((2 "q") 7 "1name523")"##,
    );
}

#[test]
fn a_hook_may_print() {
    assert_prints(
        r##"(let ((standard-output (current-buffer)) (b (current-buffer)))
  (set (make-local-variable 'before-change-functions)
       (list (lambda (_b _e) (let ((inhibit-modification-hooks t)) (save-current-buffer (set-buffer (get-buffer-create "other")) (princ "nested" (current-buffer)) (prin1 7 (current-buffer)))))))
  (princ "outer") (prin1 42)
  (list (eq b (current-buffer)) (buffer-string)))"##,
        r##"(t "outer42")"##,
    );
}

#[test]
fn a_print_inside_a_print() {
    assert_prints(
        r##"(let ((print-unreadable-function (lambda (_o _n) (princ "U" (current-buffer)) (prin1 5 (current-buffer)) "R")))
  (prin1 (list 'a (current-buffer) 'b) (current-buffer))
  (buffer-string))"##,
        r##""U5(R b)""##,
    );
}

#[test]
fn undo_markers_and_read_only_text() {
    assert_prints(
        r##"(let ((m (copy-marker 1)) (a (copy-marker 1 t)))
  (setq buffer-undo-list nil)
  (princ "abc" (current-buffer)) (prin1 7 (current-buffer))
  (list buffer-undo-list (marker-position m) (marker-position a) (point)
        (progn (setq buffer-read-only t) (condition-case e (princ "a" (current-buffer)) (error (car e)))) (buffer-string)))"##,
        r##"(((1 . 5) (t . 0)) 1 5 5 buffer-read-only "abc7")"##,
    );
}
