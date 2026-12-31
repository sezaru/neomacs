//! The quotes in the documentation of primitive variables.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(dolist (part '((load-path ".*default-directory.*") (command-error-function ".*'face.*") (text-quoting-style ".*curved single quotes .*like.*")
                (text-quoting-style ".*straight apostrophes.*") (fill-column "Interactively.*") (kill-emacs-on-sigint ".*signal instead.*")
                (mode-name ".*major mode.*")))
  (dolist (style '(curve grave straight))
    (dolist (raw '(nil t))
      (let* ((text-quoting-style style)
             (doc (substring-no-properties (documentation-property (car part) 'variable-documentation raw))))
        (push (format "%s %s %s: %s" (car part) style raw
                      (and (string-match (cadr part) doc) (match-string 0 doc)))
              lines)))))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    "load-path curve nil: ‘default-directory’).",
    "load-path curve t: `default-directory').",
    "load-path grave nil: `default-directory').",
    "load-path grave t: `default-directory').",
    "load-path straight nil: 'default-directory').",
    "load-path straight t: `default-directory').",
    "command-error-function curve nil:                                       'face 'error))))",
    r#"command-error-function curve t:                                       \='face \='error))))"#,
    "command-error-function grave nil:                                       'face 'error))))",
    r#"command-error-function grave t:                                       \='face \='error))))"#,
    "command-error-function straight nil:                                       'face 'error))))",
    r#"command-error-function straight t:                                       \='face \='error))))"#,
    "text-quoting-style curve nil:   ‘curve’:    quote with curved single quotes ‘like this’.",
    "text-quoting-style curve t:   `curve':    quote with curved single quotes ‘like this’.",
    "text-quoting-style grave nil:   `curve':    quote with curved single quotes ‘like this’.",
    "text-quoting-style grave t:   `curve':    quote with curved single quotes ‘like this’.",
    "text-quoting-style straight nil:   'curve':    quote with curved single quotes ‘like this’.",
    "text-quoting-style straight t:   `curve':    quote with curved single quotes ‘like this’.",
    "text-quoting-style curve nil:   ‘straight’: quote with straight apostrophes 'like this'.",
    r#"text-quoting-style curve t:   `straight': quote with straight apostrophes \='like this\='."#,
    "text-quoting-style grave nil:   `straight': quote with straight apostrophes 'like this'.",
    r#"text-quoting-style grave t:   `straight': quote with straight apostrophes \='like this\='."#,
    "text-quoting-style straight nil:   'straight': quote with straight apostrophes 'like this'.",
    r#"text-quoting-style straight t:   `straight': quote with straight apostrophes \='like this\='."#,
    "fill-column curve nil: Interactively, you can set the buffer local value using C-x f.",
    r#"fill-column curve t: Interactively, you can set the buffer local value using \[set-fill-column]."#,
    "fill-column grave nil: Interactively, you can set the buffer local value using C-x f.",
    r#"fill-column grave t: Interactively, you can set the buffer local value using \[set-fill-column]."#,
    "fill-column straight nil: Interactively, you can set the buffer local value using C-x f.",
    r#"fill-column straight t: Interactively, you can set the buffer local value using \[set-fill-column]."#,
    "kill-emacs-on-sigint curve nil: If nil, a SIGINT event causes a ‘quit‘ signal instead.",
    "kill-emacs-on-sigint curve t: If nil, a SIGINT event causes a `quit` signal instead.",
    "kill-emacs-on-sigint grave nil: If nil, a SIGINT event causes a `quit` signal instead.",
    "kill-emacs-on-sigint grave t: If nil, a SIGINT event causes a `quit` signal instead.",
    "kill-emacs-on-sigint straight nil: If nil, a SIGINT event causes a 'quit' signal instead.",
    "kill-emacs-on-sigint straight t: If nil, a SIGINT event causes a `quit` signal instead.",
    "mode-name curve nil: Pretty name of current buffer’s major mode.",
    "mode-name curve t: Pretty name of current buffer's major mode.",
    "mode-name grave nil: Pretty name of current buffer's major mode.",
    "mode-name grave t: Pretty name of current buffer's major mode.",
    "mode-name straight nil: Pretty name of current buffer's major mode.",
    "mode-name straight t: Pretty name of current buffer's major mode.",
];

#[test]
fn quotes_of_variable_documentation_follow_the_style() {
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
