//! The keymaps of a click on a string: where the string has none, those of the buffer position count, and then the local map of the buffer.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(with-temp-buffer
 (let ((keymap (make-sparse-keymap "at-point")) (lm (make-sparse-keymap "local")) (ml (make-sparse-keymap "ml")) (lp (make-sparse-keymap "lp")))
  (set-window-buffer nil (current-buffer))
  (use-local-map lm)
  (insert (propertize "string" 'keymap keymap) (propertize "abc" 'local-map lp) "def")
  (goto-char (point-min))
  (dolist (pos '(1 7 11 nil))
   (dolist (area '(mode-line header-line nil))
    (dolist (str (list nil "s" (propertize "string" 'keymap ml) (propertize "string" 'local-map ml)))
     (let ((maps (current-active-maps nil (list (selected-window) (or area pos) '(0 . 0) 0 (and str (cons str 0)) pos))))
      (push (format "%S" (list pos area (text-properties-at 0 (or str "")) (mapcar (lambda (m) (cond ((eq m keymap) 'at) ((eq m lm) 'local) ((eq m ml) 'ml) ((eq m lp) 'lp) ((eq m global-map) 'g) (t 'other))) maps))) lines)))))))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    "(1 mode-line nil (at local g))",
    "(1 mode-line nil (at local g))",
    r#"(1 mode-line (keymap (keymap "ml")) (ml local g))"#,
    r#"(1 mode-line (local-map (keymap "ml")) (at ml g))"#,
    "(1 header-line nil (at local g))",
    "(1 header-line nil (at local g))",
    r#"(1 header-line (keymap (keymap "ml")) (ml local g))"#,
    r#"(1 header-line (local-map (keymap "ml")) (at ml g))"#,
    "(1 nil nil (at local g))",
    "(1 nil nil (at local g))",
    r#"(1 nil (keymap (keymap "ml")) (ml local g))"#,
    r#"(1 nil (local-map (keymap "ml")) (at ml g))"#,
    "(7 mode-line nil (at lp g))",
    "(7 mode-line nil (at lp g))",
    r#"(7 mode-line (keymap (keymap "ml")) (ml lp g))"#,
    r#"(7 mode-line (local-map (keymap "ml")) (at ml g))"#,
    "(7 header-line nil (at lp g))",
    "(7 header-line nil (at lp g))",
    r#"(7 header-line (keymap (keymap "ml")) (ml lp g))"#,
    r#"(7 header-line (local-map (keymap "ml")) (at ml g))"#,
    "(7 nil nil (at lp g))",
    "(7 nil nil (at lp g))",
    r#"(7 nil (keymap (keymap "ml")) (ml lp g))"#,
    r#"(7 nil (local-map (keymap "ml")) (at ml g))"#,
    "(11 mode-line nil (local g))",
    "(11 mode-line nil (local g))",
    r#"(11 mode-line (keymap (keymap "ml")) (ml local g))"#,
    r#"(11 mode-line (local-map (keymap "ml")) (ml g))"#,
    "(11 header-line nil (local g))",
    "(11 header-line nil (local g))",
    r#"(11 header-line (keymap (keymap "ml")) (ml local g))"#,
    r#"(11 header-line (local-map (keymap "ml")) (ml g))"#,
    "(11 nil nil (local g))",
    "(11 nil nil (local g))",
    r#"(11 nil (keymap (keymap "ml")) (ml local g))"#,
    r#"(11 nil (local-map (keymap "ml")) (ml g))"#,
    "(nil mode-line nil (local g))",
    "(nil mode-line nil (local g))",
    r#"(nil mode-line (keymap (keymap "ml")) (ml local g))"#,
    r#"(nil mode-line (local-map (keymap "ml")) (ml g))"#,
    "(nil header-line nil (local g))",
    "(nil header-line nil (local g))",
    r#"(nil header-line (keymap (keymap "ml")) (ml local g))"#,
    r#"(nil header-line (local-map (keymap "ml")) (ml g))"#,
    "(nil nil nil (local g))",
    "(nil nil nil (local g))",
    r#"(nil nil (keymap (keymap "ml")) (ml local g))"#,
    r#"(nil nil (local-map (keymap "ml")) (ml g))"#,
];

#[test]
fn a_click_on_a_string_keeps_the_maps_of_its_buffer() {
    crate::test_utils::init_test_tracing();
    let expected: Vec<_> = EXPECTED
        .iter()
        .map(|line| format!("\"{}\"", line.replace('\\', "\\\\").replace('"', "\\\"")))
        .collect();
    assert_eq!(
        runtime_startup_eval_one(PROGRAM),
        format!("OK ({})", expected.join(" "))
    );
}
