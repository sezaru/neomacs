//! Identity of error objects: every handler of a signal and every re-signal has the same object.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(define-error 'foo "Foo")
(defmacro s (&rest b) `(push (format "%S" (condition-case e (progn ,@b) (error (list 'E e)))) lines))
(defvar in nil)
(s (condition-case e (handler-bind ((error (lambda (x) (setq in x)))) (car 1)) (error (eq e in))))
(s (condition-case e (handler-bind ((error (lambda (x) (setq in x)))) (signal 'foo '(1 2))) (error (list e (eq e in)))))
(s (condition-case e (handler-bind ((error (lambda (x) (push x in)))) (setq in nil) (handler-bind ((error (lambda (x) (push x in)))) (signal 'foo '(1 2)))) (error (list (length in) (eq e (car in)) (eq e (cadr in))))))
(let ((o (list 'foo 1)))
 (s (condition-case e (signal o nil) (error (list (eq e o) e))))
 (s (condition-case e (signal nil o) (error (list (eq e o) e))))
 (s (condition-case e (handler-bind ((error (lambda (x) (setq in x)))) (signal o nil)) (error (list (eq e o) (eq in o) e))))
 (s (condition-case e (signal 'foo (cdr o)) (error (list (eq e o) (eq (cdr e) (cdr o)) e)))))
(let ((o (list 'foo 1 2 3)))
 (s (condition-case e (condition-case e2 (signal o nil) (error (setcar (cdr e2) 9) (signal e2 nil))) (error (list (eq e o) e)))))
(let ((d (list 1 2 3)))
 (s (condition-case e (signal 'foo d) (error (list (eq (cdr e) d) e))))
 (s (condition-case e (signal 'error d) (error (setcar (cdr e) 'x) d)))
 (s (condition-case e (signal 'foo (cons 1 2)) (error e)))
 (s (condition-case e (signal 'foo 5) (error e)))
 (s (condition-case e (signal 'foo "x") (error e))))
(s (condition-case e (handler-bind ((error (lambda (x) (setcdr x '(changed))))) (signal 'foo '(1 2))) (error e)))
(s (condition-case e (handler-bind ((error (lambda (x) (setcar x 'other)))) (signal 'foo '(1 2))) (error e)))
(s (signal 'nosuch '(1)))
(s (signal "abc" '(1)))
(s (signal '("abc" 1) nil))
(s (signal 5 nil))
(s (signal nil nil))
(s (condition-case e (handler-bind ((error (lambda (x) (signal x nil)))) (car 1)) (error e)))
(let (a b) (s (condition-case e (handler-bind ((error (lambda (x) (setq a x) (condition-case y (signal x nil) (error (setq b y)))))) (car 1)) (error (list (eq a b) (eq a e))))))
(s (let ((debug-on-signal nil) (signal-hook-function (lambda (&rest a) (push (format "hook %S" a) lines)))) (condition-case e (signal 'foo '(1 2)) (error e))))
(s (let ((signal-hook-function (lambda (&rest a) (push (format "hook %S" a) lines)))) (condition-case e (signal (list 'foo 1) nil) (error e))))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    "t",
    "((foo 1 2) t)",
    "(2 t t)",
    "(t (foo 1))",
    "(t (foo 1))",
    "(t t (foo 1))",
    "(nil t (foo 1))",
    "(t (foo 9 2 3))",
    "(t (foo 1 2 3))",
    "(x 2 3)",
    "(foo 1 . 2)",
    "(foo . 5)",
    r#"(foo . "x")"#,
    "(foo changed)",
    "(other 1 2)",
    r#"(E (error "Invalid error symbol" nosuch))"#,
    r#"(E (wrong-type-argument symbolp "abc"))"#,
    r#"(E (wrong-type-argument symbolp "abc"))"#,
    "(E (wrong-type-argument symbolp 5))",
    "(E (error))",
    "(wrong-type-argument listp 1)",
    "(t t)",
    "hook (foo (1 2))",
    "(foo 1 2)",
    "hook (foo (1))",
    "(foo 1)",
];

#[test]
fn every_handler_gets_the_error_object_that_was_signaled() {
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
