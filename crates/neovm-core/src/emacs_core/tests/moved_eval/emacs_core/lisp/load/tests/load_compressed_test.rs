//! Compressed files that `load` and `require` find.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(let* ((d (file-name-as-directory (make-temp-file "packed" t)))
       (load-path (cons d load-path)) (before load-history)
       (say (lambda (label value)
              (push (format "%s: %s" label
                            (string-replace d "D/" (format "%S" value)))
                    lines)))
       (write (lambda (name text)
                (let ((coding-system-for-write 'no-conversion)
                      (file-name-handler-alist nil))
                  (write-region (base64-decode-string text) nil
                                (expand-file-name name d) nil 'quiet)))))
  (defvar packed-log nil)
  (unwind-protect
      (progn
        (funcall write "packed.el.gz" "H4sIAAAAAAACA12MQQ7CMAwE73mF1ZONZB5ArnwkJKZYmLjQpOL5EAkuva1mtBNjBD4wmLw1J+OL1qJ1PkEbOGCRa6+wpHyXwmMiwXT2fJzAPH2RmnBND6GAS19vgKZr27l9nf5B83n8Xr5pEcBn9yY/RxQ+Cjjig5wAAAA=")
        (funcall write "packedc.elc.gz" "H4sIAAAAAAACAy3LPQ6AIAxAYWYOYTrCwAkYjZuXQFuxsVL8jcfXwfV9ebHr28YYY2OM0OpaWQitq9cxgxM+ThBNGKYvh5JWAqGHxyRh4IJcsoeaxoUwiGb/fbvejARuu/Sk37y3L7CkBE9nAAAA")
        (dolist (file (list "packed" "packed.el" (expand-file-name "packed" d) "packedc"))
          (setq packed-log nil load-history before)
          (funcall say (string-replace d "" file) (list (condition-case e (load file nil t) (error e))
                                  packed-log (caar load-history))))
        (setq features (delq 'packed features) load-history before)
        (funcall say "require" (condition-case e (require 'packed) (error e)))
        (funcall say "symbol-file" (symbol-file 'packed-fun 'defun))
        (auto-compression-mode -1)
        (funcall say "no compression"
                 (condition-case e (load "packedc" nil t) (error e))))
    (auto-compression-mode 1)
    (delete-directory d t)))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    r#"packed: (t (("D/packed.el.gz" t)) "D/packed.el.gz")"#,
    r#"packed.el: (t (("D/packed.el.gz" t)) "D/packed.el.gz")"#,
    r#"packed: (t (("D/packed.el.gz" t)) "D/packed.el.gz")"#,
    r#"packedc: (t (("D/packedc.elc.gz" nil)) "D/packedc.elc.gz")"#,
    "require: packed",
    r#"symbol-file: "D/packed.el.gz""#,
    r#"no compression: (file-missing "Cannot open load file" "No such file or directory" "packedc")"#,
];

#[test]
fn load_reads_compressed_files_under_their_own_name() {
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
