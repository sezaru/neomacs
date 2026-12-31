//! A call to a symbol whose definition is a macro, an alias of nothing, a number and so on names that symbol in the error.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(defmacro s (&rest b) `(push (format "%S" (condition-case e (progn ,@b) (error (list 'E e)))) lines))
(defalias 'al-when 'when) (defalias 'al-if 'if) (defalias 'al-void 'al-nosuch) (defalias 'al-num 5) (defalias 'al-num1 'al-num) (defalias 'al-cons '(1 2)) (defalias 'al-lam '(lambda (x) (list x)))  (defalias 'al-lam1 'al-lam) (defalias 'al-nil nil) (defalias 'al-nil1 'al-nil) (defalias 'al-str "abc")
(defmacro al-mac (x) x) (defalias 'al-mac1 'al-mac)
(defalias 'al-auto '(autoload "nosuch-al" nil nil nil)) (defalias 'al-auto1 'al-auto)
(defalias 'al-autom '(autoload "nosuch-al" nil nil macro)) 
(defvar fs '(al-when when al-if if al-void al-nosuch al-num al-num1 al-cons al-lam al-lam1 al-nil al-nil1 al-str al-mac al-mac1 al-auto al-auto1 al-autom nil t))
(dolist (f fs) (s (list f (funcall f 1))))
(dolist (f fs) (s (list f (apply f '(1)))))
(dolist (f fs) (s (list f (mapcar f '(1)))))
(dolist (f fs) (s (list f (eval `(,f 1) t))))
(dolist (f (seq-remove (lambda (f) (string-prefix-p "al-auto" (symbol-name f))) fs)) (let ((g (byte-compile (lambda (x) (funcall f x))))) (s (list f (let (r) (dotimes (_ 1200) (setq r (condition-case e (funcall g 1) (error e)))) r)))))
(dolist (f fs) (s (let ((x (make-symbol "un"))) (fset x f) (funcall x 1))))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    "(E (invalid-function al-when))",
    "(E (invalid-function when))",
    "(E (invalid-function #<subr if>))",
    "(E (invalid-function #<subr if>))",
    "(E (void-function al-void))",
    "(E (void-function al-nosuch))",
    "(E (invalid-function al-num))",
    "(E (invalid-function al-num1))",
    "(E (invalid-function al-cons))",
    "(al-lam (1))",
    "(al-lam1 (1))",
    "(E (void-function al-nil))",
    "(E (void-function al-nil1))",
    "(E (invalid-function al-str))",
    "(E (invalid-function al-mac))",
    "(E (invalid-function al-mac1))",
    r#"(E (file-missing "Cannot open load file" "No such file or directory" "nosuch-al"))"#,
    r#"(E (file-missing "Cannot open load file" "No such file or directory" "nosuch-al"))"#,
    r#"(E (file-missing "Cannot open load file" "No such file or directory" "nosuch-al"))"#,
    "(E (void-function nil))",
    "(E (void-function t))",
    "(E (invalid-function al-when))",
    "(E (invalid-function when))",
    "(E (invalid-function #<subr if>))",
    "(E (invalid-function #<subr if>))",
    "(E (void-function al-void))",
    "(E (void-function al-nosuch))",
    "(E (invalid-function al-num))",
    "(E (invalid-function al-num1))",
    "(E (invalid-function al-cons))",
    "(al-lam (1))",
    "(al-lam1 (1))",
    "(E (void-function al-nil))",
    "(E (void-function al-nil1))",
    "(E (invalid-function al-str))",
    "(E (invalid-function al-mac))",
    "(E (invalid-function al-mac1))",
    r#"(E (file-missing "Cannot open load file" "No such file or directory" "nosuch-al"))"#,
    r#"(E (file-missing "Cannot open load file" "No such file or directory" "nosuch-al"))"#,
    r#"(E (file-missing "Cannot open load file" "No such file or directory" "nosuch-al"))"#,
    "(E (void-function nil))",
    "(E (void-function t))",
    "(E (invalid-function al-when))",
    "(E (invalid-function when))",
    "(E (invalid-function #<subr if>))",
    "(E (invalid-function #<subr if>))",
    "(E (void-function al-void))",
    "(E (void-function al-nosuch))",
    "(E (invalid-function al-num))",
    "(E (invalid-function al-num1))",
    "(E (invalid-function al-cons))",
    "(al-lam ((1)))",
    "(al-lam1 ((1)))",
    "(E (void-function al-nil))",
    "(E (void-function al-nil1))",
    "(E (invalid-function al-str))",
    "(E (invalid-function al-mac))",
    "(E (invalid-function al-mac1))",
    r#"(E (file-missing "Cannot open load file" "No such file or directory" "nosuch-al"))"#,
    r#"(E (file-missing "Cannot open load file" "No such file or directory" "nosuch-al"))"#,
    r#"(E (file-missing "Cannot open load file" "No such file or directory" "nosuch-al"))"#,
    "(E (void-function nil))",
    "(E (void-function t))",
    "(al-when nil)",
    "(when nil)",
    "(E (wrong-number-of-arguments al-if 1))",
    "(E (wrong-number-of-arguments if 1))",
    "(E (void-function al-void))",
    "(E (void-function al-nosuch))",
    "(E (invalid-function al-num))",
    "(E (invalid-function al-num1))",
    "(E (invalid-function al-cons))",
    "(al-lam (1))",
    "(al-lam1 (1))",
    "(E (void-function al-nil))",
    "(E (void-function al-nil1))",
    "(E (invalid-function al-str))",
    "(al-mac 1)",
    "(al-mac1 1)",
    r#"(E (file-missing "Cannot open load file" "No such file or directory" "nosuch-al"))"#,
    r#"(E (file-missing "Cannot open load file" "No such file or directory" "nosuch-al"))"#,
    r#"(E (file-missing "Cannot open load file" "No such file or directory" "nosuch-al"))"#,
    "(E (void-function nil))",
    "(E (void-function t))",
    "(al-when (invalid-function al-when))",
    "(when (invalid-function when))",
    "(al-if (invalid-function #<subr if>))",
    "(if (invalid-function #<subr if>))",
    "(al-void (void-function al-void))",
    "(al-nosuch (void-function al-nosuch))",
    "(al-num (invalid-function al-num))",
    "(al-num1 (invalid-function al-num1))",
    "(al-cons (invalid-function al-cons))",
    "(al-lam (1))",
    "(al-lam1 (1))",
    "(al-nil (void-function al-nil))",
    "(al-nil1 (void-function al-nil1))",
    "(al-str (invalid-function al-str))",
    "(al-mac (invalid-function al-mac))",
    "(al-mac1 (invalid-function al-mac1))",
    "(nil (void-function nil))",
    "(t (void-function t))",
    "(E (invalid-function un))",
    "(E (invalid-function un))",
    "(E (invalid-function #<subr if>))",
    "(E (invalid-function #<subr if>))",
    "(E (void-function un))",
    "(E (void-function un))",
    "(E (invalid-function un))",
    "(E (invalid-function un))",
    "(E (invalid-function un))",
    "(1)",
    "(1)",
    "(E (void-function un))",
    "(E (void-function un))",
    "(E (invalid-function un))",
    "(E (invalid-function un))",
    "(E (invalid-function un))",
    r#"(E (file-missing "Cannot open load file" "No such file or directory" "nosuch-al"))"#,
    r#"(E (file-missing "Cannot open load file" "No such file or directory" "nosuch-al"))"#,
    r#"(E (file-missing "Cannot open load file" "No such file or directory" "nosuch-al"))"#,
    "(E (void-function un))",
    "(E (void-function un))",
];

#[test]
fn errors_of_a_call_name_the_symbol_called() {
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
