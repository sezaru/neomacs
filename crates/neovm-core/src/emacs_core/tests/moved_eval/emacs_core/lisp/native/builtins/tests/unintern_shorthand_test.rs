//! Names that `unintern' expands, and variables that primitives set in a buffer.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(defmacro s (&rest b) `(push (format "%S" (condition-case e (progn ,@b) (error (list 'E e)))) lines))
(dolist (oa (list (obarray-make) nil))
 (let ((read-symbol-shorthands '(("a·" . "ZZ•") ("loooong-" . "s-") (1 . 2) nil)) (l (lambda (n) (intern n oa))))
  (s (progn (funcall l "a·abc") (list (unintern "ZZ•abc" oa) (intern-soft "a·abc" oa) (unintern "a·abc" oa))))
  (s (progn (funcall l "a·abc") (list (unintern "a·abc" oa) (intern-soft "ZZ•abc" oa))))
  (s (let ((x (funcall l "a·abc"))) (list (unintern x oa) (intern-soft "a·abc" oa))))
  (s (progn (funcall l "loooong-x1") (list (unintern "loooong-x1" oa) (unintern "loooong-x1" oa))))
  (s (progn (funcall l "s-x1") (list (unintern "loooong-x1" oa) (unintern "s-x1" oa))))
  (s (progn (funcall l "é·x1") (list (unintern "é·x1" oa) (unintern "é·x1" oa))))))
(s (unintern 5 nil))
(s (unintern "x" 5))
(defun lcs (f) (with-temp-buffer (let ((r (funcall f))) (list r last-coding-system-used (default-value 'last-coding-system-used) (local-variable-p 'last-coding-system-used)))))
(s (lcs (lambda () (setq last-coding-system-used 'top) (make-local-variable 'last-coding-system-used) (decode-coding-string "hello" nil))))
(s (lcs (lambda () (setq last-coding-system-used 'top) (setq-local last-coding-system-used 'here) (encode-coding-string "hé" 'utf-8))))
(s (lcs (lambda () (setq last-coding-system-used 'top) (let ((last-coding-system-used 'here)) (encode-coding-string "hé" 'latin-1) last-coding-system-used))))
(s (lcs (lambda () (setq last-coding-system-used 'top) (setq-local last-coding-system-used 'here) (with-temp-buffer (encode-coding-string "hé" 'utf-8) last-coding-system-used))))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    "(t nil nil)",
    "(t nil)",
    "(t nil)",
    "(t nil)",
    "(t nil)",
    "(t nil)",
    "(t nil nil)",
    "(t nil)",
    "(t nil)",
    "(t nil)",
    "(t nil)",
    "(t nil)",
    "(E (wrong-type-argument stringp 5))",
    "(E (wrong-type-argument obarrayp 5))",
    r#"("hello" no-conversion top t)"#,
    r#"("h\303\251" utf-8 top t)"#,
    "(latin-1 top top nil)",
    "(utf-8 here utf-8 t)",
];

#[test]
fn names_and_variables_that_the_c_code_resolves() {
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
