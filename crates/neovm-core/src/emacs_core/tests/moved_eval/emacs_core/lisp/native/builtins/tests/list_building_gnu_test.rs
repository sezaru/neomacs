//! The list builtins that build or reverse a whole list, with the values
//! Emacs 31.2 gives.

use crate::test_utils::runtime_startup_eval_one;

const TRY: &str = r#"
  (let* ((try (lambda (f &rest args)
                (condition-case e (apply f args) (circular-list 'circular) (error e))))
         (circ (lambda (n back)
                 (let ((l (number-sequence 1 n))) (setcdr (last l) (nthcdr back l)) l))))
    (ignore circ)
    (list . BODY))"#;

fn check(cases: &[(&str, &str)]) {
    crate::test_utils::init_test_tracing();
    let body: Vec<_> = cases.iter().map(|(form, _)| *form).collect();
    let expected: Vec<_> = cases.iter().map(|(_, value)| *value).collect();
    assert_eq!(
        runtime_startup_eval_one(&TRY.replace(". BODY", &body.join("\n"))),
        format!("OK ({})", expected.join(" "))
    );
}

#[test]
fn append_and_copy_sequence() {
    check(&[
        (
            "(funcall try 'append '(1 2) \"ab\" [3 4] nil '(5 . 6))",
            "(1 2 97 98 3 4 5 . 6)",
        ),
        ("(funcall try 'append nil nil 7)", "7"),
        ("(funcall try 'append '(1) 2)", "(1 . 2)"),
        (
            "(funcall try 'append '(1 . 2) nil)",
            "(wrong-type-argument listp 2)",
        ),
        (
            "(funcall try 'append '(1 2) 5 nil)",
            "(wrong-type-argument sequencep 5)",
        ),
        ("(funcall try 'append (funcall circ 5 2) nil)", "circular"),
        (
            "(funcall try 'append (make-bool-vector 3 t) \"\\351\" '(a))",
            "(t t t 233 a)",
        ),
        ("(funcall try 'append)", "nil"),
        ("(funcall try 'append 5)", "5"),
        ("(funcall try 'copy-sequence '(1 2 3))", "(1 2 3)"),
        (
            "(funcall try 'copy-sequence '(1 2 . 3))",
            "(wrong-type-argument listp 3)",
        ),
        (
            "(funcall try 'copy-sequence (funcall circ 5 1))",
            "circular",
        ),
    ]);
}

#[test]
fn reverse_and_nreverse() {
    check(&[
        ("(funcall try 'reverse '(1 2 3))", "(3 2 1)"),
        (
            "(funcall try 'reverse '(1 2 . 3))",
            "(wrong-type-argument listp 3)",
        ),
        ("(funcall try 'reverse (funcall circ 5 0))", "circular"),
        ("(funcall try 'reverse (funcall circ 9 3))", "circular"),
        ("(funcall try 'nreverse (list 1 2 3))", "(3 2 1)"),
        ("(funcall try 'nreverse (list 1))", "(1)"),
        (
            "(funcall try 'nreverse (cons 1 (cons 2 3)))",
            "(wrong-type-argument listp (1))",
        ),
        ("(funcall try 'nreverse (funcall circ 5 0))", "circular"),
        (
            "(let ((l (cons 1 (cons 2 3)))) (funcall try 'nreverse l) l)",
            "(1)",
        ),
        (
            "(let ((l (funcall circ 6 2))) (list (funcall try 'nreverse l) l))",
            "(circular (1))",
        ),
    ]);
}
