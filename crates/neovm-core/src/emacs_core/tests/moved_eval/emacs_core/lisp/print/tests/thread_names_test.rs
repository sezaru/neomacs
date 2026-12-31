//! How threads, mutexes and condition variables are printed.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(defmacro thread--line (form)
  `(push (format "%s => %s" (string-replace "\n" "\\n" (format "%S" ',form))
                 (string-replace
                  "\n" "NEWLINE"
                  (replace-regexp-in-string "0x[0-9a-f]+" "0x"
                                            (format "%S" (condition-case err ,form (error err))))))
         lines))
(let ((text-quoting-style 'curve))
  (thread--line main-thread)
  (thread--line (current-thread))
  (thread--line (list (make-mutex) (make-mutex "a name") (make-mutex "é\n")))
  (thread--line (let ((mutex (make-mutex "m")))
                  (list (make-condition-variable mutex) (make-condition-variable mutex "c"))))
  (thread--line (list (make-thread #'ignore) (make-thread #'ignore "worker")))
  (thread--line (format "%s %s" (make-mutex "a\nb") (make-mutex)))
  (thread--line (let ((print-escape-newlines t)) (prin1-to-string (make-mutex "a\nb"))))
  (thread--line (let ((mutex (make-mutex))) (equal (format "%s" mutex) (format "%S" mutex))))
  (thread--line (let ((mutex (make-mutex))) (equal (format "%s" mutex) (format "%S" (make-mutex)))))
  (thread--line (condition-wait (make-condition-variable (make-mutex "m") "c")))
  (thread--line (condition-notify (make-condition-variable (make-mutex "m") "c")))
  (thread--line (mutex-lock 5)))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    "main-thread => #<thread 0x>",
    "(current-thread) => #<thread 0x>",
    r#"(list (make-mutex) (make-mutex "a name") (make-mutex "é\n")) => (#<mutex 0x> #<mutex a name> #<mutex éNEWLINE>)"#,
    r#"(let ((mutex (make-mutex "m"))) (list (make-condition-variable mutex) (make-condition-variable mutex "c"))) => (#<condvar 0x> #<condvar c>)"#,
    r#"(list (make-thread #'ignore) (make-thread #'ignore "worker")) => (#<thread 0x> #<thread worker>)"#,
    r##"(format "%s %s" (make-mutex "a\nb") (make-mutex)) => "#<mutex aNEWLINEb> #<mutex 0x>""##,
    r##"(let ((print-escape-newlines t)) (prin1-to-string (make-mutex "a\nb"))) => "#<mutex aNEWLINEb>""##,
    r#"(let ((mutex (make-mutex))) (equal (format "%s" mutex) (format "%S" mutex))) => t"#,
    r#"(let ((mutex (make-mutex))) (equal (format "%s" mutex) (format "%S" (make-mutex)))) => nil"#,
    r#"(condition-wait (make-condition-variable (make-mutex "m") "c")) => (error "Condition variable’s mutex is not held by current thread")"#,
    r#"(condition-notify (make-condition-variable (make-mutex "m") "c")) => (error "Condition variable’s mutex is not held by current thread")"#,
    "(mutex-lock 5) => (wrong-type-argument mutexp 5)",
];

#[test]
fn threads_and_mutexes_print_their_names() {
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
