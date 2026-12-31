//! Calls through `defalias`, from compiled code that has run often, after each cell of the chain changed.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(defmacro s (&rest b) `(push (format "%S" (condition-case e (progn ,@b) (error (list 'E e)))) lines))
(defun al-f (x) (list 'f x))
(defun al-g (x &optional y) (list 'g x y))
(byte-compile 'al-f) (byte-compile 'al-g)
(defalias 'al-1 'al-f) (defalias 'al-2 'al-1) (defalias 'al-car 'car) (defalias 'al-if 'if) (defalias 'al-when 'when)
(defvar al-run (byte-compile (lambda (f n &rest args) (let (r) (dotimes (_ n) (setq r (condition-case e (pcase args (`(,a) (funcall f a)) (`(,a ,b) (funcall f a b)) (_ (funcall f))) (error (list 'E e))))) r))))
(defvar al-direct (byte-compile (lambda (n x) (let (r) (dotimes (_ n) (setq r (list (al-2 x) (al-car (list x))))) r))))
(dolist (n '(1 5000))
  (dolist (f '(al-f al-1 al-2 al-car al-if al-when))
    (s (list n f (funcall al-run f n '(5 6)) (funcall al-run f n '(1) 2) (funcall al-run f n))))
  (s (funcall al-direct n 7))
  (fset 'al-f (symbol-function 'al-g))
  (s (list (funcall al-run 'al-1 n 1) (funcall al-run 'al-2 n 1 2) (funcall al-direct n 7)))
  (defalias 'al-1 (byte-compile (lambda (&rest x) (cons 'new x))))
  (s (list (funcall al-run 'al-1 n 1) (funcall al-run 'al-2 n 1 2) (funcall al-direct n 7)))
  (fmakunbound 'al-1)
  (s (list (funcall al-run 'al-1 n 1) (funcall al-run 'al-2 n 1 2)))
  (defalias 'al-1 'al-f)
  (advice-add 'al-f :around (lambda (o &rest a) (list 'advised (apply o a))) '((name . al-a)))
  (s (list (funcall al-run 'al-1 n 1) (funcall al-run 'al-2 n 1 2) (funcall al-direct n 7)))
  (advice-remove 'al-f 'al-a)
  (advice-add 'al-1 :filter-return (lambda (r) (list 'filtered r)) '((name . al-b)))
  (s (list (funcall al-run 'al-1 n 1) (funcall al-run 'al-2 n 1 2) (funcall al-run 'al-f n 1 2) (funcall al-direct n 7)))
  (advice-remove 'al-1 'al-b)
  (fset 'al-1 (symbol-function 'cdr))
  (s (list (funcall al-run 'al-1 n '(1 2)) (funcall al-run 'al-2 n '(1 2)) (funcall al-run 'al-2 n 1 2)))
  (defalias 'al-1 'al-f)
  (fset 'al-f (byte-compile (lambda (x) (list 'f x)))))
(s (progn (fset 'al-x 'al-y) (fset 'al-y 'al-x)))
(dotimes (i 40) (fset (intern (format "al-long%d" i)) (intern (format "al-long%d" (1+ i)))))
(fset 'al-long40 'al-g)
(s (list (funcall al-run 'al-long0 5000 1) (funcall al-run 'al-long30 5000 1)))
(s (let ((names nil)) (defun al-bt (_x) (setq names nil) (mapbacktrace (lambda (_e f _a _fl) (when (and (symbolp f) (string-prefix-p "al-" (symbol-name f))) (push f names)))) names) (byte-compile 'al-bt) (defalias 'al-bt1 'al-bt) (list (funcall al-run 'al-bt1 3000 1) (funcall al-run 'al-bt 3000 1))))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    "(1 al-f (f (5 6)) (E (wrong-number-of-arguments (1 . 1) 2)) (E (wrong-number-of-arguments (1 . 1) 0)))",
    "(1 al-1 (f (5 6)) (E (wrong-number-of-arguments (1 . 1) 2)) (E (wrong-number-of-arguments (1 . 1) 0)))",
    "(1 al-2 (f (5 6)) (E (wrong-number-of-arguments (1 . 1) 2)) (E (wrong-number-of-arguments (1 . 1) 0)))",
    "(1 al-car 5 (E (wrong-number-of-arguments #<subr car> 2)) (E (wrong-number-of-arguments #<subr car> 0)))",
    "(1 al-if (E (invalid-function #<subr if>)) (E (invalid-function #<subr if>)) (E (invalid-function #<subr if>)))",
    "(1 al-when (E (invalid-function al-when)) (E (invalid-function al-when)) (E (invalid-function al-when)))",
    "((f 7) 7)",
    "((g 1 nil) (g 1 2) ((g 7 nil) 7))",
    "((new 1) (new 1 2) ((new 7) 7))",
    "((E (void-function al-1)) (E (void-function al-2)))",
    "((advised (g 1 nil)) (advised (g 1 2)) ((advised (g 7 nil)) 7))",
    "((filtered (g 1 nil)) (filtered (g 1 2)) (g 1 2) ((filtered (g 7 nil)) 7))",
    "((2) (2) (E (wrong-number-of-arguments #<subr cdr> 2)))",
    "(5000 al-f (f (5 6)) (E (wrong-number-of-arguments (1 . 1) 2)) (E (wrong-number-of-arguments (1 . 1) 0)))",
    "(5000 al-1 (f (5 6)) (E (wrong-number-of-arguments (1 . 1) 2)) (E (wrong-number-of-arguments (1 . 1) 0)))",
    "(5000 al-2 (f (5 6)) (E (wrong-number-of-arguments (1 . 1) 2)) (E (wrong-number-of-arguments (1 . 1) 0)))",
    "(5000 al-car 5 (E (wrong-number-of-arguments #<subr car> 2)) (E (wrong-number-of-arguments #<subr car> 0)))",
    "(5000 al-if (E (invalid-function #<subr if>)) (E (invalid-function #<subr if>)) (E (invalid-function #<subr if>)))",
    "(5000 al-when (E (invalid-function al-when)) (E (invalid-function al-when)) (E (invalid-function al-when)))",
    "((f 7) 7)",
    "((g 1 nil) (g 1 2) ((g 7 nil) 7))",
    "((new 1) (new 1 2) ((new 7) 7))",
    "((E (void-function al-1)) (E (void-function al-2)))",
    "((advised (g 1 nil)) (advised (g 1 2)) ((advised (g 7 nil)) 7))",
    "((filtered (g 1 nil)) (filtered (g 1 2)) (g 1 2) ((filtered (g 7 nil)) 7))",
    "((2) (2) (E (wrong-number-of-arguments #<subr cdr> 2)))",
    "(E (cyclic-function-indirection al-y))",
    "((g 1 nil) (g 1 nil))",
    "((al-bt1) (al-bt))",
];

#[test]
fn aliases_run_the_function_they_end_at_now() {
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
