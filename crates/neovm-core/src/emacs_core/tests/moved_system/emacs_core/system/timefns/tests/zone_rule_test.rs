//! Zone rules with a wrong abbreviation and times that have no year.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(defmacro tz--lines (&rest forms)
  `(progn ,@(mapcar (lambda (form)
                      `(push (format "%S => %S" ',form (condition-case err ,form (error err))) lines))
                    forms)))
(tz--lines
 (current-time-zone (ash 1 55) t)
 (current-time-zone (- (ash 1 55)) t)
 (current-time-zone (ash 1 56))
 (current-time-zone (ash 1 70))
 (current-time-zone (- (ash 1 70)))
 (current-time-zone (ash 1 56) t)
 (current-time-zone (ash 1 56) "UTC0")
 (current-time-zone (ash 1 56) 3600)
 (current-time-zone (- (ash 1 56)) '(3600 "ABC"))
 (current-time-zone (ash 1 56) 'wall)
 (current-time-zone (ash 1 56) 'y)
 (current-time-zone 0 '(3600 5))
 (current-time-zone 0 '(3600 foo))
 (current-time-zone 0 '(3600 nil))
 (current-time-zone 0 '(3600 t))
 (current-time-zone 0 '(3600))
 (current-time-zone 0 '(3600 . 5))
 (current-time-zone 0 '(3600 "ABC"))
 (current-time-zone 0 '(3600 "ABC" 3))
 (current-time-zone 0 '(3600 "ABC" . 3))
 (current-time-zone 0 '(nil "ABC"))
 (current-time-zone 0 '(3600.0 "ABC"))
 (current-time-zone 0 '(3600 "AB"))
 (format-time-string "%Z %z" 0 '(3600 foo))
 (format-time-string "%Z %z" 0 '(3600 "ABC" 3))
 (decode-time 0 '(3600 foo))
 (encode-time '(0 0 0 1 1 1970 nil nil (3600 foo)))
 (encode-time '(0 0 0 1 1 1970 nil nil (3600 "ABC" 3)))
 (set-time-zone-rule '(3600 foo)))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    r#"(current-time-zone (ash 1 55) t) => (0 "GMT")"#,
    r#"(current-time-zone (- (ash 1 55)) t) => (0 "GMT")"#,
    r#"(current-time-zone (ash 1 56)) => (error "Specified time is not representable")"#,
    r#"(current-time-zone (ash 1 70)) => (error "Specified time is not representable")"#,
    r#"(current-time-zone (- (ash 1 70))) => (error "Specified time is not representable")"#,
    r#"(current-time-zone (ash 1 56) t) => (error "Specified time is not representable")"#,
    r#"(current-time-zone (ash 1 56) "UTC0") => (error "Specified time is not representable")"#,
    r#"(current-time-zone (ash 1 56) 3600) => (error "Specified time is not representable")"#,
    r#"(current-time-zone (- (ash 1 56)) '(3600 "ABC")) => (error "Specified time is not representable")"#,
    r#"(current-time-zone (ash 1 56) 'wall) => (error "Specified time is not representable")"#,
    r#"(current-time-zone (ash 1 56) 'y) => (error "Invalid time zone specification" y)"#,
    "(current-time-zone 0 '(3600 5)) => (wrong-type-argument stringp 5)",
    "(current-time-zone 0 '(3600 foo)) => (wrong-type-argument stringp foo)",
    "(current-time-zone 0 '(3600 nil)) => (wrong-type-argument stringp nil)",
    "(current-time-zone 0 '(3600 t)) => (wrong-type-argument stringp t)",
    r#"(current-time-zone 0 '(3600)) => (error "Invalid time zone specification" (3600))"#,
    r#"(current-time-zone 0 '(3600 . 5)) => (error "Invalid time zone specification" (3600 . 5))"#,
    r#"(current-time-zone 0 '(3600 "ABC")) => (3600 "ABC")"#,
    r#"(current-time-zone 0 '(3600 "ABC" 3)) => (3600 "ABC")"#,
    r#"(current-time-zone 0 '(3600 "ABC" . 3)) => (3600 "ABC")"#,
    r#"(current-time-zone 0 '(nil "ABC")) => (error "Invalid time zone specification" (nil "ABC"))"#,
    r#"(current-time-zone 0 '(3600.0 "ABC")) => (error "Invalid time zone specification" (3600.0 "ABC"))"#,
    r#"(current-time-zone 0 '(3600 "AB")) => (0 "+00")"#,
    r#"(format-time-string "%Z %z" 0 '(3600 foo)) => (wrong-type-argument stringp foo)"#,
    r#"(format-time-string "%Z %z" 0 '(3600 "ABC" 3)) => "ABC +0100""#,
    "(decode-time 0 '(3600 foo)) => (wrong-type-argument stringp foo)",
    "(encode-time '(0 0 0 1 1 1970 nil nil (3600 foo))) => (wrong-type-argument stringp foo)",
    r#"(encode-time '(0 0 0 1 1 1970 nil nil (3600 "ABC" 3))) => (-1 61936)"#,
    "(set-time-zone-rule '(3600 foo)) => (wrong-type-argument stringp foo)",
];

#[test]
fn zone_rules_and_times_are_checked() {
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
