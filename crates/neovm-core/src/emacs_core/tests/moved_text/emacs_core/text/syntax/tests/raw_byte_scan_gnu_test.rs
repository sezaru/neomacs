//! Syntax scans over characters outside Unicode and with the rarer options,
//! run in process against the answers GNU 31.1 gave.

use crate::test_utils::{oracle_expect_transcript, runtime_startup_eval_one};

#[test]
fn raw_bytes_in_comments_strings_and_words() {
    crate::test_utils::init_test_tracing();
    let form = r##"
(let ((raw (string-to-multibyte "\200")) (table (copy-syntax-table (standard-syntax-table))) out)
  (dolist (entry '((?\; "<") (?\n ">") (?/ ". 124b") (?* ". 23") (?' "\"")))
    (modify-syntax-entry (car entry) (cadr entry) table))
  (dolist (case '(("; aRb\nx" (forward-comment 1))
                  ("/* aRb */x" (forward-comment 1))
                  ("/* aRb */x" (progn (goto-char 10) (forward-comment -1)))
                  ("x; aR'b\nx" (progn (goto-char 9) (forward-comment -1)))
                  ("(a /* ) R */ b) c" (scan-sexps 1 1))
                  ("(a /* ) R */ b) c" (scan-sexps 16 -1))
                  ("aRb c" (skip-syntax-forward "w"))
                  ("(a Rb'R' c" (parse-partial-sexp 1 11))
                  ("aRb" (progn (put-text-property 2 3 'syntax-table '(1))
                                (setq-local parse-sexp-lookup-properties t)
                                (scan-sexps 1 1)))
                  ("Ra bR c" (progn (modify-syntax-entry #x3fff80 "\"")
                                    (list (scan-sexps 1 1) (nth 3 (parse-partial-sexp 1 4))
                                          (parse-partial-sexp 4 7 nil nil
                                                              (parse-partial-sexp 1 4)))))))
    (with-temp-buffer
      (insert (replace-regexp-in-string "R" raw (car case) t t))
      (set-syntax-table (copy-syntax-table table))
      (setq-local parse-sexp-ignore-comments t)
      (goto-char (point-min))
      (push (list (eval (cadr case) t) (point)) out)))
  (nreverse out))
"##;
    assert_eq!(
        runtime_startup_eval_one(form),
        oracle_expect_transcript(
            r#""OK ((t 7) (t 10) (t 1) (t 2) (16 1) (1 1) (3 4) ((1 1 10 nil nil nil 0 nil nil (1) nil) 11) (2 1) ((6 4194176 (0 nil nil nil nil nil 0 nil nil nil nil)) 7))""#
        )
    );
}

#[test]
fn high_bytes_of_a_unibyte_buffer_are_raw_bytes() {
    crate::test_utils::init_test_tracing();
    let form = r##"
(with-temp-buffer
  (set-buffer-multibyte nil)
  (insert "(\351t\351 \351) x")
  (list (scan-sexps 1 1) (scan-sexps 2 1) (char-syntax ?\351) (char-syntax #x65e5)
        (progn (goto-char 2) (skip-syntax-forward "w")) (nth 2 (parse-partial-sexp 1 6))))
"##;
    assert_eq!(
        runtime_startup_eval_one(form),
        oracle_expect_transcript(r#""OK (8 5 119 119 3 2)""#)
    );
}

#[test]
fn a_scan_error_names_the_position_asked_for() {
    crate::test_utils::init_test_tracing();
    let form = r##"
(with-temp-buffer
  (insert "a) b")
  (mapcar (lambda (args) (condition-case err (apply #'scan-lists args) (scan-error (cdr err))))
          '((0 -1 1) (99 1 1) (-5 1 1) (2 1 1))))
"##;
    assert_eq!(
        runtime_startup_eval_one(form),
        oracle_expect_transcript(
            r#""OK ((\"Unbalanced parentheses\" 0 1) (\"Unbalanced parentheses\" 99 5) 3 3)""#
        )
    );
}

#[test]
fn skip_syntax_takes_high_bytes_of_a_unibyte_buffer_as_latin_1() {
    crate::test_utils::init_test_tracing();
    let form = r##"
(with-temp-buffer
  (set-buffer-multibyte nil)
  (insert "a\351\260\253\240\200b")
  (list (mapcar (lambda (from) (goto-char from)
                  (list (skip-syntax-forward "w") (skip-syntax-forward "_")
                        (skip-syntax-forward ".") (skip-syntax-forward " ")
                        (skip-syntax-forward "^ ")))
                '(1 2 3))
        (mapcar (lambda (from) (goto-char from)
                  (list (skip-syntax-backward "w") (skip-syntax-backward " ")
                        (skip-syntax-backward ".") (skip-syntax-backward "_")
                        (skip-syntax-backward "^_")))
                '(8 6 5))
        (progn (set-buffer-multibyte t) (goto-char 1) (skip-syntax-forward "w"))))
"##;
    assert_eq!(
        runtime_startup_eval_one(form),
        oracle_expect_transcript(
            r#""OK (((2 1 1 1 2) (1 1 1 1 2) (0 1 1 1 2)) ((-2 -1 -1 -1 -2) (0 -1 -1 -1 -2) (0 0 -1 -1 -2)) 5)""#
        )
    );
}

#[test]
fn escapes_can_be_part_of_words() {
    crate::test_utils::init_test_tracing();
    let form = r##"
(let ((words-include-escapes t))
  (with-temp-buffer
    (insert "ab\\\"cd \\e")
    (list (progn (goto-char 1) (forward-word 1) (point))
          (progn (forward-word 1) (point))
          (progn (goto-char (point-max)) (forward-word -1) (point))
          (progn (forward-word -1) (point))
          (let ((words-include-escapes nil)) (goto-char 1) (forward-word 1) (point)))))
"##;
    assert_eq!(
        runtime_startup_eval_one(form),
        oracle_expect_transcript(r#""OK (4 7 8 5 3)""#)
    );
}

#[test]
fn an_empty_parse_keeps_only_what_is_open() {
    crate::test_utils::init_test_tracing();
    let form = r##"
(with-temp-buffer
  (insert "ab\ncd")
  (narrow-to-region 2 5)
  (mapcar (lambda (args) (apply #'parse-partial-sexp args))
          '((2 2 nil nil (0 nil nil nil 4 nil 0 nil 1 nil 4587531))
            (3 3 nil nil (0 nil nil nil 4 nil 0 nil 1 nil 4587531))
            (3 3 nil nil (0 nil nil nil nil nil 0 nil 1 nil 65536))
            (3 4 nil nil (0 nil nil nil nil nil 0 nil 1 nil nil))
            (3 3 nil nil (0 nil nil ?a nil nil 0 nil 1 nil nil)))))
"##;
    assert_eq!(
        runtime_startup_eval_one(form),
        oracle_expect_transcript(
            r#""OK ((0 nil nil nil 4 nil 0 nil 1 nil nil) (0 nil nil nil 4 nil 0 nil 1 nil 4587531) (0 nil nil nil nil nil 0 nil nil nil 65536) (0 nil nil nil nil nil 0 nil nil nil nil) (0 nil nil 97 nil nil 0 nil 1 nil nil))""#
        )
    );
}
