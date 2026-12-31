//! Times whose year is no C integer.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(dolist (time (list (ash 1 56) (ash 1 62) (ash 1 63) (ash 1 70) (- (ash 1 56))
                    (- (ash 1 70)) 1e300 -1e300 1.0e+INF 0.0e+NaN))
  (push (format "%S %S" time
                (mapcar (lambda (function)
                          (condition-case e (funcall function time) (error (cadr e))))
                        (list #'current-time-zone
                              (lambda (time) (current-time-zone time t))
                              (lambda (time) (current-time-zone time "EST5"))
                              #'decode-time
                              (lambda (time) (decode-time time t))
                              (lambda (time) (format-time-string "%Y" time))
                              (lambda (time) (format-time-string "%Y" time t))
                              #'current-time-string)))
        lines))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    r#"72057594037927936 ("Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable")"#,
    r#"4611686018427387904 ("Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable")"#,
    r#"9223372036854775808 ("Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable")"#,
    r#"1180591620717411303424 ("Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable")"#,
    r#"-72057594037927936 ("Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable")"#,
    r#"-1180591620717411303424 ("Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable")"#,
    r#"1e+300 ("Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable")"#,
    r#"-1e+300 ("Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable")"#,
    r#"1.0e+INF ("Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable" "Specified time is not representable")"#,
    r#"0.0e+NaN ("Invalid time specification" "Invalid time specification" "Invalid time specification" "Invalid time specification" "Invalid time specification" "Invalid time specification" "Invalid time specification" "Invalid time specification")"#,
];

#[test]
fn times_out_of_range_say_so() {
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
