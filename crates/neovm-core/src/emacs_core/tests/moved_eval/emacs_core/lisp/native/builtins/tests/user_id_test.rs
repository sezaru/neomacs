//! User and group IDs as floats and conses.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(dolist (uid (list 0.0 '(0 0) '(0 . 0) '(0 0 5) '(0 0 . 0) '(1.0 . 2) '(0 70000)
                   '(-1 5) -1 0.5 (ash 1 40) (ash 1 80) 'root [0]))
  (push (format "%S %S" uid
                (mapcar (lambda (function)
                          (condition-case e
                              (equal (funcall function uid) (funcall function 0))
                            (error e)))
                        '(user-login-name user-full-name group-name)))
        lines))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    "0.0 (t t t)",
    r#"(0 0) (t (error "Invalid UID specification") t)"#,
    r#"(0 . 0) (t (error "Invalid UID specification") t)"#,
    r#"(0 0 5) (t (error "Invalid UID specification") t)"#,
    r#"(0 0 . 0) (t (error "Invalid UID specification") t)"#,
    r#"(1.0 . 2) ((error "Not an in-range integer, integral float, or cons of integers") (error "Invalid UID specification") (error "Not an in-range integer, integral float, or cons of integers"))"#,
    r#"(0 70000) ((error "Not an in-range integer, integral float, or cons of integers") (error "Invalid UID specification") (error "Not an in-range integer, integral float, or cons of integers"))"#,
    r#"(-1 5) ((error "Not an in-range integer, integral float, or cons of integers") (error "Invalid UID specification") (error "Not an in-range integer, integral float, or cons of integers"))"#,
    r#"-1 ((error "Not an in-range integer, integral float, or cons of integers") (error "Not an in-range integer, integral float, or cons of integers") (error "Not an in-range integer, integral float, or cons of integers"))"#,
    r#"0.5 ((error "Not an in-range integer, integral float, or cons of integers") (error "Not an in-range integer, integral float, or cons of integers") (error "Not an in-range integer, integral float, or cons of integers"))"#,
    r#"1099511627776 ((error "Not an in-range integer, integral float, or cons of integers") (error "Not an in-range integer, integral float, or cons of integers") (error "Not an in-range integer, integral float, or cons of integers"))"#,
    r#"1208925819614629174706176 ((error "Not an in-range integer, integral float, or cons of integers") (error "Not an in-range integer, integral float, or cons of integers") (error "Not an in-range integer, integral float, or cons of integers"))"#,
    r#"root ((error "Not an in-range integer, integral float, or cons of integers") (error "Invalid UID specification") (error "Invalid GID specification"))"#,
    r#"[0] ((error "Not an in-range integer, integral float, or cons of integers") (error "Invalid UID specification") (error "Invalid GID specification"))"#,
];

#[test]
fn user_ids_in_every_form() {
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
