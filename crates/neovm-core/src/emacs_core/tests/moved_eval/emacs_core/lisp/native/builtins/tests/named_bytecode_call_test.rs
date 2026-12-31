//! Calls through a symbol that names a compiled function, as `mapcar`,
//! `apply` and `sort` make them. The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const FUNCTIONS: &str = r#"
  (progn
    (defalias 'nf-opt (byte-compile (lambda (a &optional b &rest c) (list a b c))))
    (defalias 'nf-two (byte-compile (lambda (a b) (cons a b))))
    (defalias 'nf-redefines
      (byte-compile (lambda (x)
                      (when (= x 2) (defalias 'nf-redefines (lambda (y) (list 'new y))))
                      (garbage-collect)
                      (* x 10))))
    (defalias 'nf-unbinds
      (byte-compile (lambda (x) (when (= x 2) (fmakunbound 'nf-unbinds)) x)))
    (defalias 'nf-frame
      (byte-compile
       (lambda (x)
         (let (names)
           (mapbacktrace (lambda (_evald f args _flags)
                           (when (memq f '(nf-frame mapcar apply))
                             (push (cons f (if (eq f 'nf-frame) args)) names))))
           (cons x names)))))
    (defalias 'nf-self
      (byte-compile
       (lambda (x) (if (> x 0) (mapcar 'nf-self (list (1- x))) (list 'end)))))
    (let ((try (lambda (f &rest args) (condition-case e (apply f args) (error e)))))
      (list . BODY)))"#;

#[test]
fn calls_through_the_name_of_a_compiled_function() {
    crate::test_utils::init_test_tracing();
    let cases = [
        (
            "(funcall try 'mapcar 'nf-opt '(1 2))",
            "((1 nil nil) (2 nil nil))",
        ),
        ("(funcall try 'apply 'nf-opt 1 '(2 3 4))", "(1 2 (3 4))"),
        ("(funcall try 'apply 'nf-opt '(1))", "(1 nil nil)"),
        (
            "(funcall try 'mapcar 'nf-two '(1 2))",
            "(wrong-number-of-arguments (2 . 2) 1)",
        ),
        ("(funcall try 'apply 'nf-two '(1 2))", "(1 . 2)"),
        (
            "(funcall try 'apply 'nf-two '(1 2 3))",
            "(wrong-number-of-arguments (2 . 2) 3)",
        ),
        (
            "(funcall try 'mapcar 'nf-redefines '(1 2 3))",
            "(10 20 (new 3))",
        ),
        (
            "(funcall try 'mapcar 'nf-unbinds '(1 2 3))",
            "(void-function nf-unbinds)",
        ),
        (
            "(funcall try 'mapcar 'nf-frame '(7 8))",
            "((7 (apply) (mapcar) (nf-frame 7)) (8 (apply) (mapcar) (nf-frame 8)))",
        ),
        (
            "(funcall try 'apply 'nf-frame '(9))",
            "(9 (apply) (apply) (nf-frame 9))",
        ),
        ("(funcall try 'nf-self 5)", "((((((end))))))"),
        (
            "(funcall try 'mapconcat 'nf-opt '(1 2) \",\")",
            "(wrong-type-argument characterp nil)",
        ),
        (
            // The call and the frame count apart, so the limit is met in the
            // one or in the other.
            "(sort (mapcar (lambda (limit)
                             (let ((max-lisp-eval-depth limit))
                               (condition-case e (mapcar 'nf-self '(5000))
                                 (error (car e)))))
                           '(200 201)))",
            "(error excessive-lisp-nesting)",
        ),
    ];
    let body: Vec<_> = cases.iter().map(|(form, _)| *form).collect();
    let expected: Vec<_> = cases.iter().map(|(_, value)| *value).collect();
    assert_eq!(
        runtime_startup_eval_one(&FUNCTIONS.replace(". BODY", &body.join("\n"))),
        format!("OK ({})", expected.join(" "))
    );
}
