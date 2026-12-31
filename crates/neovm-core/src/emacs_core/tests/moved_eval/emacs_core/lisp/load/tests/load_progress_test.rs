//! What `load` says about the file it reads in an interactive session.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(setq text-quoting-style 'grave)
(defvar dir (file-name-as-directory (make-temp-file "ld" t)))
(defun w (name text) (let ((f (concat dir name))) (write-region text nil f nil 'silent) f))
(defun logged (thunk)
  (with-current-buffer (messages-buffer) (let ((inhibit-read-only t)) (erase-buffer)))
  (let ((r (condition-case e (funcall thunk) (error (list 'E e)))))
    (list r (split-string (string-replace dir "DIR/" (with-current-buffer (messages-buffer) (buffer-string))) "\n" t))))
(defmacro s (&rest b) `(push (format "%S" (let ((noninteractive nil)) (logged (lambda () ,@b)))) lines))
(defvar ld1 nil)
(let* ((f (w "a.el" ";;; -*- lexical-binding: t -*-\n(setq ld1 ?a)\n")) (b (file-name-sans-extension f)) (c (concat b ".elc")))
 (byte-compile-file f)
 (s (load b)) (s (load b nil t)) (s (load f)) (s (load f nil t))
 (s (let ((force-load-messages t)) (load f nil t) (load b nil t)))
 (s (let ((load-source-file-function nil)) (load f) (load f nil t)))
 (set-file-times f (time-add nil 100))
 (s (load b)) (s (load b nil t)) (s (let ((load-prefer-newer t)) (load b) (load c)))
 (s (let ((force-load-messages t)) (load b nil t)))
 (set-file-times c 0)
 (s (load b)) (s (load b nil t)))
(let* ((f (w "b 50%d.el" ";;; -*- lexical-binding: t -*-\n(setq ld1 ?\\\")\n")) (b (file-name-sans-extension f)))
 (byte-compile-file f)
 (set-file-times f (time-add nil 100))
 (s (load b)) (s (load b nil t)))
(s (load (w "e.el" ";;; -*- lexical-binding: t -*-\n(error \"foo\")")))
(s (load (w "e.elc" "")))
(delete-directory dir t)
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    r#"(t ("Loading DIR/a...done"))"#,
    "(t nil)",
    r#"(t ("Loading DIR/a.el (source)...done"))"#,
    "(t nil)",
    r#"(t ("Loading DIR/a.el (source)...done" "Loading DIR/a...done"))"#,
    r#"(t ("Loading DIR/a.el (source)...done"))"#,
    r#"(t ("Loading DIR/a (compiled; note, source file is newer)...done"))"#,
    r#"(t ("Source file `DIR/a.el' newer than byte-compiled file; using older file"))"#,
    r#"(t ("Loading DIR/a.el (source)...done" "Loading DIR/a.elc...done"))"#,
    r#"(t ("Loading DIR/a (compiled; note, source file is newer)...done"))"#,
    r#"(t ("Loading DIR/a (compiled; note, source file is newer)...done"))"#,
    "(t nil)",
    r#"(t ("Loading DIR/b 50%d (compiled; note, source file is newer)...done"))"#,
    r#"(t ("Source file `DIR/b 50%d.el' newer than byte-compiled file; using older file"))"#,
    r#"((E (error "foo")) ("Loading DIR/e.el (source)..."))"#,
    r#"(t ("Loading DIR/e.elc...done"))"#,
];

#[test]
fn load_reports_which_file_it_reads() {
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
