//! `lookup-key' with lists of keymaps, and the global keys that minor modes hide.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(defvar lkl--one (make-sparse-keymap))
(defvar lkl--two (make-sparse-keymap))
(define-key lkl--one "a" 'one)
(define-key lkl--two "b" 'two)
(define-key lkl--two "ax" 'two-ax)
(fset 'lkl--symbol lkl--one)
(fset 'lkl--autoload '(autoload "lkl-no-file" nil nil keymap))
(defmacro lkl--lines (&rest forms)
  `(progn ,@(mapcar (lambda (form)
                      `(push (format "%S => %S" ',form (condition-case err ,form (error err))) lines))
                    forms)))
(lkl--lines
 (lookup-key lkl--one [])
 (lookup-key (list lkl--one lkl--two) [])
 (let ((maps (list lkl--one lkl--two))) (eq maps (lookup-key maps "")))
 (lookup-key (list lkl--one nil) [])
 (lookup-key nil [])
 (lookup-key '(5) [])
 (lookup-key 5 [])
 (eq (lookup-key 'lkl--symbol []) lkl--one)
 (lookup-key '(lkl--symbol) [])
 (lookup-key '(lkl--autoload) [])
 (lookup-key '(lkl--symbol) "a")
 (lookup-key (list lkl--one lkl--two) "b")
 (lookup-key (list lkl--one lkl--two) "ax")
 (lookup-key (list lkl--two lkl--one) "ax")
 (lookup-key (list 5 lkl--one) "a")
 (lookup-key (cons lkl--one 5) "b")
 (lookup-key (list lkl--one) nil))
(defvar lkl--mode-one t)
(defvar lkl--mode-two t)
(let ((first (make-sparse-keymap)) (second (make-sparse-keymap)))
  (define-key first [down] 'lkl--first-command)
  (define-key second [up] 'lkl--second-command)
  (with-temp-buffer
    (rename-buffer "lkl")
    (let ((minor-mode-map-alist `((lkl--mode-one . ,first) (lkl--mode-two . ,second)))
          (buffer (current-buffer)))
      (with-temp-buffer
        (describe-buffer-bindings buffer)
        (goto-char (point-min))
        (while (re-search-forward "^\\(<\\(?:up\\|down\\|left\\)>\\)[ \t]+\\(.*\\)$" nil t)
          (push (concat (match-string-no-properties 1) " "
                        (match-string-no-properties 2))
                lines))))))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    "(lookup-key lkl--one []) => (keymap (97 . one))",
    "(lookup-key (list lkl--one lkl--two) []) => ((keymap (97 . one)) (keymap (97 keymap (120 . two-ax)) (98 . two)))",
    r#"(let ((maps (list lkl--one lkl--two))) (eq maps (lookup-key maps ""))) => t"#,
    "(lookup-key (list lkl--one nil) []) => ((keymap (97 . one)) nil)",
    "(lookup-key nil []) => nil",
    "(lookup-key '(5) []) => (5)",
    "(lookup-key 5 []) => (wrong-type-argument keymapp 5)",
    "(eq (lookup-key 'lkl--symbol []) lkl--one) => t",
    "(lookup-key '(lkl--symbol) []) => (lkl--symbol)",
    "(lookup-key '(lkl--autoload) []) => (lkl--autoload)",
    r#"(lookup-key '(lkl--symbol) "a") => one"#,
    r#"(lookup-key (list lkl--one lkl--two) "b") => two"#,
    r#"(lookup-key (list lkl--one lkl--two) "ax") => 1"#,
    r#"(lookup-key (list lkl--two lkl--one) "ax") => two-ax"#,
    r#"(lookup-key (list 5 lkl--one) "a") => one"#,
    r#"(lookup-key (cons lkl--one 5) "b") => nil"#,
    "(lookup-key (list lkl--one) nil) => (wrong-type-argument arrayp nil)",
    "<down> lkl--first-command",
    "<up> lkl--second-command",
    "<left> left-char",
];

#[test]
fn lists_of_keymaps_are_returned_whole_for_an_empty_key() {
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
