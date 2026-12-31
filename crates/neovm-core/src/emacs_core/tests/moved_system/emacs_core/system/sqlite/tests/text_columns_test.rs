//! How the bytes of a text column become a string.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(defun sqlite--note (what rows)
  (let ((print-escape-newlines t) (print-escape-control-characters t) (print-escape-multibyte t))
    (push (format "%s: %s" what
                  (prin1-to-string (mapcar (lambda (row)
                                             (list (car row) (multibyte-string-p (car row))))
                                           rows)))
          lines)))
(let ((db (sqlite-open)))
  (sqlite-execute db "create table a (n integer, x)")
  (sqlite-execute db "insert into a values (1, 'é日本😀')")
  (sqlite-execute db "insert into a values (2, 'a' || char(13) || char(10) || 'b' || char(13) || char(10))")
  (sqlite-execute db "insert into a values (3, 'a' || char(13) || 'b' || char(13))")
  (sqlite-execute db "insert into a values (4, 'a' || char(13) || char(10) || 'b' || char(10))")
  (sqlite-execute db "insert into a values (5, 'a' || char(10) || 'b' || char(13))")
  (sqlite-execute db "insert into a values (6, cast(x'61C8E962' as text))")
  (sqlite-execute db "insert into a values (7, cast(x'EDA080' as text))")
  (sqlite-execute db "insert into a values (8, cast(x'C0AF61F8888080' as text))")
  (sqlite-execute db "insert into a values (9, x'610D0AC8')")
  (sqlite-execute db "insert into a values (10, '')")
  (sqlite-execute db "insert into a values (11, 'a' || char(0) || 'b')")
  (sqlite-execute db "insert into a values (12, x'EFBBBF61')")
  (sqlite-execute db "insert into a values (13, cast(x'EFBBBF61' as text))")
  (dotimes (i 13)
    (sqlite--note (1+ i) (sqlite-select db "select x from a where n = ?" (list (1+ i)))))
  (let ((coding-system-for-read 'latin-1))
    (sqlite--note 'latin-1 (sqlite-select db "select x from a where n < 3")))
  (let ((inhibit-eol-conversion t))
    (sqlite--note 'inhibited (sqlite-select db "select x from a where n = 2")))
  (let ((set (sqlite-select db "select x from a where n = 2" nil 'set)))
    (sqlite--note 'set (list (sqlite-next set))))
  (sqlite-close db))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    r#"1: (("\x00e9\x65e5\x672c\x1f600" t))"#,
    r#"2: (("a\nb\n" t))"#,
    r#"3: (("a\nb\n" t))"#,
    r#"4: (("a\15\nb\n" t))"#,
    r#"5: (("a\nb\15" t))"#,
    r#"6: (("a\310\351b" t))"#,
    r#"7: (("\355\240\200" t))"#,
    r#"8: (("\300\257a\370\210\200\200" t))"#,
    r#"9: (("a\15\n\310" nil))"#,
    r#"10: (("" t))"#,
    r#"11: (("a\0b" t))"#,
    r#"12: (("\357\273\277a" nil))"#,
    r#"13: (("\xfeff\ a" t))"#,
    r#"latin-1: (("\x00e9\x65e5\x672c\x1f600" t) ("a\nb\n" t))"#,
    r#"inhibited: (("a\15\nb\15\n" t))"#,
    r#"set: (("a\nb\n" t))"#,
];

#[test]
fn sqlite_text_columns_decode_like_emacs() {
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
