//! `find-operation-coding-system`: the rules are matched with case and leave the match data alone.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(defmacro try (name form) `(push (format "%s=%S" ,name (condition-case e ,form (error (list 'err e)))) lines))
(let ((file-coding-system-alist '(("\\.elc\\'" . utf-8-emacs) ("\\.tar\\'" no-conversion . no-conversion) ("" undecided)))
      (process-coding-system-alist '(("cat" . utf-8) ("SH" . latin-1)))
      (network-coding-system-alist '(("smtp" . utf-8) (25 . latin-1))))
  (dolist (fold '(t nil))
    (let ((case-fold-search fold))
      (dolist (file '("a.elc" "A.ELC" "b.tar" "b.TAR" "c"))
        (set-match-data '(2 6 3 5))
        (try (format "%s %s read" fold file) (find-operation-coding-system 'insert-file-contents file))
        (try (format "%s %s write" fold file) (find-operation-coding-system 'write-region 1 2 file)))
      (dolist (program '("cat" "CAT" "sh" "SH"))
        (try (format "%s %s" fold program) (find-operation-coding-system 'call-process program nil nil nil)))
      (dolist (service '("smtp" "SMTP" 25 26))
        (try (format "%s %s" fold service) (find-operation-coding-system 'open-network-stream "n" nil "host" service)))
      (try "match data" (match-data t)))))
(let ((file-coding-system-alist '(("\\(" . utf-8))))
  (try "bad regexp" (find-operation-coding-system 'insert-file-contents "a")))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    "t a.elc read=(utf-8-emacs . utf-8-emacs)",
    "t a.elc write=(utf-8-emacs . utf-8-emacs)",
    "t A.ELC read=(undecided)",
    "t A.ELC write=(undecided)",
    "t b.tar read=(no-conversion . no-conversion)",
    "t b.tar write=(no-conversion . no-conversion)",
    "t b.TAR read=(undecided)",
    "t b.TAR write=(undecided)",
    "t c read=(undecided)",
    "t c write=(undecided)",
    "t cat=(utf-8 . utf-8)",
    "t CAT=nil",
    "t sh=nil",
    "t SH=(latin-1 . latin-1)",
    "t smtp=(utf-8 . utf-8)",
    "t SMTP=nil",
    "t 25=(latin-1 . latin-1)",
    "t 26=nil",
    "match data=(2 6 3 5)",
    "nil a.elc read=(utf-8-emacs . utf-8-emacs)",
    "nil a.elc write=(utf-8-emacs . utf-8-emacs)",
    "nil A.ELC read=(undecided)",
    "nil A.ELC write=(undecided)",
    "nil b.tar read=(no-conversion . no-conversion)",
    "nil b.tar write=(no-conversion . no-conversion)",
    "nil b.TAR read=(undecided)",
    "nil b.TAR write=(undecided)",
    "nil c read=(undecided)",
    "nil c write=(undecided)",
    "nil cat=(utf-8 . utf-8)",
    "nil CAT=nil",
    "nil sh=nil",
    "nil SH=(latin-1 . latin-1)",
    "nil smtp=(utf-8 . utf-8)",
    "nil SMTP=nil",
    "nil 25=(latin-1 . latin-1)",
    "nil 26=nil",
    "match data=(2 6 3 5)",
    r#"bad regexp=(err (invalid-regexp "Unmatched ( or \\("))"#,
];

#[test]
fn operation_coding_rules_ignore_case_fold_search() {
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
