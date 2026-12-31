//! The file name and the directories that `load' and `require' search.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(defvar filt--dir (make-temp-file "filt" t))
(defvar filt--calls nil)
(defvar filt--loaded nil)
(defmacro filt--lines (&rest forms)
  `(progn ,@(mapcar (lambda (form)
                      `(push (progn (setq filt--calls nil filt--loaded nil features (delq 'filt-lib features))
                                    (string-replace "\0" "NUL"
                                     (string-replace filt--dir "DIR"
                                             (format "%S => %S" ',form
                                                     (condition-case err (list ,form filt--loaded filt--calls) (error err))))))
                             lines))
                    forms)))
(let* ((d filt--dir)
       (load-path (list (expand-file-name "one" d) (expand-file-name "two" d)))
       (load-suffixes '(".el")) (load-file-rep-suffixes '(""))
       (process-environment (cons "FILT_PART=filt" process-environment))
       (rest (lambda (path file suffixes) (push (list path file suffixes) filt--calls) (cdr path)))
       (none (lambda (_path _file _suffixes) nil)))
  (dolist (name '("one" "two"))
    (make-directory (expand-file-name name d))
    (write-region (format ";;; -*- lexical-binding: t -*-\n(setq filt--loaded %S)\n(provide 'filt-lib)\n" name)
                  nil (expand-file-name (concat name "/filt-lib.el") d) nil 'silent))
  (filt--lines
   (load "filt-lib" nil t)
   (let ((load-path-filter-function rest)) (load "filt-lib" nil t))
   (let ((load-path-filter-function rest)) (load "filt-lib" nil t nil t))
   (let ((load-path-filter-function rest)) (load "filt-lib.el" nil t t))
   (let ((load-path-filter-function rest)) (require 'filt-lib))
   (let ((load-path-filter-function rest)) (require 'filt-lib "filt-lib"))
   (let ((load-path-filter-function rest)) (load "" t t))
   (let ((load-path-filter-function none)) (load "filt-lib" nil t))
   (let ((load-path-filter-function none)) (load "filt-lib" t t))
   (let ((load-path-filter-function none)) (load (expand-file-name "one/filt-lib" d) t t))
   (let ((load-path-filter-function none)) (require 'filt-lib nil t))
   (let ((load-path-filter-function none)) (locate-library "filt-lib"))
   (let ((load-path-filter-function (lambda (_p _f _s) 5))) (load "filt-lib" t t))
   (let ((load-path-filter-function (lambda (_p _f _s) (error "Oops")))) (load "filt-lib" t t))
   (let ((load-path-filter-function 5)) (load "filt-lib" t t))
   (let ((load-path-filter-function 'filt--none)) (load "filt-lib" t t))
   (let ((load-path-filter-function #'load-path-filter-cache-directory-files)) (load "filt-lib" nil t))
   (let ((load-path-filter-function #'load-path-filter-cache-directory-files)) (load "filt-zzz" t t))
   (load "${FILT_PART}-lib" nil t)
   (load "$FILT_PART-lib" nil t)
   (require 'filt-lib "${FILT_PART}-lib")
   (load "$FILT_PART/zzz")
   (load "$FILT_NONE/zzz")
   (load "a$$b")
   (load "/a//zzz")
   (load "")
   (load "" t)
   (require 'filt-lib "")
   (require 'filt-lib "" t)
   (load "a\0b")
   (load "a\0b" t)
   (load "a\0b" t t t)
   (load "$FILT_PART/a\0b")
   (require 'filt-lib "a\0b" t)))
(delete-directory filt--dir t)
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    r#"(load "filt-lib" nil t) => (t "one" nil)"#,
    r#"(let ((load-path-filter-function rest)) (load "filt-lib" nil t)) => (t "two" ((("DIR/one" "DIR/two") "filt-lib" (".el" ""))))"#,
    r#"(let ((load-path-filter-function rest)) (load "filt-lib" nil t nil t)) => (t "two" ((("DIR/one" "DIR/two") "filt-lib" (".el"))))"#,
    r#"(let ((load-path-filter-function rest)) (load "filt-lib.el" nil t t)) => (t "two" ((("DIR/one" "DIR/two") "filt-lib.el" nil)))"#,
    r#"(let ((load-path-filter-function rest)) (require 'filt-lib)) => (filt-lib "two" ((("DIR/one" "DIR/two") "filt-lib" (".el"))))"#,
    r#"(let ((load-path-filter-function rest)) (require 'filt-lib "filt-lib")) => (filt-lib "two" ((("DIR/one" "DIR/two") "filt-lib" (".el" ""))))"#,
    r#"(let ((load-path-filter-function rest)) (load "" t t)) => (nil nil nil)"#,
    r#"(let ((load-path-filter-function none)) (load "filt-lib" nil t)) => (file-missing "Cannot open load file" "No such file or directory" "filt-lib")"#,
    r#"(let ((load-path-filter-function none)) (load "filt-lib" t t)) => (nil nil nil)"#,
    r#"(let ((load-path-filter-function none)) (load (expand-file-name "one/filt-lib" d) t t)) => (t "one" nil)"#,
    "(let ((load-path-filter-function none)) (require 'filt-lib nil t)) => (nil nil nil)",
    r#"(let ((load-path-filter-function none)) (locate-library "filt-lib")) => ("DIR/one/filt-lib.el" nil nil)"#,
    r#"(let ((load-path-filter-function (lambda (_p _f _s) 5))) (load "filt-lib" t t)) => (nil nil nil)"#,
    r#"(let ((load-path-filter-function (lambda (_p _f _s) (error "Oops")))) (load "filt-lib" t t)) => (error "Oops")"#,
    r#"(let ((load-path-filter-function 5)) (load "filt-lib" t t)) => (t "one" nil)"#,
    r#"(let ((load-path-filter-function 'filt--none)) (load "filt-lib" t t)) => (t "one" nil)"#,
    r#"(let ((load-path-filter-function #'load-path-filter-cache-directory-files)) (load "filt-lib" nil t)) => (t "one" nil)"#,
    r#"(let ((load-path-filter-function #'load-path-filter-cache-directory-files)) (load "filt-zzz" t t)) => (nil nil nil)"#,
    r#"(load "${FILT_PART}-lib" nil t) => (t "one" nil)"#,
    r#"(load "$FILT_PART-lib" nil t) => (t "one" nil)"#,
    r#"(require 'filt-lib "${FILT_PART}-lib") => (filt-lib "one" nil)"#,
    r#"(load "$FILT_PART/zzz") => (file-missing "Cannot open load file" "No such file or directory" "filt/zzz")"#,
    r#"(load "$FILT_NONE/zzz") => (file-missing "Cannot open load file" "No such file or directory" "$FILT_NONE/zzz")"#,
    r#"(load "a$$b") => (file-missing "Cannot open load file" "No such file or directory" "a$b")"#,
    r#"(load "/a//zzz") => (file-missing "Cannot open load file" "No such file or directory" "/zzz")"#,
    r#"(load "") => (file-missing "Cannot open load file" "No such file or directory" "")"#,
    r#"(load "" t) => (nil nil nil)"#,
    r#"(require 'filt-lib "") => (file-missing "Cannot open load file" "No such file or directory" "")"#,
    r#"(require 'filt-lib "" t) => (nil nil nil)"#,
    r#"(load "aNULb") => (wrong-type-argument filenamep "aNULb")"#,
    r#"(load "aNULb" t) => (wrong-type-argument filenamep "aNULb")"#,
    r#"(load "aNULb" t t t) => (wrong-type-argument filenamep "aNULb")"#,
    r#"(load "$FILT_PART/aNULb") => (wrong-type-argument filenamep "filt/aNULb")"#,
    r#"(require 'filt-lib "aNULb" t) => (wrong-type-argument filenamep "aNULb")"#,
];

#[test]
fn load_searches_the_filtered_path_for_the_substituted_name() {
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
