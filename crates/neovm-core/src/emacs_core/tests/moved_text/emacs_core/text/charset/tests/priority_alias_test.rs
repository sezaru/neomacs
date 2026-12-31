//! Aliases of charsets in `set-charset-priority'.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(define-charset-alias 'lisp-test-koi 'koi8)
(dolist (form '((progn (set-charset-priority 'koi8) (take 3 (charset-priority-list)))
                (charset-priority-list t)
                (memq 'koi8 (charset-priority-list))
                (progn (set-charset-priority 'lisp-test-koi) (take 3 (charset-priority-list)))
                (progn (set-charset-priority 'iso-8859-1 'koi8-r 'koi8 'lisp-test-koi) (take 4 (charset-priority-list)))
                (let ((names (charset-priority-list))) (= (length names) (length (delete-dups (copy-sequence names)))))
                (set-charset-priority 'koi9)))
  (push (format "%S => %S" form (condition-case err (eval form t) (error err))) lines))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    "(progn (set-charset-priority 'koi8) (take 3 (charset-priority-list))) => (koi8-r ascii iso-8859-1)",
    "(charset-priority-list t) => koi8-r",
    "(memq 'koi8 (charset-priority-list)) => nil",
    "(progn (set-charset-priority 'lisp-test-koi) (take 3 (charset-priority-list))) => (koi8-r ascii iso-8859-1)",
    "(progn (set-charset-priority 'iso-8859-1 'koi8-r 'koi8 'lisp-test-koi) (take 4 (charset-priority-list))) => (iso-8859-1 koi8-r ascii unicode)",
    "(let ((names (charset-priority-list))) (= (length names) (length (delete-dups (copy-sequence names))))) => t",
    "(set-charset-priority 'koi9) => (wrong-type-argument charsetp koi9)",
];

#[test]
fn aliases_do_not_enter_the_priority_list() {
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
