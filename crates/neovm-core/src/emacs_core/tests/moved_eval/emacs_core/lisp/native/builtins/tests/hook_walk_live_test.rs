//! Hook functions that change the hook while it runs.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(defvar h nil) (defvar out nil)
(defun say (x) (push x out) nil)
(defun show (what) (push (format "%s %S" what (nreverse out)) lines) (setq out nil))
(defun g1 (&rest _) (say 'g1)) (defun g2 (&rest _) (say 'g2)) (defun g3 (&rest _) (say 'g3))
(defun adder (&rest _) (say 'adder) (set-default 'h (append (default-value 'h) (list #'g2))) nil)
(defun cutter (&rest _) (say 'cutter) (setcdr (memq #'cutter h) nil) (garbage-collect) nil)
(defun cutself (&rest _) (say 'cutself) (setq h (delq #'cutself h)) (garbage-collect) (make-list 100 1) nil)
(defun grower (&rest _) (say 'grower) (nconc h (list #'g3)) nil)
(defun setter (&rest _) (say 'setter) (setq h (list #'g3)) nil)
(dolist (run (list (lambda () (run-hooks 'h)) (lambda () (run-hook-with-args 'h 1)) (lambda () (run-hook-with-args-until-success 'h 1)) (lambda () (run-hook-with-args-until-failure 'h 1)) (lambda () (run-hook-wrapped 'h (lambda (f &rest a) (apply f a) nil) 1))))
  (with-temp-buffer
    (set-default 'h (list #'g1)) (setq-local h (list #'adder t)) (show (list (funcall run)))
    (setq-local h (list #'g1 #'cutter #'g2 #'g3)) (show (list (funcall run)))
    (setq-local h (list #'cutself #'g2 #'g3)) (show (list (funcall run)))
    (setq-local h (list #'g1 #'cutself #'g2 #'g3)) (show (list (funcall run)))
    (setq-local h (list #'grower #'g1)) (show (list (funcall run)))
    (setq-local h (list #'setter #'g1 t)) (show (list (funcall run)))
    (set-default 'h (list t #'g2 t)) (setq-local h (list t #'g1 t)) (show (list (funcall run)))
    (set-default 'h #'g3) (show (list (funcall run)))
    (set-default 'h '(lambda (&rest _) (say 'gl))) (show (list (funcall run)))
    (set-default 'h nil) (show (list (funcall run)))
    (setq-local h '(lambda (&rest _) (say 'l))) (show (list (funcall run)))
    (setq-local h (cons #'g1 #'g2)) (show (list (condition-case e (funcall run) (error e))))
    (setq-local h (list #'g1 'nofun #'g2)) (show (list (condition-case e (funcall run) (error e))))
    (setq-local h (list #'g1 (lambda (&rest _) (say 'x) 5) #'g2)) (show (list (funcall run)))
    (setq-local h (list (lambda (&rest _) (say 'x) 5) (lambda (&rest _) (say 'y) 6))) (show (list (funcall run)))
    (setq-local h 5) (show (list (condition-case e (funcall run) (error e))))))
(push (format "%S" (list (condition-case e (run-hooks 5) (error e)) (condition-case e (run-hook-with-args "a") (error e)) (run-hook-with-args 'unbound-h 1) (run-hook-with-args-until-failure 'unbound-h 1) (run-hook-wrapped 'unbound-h #'ignore))) lines)
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    "(nil) (adder g1 g2)",
    "(nil) (g1 cutter)",
    "(nil) (cutself g2 g3)",
    "(nil) (g1 cutself g2 g3)",
    "(nil) (grower g1 g3)",
    "(nil) (setter g1 g1 g2)",
    "(nil) (g2 g1 g2)",
    "(nil) (g3 g1 g3)",
    "(nil) (gl g1 gl)",
    "(nil) (g1)",
    "(nil) (l)",
    "(nil) (g1)",
    "((void-function nofun)) (g1)",
    "(nil) (g1 x g2)",
    "(nil) (x y)",
    "((invalid-function 5)) nil",
    "(nil) (adder g1 g2)",
    "(nil) (g1 cutter)",
    "(nil) (cutself g2 g3)",
    "(nil) (g1 cutself g2 g3)",
    "(nil) (grower g1 g3)",
    "(nil) (setter g1 g1 g2)",
    "(nil) (g2 g1 g2)",
    "(nil) (g3 g1 g3)",
    "(nil) (gl g1 gl)",
    "(nil) (g1)",
    "(nil) (l)",
    "(nil) (g1)",
    "((void-function nofun)) (g1)",
    "(nil) (g1 x g2)",
    "(nil) (x y)",
    "((invalid-function 5)) nil",
    "(nil) (adder g1 g2)",
    "(nil) (g1 cutter)",
    "(nil) (cutself g2 g3)",
    "(nil) (g1 cutself g2 g3)",
    "(nil) (grower g1 g3)",
    "(nil) (setter g1 g1 g2)",
    "(nil) (g2 g1 g2)",
    "(nil) (g3 g1 g3)",
    "(nil) (gl g1 gl)",
    "(nil) (g1)",
    "(nil) (l)",
    "(nil) (g1)",
    "((void-function nofun)) (g1)",
    "(5) (g1 x)",
    "(5) (x)",
    "((invalid-function 5)) nil",
    "(nil) (adder)",
    "(nil) (g1)",
    "(nil) (cutself)",
    "(nil) (g1)",
    "(nil) (grower)",
    "(nil) (setter)",
    "(nil) (g2)",
    "(nil) (g3)",
    "(nil) (gl)",
    "(nil) (g1)",
    "(nil) (l)",
    "(nil) (g1)",
    "(nil) (g1)",
    "(nil) (g1)",
    "(t) (x y)",
    "((invalid-function 5)) nil",
    "(nil) (adder g1 g2)",
    "(nil) (g1 cutter)",
    "(nil) (cutself g2 g3)",
    "(nil) (g1 cutself g2 g3)",
    "(nil) (grower g1 g3)",
    "(nil) (setter g1 g1 g2)",
    "(nil) (g2 g1 g2)",
    "(nil) (g3 g1 g3)",
    "(nil) (gl g1 gl)",
    "(nil) (g1)",
    "(nil) (l)",
    "(nil) (g1)",
    "((void-function nofun)) (g1)",
    "(nil) (g1 x g2)",
    "(nil) (x y)",
    "((invalid-function 5)) nil",
    r#"((wrong-type-argument symbolp 5) (wrong-type-argument symbolp "a") nil t nil)"#,
];

#[test]
fn hooks_are_walked_live() {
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
