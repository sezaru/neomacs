//! The character literals such as `?(` that `read` collects, and the message of `load` about them.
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
(defmacro s (&rest b) `(push (format "%S" (logged (lambda () ,@b))) lines))
(defvar u1 nil) (defvar u2 nil)
(s (load (w "u1.el" ";;; -*- lexical-binding: t -*-\n(setq u1 ?( u2 '(?) ?\"))\n") nil t))
(s (list lread--unescaped-character-literals u1 u2))
(s (load (w "u2.el" ";;; -*- lexical-binding: t -*-\n(setq u1 ?( u2 '(?) ?\"))\n(error \"foo\")") nil t))
(s (load (w "u3.el" ";;; -*- lexical-binding: t -*-\n(setq u1 (read \"?[\"))\n")))
(s (let ((load-source-file-function nil)) (load (w "u4.el" ";;; -*- lexical-binding: t -*-\n(setq u1 ?;)\n") nil t)))
(s lread--unescaped-character-literals)
(s (byte-compile-file (w "u5.el" ";;; -*- lexical-binding: t -*-\n(defvar lisp-u1 ?()\n(defvar lisp-u2 ?\\))\n(defvar lisp-u3 ?[)")))
(delete-directory dir t)
(dolist (text '("?(" "?)" "?[" "?]" "?\"" "?;" "?\\(" "?a" "? " "?'" "(?) ?\" ?; ?[ ?] ?\\( ? ?a)" "[?( ?( (?))]" "\"?(\"" "?(a"))
  (s (list text (condition-case e (read text) (error e)) lread--unescaped-character-literals))
  (setq lread--unescaped-character-literals nil))
(s (with-temp-buffer (insert ";;; -*- lexical-binding: t -*-\n(setq u1 ?[)") (eval-buffer) lread--unescaped-character-literals))
(s (with-temp-buffer (insert "?( ?) foo") (goto-char 1) (list (read (current-buffer)) (point) (read (current-buffer)) (point) lread--unescaped-character-literals)))
(s (let ((l (list 40 41))) (list (let ((lread--unescaped-character-literals l)) (read "(?( ?))") (eq l lread--unescaped-character-literals)) lread--unescaped-character-literals)))
(s (let ((lread--unescaped-character-literals 5)) (list (read "?a") (read "?("))))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    r#"(t ("Loading `DIR/u1.el': unescaped character literals `?\"', `?(', `?)' detected, `?\\\"', `?\\(', `?\\)' expected!"))"#,
    "((nil 40 (41 34)) nil)",
    r#"((E (error "foo")) ("Loading `DIR/u2.el': unescaped character literals `?\"', `?(', `?)' detected, `?\\\"', `?\\(', `?\\)' expected!"))"#,
    r#"(t ("Loading DIR/u3.el (source)..." "Loading `DIR/u3.el': unescaped character literals `?[' detected, `?\\[' expected!"))"#,
    r#"(t ("Loading `DIR/u4.el': unescaped character literals `?;' detected, `?\\;' expected!"))"#,
    "(nil nil)",
    r#"(t ("In toplevel form:" "u5.el:2:2: Warning: unescaped character literals `?(' detected, `?\\(' expected!" "u5.el:4:2: Warning: unescaped character literals `?[' detected, `?\\[' expected!"))"#,
    r#"(("?(" 40 (40)) nil)"#,
    r#"(("?)" 41 (41)) nil)"#,
    r#"(("?[" 91 (91)) nil)"#,
    r#"(("?]" 93 (93)) nil)"#,
    r#"(("?\"" 34 (34)) nil)"#,
    r#"(("?;" 59 (59)) nil)"#,
    r#"(("?\\(" 40 nil) nil)"#,
    r#"(("?a" 97 nil) nil)"#,
    r#"(("? " 32 nil) nil)"#,
    r#"(("?'" 39 nil) nil)"#,
    r#"(("(?) ?\" ?; ?[ ?] ?\\( ? ?a)" (41 34 59 91 93 40 32 97) (93 91 59 34 41)) nil)"#,
    r#"(("[?( ?( (?))]" [40 40 (41)] (41 40)) nil)"#,
    r#"(("\"?(\"" "?(" nil) nil)"#,
    r#"(("?(a" (invalid-read-syntax "?") (40)) nil)"#,
    "((91) nil)",
    "((40 3 41 6 (41 40 91)) nil)",
    "((t (41 40 91)) nil)",
    "((E (wrong-type-argument listp 5)) nil)",
];

#[test]
fn read_collects_unescaped_character_literals_for_a_warning() {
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
