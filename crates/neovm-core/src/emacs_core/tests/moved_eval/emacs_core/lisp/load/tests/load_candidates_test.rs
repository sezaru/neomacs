//! Which files a `load` or `require` passes over, and what it says when none is left.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(let* ((d (file-name-as-directory (make-temp-file "loadnext" t)))
       (a (expand-file-name "a/" d)) (b (expand-file-name "b/" d))
       (load-path (list a b)) (got nil)
       (say (lambda (label value)
              (push (format "%s: %s" label
                            (string-replace d "D/" (format "%S" value)))
                    lines)))
       (run (lambda (label file &rest more)
              (setq got nil)
              (let ((value (condition-case e (apply #'load file more)
                             (error e))))
                (funcall say label (cons value got)))))
       (write (lambda (name text &optional mode)
                (let ((coding-system-for-write 'no-conversion))
                  (write-region text nil name nil 'quiet))
                (when mode (set-file-modes name mode)))))
  (defvar loadnext-log nil)
  (unwind-protect
      (progn
        (make-directory a) (make-directory b)
        (make-directory (expand-file-name "dir.el" a))
        (funcall write (expand-file-name "x.elc" a) "" 0)
        (funcall write (expand-file-name "x.el" a)
                 ";;; -*- lexical-binding: t -*-\n(push 'a-x-el loadnext-log)")
        (funcall write (expand-file-name "y.el" a) "" 0)
        (funcall write (expand-file-name "y.el" b)
                 ";;; -*- lexical-binding: t -*-\n(push 'b-y-el loadnext-log)")
        (funcall write (expand-file-name "z.el" a) "" 0)
        (funcall write (expand-file-name "w.el.zz" a) "packed")
        (dolist (file '("x" "y"))
          (setq loadnext-log nil)
          (load file nil t)
          (funcall say file loadnext-log))
        (funcall run "unreadable" "z" nil t)
        (funcall run "unreadable, no error" "z" t t)
        (funcall run "unreadable, whole name" (expand-file-name "z.el" a) nil t t)
        (funcall run "directory" "dir" nil t)
        (funcall run "directory, whole name" a nil t)
        (funcall run "nothing" "nothing" nil t)
        (funcall run "device" "/dev/null" nil t)
        (funcall say "require" (condition-case e (require 'z) (error e)))
        (let* ((load-file-rep-suffixes '("" ".zz"))
               (file-name-handler-alist
                (cons (cons "\\.zz\\'"
                            (lambda (operation &rest arguments)
                              (if (eq operation 'load)
                                  (progn (push arguments got) 'loaded)
                                (let ((inhibit-file-name-handlers nil)
                                      (file-name-handler-alist nil))
                                  (apply operation arguments)))))
                      file-name-handler-alist)))
          (funcall run "handler of the found file" "w" t nil)
          (funcall run "handler of the name" (expand-file-name "w.el.zz" a)
                   nil 'nomessage 'nosuffix 'must)
          (setq got nil)
          (ignore-errors (require 'w))
          (funcall say "require by a handler" got))
        (let ((text-quoting-style 'curve))
          (funcall say "nothing provided"
                   (condition-case e (require 'y) (error e)))))
    (delete-directory d t)))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    "x: (a-x-el)",
    "y: (b-y-el)",
    r#"unreadable: ((permission-denied "Cannot open load file" "Permission denied" "z"))"#,
    "unreadable, no error: (nil)",
    r#"unreadable, whole name: ((permission-denied "Cannot open load file" "Permission denied" "D/a/z.el"))"#,
    r#"directory: ((file-error "Cannot open load file" "Is a directory" "dir"))"#,
    r#"directory, whole name: ((file-error "Cannot open load file" "Is a directory" "D/a/"))"#,
    r#"nothing: ((file-missing "Cannot open load file" "No such file or directory" "nothing"))"#,
    "device: (t)",
    r#"require: (permission-denied "Cannot open load file" "Permission denied" "z")"#,
    r#"handler of the found file: (loaded ("D/a/w.el.zz" t nil t))"#,
    r#"handler of the name: (loaded ("D/a/w.el.zz" nil nomessage nosuffix must))"#,
    r#"require by a handler: (("D/a/w.el.zz" nil t t))"#,
    r#"nothing provided: (error "Loading file D/b/y.el failed to provide feature ‘y’")"#,
];

#[test]
fn load_goes_on_to_the_next_candidate() {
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
