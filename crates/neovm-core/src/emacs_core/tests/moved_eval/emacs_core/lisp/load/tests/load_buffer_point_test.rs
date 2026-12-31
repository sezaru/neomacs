//! What a load shows in its buffer and leaves alone.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(defvar load--seen nil)
(defmacro load--line (form)
  `(push (format "%S => %S" ',form (condition-case err ,form (error err))) lines))
(let ((file (make-temp-file "load-point" nil ".el"
                            "(defun load--here ()
  (let ((buffer (car eval-buffer-list)))
    (and buffer (with-current-buffer buffer (list (point) (point-max) (eq buffer (current-buffer)))))))
(push (load--here) load--seen)

(push (load--here) load--seen) ; é日本
(let ((text \"é\")) (push (load--here) load--seen) text)
(push (list (load--here) (eval-buffer (generate-new-buffer \"empty\") nil \"other-name.el\")) load--seen)
(with-temp-buffer
  (insert \"(setq load--value 5) load--value\")
  (push (list (eval-buffer) (eval-buffer nil nil \"another.el\") (eval-buffer nil nil nil)
              (eval-region (point-min) (point-max)))
        load--seen))
(push (load--here) load--seen)")))
  (load--line (load file nil t t))
  (load--line (nreverse load--seen))
  (setq load--seen nil)
  (with-temp-buffer
    (insert-file-contents file)
    (load--line (eval-buffer))
    (load--line (point))
    (load--line (nreverse load--seen)))
  (delete-file file))
(string-match "b\\(c\\)" "abcd")
(load--line (get-char-code-property ?a 'name))
(load--line (match-data))
(load--line (get-char-code-property ?a 'old-name))
(load--line (get-char-code-property ?½ 'numeric-value))
(load--line (get-char-code-property ?ß 'uppercase))
(load--line (match-data))
(load--line (char-to-name ?é))
(load--line (match-data))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    "(load file nil t t) => t",
    "(nreverse load--seen) => ((197 650 t) (229 650 t) (290 650 t) ((392 650 t) nil) (nil nil nil nil) (650 650 t))",
    "(eval-buffer) => nil",
    "(point) => 1",
    "(nreverse load--seen) => ((197 650 t) (229 650 t) (290 650 t) ((392 650 t) nil) (nil nil nil nil) (650 650 t))",
    r#"(get-char-code-property 97 'name) => "LATIN SMALL LETTER A""#,
    "(match-data) => (1 3 2 3)",
    "(get-char-code-property 97 'old-name) => nil",
    "(get-char-code-property 189 'numeric-value) => 0.5",
    "(get-char-code-property 223 'uppercase) => nil",
    "(match-data) => (1 3 2 3)",
    r#"(char-to-name 233) => "LATIN SMALL LETTER E WITH ACUTE""#,
    "(match-data) => (1 3 2 3)",
];

#[test]
fn loading_moves_point_and_keeps_the_match_data() {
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
