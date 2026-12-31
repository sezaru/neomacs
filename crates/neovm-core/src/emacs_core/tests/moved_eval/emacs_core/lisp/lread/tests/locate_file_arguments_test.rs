//! What `locate-file-internal' does with odd names, paths, suffixes and predicates.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(defvar locate--dir (make-temp-file "locate-file" t))
(defmacro locate--lines (&rest forms)
  `(progn ,@(mapcar (lambda (form)
                      `(push (string-replace locate--dir "DIR"
                                             (format "%S => %S" ',form
                                                     (condition-case err ,form (error err))))
                             lines))
                    forms)))
(let* ((d locate--dir) (file (expand-file-name "file" d)) (path (list d)) (default-directory d))
  (make-directory (expand-file-name "sub" d))
  (write-region "" nil file nil 'silent)
  (locate--lines
   (executable-find 'upcase) (executable-find 5) (executable-find nil)
   (locate-file 'x path) (locate-file-internal 'x path) (locate-file-internal nil path)
   (locate-file-internal "sub" path) (locate-file-internal "sub" path nil 'zz-void)
   (locate-file-internal "sub" path nil (lambda (_) 'dir-ok))
   (locate-file-internal "sub" path nil (lambda (_) t))
   (locate-file-internal "file" (list d 5)) (locate-file-internal "file" (list 5 d))
   (locate-file-internal (substring file 1) '(5)) (locate-file-internal (substring file 1) '(foo))
   (locate-file-internal "file" 5) (locate-file-internal file 5) (locate-file-internal file nil)
   (locate-file-internal "file" (cons d 5)) (locate-file-internal "zzz" (cons d 5))
   (locate-file-internal "file" path 5) (locate-file-internal "file" path "x")
   (locate-file-internal "file" path '("" . 5)) (locate-file-internal "file" path '("" 5))
   (locate-file-internal "file" path '(nil)) (locate-file-internal "fil" path '("x" "e"))
   (locate-file-internal "fil" path '("x" "e" . z)) (locate-file-internal "file" path nil 4)
   (locate-file-internal "file" path nil 1) (locate-file-internal "file" path nil 0)
   (locate-file-internal "file" path nil -1) (locate-file-internal "file" path nil 1.5)
   (locate-file-internal "file" path nil 'ignore) (locate-file-internal "file" path nil t)
   (locate-file-internal "" path) (locate-file-internal "file" nil) (locate-file-internal "file" '(nil))
   (locate-file-internal "file" '("")) (locate-file-internal "file" (vector d))
   (locate-file-internal "file" (let ((l (list "/zzz"))) (setcdr l l) l))
   (locate-file-internal "file" (let ((l (list "/zzz" d))) (setcdr (cdr l) l) l)))
  (delete-directory d t))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    "(executable-find 'upcase) => (wrong-type-argument stringp upcase)",
    "(executable-find 5) => (wrong-type-argument stringp 5)",
    "(executable-find nil) => (wrong-type-argument stringp nil)",
    "(locate-file 'x path) => (wrong-type-argument stringp x)",
    "(locate-file-internal 'x path) => (wrong-type-argument stringp x)",
    "(locate-file-internal nil path) => (wrong-type-argument stringp nil)",
    r#"(locate-file-internal "sub" path) => nil"#,
    r#"(locate-file-internal "sub" path nil 'zz-void) => (void-function zz-void)"#,
    r#"(locate-file-internal "sub" path nil (lambda (_) 'dir-ok)) => "DIR/sub""#,
    r#"(locate-file-internal "sub" path nil (lambda (_) t)) => nil"#,
    r#"(locate-file-internal "file" (list d 5)) => "DIR/file""#,
    r#"(locate-file-internal "file" (list 5 d)) => "DIR/file""#,
    r#"(locate-file-internal (substring file 1) '(5)) => "DIR/file""#,
    r#"(locate-file-internal (substring file 1) '(foo)) => "DIR/file""#,
    r#"(locate-file-internal "file" 5) => nil"#,
    "(locate-file-internal file 5) => nil",
    r#"(locate-file-internal file nil) => "DIR/file""#,
    r#"(locate-file-internal "file" (cons d 5)) => "DIR/file""#,
    r#"(locate-file-internal "zzz" (cons d 5)) => nil"#,
    r#"(locate-file-internal "file" path 5) => nil"#,
    r#"(locate-file-internal "file" path "x") => nil"#,
    r#"(locate-file-internal "file" path '("" . 5)) => "DIR/file""#,
    r#"(locate-file-internal "file" path '("" 5)) => (wrong-type-argument stringp 5)"#,
    r#"(locate-file-internal "file" path '(nil)) => (wrong-type-argument stringp nil)"#,
    r#"(locate-file-internal "fil" path '("x" "e")) => "DIR/file""#,
    r#"(locate-file-internal "fil" path '("x" "e" . z)) => "DIR/file""#,
    r#"(locate-file-internal "file" path nil 4) => "DIR/file""#,
    r#"(locate-file-internal "file" path nil 1) => nil"#,
    r#"(locate-file-internal "file" path nil 0) => "DIR/file""#,
    r#"(locate-file-internal "file" path nil -1) => (invalid-function -1)"#,
    r#"(locate-file-internal "file" path nil 1.5) => (invalid-function 1.5)"#,
    r#"(locate-file-internal "file" path nil 'ignore) => nil"#,
    r#"(locate-file-internal "file" path nil t) => "DIR/file""#,
    r#"(locate-file-internal "" path) => nil"#,
    r#"(locate-file-internal "file" nil) => "DIR/file""#,
    r#"(locate-file-internal "file" '(nil)) => "DIR/file""#,
    r#"(locate-file-internal "file" '("")) => "DIR/file""#,
    r#"(locate-file-internal "file" (vector d)) => nil"#,
    r#"(locate-file-internal "file" (let ((l (list "/zzz"))) (setcdr l l) l)) => nil"#,
    r#"(locate-file-internal "file" (let ((l (list "/zzz" d))) (setcdr (cdr l) l) l)) => "DIR/file""#,
];

#[test]
fn locate_file_internal_arguments_like_emacs() {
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
