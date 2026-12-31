//! File names with a null character.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(let ((default-directory "/"))
  (dolist (function '(file-selinux-context file-system-info delete-file-internal delete-directory-internal
                      make-directory-internal file-extended-attributes file-exists-p file-newer-than-file-p))
    (dolist (name '("a\0b" "/x/a\0b" "~/a\0b"))
      (push (string-replace "\0" "NUL"
                            (format "%S %S => %S" function name
                                    (condition-case err
                                        (if (eq function 'file-newer-than-file-p)
                                            (list (condition-case err (funcall function "/dev/null" name) (error err))
                                                  (condition-case err (funcall function "/zz-none" name) (error err))
                                                  (condition-case err (funcall function name "/dev/null") (error err)))
                                          (funcall function name))
                                      (error err))))
            lines))))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    r#"file-selinux-context "aNULb" => (wrong-type-argument filenamep "aNULb")"#,
    r#"file-selinux-context "/x/aNULb" => (wrong-type-argument filenamep "/x/aNULb")"#,
    r#"file-selinux-context "~/aNULb" => (wrong-type-argument filenamep "~/aNULb")"#,
    r#"file-system-info "aNULb" => (wrong-type-argument filenamep "aNULb")"#,
    r#"file-system-info "/x/aNULb" => (wrong-type-argument filenamep "/x/aNULb")"#,
    r#"file-system-info "~/aNULb" => (wrong-type-argument filenamep "~/aNULb")"#,
    r#"delete-file-internal "aNULb" => (wrong-type-argument filenamep "aNULb")"#,
    r#"delete-file-internal "/x/aNULb" => (wrong-type-argument filenamep "/x/aNULb")"#,
    r#"delete-file-internal "~/aNULb" => (wrong-type-argument filenamep "~/aNULb")"#,
    r#"delete-directory-internal "aNULb" => (wrong-type-argument filenamep "aNULb")"#,
    r#"delete-directory-internal "/x/aNULb" => (wrong-type-argument filenamep "/x/aNULb")"#,
    r#"delete-directory-internal "~/aNULb" => (wrong-type-argument filenamep "~/aNULb")"#,
    r#"make-directory-internal "aNULb" => (wrong-type-argument filenamep "aNULb")"#,
    r#"make-directory-internal "/x/aNULb" => (wrong-type-argument filenamep "/x/aNULb")"#,
    r#"make-directory-internal "~/aNULb" => (wrong-type-argument filenamep "~/aNULb")"#,
    r#"file-extended-attributes "aNULb" => (wrong-type-argument filenamep "aNULb")"#,
    r#"file-extended-attributes "/x/aNULb" => (wrong-type-argument filenamep "/x/aNULb")"#,
    r#"file-extended-attributes "~/aNULb" => (wrong-type-argument filenamep "~/aNULb")"#,
    r#"file-exists-p "aNULb" => (wrong-type-argument filenamep "aNULb")"#,
    r#"file-exists-p "/x/aNULb" => (wrong-type-argument filenamep "/x/aNULb")"#,
    r#"file-exists-p "~/aNULb" => (wrong-type-argument filenamep "~/aNULb")"#,
    r#"file-newer-than-file-p "aNULb" => ((wrong-type-argument filenamep "aNULb") (wrong-type-argument filenamep "aNULb") (wrong-type-argument filenamep "aNULb"))"#,
    r#"file-newer-than-file-p "/x/aNULb" => ((wrong-type-argument filenamep "/x/aNULb") (wrong-type-argument filenamep "/x/aNULb") (wrong-type-argument filenamep "/x/aNULb"))"#,
    r#"file-newer-than-file-p "~/aNULb" => ((wrong-type-argument filenamep "~/aNULb") (wrong-type-argument filenamep "~/aNULb") (wrong-type-argument filenamep "~/aNULb"))"#,
];

#[test]
fn errors_give_the_name_with_a_null_character_as_given() {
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
