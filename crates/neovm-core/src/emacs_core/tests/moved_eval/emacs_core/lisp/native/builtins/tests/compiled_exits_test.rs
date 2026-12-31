//! Nonlocal exits and cleanups of compiled code, and functions redefined after
//! their body went into a compiled caller.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(defvar trace nil) (defvar dyn 1)
(defun note (&rest x) (push x trace) x)
(defmacro c (&rest body) `(byte-compile (lambda ,@body)))
(defvar many (c (f) (let ((i 0) r) (while (< i 700) (setq r (funcall f) i (1+ i))) r)))
(defun show (n v) (push (format "%s %S %S" n v (let ((o (nreverse trace))) (setq trace nil) (last o 6))) lines))
(defmacro try (n &rest body) `(show ,n (condition-case e (progn ,@body) (error (list 'err e)))))
(string-match "b" "abc")
(try 'u1 (funcall many (c () (let ((x (list 1 2))) (unwind-protect (car x) (note x))))))
(try 'u2 (funcall many (c () (condition-case e (unwind-protect (signal 'error '(1)) (note 'clean)) (error e)))))
(try 'u3 (funcall many (c () (catch 'k (unwind-protect (throw 'k 1) (throw 'k 2))))))
(try 'u4 (funcall many (c () (condition-case e (unwind-protect (signal 'error '(1)) (signal 'arith-error '(2))) (error e)))))
(try 'u5 (funcall many (c () (catch 'k (unwind-protect (unwind-protect (note 1) (note 2) (throw 'k (note 3))) (note 4))))))
(try 'u6 (funcall many (c () (let ((dyn 5)) (unwind-protect (let ((dyn 6)) (note dyn)) (note dyn))))))
(try 'u7 (funcall many (c () (unwind-protect (make-list 5 1) (ignore (make-string 20 ?x)) (garbage-collect-maybe 1)))) )
(try 'u8 (funcall many (c () (let ((max-lisp-eval-depth 200)) (condition-case e (letrec ((f (lambda (n) (unwind-protect (funcall f (1+ n)) (setq n nil))))) (funcall f 0)) (error (car e)))))))
(try 'u9 (let ((fn (let ((lexical-binding t)) (eval '(let ((y 3)) (lambda () (unwind-protect y (setq y (1+ y))))) t)))) (list (funcall many fn) (funcall fn))))
(try 'u10 (funcall many (c () (with-temp-buffer (insert "abc") (save-excursion (goto-char 2) (unwind-protect (point) (goto-char 1))) (point)))))
(try 'u11 (funcall many (c () (save-match-data (string-match "b" "ab")) (match-data))))

(try 't1 (funcall many (c () (catch 'a (catch 'b (throw 'a 1)) 2))))
(try 't2 (funcall many (c () (catch 'a (catch 'b (throw 'b 1)) 2))))
(try 't3 (funcall many (c () (condition-case e (throw 'nocatch 1) (no-catch e)))))
(try 't4 (funcall many (c () (catch 'a (let ((dyn 9)) (throw 'a dyn))))))
(try 't5 (list dyn (funcall many (c () (catch nil (condition-case e (throw nil 1) (error e)))))))
(try 't6 (funcall many (c () (let ((tag (list 1))) (catch tag (mapc (lambda (x) (if (= x 3) (throw tag x))) '(1 2 3 4)))))))
(try 't7 (funcall many (c () (condition-case e (apply 'throw '(a)) (error e)))))
(let ((old (symbol-function 'throw)))
  (try 't8 (cl-letf (((symbol-function 'throw) (lambda (a b) (list 'mine a b)))) (funcall many (c () (catch 'a (throw 'a 1))))))
  (try 't9 (funcall many (c () (catch 'a (throw 'a 1))))))
(try 't10 (funcall many (c () (catch 'a (unwind-protect (throw 'a (list 1)) (note 'gone) (make-list 10 0))))))
(try 't11 (funcall many (c () (catch 'a (condition-case nil (throw 'a 7) (error 8))))))

(defalias 'in1 (c (x) (1+ x)))
(defalias 'in2 (c (x) (in1 (in1 x))))
(defalias 'in3 (c (x) (list (in2 x) (in1 x))))
(try 'i1 (list (funcall many (c () (in3 1))) (mapcar #'in3 (number-sequence 1 5))))
(defalias 'in1 (c (x) (* 10 x)))
(try 'i2 (list (funcall many (c () (in3 1))) (mapcar #'in3 (number-sequence 1 3)) (in2 1)))
(try 'i3 (cl-letf (((symbol-function 'in1) (lambda (x) (- x)))) (list (funcall many (c () (in3 1))) (mapcar #'in2 '(1 2)))))
(try 'i4 (list (in3 1) (in2 3) (mapcar #'in2 '(1 2))))
(advice-add 'in1 :filter-return (lambda (r) (list 'adv r)) '((name . a)))
(defalias 'in4 (c (x) (in1 x)))
(try 'i5 (list (funcall many (c () (in4 1))) (mapcar #'in4 '(1 2))))
(advice-remove 'in1 'a)
(try 'i6 (list (funcall many (c () (in4 1))) (mapcar #'in4 '(1 2)) (sort (list 3 1 2) :key #'in2)))
(defalias 'in5 (c (x) (+ 1 (in1 x))))
(funcall many (c () (in5 1)))
(try 'i7 (let ((n 0)) (mapcar (lambda (x) (if (= (setq n (1+ n)) 3) (defalias 'in1 (c (x) (* 100 x)))) (in5 x)) '(1 2 3 4))))
(defalias 'in6 (c (x) (list (in1 x) (progn (if (eq x 5) (fset 'in1 (c (_) 'new))) (in1 x)) (in1 x))))
(funcall many (c () (in6 1)))
(try 'i8 (list (in6 1) (in6 5) (in6 1)))
(fmakunbound 'in1)
(try 'i9 (in5 1))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    "u1 1 (((1 2)) ((1 2)) ((1 2)) ((1 2)) ((1 2)) ((1 2)))",
    "u2 (error 1) ((clean) (clean) (clean) (clean) (clean) (clean))",
    "u3 2 nil",
    "u4 (arith-error 2) nil",
    "u5 (3) ((3) (4) (1) (2) (3) (4))",
    "u6 (6) ((6) (5) (6) (5) (6) (5))",
    "u7 (1 1 1 1 1) nil",
    "u8 error nil",
    "u9 (702 703) nil",
    "u10 4 nil",
    "u11 (1 2) nil",
    "t1 1 nil",
    "t2 2 nil",
    "t3 (no-catch nocatch 1) nil",
    "t4 9 nil",
    "t5 (1 (no-catch nil 1)) nil",
    "t6 3 nil",
    "t7 (wrong-number-of-arguments #<subr throw> 1) nil",
    "t8 (mine a 1) nil",
    "t9 1 nil",
    "t10 (1) ((gone) (gone) (gone) (gone) (gone) (gone))",
    "t11 7 nil",
    "i1 ((3 2) ((3 2) (4 3) (5 4) (6 5) (7 6))) nil",
    "i2 ((100 10) ((100 10) (200 20) (300 30)) 100) nil",
    "i3 ((1 -1) (1 2)) nil",
    "i4 ((100 10) 300 (100 200)) nil",
    "i5 ((adv 10) ((adv 10) (adv 20))) nil",
    "i6 (10 (10 20) (1 2 3)) nil",
    "i7 (11 21 301 401) nil",
    "i8 ((100 100 100) (500 new new) (new new new)) nil",
    "i9 (err (void-function in1)) nil",
];

#[test]
fn exits_and_redefinitions_of_compiled_functions() {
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
