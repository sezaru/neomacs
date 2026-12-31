use super::*;

use crate::emacs_core::builtins::search::{
    builtin_looking_at, builtin_match_data, builtin_match_data_translate, builtin_match_string,
    builtin_re_search_forward, builtin_replace_match, builtin_set_match_data, builtin_string_match,
};

use neovm_edit::buffer::LispCharPos1;

use neovm_edit::emacs_core::marker;

use neovm_value::error::FlowResultExt as _;

use neovm_value::error::{EvalResult, LispCondition, signal};

use neovm_value::heap_types::LispString;

use neovm_value::value::Value;

use neovm_value::value::{ValueKind, list_to_vec};

use std::cell::RefCell;

#[test]
fn buffer_replace_match_backref_does_not_copy_source_properties() {
    crate::test_utils::init_test_tracing();
    let mut ev = crate::test_utils::new_context();
    let result = ev
        .eval_str(
            r#"(progn
  (insert "fooXXXbar")
  (put-text-property 1 10 'group 'first)
  (goto-char 1)
  (re-search-forward "foo\\([A-Z]+\\)bar" nil t)
  (replace-match "qux\\1baz")
  (list (buffer-string)
        (get-text-property 1 'group)
        (get-text-property 4 'group)))"#,
        )
        .expect("replace-match form should evaluate");
    let items = list_to_vec(&result).expect("expected list result");
    assert_eq!(items.len(), 3);
    assert_str(items[0], "quxXXXbaz");
    assert!(items[1].is_nil());
    assert!(items[2].is_nil());
}

#[test]
fn replace_match_rejects_a_backslash_at_the_end_of_the_replacement() {
    crate::test_utils::init_test_tracing();
    let mut ev = crate::test_utils::new_context();
    let result = ev
        .eval_str(
            r#"(progn
  (insert "foo bar")
  (goto-char 1)
  (re-search-forward "foo")
  (list (condition-case nil (replace-match "a\\") (error 'error))
        (condition-case nil (replace-match "a\\" t) (error 'error))
        (progn (string-match "foo" "foo bar")
               (condition-case nil (replace-match "a\\" nil nil "foo bar") (error 'error)))
        (buffer-string)))"#,
        )
        .expect("the errors are handled");
    let items = list_to_vec(&result).expect("expected list result");
    for item in &items[..3] {
        assert!(item.is_bare_symbol_named("error"), "got {item:?}");
    }
    assert_str(items[3], "foo bar");
}

#[test]
fn the_end_of_a_partly_propertied_replacement_does_not_keep_the_old_properties() {
    crate::test_utils::init_test_tracing();
    let mut ev = crate::test_utils::runtime_startup_context();
    let result = ev
        .eval_str(
            r#"(let ((s (concat "ab" (propertize "c" 'k 'v) "de")))
  (with-temp-buffer
    (insert (propertize "xxxxxx" 'face 'bold))
    (goto-char 3)
    (search-forward "xxx")
    (replace-match s t t)
    (format "%S" (buffer-string))))"#,
        )
        .expect("replace-match form should evaluate");
    assert_str(
        result,
        r##"#("xxabcdex" 0 2 (face bold) 4 5 (k v) 7 8 (face bold))"##,
    );
}

/// GNU `Freplace_match` (search.c) treats the buffer and string replacement
/// paths differently for `\?`: the string path (search.c:2567,
/// `else if (c != '?')`) tolerates it as a literal because `\?' is reserved for
/// `query-replace-regexp`, but the buffer path (search.c:2694) rejects it like
/// any other invalid escape with "Invalid use of `\\' in replacement text".
/// neomacs previously whitelisted `\?' in both paths; this asserts the buffer
/// path now errors while the string path (replace-regexp-in-string) still
/// passes it through literally, and that the other escapes (\& \N \\) keep
/// working in the buffer path.  Verified against `/usr/bin/emacs --batch`.
#[test]
fn buffer_replace_match_rejects_backslash_question_but_string_path_allows_it() {
    crate::test_utils::init_test_tracing();

    // Buffer path: `\?' must signal `error' "Invalid use of `\\' in replacement text".
    let mut ev = crate::test_utils::new_context();
    let err = ev
        .eval_str(
            r#"(progn
  (insert "abc")
  (goto-char 1)
  (re-search-forward "b")
  (condition-case e (replace-match "\\?") (error e)))"#,
        )
        .expect("condition-case form should evaluate to the captured error");
    let items = list_to_vec(&err).expect("captured error should be a list");
    assert_eq!(items.len(), 2);
    assert!(
        items[0].is_bare_symbol_named("error"),
        "expected `error' symbol, got {:?}",
        items[0]
    );
    // The C-level message `Invalid use of `\\' in replacement text` is requoted
    // through `text-quoting-style` (curly by default), matching GNU's default
    // `--batch` output of U+2018/U+2019 around the backslash.
    assert_str(
        items[1],
        "Invalid use of \u{2018}\\\u{2019} in replacement text",
    );

    // Buffer path: other escapes still resolve normally.
    drop(ev);
    let mut ev = crate::test_utils::new_context();
    let ok = ev
        .eval_str(
            r#"(progn
  (insert "abc")
  (goto-char 1)
  (re-search-forward "\\(b\\)")
  (replace-match "[\\&-\\1-\\\\]")
  (buffer-string))"#,
        )
        .expect("valid backslash escapes should evaluate");
    assert_str(ok, "a[b-b-\\]c");

    // String path (replace-regexp-in-string): `\?' is kept literally.
    drop(ev);
    let result = call_replace_regexp_in_string(vec![
        Value::string("b"),
        Value::string("\\?"),
        Value::string("abc"),
    ])
    .expect("string replacement with `\\?' should succeed");
    assert_str(result, "a\\?c");
}

#[test]
fn replace_match_buffer_replacement_leaves_point_at_replacement_end() {
    crate::test_utils::init_test_tracing();
    let mut ev = crate::test_utils::new_context();
    let result = ev
        .eval_str(
            r#"(progn
  (insert "&amp;")
  (goto-char 1)
  (looking-at "&amp;")
  (replace-match "&#38;" t t)
  (let ((after-first (point)))
    (goto-char 1)
    (looking-at "&#38;")
    (replace-match "&" t t)
    (list after-first (point) (buffer-string))))"#,
        )
        .expect("replace-match point form should evaluate");
    let items = list_to_vec(&result).expect("expected list result");
    assert_eq!(items.len(), 3);
    assert_int(items[0], 6);
    assert_int(items[1], 2);
    assert_str(items[2], "&");
}

#[test]
fn replace_match_preserves_raw_nil_boundaries_for_later_properties() {
    crate::test_utils::init_test_tracing();
    let mut ev = crate::test_utils::new_context();
    let result = ev
        .eval_str(
            r#"(progn
  (insert (concat (make-string 46 ?x) "abc" (make-string 31 ?x)))
  (put-text-property 1 25 'face 'org-table)
  (goto-char 47)
  (looking-at "abc")
  (replace-match "abcde" t t)
  (put-text-property 43 54 'face 'org-table)
  (prin1-to-string (buffer-string)))"#,
        )
        .expect("replace-match interval shape form should evaluate");
    let printed = result.as_utf8_str().unwrap().to_owned();
    assert!(
        printed.contains("42 46 (face org-table) 46 51 (face org-table) 51 53 (face org-table)"),
        "raw nil boundaries inside later property range should be preserved: {printed}"
    );
}

#[test]
fn replace_match_after_change_end_uses_replacement_length() {
    crate::test_utils::init_test_tracing();
    let mut ev = crate::test_utils::new_context();
    let result = ev
        .eval_str(
            r#"(progn
  (insert "* TODO Wed-task
SCHEDULED: <2026-05-27 Wed>
")
  (setq hook-log nil)
  (setq after-change-functions
        (list (lambda (beg end old-len)
                (setq hook-log (list beg end old-len)))))
  (goto-char 1)
  (search-forward "TODO Wed-task")
  (replace-match "DONE Wed-task" t t)
  (list hook-log (buffer-string)))"#,
        )
        .expect("replace-match after-change form should evaluate");
    let items = list_to_vec(&result).expect("expected list result");
    assert_eq!(items.len(), 2);
    let hook = list_to_vec(&items[0]).expect("expected hook list");
    assert_eq!(hook.len(), 3);
    assert_int(hook[0], 3);
    assert_int(hook[1], 16);
    assert_int(hook[2], 13);
    assert_str(items[1], "* DONE Wed-task\nSCHEDULED: <2026-05-27 Wed>\n");
}

#[test]
fn replace_match_after_change_uses_restored_integer_match_positions() {
    crate::test_utils::init_test_tracing();
    let mut ev = crate::test_utils::new_context();
    let result = ev
        .eval_str(
            r#"(progn
  (insert "alpha one")
  (goto-char 1)
  (search-forward "alpha")
  (let ((saved (match-data t))
        hook-log)
    (set-match-data saved)
    (setq after-change-functions
          (list (lambda (beg end old-len)
                  (setq hook-log (list beg end old-len)))))
    (replace-match "omega" t t)
    (list hook-log (buffer-string))))"#,
        )
        .expect("replace-match restored match data form should evaluate");
    let items = list_to_vec(&result).expect("expected list result");
    assert_eq!(items.len(), 2);
    let hook = list_to_vec(&items[0]).expect("expected hook list");
    assert_eq!(hook.len(), 3);
    assert_int(hook[0], 1);
    assert_int(hook[1], 6);
    assert_int(hook[2], 5);
    assert_str(items[1], "omega one");
}

#[test]
fn set_match_data_without_buffer_restores_string_match_positions() {
    crate::test_utils::init_test_tracing();
    let mut ev = crate::test_utils::new_context();
    let result = ev
        .eval_str(
            r#"(progn
  (set-match-data '(3 4))
  (replace-match "X" t t "ab红阵营cd"))"#,
        )
        .expect("replace-match should use restored string character positions");
    assert_str(result, "ab红X营cd");
}

#[test]
fn save_match_data_preserves_string_match_positions_for_replace_match() {
    crate::test_utils::init_test_tracing();
    let mut ev = crate::test_utils::new_context();
    let result = ev
        .eval_str(
            r#"(progn
  (string-match "阵" "ab红阵营cd")
  (let ((saved-match-data (match-data)))
    (unwind-protect
        (string-match "x" "x")
      (set-match-data saved-match-data t)))
  (replace-match "X" t t "ab红阵营cd"))"#,
        )
        .expect("replace-match should use saved string character positions");
    assert_str(result, "ab红X营cd");
}

#[test]
fn replace_match_after_change_reports_multibyte_char_positions() {
    crate::test_utils::init_test_tracing();
    let mut ev = crate::test_utils::new_context();
    let result = ev
        .eval_str(
            r#"(progn
  (insert "ab")
  (setq hook-log nil)
  (setq after-change-functions
        (list (lambda (beg end old-len)
                (setq hook-log (list beg end old-len)))))
  (goto-char 1)
  (looking-at "a")
  (replace-match "éé" t t)
  (list hook-log (buffer-string)))"#,
        )
        .expect("replace-match multibyte after-change form should evaluate");
    let items = list_to_vec(&result).expect("expected list result");
    assert_eq!(items.len(), 2);
    let hook = list_to_vec(&items[0]).expect("expected hook list");
    assert_eq!(hook.len(), 3);
    assert_int(hook[0], 1);
    assert_int(hook[1], 3);
    assert_int(hook[2], 1);
    assert_str(items[1], "ééb");
}

#[test]
fn string_match_basic() {
    crate::test_utils::init_test_tracing();
    let result = call_string_match(vec![Value::string("he..o"), Value::string("hello world")]);
    assert_int(result.unwrap(), 0);
}

#[test]
fn string_match_with_start() {
    crate::test_utils::init_test_tracing();
    let result = call_string_match(vec![
        Value::string("world"),
        Value::string("hello world"),
        Value::fixnum(6),
    ]);
    assert_int(result.unwrap(), 6);
}

#[test]
fn string_match_no_match() {
    crate::test_utils::init_test_tracing();
    let result = call_string_match(vec![Value::string("xyz"), Value::string("hello world")]);
    assert_nil(result.unwrap());
}

#[test]
fn string_match_defaults_to_case_fold() {
    crate::test_utils::init_test_tracing();
    let result = call_string_match(vec![Value::string("a"), Value::string("A")]);
    assert_int(result.unwrap(), 0);
}

/// `string-match-p' has no subr, here or in GNU: it is a `defsubst' at
/// lisp/subr.el:5941 whose whole body is `(string-match REGEXP STRING START t)',
/// so a caller inlines the C primitive with its INHIBIT-MODIFY argument set and
/// never looks the name up (DIVERGENCES.md 152).  What a bare evaluator can
/// measure is that argument, on `string-match' (src/search.c:442) -- which is
/// what the three `string_match_p_*' tests that used to sit here were about:
/// the answer, the miss, the case fold, and the match data left alone.
///
/// Measured on GNU 31.0.90 `-Q --batch' first.
#[test]
fn string_match_with_inhibit_modify_answers_without_touching_match_data() {
    crate::test_utils::init_test_tracing();
    let mut ev = crate::test_utils::new_context();
    let result = ev.eval_str(
        r#"(list (string-match "x\\([0-9]+\\)" "x42")
                     (match-data)
                     (string-match "[0-9]+" "abc 123 def" nil t)
                     (string-match "[0-9]+" "no digits here" nil t)
                     (string-match "a" "A" nil t)
                     (match-data))"#,
    );
    assert_eq!(
        neovm_eval::emacs_core::print::format_eval_result(&result),
        "OK (0 (0 3 1 3) 4 nil 0 (0 3 1 3))",
    );
}

#[test]
fn string_match_accepts_raw_unibyte_regexp_pattern() {
    crate::test_utils::init_test_tracing();
    let pattern = Value::heap_string(LispString::from_unibyte(vec![0xFF]));
    let haystack = Value::heap_string(LispString::from_unibyte(vec![0x80, 0xFF, 0x81]));
    let result = call_string_match(vec![pattern, haystack]).unwrap();
    assert_int(result, 1);
}

#[test]
fn string_match_accepts_start_on_raw_unibyte_haystack() {
    crate::test_utils::init_test_tracing();
    let pattern = Value::heap_string(LispString::from_unibyte(vec![0xFF]));
    let haystack = Value::heap_string(LispString::from_unibyte(vec![0x80, 0xFF, 0x81]));
    let result = call_string_match(vec![pattern, haystack, Value::fixnum(1)]).unwrap();
    assert_int(result, 1);
}

#[test]
fn match_string_preserves_raw_unibyte_bytes_with_explicit_string() {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::new_context();
    let pattern = Value::heap_string(LispString::from_unibyte(vec![0xFF]));
    let haystack = Value::heap_string(LispString::from_unibyte(vec![0x80, 0xFF, 0x81]));
    let matched = builtin_string_match(&mut eval, &[pattern, haystack]).unwrap();
    assert_int(matched, 1);

    let slice = builtin_match_string(&mut eval, &[Value::fixnum(0), haystack]).unwrap();
    let string = slice
        .as_lisp_string()
        .expect("match-string should return string");
    assert!(!string.is_multibyte());
    assert_eq!(string.as_bytes(), &[0xFF]);
}

#[test]
fn explicit_string_match_uses_public_register_positions_after_buffer_search() {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::new_context();
    let buffer_id = eval
        .edit
        .buffers
        .create_buffer("explicit-string-buffer-match");
    eval.edit.buffers.set_current(buffer_id);
    eval.edit
        .buffers
        .insert_into_buffer(buffer_id, "abcdef")
        .expect("insert test text");
    eval.edit
        .buffers
        .goto_buffer_emacs_byte_pos(buffer_id, neovm_edit::buffer::EmacsBytePos::new(0))
        .expect("rewind point");

    builtin_re_search_forward(&mut eval, &[Value::string("bc")]).expect("regexp should match");

    assert_eq!(
        builtin_match_string(&mut eval, &[Value::fixnum(0), Value::string("abcdef")])
            .expect("match-string should succeed"),
        Value::string("cd")
    );
    assert_eq!(
        builtin_replace_match(
            &mut eval,
            &[
                Value::string("X"),
                Value::NIL,
                Value::NIL,
                Value::string("abcdef"),
            ],
        )
        .expect("replace-match should succeed"),
        Value::string("abXef")
    );
}

#[test]
fn translated_buffer_match_data_expands_backrefs_in_explicit_string() {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::new_context();
    let buffer_id = eval
        .edit
        .buffers
        .create_buffer("translated-explicit-string-backrefs");
    eval.edit.buffers.set_current(buffer_id);
    eval.edit
        .buffers
        .insert_into_buffer(buffer_id, "a1b2c3")
        .expect("insert test text");
    eval.edit
        .buffers
        .goto_buffer_emacs_byte_pos(buffer_id, neovm_edit::buffer::EmacsBytePos::new(0))
        .expect("rewind point");

    builtin_re_search_forward(&mut eval, &[Value::string("\\(.\\)\\(.\\)")])
        .expect("regexp should match");
    builtin_match_data_translate(&mut eval, &[Value::fixnum(-1)])
        .expect("match data translation should succeed");

    assert_eq!(
        builtin_match_string(&mut eval, &[Value::fixnum(0), Value::string("a1")])
            .expect("match-string should succeed"),
        Value::string("a1")
    );
    assert_eq!(
        builtin_replace_match(
            &mut eval,
            &[
                Value::string("[\\1\\2]"),
                Value::NIL,
                Value::NIL,
                Value::string("a1"),
            ],
        )
        .expect("replace-match should succeed"),
        Value::string("[a1]")
    );
}

#[test]
fn looking_at_accepts_raw_unibyte_regexp_pattern_in_buffer() {
    crate::test_utils::init_test_tracing();
    let pattern = Value::heap_string(LispString::from_unibyte(vec![0xFF]));
    let result = call_looking_at_in_buffer(pattern, "tool-bar").unwrap();
    assert_nil(result);
}

#[test]
fn regexp_quote_specials() {
    crate::test_utils::init_test_tracing();
    let result = builtin_regexp_quote(&[Value::string("foo.bar*baz+qux")]);
    assert_str(result.unwrap(), "foo\\.bar\\*baz\\+qux");
}

#[test]
fn regexp_quote_no_specials() {
    crate::test_utils::init_test_tracing();
    let result = builtin_regexp_quote(&[Value::string("hello")]);
    assert_str(result.unwrap(), "hello");
}

#[test]
fn regexp_quote_returns_a_string_without_specials_itself() {
    crate::test_utils::init_test_tracing();
    assert_eq!(
        crate::test_utils::runtime_startup_eval_one(
            r#"(let ((s (propertize "ab" 'face 'bold)))
                 (list (eq s (regexp-quote s)) (regexp-quote (propertize "a.b" 'face 'bold))))"#
        ),
        r#"OK (t "a\\.b")"#
    );
}

#[test]
fn matching_paren_takes_every_character() {
    crate::test_utils::init_test_tracing();
    assert_eq!(
        crate::test_utils::runtime_startup_eval_one(
            r#"(list (matching-paren ?\() (matching-paren ?a) (matching-paren #x3fff80)
                     (matching-paren #x3fffff)
                     (condition-case e (matching-paren (+ (ash 1 32) ?\()) (error (car e)))
                     (condition-case e (matching-paren -1) (error (car e))))"#
        ),
        "OK (41 nil nil nil wrong-type-argument wrong-type-argument)"
    );
}

#[test]
fn regexp_quote_all_specials() {
    crate::test_utils::init_test_tracing();
    let result = builtin_regexp_quote(&[Value::string(".*+?[]^$\\")]);
    // GNU regexp-quote does NOT escape ']' — only '[' is special.
    assert_str(result.unwrap(), "\\.\\*\\+\\?\\[]\\^\\$\\\\");
}

#[test]
fn regexp_quote_preserves_raw_unibyte_bytes() {
    crate::test_utils::init_test_tracing();
    let input = Value::heap_string(LispString::from_unibyte(vec![b'a', 0xFF, b'*', b'[', b'z']));
    let result = builtin_regexp_quote(&[input]).unwrap();
    let string = result
        .as_lisp_string()
        .expect("regexp-quote should return string");
    assert!(!string.is_multibyte());
    assert_eq!(
        string.as_bytes(),
        &[b'a', 0xFF, b'\\', b'*', b'\\', b'[', b'z']
    );
    assert!(string.as_utf8_str().is_none());
}

#[test]
fn match_data_nil_without_match_data() {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::new_context();
    builtin_set_match_data(&mut eval, &[Value::NIL]).unwrap();
    let result = builtin_match_data(&mut eval, &[]);
    assert_nil(result.unwrap());
}

#[test]
fn set_match_data_nil_clears_state() {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::new_context();
    builtin_set_match_data(
        &mut eval,
        &[Value::list(vec![Value::fixnum(1), Value::fixnum(2)])],
    )
    .unwrap();
    let result = builtin_set_match_data(&mut eval, &[Value::NIL]);
    assert_nil(result.unwrap());
    let md = builtin_match_data(&mut eval, &[]).unwrap();
    assert_nil(md);
}

#[test]
fn set_match_data_round_trip() {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::new_context();
    builtin_set_match_data(
        &mut eval,
        &[Value::list(vec![
            Value::fixnum(1),
            Value::fixnum(2),
            Value::NIL,
            Value::NIL,
            Value::fixnum(5),
            Value::fixnum(7),
        ])],
    )
    .unwrap();
    let md = builtin_match_data(&mut eval, &[]).unwrap();
    assert_eq!(
        md,
        Value::list(vec![
            Value::fixnum(1),
            Value::fixnum(2),
            Value::NIL,
            Value::NIL,
            Value::fixnum(5),
            Value::fixnum(7)
        ])
    );
}

#[test]
fn killed_buffer_match_data_uses_detached_markers_and_restores_zero() {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::new_context();
    let buffer_id = eval.edit.buffers.create_buffer("dead-core-match-data");
    eval.edit.buffers.set_current(buffer_id);
    eval.edit
        .buffers
        .insert_into_buffer(buffer_id, "abc")
        .expect("insert test text");
    eval.edit
        .buffers
        .goto_buffer_emacs_byte_pos(buffer_id, neovm_edit::buffer::EmacsBytePos::ZERO)
        .expect("rewind point");
    builtin_re_search_forward(&mut eval, &[Value::string("\\(abc\\)")])
        .expect("seed buffer match data");
    assert!(eval.edit.buffers.kill_buffer(buffer_id));

    let saved = builtin_match_data(&mut eval, &[]).expect("materialize dead-buffer match data");
    let items = list_to_vec(&saved).expect("match-data returns a proper list");
    assert_eq!(items.len(), 4);
    for marker in &items {
        let data = marker
            .as_marker_data()
            .expect("dead buffer positions materialize as markers");
        assert_eq!(data.buffer_id(), None);
        assert_eq!(data.charpos.get(), 0);
        assert!(!data.last_position_valid());
    }

    builtin_set_match_data(&mut eval, &[saved]).expect("detached markers coerce to zero");
    let restored = builtin_match_data(&mut eval, &[Value::T]).expect("read restored registers");
    assert_eq!(
        list_to_vec(&restored),
        Some(vec![
            Value::fixnum(0),
            Value::fixnum(0),
            Value::fixnum(0),
            Value::fixnum(0),
        ])
    );
}

#[test]
fn set_match_data_reseat_detaches_buffer_markers() {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::new_context();
    let buffer_id = eval.edit.buffers.create_buffer("match-data-reseat");
    eval.edit.buffers.set_current(buffer_id);
    eval.edit
        .buffers
        .insert_into_buffer(buffer_id, "alpha beta")
        .expect("insert test text");
    eval.edit
        .buffers
        .goto_buffer_emacs_byte_pos(buffer_id, neovm_edit::buffer::EmacsBytePos::new(0))
        .expect("rewind point");

    assert_true(builtin_looking_at(&mut eval, &[Value::string("alpha")]).unwrap());
    let saved = builtin_match_data(&mut eval, &[]).unwrap();
    let start_marker = saved.cons_car();
    let end_marker = saved.cons_cdr().cons_car();
    assert!(start_marker.as_marker_data().unwrap().buffer_id().is_some());
    assert!(end_marker.as_marker_data().unwrap().buffer_id().is_some());

    builtin_set_match_data(&mut eval, &[saved, Value::T]).unwrap();

    assert!(start_marker.as_marker_data().unwrap().buffer_id().is_none());
    assert!(end_marker.as_marker_data().unwrap().buffer_id().is_none());
    assert_nil(saved.cons_car());
    assert_nil(saved.cons_cdr().cons_car());
    let buffer = eval.edit.buffers.get(buffer_id).expect("test buffer");
    assert_eq!(buffer.marker_chain_len(), 0);
}

#[test]
fn match_data_destructively_fills_reuse_list_like_gnu() {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::new_context();
    let buffer_id = eval.edit.buffers.create_buffer("match-data-reuse");
    eval.edit.buffers.set_current(buffer_id);
    eval.edit
        .buffers
        .insert_into_buffer(buffer_id, "abc")
        .expect("insert test text");
    eval.edit
        .buffers
        .goto_buffer_emacs_byte_pos(buffer_id, neovm_edit::buffer::EmacsBytePos::new(0))
        .expect("rewind point");

    builtin_re_search_forward(&mut eval, &[Value::string("\\(a\\)b")])
        .expect("regexp should match");
    let reuse = Value::list(vec![
        Value::symbol("a"),
        Value::symbol("b"),
        Value::symbol("c"),
        Value::symbol("d"),
        Value::symbol("e"),
    ]);

    let result = builtin_match_data(&mut eval, &[Value::T, reuse]).unwrap();

    assert_eq!(result, reuse);
    assert_eq!(
        list_to_vec(&reuse).unwrap(),
        vec![
            Value::fixnum(1),
            Value::fixnum(3),
            Value::fixnum(1),
            Value::fixnum(2),
            Value::make_buffer(buffer_id),
        ]
    );
}

#[test]
fn match_data_reseat_reuse_markers_before_refill_like_gnu() {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::new_context();
    let buffer_id = eval.edit.buffers.create_buffer("match-data-reseat-reuse");
    eval.edit.buffers.set_current(buffer_id);
    eval.edit
        .buffers
        .insert_into_buffer(buffer_id, "abc")
        .expect("insert test text");
    eval.edit
        .buffers
        .goto_buffer_emacs_byte_pos(buffer_id, neovm_edit::buffer::EmacsBytePos::new(0))
        .expect("rewind point");

    builtin_re_search_forward(&mut eval, &[Value::string("b")]).expect("regexp should match");
    let first_marker = marker::make_registered_buffer_marker(
        &mut eval.edit.buffers,
        buffer_id,
        LispCharPos1::new(3),
        false,
    );
    let reuse = Value::list(vec![
        first_marker,
        marker::make_registered_buffer_marker(
            &mut eval.edit.buffers,
            buffer_id,
            LispCharPos1::new(3),
            false,
        ),
        marker::make_registered_buffer_marker(
            &mut eval.edit.buffers,
            buffer_id,
            LispCharPos1::new(3),
            false,
        ),
        marker::make_registered_buffer_marker(
            &mut eval.edit.buffers,
            buffer_id,
            LispCharPos1::new(3),
            false,
        ),
        marker::make_registered_buffer_marker(
            &mut eval.edit.buffers,
            buffer_id,
            LispCharPos1::new(3),
            false,
        ),
    ]);

    let result = builtin_match_data(&mut eval, &[Value::T, reuse, Value::T]).unwrap();

    assert_eq!(result, reuse);
    assert!(first_marker.as_marker_data().unwrap().buffer_id().is_none());
    assert_eq!(
        list_to_vec(&reuse).unwrap(),
        vec![
            Value::fixnum(2),
            Value::fixnum(3),
            Value::make_buffer(buffer_id),
            Value::NIL,
            Value::NIL,
        ]
    );
}

#[test]
fn string_match_start_nil_and_negative() {
    crate::test_utils::init_test_tracing();
    let with_nil =
        call_string_match(vec![Value::string("a"), Value::string("ba"), Value::NIL]).unwrap();
    assert_int(with_nil, 1);

    let with_negative = call_string_match(vec![
        Value::string("a"),
        Value::string("ba"),
        Value::fixnum(-1),
    ])
    .unwrap();
    assert_int(with_negative, 1);

    let out_of_range = call_string_match(vec![
        Value::string("a"),
        Value::string("ba"),
        Value::fixnum(3),
    ]);
    assert!(out_of_range.is_err());
}

#[test]
fn replace_regexp_basic() {
    crate::test_utils::init_test_tracing();
    let result = call_replace_regexp_in_string(vec![
        Value::string("[0-9]+"),
        Value::string("NUM"),
        Value::string("abc 123 def 456"),
    ]);
    assert_str(result.unwrap(), "abc NUM def NUM");
}

#[test]
fn replace_regexp_literal() {
    crate::test_utils::init_test_tracing();
    let result = call_replace_regexp_in_string(vec![
        Value::string("[0-9]+"),
        Value::string("$0"),
        Value::string("abc 123 def"),
        Value::NIL, // fixedcase
        Value::T,   // literal
    ]);
    assert_str(result.unwrap(), "abc $0 def");
}

#[test]
fn replace_regexp_with_backref() {
    crate::test_utils::init_test_tracing();
    // Use Emacs-style group: \(\w+\) and back-reference \1
    let result = call_replace_regexp_in_string(vec![
        Value::string("\\(\\w+\\)"),
        Value::string("[\\1]"),
        Value::string("hello world"),
    ]);
    assert_str(result.unwrap(), "[hello] [world]");
}

#[test]
fn replace_regexp_with_start() {
    crate::test_utils::init_test_tracing();
    // Emacs: START omits the first START chars from the result.
    let result = call_replace_regexp_in_string(vec![
        Value::string("[0-9]+"),
        Value::string("X"),
        Value::string("111 222 333"),
        Value::NIL,       // fixedcase
        Value::NIL,       // literal
        Value::NIL,       // subexp
        Value::fixnum(4), // start
    ]);
    assert_str(result.unwrap(), "X X");
}

#[test]
fn replace_regexp_with_start_no_subexp() {
    crate::test_utils::init_test_tracing();
    // In Emacs, arg 6 is SUBEXP and arg 7 is START.
    // To pass START without SUBEXP, use nil for SUBEXP.
    let result = call_replace_regexp_in_string(vec![
        Value::string("[0-9]+"),
        Value::string("X"),
        Value::string("111 222 333"),
        Value::NIL,       // fixedcase
        Value::NIL,       // literal
        Value::NIL,       // subexp (default 0)
        Value::fixnum(4), // start
    ]);
    assert_str(result.unwrap(), "X X");
}

#[test]
fn replace_regexp_subexp() {
    crate::test_utils::init_test_tracing();
    let result = call_replace_regexp_in_string(vec![
        Value::string("\\([a-z]+\\)-\\([0-9]+\\)"),
        Value::string("N"),
        Value::string("aaa-111 bbb-222"),
        Value::NIL, // fixedcase
        Value::NIL, // literal
        Value::fixnum(1),
        Value::NIL, // start
    ]);
    assert_str(result.unwrap(), "N-111 N-222");
}

#[test]
fn replace_regexp_subexp_unmatched_errors() {
    crate::test_utils::init_test_tracing();
    let result = call_replace_regexp_in_string(vec![
        Value::string("\\(a\\)?b"),
        Value::string("N"),
        Value::string("b"),
        Value::NIL,
        Value::NIL,
        Value::fixnum(1),
        Value::NIL,
    ]);
    assert!(result.is_err());
}

#[test]
fn replace_regexp_subexp_past_gnu_search_regs_errors_out_of_range() {
    crate::test_utils::init_test_tracing();
    let result = call_replace_regexp_in_string(vec![
        Value::string("cat"),
        Value::string("dog"),
        Value::string("Cat sat on cat mat with cat"),
        Value::NIL,
        Value::NIL,
        Value::fixnum(10),
    ]);

    assert!(if matches!(
        result.kinded_ref(),
        Err(neovm_value::error::FlowRef::Signal(sig))
            if sig.symbol_name() == "args-out-of-range"
                && sig.data == vec![Value::fixnum(10), Value::fixnum(0), Value::fixnum(6)]
    ) {
        drop(result);
        true
    } else {
        false
    });
}

#[test]
fn replace_regexp_preserves_case_when_fixedcase_nil() {
    crate::test_utils::init_test_tracing();
    let result = call_replace_regexp_in_string(vec![
        Value::string("a"),
        Value::string("x"),
        Value::string("A a"),
    ]);
    assert_str(result.unwrap(), "X x");
}

#[test]
fn replace_regexp_fixedcase_disables_case_preserve() {
    crate::test_utils::init_test_tracing();
    let result = call_replace_regexp_in_string(vec![
        Value::string("a"),
        Value::string("x"),
        Value::string("A a"),
        Value::T, // fixedcase
    ]);
    assert_str(result.unwrap(), "x x");
}

#[test]
fn string_match_wrong_type() {
    crate::test_utils::init_test_tracing();
    let result = call_string_match(vec![Value::fixnum(42), Value::string("hello")]);
    assert!(result.is_err());
}

#[test]
fn string_match_too_few_args() {
    crate::test_utils::init_test_tracing();
    let result = call_string_match(vec![Value::string("foo")]);
    assert!(result.is_err());
}

#[test]
fn regexp_quote_parens_not_escaped() {
    crate::test_utils::init_test_tracing();
    // In Emacs regex, literal ( ) are NOT special, so regexp-quote
    // should NOT escape them.
    let result = builtin_regexp_quote(&[Value::string("(foo)")]);
    assert_str(result.unwrap(), "(foo)");
}

#[test]
fn regexp_quote_right_bracket_not_escaped() {
    crate::test_utils::init_test_tracing();
    let result = builtin_regexp_quote(&[Value::string("]")]);
    assert_str(result.unwrap(), "]");
}

#[test]
fn regexp_quote_preserves_raw_unibyte_bytes_compact_case() {
    crate::test_utils::init_test_tracing();
    let raw = Value::heap_string(neovm_value::heap_types::LispString::from_unibyte(vec![
        b'a', 0xFF, b'[', b'.',
    ]));
    let result = builtin_regexp_quote(&[raw]).unwrap();
    assert_lisp_string_bytes(result, &[b'a', 0xFF, b'\\', b'[', b'\\', b'.'], false);
}

#[test]
fn string_match_emacs_groups() {
    crate::test_utils::init_test_tracing();
    // Emacs regex with groups: \(foo\|bar\) matching "test bar"
    let result = call_string_match(vec![
        Value::string("\\(foo\\|bar\\)"),
        Value::string("test bar"),
    ]);
    assert_int(result.unwrap(), 5);
}

#[test]
fn replace_regexp_preserves_raw_unibyte_source() {
    crate::test_utils::init_test_tracing();
    let source = Value::heap_string(neovm_value::heap_types::LispString::from_unibyte(vec![
        b'a', 0xFF, b'b',
    ]));
    let result =
        call_replace_regexp_in_string(vec![Value::string("a"), Value::string("x"), source])
            .unwrap();
    assert_lisp_string_bytes(result, &[b'x', 0xFF, b'b'], false);
}

#[test]
fn replace_regexp_preserves_raw_unibyte_replacement() {
    crate::test_utils::init_test_tracing();
    let replacement = Value::heap_string(neovm_value::heap_types::LispString::from_unibyte(vec![
        0xFE,
    ]));
    let source = Value::heap_string(neovm_value::heap_types::LispString::from_unibyte(vec![
        b'a', 0xFF, b'b',
    ]));
    let result =
        call_replace_regexp_in_string(vec![Value::string("a"), replacement, source]).unwrap();
    assert_lisp_string_bytes(result, &[0xFE, 0xFF, b'b'], false);
}

#[test]
fn replace_regexp_function_can_return_raw_unibyte_string() {
    crate::test_utils::init_test_tracing();
    let source = Value::heap_string(neovm_value::heap_types::LispString::from_unibyte(vec![
        b'a', 0xFF, b'b',
    ]));
    let replacement = Value::list(vec![
        Value::symbol("lambda"),
        Value::list(vec![Value::symbol("_")]),
        Value::heap_string(neovm_value::heap_types::LispString::from_unibyte(vec![
            0xFE,
        ])),
    ]);
    let result =
        call_replace_regexp_in_string(vec![Value::string("a"), replacement, source]).unwrap();
    assert_lisp_string_bytes(result, &[0xFE, 0xFF, b'b'], false);
}

/// GNU's `Freplace_match' (search.c:2396) chooses between buffer and string
/// from its STRING argument alone and never consults `last_thing_searched'.
/// So a match installed by `set-match-data' from plain integers still replaces
/// in the current buffer, even though both editors record such match data as
/// string-sourced because no element names a buffer (search.c:2966).
///
/// shift-number, which evil-numbers drives, reaches `replace-match' exactly
/// this way.
#[test]
fn replace_match_uses_the_current_buffer_whatever_the_match_data_records() {
    crate::test_utils::init_test_tracing();
    let result = bootstrap_eval_one(
        r#"(list
             (with-temp-buffer
               (insert "workers = 0099\n")
               (goto-char 11)
               (set-match-data (list 11 15 11 11 11 15))
               (replace-match "0102" t t nil 2)
               (buffer-string))
             (with-temp-buffer
               (insert "workers = 0099\n")
               (set-match-data (list 11 15))
               (replace-match "X" t t nil 0)
               (buffer-string))
             (with-temp-buffer
               (insert "workers = 0099\n")
               (set-match-data (list (copy-marker 11) (copy-marker 15)))
               (replace-match "X" t t nil 0)
               (buffer-string)))"#,
    );
    assert_eq!(
        result,
        "OK (\"workers = 0102\n\" \"workers = X\n\" \"workers = X\n\")"
    );
}

/// The subexpression is checked against the *accessible* portion of the
/// buffer, and both endpoints are reported (search.c:2418-2427).  A group that
/// did not participate is a different error entirely.
#[test]
fn replace_match_reports_a_subexpression_outside_the_accessible_portion() {
    crate::test_utils::init_test_tracing();
    let result = bootstrap_eval_one(
        r#"(mapcar
             (lambda (thunk) (condition-case e (funcall thunk) (error e)))
             (list
              (lambda () (with-temp-buffer
                           (insert "abc")
                           (set-match-data (list 2 99))
                           (replace-match "X" t t nil 0)))
              (lambda () (with-temp-buffer
                           (insert "abcdef")
                           (narrow-to-region 3 6)
                           (set-match-data (list 1 2))
                           (replace-match "X" t t nil 0)))
              (lambda () (with-temp-buffer
                           (insert "abc")
                           (set-match-data (list 1 3 nil nil))
                           (replace-match "X" t t nil 1)))))"#,
    );
    assert_eq!(
        result,
        r#"OK ((args-out-of-range 2 99) (args-out-of-range 1 2) (error "replace-match subexpression does not exist" 1))"#
    );
}

/// GNU adjusts the match registers for the edit it just made
/// (`update_search_regs', search.c) whatever the match data records as its
/// origin.  Leaving them stale makes a caller that replaces in a loop -- which
/// is how shift-number drives evil-numbers -- read the same registers forever
/// and never terminate.
#[test]
fn replace_match_adjusts_the_registers_for_the_edit_it_made() {
    crate::test_utils::init_test_tracing();
    let result = bootstrap_eval_one(
        r#"(list
             (with-temp-buffer
               (insert "aa 01 bb 02 cc")
               (set-match-data (list 4 6))
               (replace-match "999" t t nil 0)
               (list (point) (match-beginning 0) (match-end 0)))
             (with-temp-buffer
               (insert "aa 01 bb 02 cc")
               (goto-char (point-min))
               (re-search-forward "[0-9]+")
               (replace-match "999" t t nil 0)
               (list (point) (match-beginning 0) (match-end 0))))"#,
    );
    assert_eq!(result, "OK ((7 4 7) (7 4 7))");
}

/// `replace-match' with a SUBEXP replaces that group, so `\&' stands for the
/// group's text -- the text actually being replaced -- and not for the whole
/// match. GNU sets `substart = sub_start' in the string branch
/// (src/search.c:2544-2547) and `idx = sub' in the buffer branch (:2685-2686).
///
/// `\1'..`\9' are unaffected: they keep addressing the groups of the whole
/// match, so the second row mixes both and pins them against each other. The
/// no-SUBEXP row and the case-preservation row already agreed with GNU and are
/// here to stay that way.
///
/// Expectations measured under GNU Emacs 31.1 (`tmp/rr/d3.el`).
#[test]
fn replace_match_expands_an_ampersand_as_the_subexp_like_gnu() {
    crate::test_utils::init_test_tracing();
    let result = bootstrap_eval_one(
        r#"(list
             (progn (string-match "\\(foo\\)\\(BAR\\)" "xxfooBARyy")
                    (replace-match "<\\&>" t nil "xxfooBARyy" 2))
             (progn (string-match "\\(foo\\)\\(BAR\\)" "xxfooBARyy")
                    (replace-match "<\\1|\\&>" t nil "xxfooBARyy" 2))
             (progn (string-match "\\(foo\\)\\(BAR\\)" "xxfooBARyy")
                    (replace-match "<\\&>" t nil "xxfooBARyy"))
             (progn (string-match "\\(FOO\\)" "FOO")
                    (replace-match "baz" nil nil "FOO" 1))
             (with-temp-buffer
               (insert "xxfooBARyy")
               (goto-char (point-min))
               (re-search-forward "\\(foo\\)\\(BAR\\)")
               (replace-match "<\\&>" t nil nil 2)
               (buffer-string)))"#,
    );
    assert_eq!(
        result,
        r#"OK ("xxfoo<BAR>yy" "xxfoo<foo|BAR>yy" "xx<fooBAR>yy" "BAZ" "xxfoo<BAR>yy")"#
    );
}

fn search_test_ctx<R>(f: impl FnOnce(&mut crate::emacs_core::eval::Context) -> R) -> R {
    SEARCH_TEST_CTX.with(|slot| {
        let mut slot = slot.borrow_mut();
        let ctx = slot.get_or_insert_with(|| {
            neovm_value::thread_exit_leak::ThreadExitLeak::new(crate::test_utils::new_context())
        });
        f(ctx.get_mut())
    })
}

fn call_string_match(args: Vec<Value>) -> EvalResult {
    search_test_ctx(|ctx| builtin_string_match(ctx, &args))
}

fn call_replace_regexp_in_string(args: Vec<Value>) -> EvalResult {
    search_test_ctx(|ctx| builtin_replace_regexp_in_string(ctx, args))
}

fn call_looking_at_in_buffer(pattern: Value, buffer_text: &str) -> EvalResult {
    search_test_ctx(|ctx| {
        // A fresh buffer per call preserves the old fresh-context fixture
        // semantics while the thread's heap (and every earlier returned
        // Value) stays alive.
        let buffer_id = ctx.edit.buffers.create_buffer("search-looking-at");
        let _ = ctx.edit.buffers.switch_current(buffer_id);
        {
            let buf = ctx
                .edit
                .buffers
                .current_buffer_mut()
                .expect("current buffer");
            buf.insert(buffer_text);
            buf.goto_emacs_byte_pos(neovm_edit::buffer::EmacsBytePos::new(0));
        }
        builtin_looking_at(ctx, &[pattern])
    })
}

fn assert_int(val: Value, expected: i64) {
    match val.kind() {
        ValueKind::Fixnum(n) => assert_eq!(n, expected),
        _other => panic!("Expected Int({}), got {:?}", expected, val),
    }
}

fn assert_nil(val: Value) {
    assert!(val.is_nil(), "Expected nil, got {:?}", val);
}

fn assert_true(val: Value) {
    assert!(val.is_truthy(), "Expected true, got {:?}", val);
}

fn assert_str(val: Value, expected: &str) {
    match val.kind() {
        ValueKind::String => {
            let s = val.as_utf8_str().unwrap().to_owned();
            assert_eq!(&*s, expected);
        }
        _other => panic!("Expected string {:?}, got {:?}", expected, val),
    }
}

fn assert_lisp_string_bytes(val: Value, expected: &[u8], multibyte: bool) {
    match val.kind() {
        ValueKind::String => {
            let s = val
                .as_lisp_string()
                .expect("ValueKind::String must carry LispString payload");
            assert_eq!(s.as_bytes(), expected);
            assert_eq!(s.is_multibyte(), multibyte);
        }
        _other => panic!("Expected string bytes {:?}, got {:?}", expected, val),
    }
}

fn bootstrap_eval_one(src: &str) -> String {
    crate::test_utils::runtime_startup_eval_all(src)
        .into_iter()
        .next()
        .expect("at least one form")
}

/// Test-only: see [`replace_regexp_in_string_lisp`].
#[cfg(test)]
pub(crate) fn builtin_replace_regexp_in_string(
    eval: &mut crate::emacs_core::eval::Context,
    args: Vec<Value>,
) -> EvalResult {
    neovm_value::error::expect_args_range("replace-regexp-in-string", &args, 3, 7)?;
    let case_fold = dynamic_or_global_symbol_value(eval, "case-fold-search")
        .map(|value| !value.is_nil())
        .unwrap_or(false);

    let fixedcase = args.get(3).is_some_and(|v| v.is_truthy());
    let literal = args.get(4).is_some_and(|v| v.is_truthy());
    let (_parsed_start, subexp) =
        neovm_text::emacs_core::search::parse_replace_regexp_subexp_start(
            &args,
            neovm_text::emacs_core::search::expect_lisp_string(&args[2])?,
        )?;

    if args[1].is_string() {
        let replacement = neovm_text::emacs_core::search::expect_lisp_string(&args[1])?.clone();
        return neovm_text::emacs_core::search::replace_regexp_in_string_lisp(
            &args,
            case_fold,
            |match_span, translated_md| {
                neovm_text::emacs_core::search::replace_match_on_substring(
                    match_span,
                    &replacement,
                    fixedcase,
                    literal,
                    subexp,
                    translated_md,
                )
            },
        );
    }

    let func = args[1];
    let gc_roots = eval.save_specpdl_roots();
    eval.push_specpdl_root(func);
    let saved_match_data = eval.match_data.clone();
    // The saved match data's searched string is a heap object held only in
    // this Rust local while REP runs arbitrary Lisp; a new string-match in
    // REP replaces its previous root and a GC frees it before the restore.
    if let Some(neovm_text::emacs_core::regex::SearchedString::Heap(searched)) = saved_match_data
        .as_ref()
        .and_then(neovm_text::emacs_core::regex::MatchData::searched_string)
    {
        eval.push_specpdl_root(*searched);
    }

    let result = neovm_text::emacs_core::search::replace_regexp_in_string_lisp(
        &args,
        case_fold,
        |match_span, translated_md| {
            // GNU wraps the whole function in `save-match-data`, but each REP
            // callback observes the translated substring-local match data.
            eval.match_data = translated_md.clone();
            let Some(match_range) = translated_md
                .as_ref()
                .and_then(|md| md.group_zero_based_char_range(0))
            else {
                return Err(signal(
                    "error",
                    vec![
                        Value::string("replace-match subexpression does not exist"),
                        Value::fixnum(subexp as i64),
                    ],
                ));
            };
            let match_start = match_range.start().get();
            let match_end = match_range.end().get();
            let match_start_byte = neovm_text::emacs_core::regex::char_pos_to_byte_lisp_string(
                match_span,
                match_start,
            );
            let match_end_byte =
                neovm_text::emacs_core::regex::char_pos_to_byte_lisp_string(match_span, match_end);
            let matched = match_span
                .slice(match_start_byte, match_end_byte)
                .expect("translated match bounds must slice");
            let func_result = eval.apply(func, vec![Value::heap_string(matched)])?;
            let replacement = func_result.as_lisp_string().ok_or_else(|| {
                signal(
                    LispCondition::WrongTypeArgument,
                    vec![Value::symbol("stringp"), func_result],
                )
            })?;
            neovm_text::emacs_core::search::replace_match_on_substring(
                match_span,
                replacement,
                fixedcase,
                literal,
                subexp,
                translated_md,
            )
        },
    );

    eval.match_data = saved_match_data;
    eval.restore_specpdl_roots(gc_roots);
    result
}

thread_local! {
    /// Held through the one typed thread-exit leak wrapper: a Context
    /// dropped inside TLS destruction drops its World and TaggedHeap, whose
    /// Collector::join emits a tracing event after tracing's own TLS may
    /// already be destroyed.  Deliberate leak, bounded by one process per
    /// nextest test.
    static SEARCH_TEST_CTX: RefCell<
        Option<
            neovm_value::thread_exit_leak::ThreadExitLeak<
                crate::emacs_core::eval::Context,
            >,
        >,
    > = const { RefCell::new(None) };
}

/// Route symbol-value reads through the full GNU lookup path so
/// LOCALIZED BLV / FORWARDED slot / specpdl let-binding state is
/// observed. Mirrors `find_symbol_value` at GNU `src/data.c:1584-1609`.
/// See the extended comment on the identical helper in
/// `builtins/misc_eval.rs` (audit finding #3 in
/// `drafts/regex-search-audit.md`).
#[cfg(test)] // sole caller is the test-only entry below
fn dynamic_or_global_symbol_value(
    eval: &crate::emacs_core::eval::Context,
    name: &str,
) -> Option<Value> {
    let id = neovm_value::intern::intern(name);
    eval.eval_symbol_by_id(id).ok()
}

#[test]
fn replace_match_takes_words_from_the_buffer_for_its_case() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(let (r)
  (dolist (mode '(text-mode emacs-lisp-mode))
    (dolist (symbols '(nil t))
      (dolist (case '(("Hello" "don't foo_bar") ("Hello_World" "foo-bar") ("Hello_world" "foo bar")
                      ("It's" "ab\\&") ("X_y" "one two") ("Straße" "don't") ("É" "élan vital")))
        (with-temp-buffer
          (funcall mode)
          (setq-local case-symbols-as-words symbols)
          (insert "<" (car case) ">")
          (let* ((text (buffer-string))
                 (in-string (progn (string-match (regexp-quote (car case)) text)
                                   (replace-match (cadr case) nil nil text))))
            (goto-char 1)
            (re-search-forward (regexp-quote (car case)))
            (replace-match (cadr case))
            (push (if (equal in-string (buffer-string)) in-string (list in-string (buffer-string))) r))))))
  (nreverse r))"#,
    );
    assert_eq!(
        result,
        r#"OK ("<Don't Foo_Bar>" "<Foo-Bar>" "<foo bar>" "<AbIt's>" "<one two>" "<Don't>" "<ÉLAN VITAL>" "<Don't Foo_bar>" "<Foo-bar>" "<Foo Bar>" "<AbIt's>" "<One Two>" "<Don't>" "<ÉLAN VITAL>" "<Don'T Foo_Bar>" "<Foo-Bar>" "<foo bar>" "<abIt's>" "<one two>" "<Don'T>" "<ÉLAN VITAL>" "<Don'T Foo_bar>" "<Foo-bar>" "<Foo Bar>" "<abIt's>" "<One Two>" "<Don'T>" "<ÉLAN VITAL>")"#
    );
}

#[test]
fn replace_match_in_a_multibyte_string_changes_case_in_a_plain_copy() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(list (replace-regexp-in-string "\\w+" "\\&-x" (propertize "É1 Ab cd" 'p 1))
      (replace-regexp-in-string "\\w+" "\\&-x" (propertize "AB Ab cd" 'p 1))
      (replace-regexp-in-string "\\w+" (propertize "xé" 'q 2) (propertize "AB cd" 'p 1))
      (with-temp-buffer
        (insert (propertize "É1 Ab cd" 'p 1))
        (goto-char 1)
        (while (re-search-forward "\\w+" nil t) (replace-match (propertize "xé" 'q 2)))
        (buffer-string)))"#,
    );
    assert_eq!(
        result,
        r#"OK (#("É1-X Ab-X cd-x" 4 5 (p 1) 9 10 (p 1) 10 12 (p 1)) #("AB-X Ab-X cd-x" 0 2 (p 1) 4 5 (p 1) 5 7 (p 1) 9 10 (p 1) 10 12 (p 1)) #("XÉ xé" 2 3 (p 1) 3 5 (q 2)) #("XÉ Xé xé" 0 2 (q 2) 2 3 (p 1) 3 5 (q 2) 5 6 (p 1) 6 8 (q 2)))"#
    );
}

#[test]
fn replace_match_joins_the_text_around_a_match_in_a_string() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(let ((replace (lambda (regexp text new &rest args)
                 (string-match regexp text)
                 (let ((r (apply #'replace-match new (append args (list text)))))
                   (list r (multibyte-string-p r) (eq r new))))))
  (list (funcall replace "b" "abc" "xy" t t)
        (funcall replace "b" "abc" "é" t t)
        (funcall replace "b" "abé" "xy" t t)
        (funcall replace "é" "é" "xy" t t)
        (funcall replace "abc" "abc" "xy" t t)
        (funcall replace "abc" "abc" "" t t)
        (funcall replace "a\\(b\\)c" "zabcz" "<\\&\\1\\\\>" t nil)
        (funcall replace "B" "aBc" "xy" nil t)
        (funcall replace "Ab" "Ab" "xy zt" nil t)
        (funcall replace "\300" "a\300b" "x" t t)
        (funcall replace "a" "ab\300" "é" t t)
        (funcall replace "abc" "abc" (propertize "xy" 'p 1) t t)
        (funcall replace "b" (propertize "abc" 'p 1) "xy" t t)
        (progn (string-match "a\\(b\\)\\(c\\)" "zabcz") (replace-match "Q" t t "zabcz" 1))
        (with-temp-buffer (insert "abc") (goto-char 1) (looking-at "ab") (replace-match "Q" t t "0123"))))"#,
    );
    assert_eq!(
        result,
        r#"OK (("axyc" nil nil) ("aéc" t nil) ("axyé" t nil) ("xy" t nil) ("xy" nil nil) ("" nil t) ("z<abcb\\>z" nil nil) ("aXYc" nil nil) ("Xy Zt" nil nil) ("axb" nil nil) ("éb\300" t nil) (#("xy" 0 2 (p 1)) nil nil) (#("axyc" 0 1 (p 1) 3 4 (p 1)) nil nil) "zaQcz" "0Q3")"#
    );
}

#[test]
fn replace_match_leaves_point_behind_text_of_another_representation() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(mapcar (lambda (multi) (mapcar (lambda (new)
  (with-temp-buffer (set-buffer-multibyte multi) (insert "abc def abc") (goto-char 1) (search-forward "c") (replace-match new)
    (list (point) (append (buffer-string) nil) (match-end 0))))
  '("é" "日" "xé" "\351\200" "y"))) '(nil t))"#,
    );
    assert_eq!(
        result,
        "OK (((4 (97 98 233 32 100 101 102 32 97 98 99) 4) (4 (97 98 229 32 100 101 102 32 97 98 99) 4) (5 (97 98 120 233 32 100 101 102 32 97 98 99) 5) (5 (97 98 233 128 32 100 101 102 32 97 98 99) 5) (4 (97 98 121 32 100 101 102 32 97 98 99) 4)) ((4 (97 98 233 32 100 101 102 32 97 98 99) 4) (4 (97 98 26085 32 100 101 102 32 97 98 99) 4) (5 (97 98 120 233 32 100 101 102 32 97 98 99) 5) (5 (97 98 4194281 4194176 32 100 101 102 32 97 98 99) 5) (4 (97 98 121 32 100 101 102 32 97 98 99) 4)))"
    );
}

#[test]
fn replace_match_records_the_text_before_its_change_of_case() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(mapcar (lambda (case) (with-temp-buffer (insert (car case)) (setq buffer-undo-list nil case-fold-search t) (goto-char 1) (search-forward (nth 1 case)) (replace-match (nth 2 case)) (undo-boundary) (let ((undo-list (seq-remove #'integerp (seq-remove #'null buffer-undo-list))) (text (buffer-string))) (primitive-undo 1 (cdr buffer-undo-list)) (list text undo-list (buffer-string)))))
  (list '("Foo x" "foo" "bar") '("FOO x" "foo" "BAR") '("FOO x" "foo" "") '("Foo Bar x" "foo bar" "1 2") (list "Foo Bar x" "foo bar" (propertize "abc déf" 'face 'bold)) '("foo x" "foo" "bar")))"#,
    );
    assert_eq!(
        result,
        r#"OK (("Bar x" ((1 . 4) ("bar" . -1) ("Foo" . -1) (4 . 7)) "Foo x") ("BAR x" ((1 . 4) ("BAR" . -1) ("FOO" . -1) (4 . 7)) "FOO x") (" x" (("FOO" . -1) (4 . 4)) "FOO x") ("1 2 x" ((1 . 4) ("1 2" . -1) ("Foo Bar" . -1) (8 . 11)) "Foo Bar x") (#("Abc Déf x" 0 7 (face bold)) ((1 . 8) (#("abc déf" 0 7 (face bold)) . -1) ("Foo Bar" . -1) (8 . 15)) "Foo Bar x") ("bar x" (("foo" . -1) (4 . 7)) "foo x"))"#
    );
}

#[test]
fn replace_match_changes_case_in_the_representation_of_the_buffer() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(mapcar (lambda (c) (with-temp-buffer (set-buffer-multibyte (car c)) (insert (nth 1 c)) (setq buffer-undo-list nil case-fold-search t) (goto-char 1) (search-forward (nth 2 c)) (replace-match (nth 3 c)) (undo-boundary) (let ((undo-list (seq-remove #'integerp (seq-remove #'null buffer-undo-list))) (text (append (buffer-string) nil)) (at (point))) (primitive-undo 1 (cdr buffer-undo-list)) (list text at (mapcar (lambda (e) (if (stringp (car e)) (list (multibyte-string-p (car e)) (append (car e) nil)) e)) undo-list) (append (buffer-string) nil)))))
  (list '(t "Foo x" "foo" "ab") '(t "Foo x" "foo" "a\351") '(t "Foo x" "foo" "a\u00e9") '(t "FOO x" "foo" "b\351c") '(t "Foo \300" "foo" "\\&b") '(nil "Foo x" "foo" "ab") '(nil "Foo x" "foo" "a\351") '(nil "Foo x" "foo" "a\u00e9") '(nil "FOO x" "foo" "\u00dfa") '(nil "Foo \300" "foo" "\\&b")))"#,
    );
    assert_eq!(
        result,
        "OK (((65 98 32 120) 3 ((1 . 3) (t (97 98)) (t (70 111 111)) (4 . 6)) (70 111 111 32 120)) ((65 4194281 32 120) 3 ((1 . 3) (t (97 4194281)) (t (70 111 111)) (4 . 6)) (70 111 111 32 120)) ((65 233 32 120) 3 ((1 . 3) (t (97 233)) (t (70 111 111)) (4 . 6)) (70 111 111 32 120)) ((66 4194281 67 32 120) 4 ((1 . 4) (t (98 4194281 99)) (t (70 79 79)) (4 . 7)) (70 79 79 32 120)) ((70 111 111 98 32 4194240) 5 ((1 . 5) (t (70 111 111 98)) (t (70 111 111)) (4 . 8)) (70 111 111 32 4194240)) ((65 98 32 120) 3 ((1 . 3) (nil (97 98)) (nil (70 111 111)) (4 . 6)) (70 111 111 32 120)) ((65 233 32 120) 3 ((1 . 3) (nil (97 233)) (nil (70 111 111)) (4 . 6)) (70 111 111 32 120)) ((65 233 32 120) 3 ((1 . 3) (nil (97 233)) (nil (70 111 111)) (4 . 6)) (70 111 111 32 120)) ((223 65 32 120) 3 ((1 . 3) (nil (223 97)) (nil (70 79 79)) (4 . 6)) (70 79 79 32 120)) ((70 111 111 98 32 192) 5 ((1 . 5) (nil (70 111 111 98)) (nil (70 111 111)) (4 . 8)) (70 111 111 32 192)))"
    );
}

#[test]
fn replace_match_survives_a_collection_in_the_change_hook() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(let ((log nil)) (with-temp-buffer (insert "Foo Bar Foo x") (goto-char 1) (search-forward "foo" nil t) (add-hook 'before-change-functions (lambda (&rest _) (garbage-collect) (push (list (point) (match-data t)) log)) nil t) (add-hook 'after-change-functions (lambda (&rest args) (push args log)) nil t) (replace-match "ab\\&c") (list (buffer-string) (point) (mapcar (lambda (l) (seq-remove #'bufferp (flatten-tree l))) (last log 2)))))"#,
    );
    assert_eq!(result, r#"OK ("AbFooc Bar Foo x" 7 ((1 7 3) (4 1 4)))"#);
}

#[test]
fn backward_regexp_search_propertizes_no_further_than_it_reads() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(with-temp-buffer
  (dotimes (i 300) (insert (format "word%d foo_bar  x\n\n" i)))
  (let (log out)
    (setq-local parse-sexp-lookup-properties t)
    (setq-local syntax-propertize-function (lambda (s e) (push (list s e) log)))
    (dolist (form '((looking-back "[^a]\\s-+x*" (line-beginning-position))
                    (re-search-backward "\\sw+" nil t)
                    (re-search-backward "\\sw\\_>" nil t)
                    (re-search-backward "oo\\_>" nil t)
                    (re-search-backward "x\\b" nil t)
                    (re-search-backward "^\\s-*$" nil t)
                    (re-search-backward "x\\_>" nil t 2)
                    (re-search-backward "\\sw\\_>" nil t 3)
                    (re-search-forward "\\sw\\_>" nil t -2)
                    (posix-search-backward "\\sw\\_>" nil t)))
      (dolist (at '(3000 3008))
        (goto-char at) (insert "x") (syntax-propertize (point)) (delete-char -1)
        (setq log nil) (set-match-data '(1 1))
        (let ((value (eval form t)))
          (push (list value (point) (match-beginning 0) (< syntax-propertize--done 3010) (length log)) out))))
    (nreverse out)))"#,
    );
    assert_eq!(
        result,
        "OK ((nil 3000 1 t 0) (t 3008 3006 t 0) (2999 2999 2999 t 0) (3005 3005 3005 t 0) (2997 2997 2997 nil 1) (3005 3005 3005 t 0) (nil 3000 1 t 0) (nil 3008 1 t 0) (2988 2988 2988 t 0) (2988 2988 2988 t 0) (2990 2990 2990 t 0) (2990 2990 2990 t 0) (2968 2968 2968 t 0) (2968 2968 2968 t 0) (2985 2985 2985 nil 1) (2988 2988 2988 t 0) (2988 2988 2988 nil 1) (2997 2997 2997 t 0) (2997 2997 2997 nil 1) (3005 3005 3005 t 0))"
    );
}

#[test]
fn replace_match_runs_change_hooks_whatever_set_the_match_data() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(mapcar (lambda (set)
          (with-temp-buffer
            (insert "one two three")
            (goto-char 3)
            (let ((log nil))
              (add-hook 'before-change-functions
                        (lambda (beg end) (push (list 'before beg end) log)) nil t)
              (add-hook 'after-change-functions
                        (lambda (beg end old) (push (list 'after beg end old) log)) nil t)
              (funcall set)
              (list (condition-case e
                        (replace-match "xyz a" t t)
                      (error (if (bufferp (cadr e)) (list (car e) 'buffer) e)))
                    (buffer-string) (point) (nreverse log)
                    (mapcar (lambda (at) (if (bufferp at) 'buffer at)) (match-data t))))))
        (list (lambda () (set-match-data '(6 7)))
              (lambda () (set-match-data (list 6 7 (current-buffer))))
              (lambda () (set-match-data (list (copy-marker 6) (copy-marker 7))))
              (lambda () (string-match "two" "one two three"))
              (lambda () (string-match "one" "one two three"))
              (lambda () (set-match-data '(6 60)))
              (lambda () (set-match-data '(5 8)) (put-text-property 6 7 'read-only t))
              (lambda () (set-match-data '(5 8)) (setq buffer-read-only t))
              (lambda () (set-match-data '(5 8)) (narrow-to-region 6 9))
              (lambda () (re-search-forward "t[a-z]+") (narrow-to-region 6 9))))"#,
    );
    assert_eq!(
        result,
        r#"OK ((nil "one txyz ao three" 11 ((before 6 7) (after 6 11 1)) (6 11)) (nil "one txyz ao three" 11 ((before 6 7) (after 6 11 1)) (6 11 buffer)) (nil "one txyz ao three" 11 ((before 6 7) (after 6 11 1)) (6 11 buffer)) (nil "onexyz ao three" 9 ((before 4 7) (after 4 9 3)) (4 9)) ((args-out-of-range 0 3) "one two three" 3 nil (0 3)) ((args-out-of-range 6 60) "one two three" 3 nil (6 60)) ((text-read-only) #("one two three" 5 6 (read-only t)) 3 ((before 6 7) (after 6 7 1)) (5 8)) ((buffer-read-only buffer) "one two three" 3 nil (5 8)) ((args-out-of-range 5 8) "wo " 6 nil (5 8)) ((args-out-of-range 5 8) "wo " 8 nil (5 8 buffer)))"#
    );
}

#[test]
fn replace_match_follows_a_hook_that_edits_whatever_set_the_match_data() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(mapcar (lambda (c)
          (with-temp-buffer
            (insert "one two three")
            (goto-char 3)
            (set-match-data (if (car c) (list 5 8 6 7) (list 5 8 6 7 (current-buffer))))
            (add-hook 'before-change-functions
                      (lambda (&rest _)
                        (let ((inhibit-modification-hooks t))
                          (save-excursion (goto-char (nth 1 c)) (insert "++")))) nil t)
            (list (condition-case e (replace-match (nth 2 c) t nil nil (nth 3 c)) (error e))
                  (buffer-string) (point)
                  (mapcar (lambda (at) (if (bufferp at) 'buffer at)) (match-data t)))))
        '((t 1 "XYZ" nil) (nil 1 "XYZ" nil) (t 6 "XYZ" nil) (nil 6 "XYZ" nil) (t 14 "XYZ" nil) (nil 14 "XYZ" nil)
          (t 1 "<\\&>" nil) (nil 1 "<\\&>" nil) (t 1 "<\\&\\1>" 1) (nil 1 "<\\&\\1>" 1)))"#,
    );
    assert_eq!(
        result,
        r#"OK ((nil "++one XYZ three" 8 (5 7 6 7)) (nil "++one XYZ three" 8 (5 7 6 7 buffer)) (nil "one XYZwo three" 8 (5 8 5 5)) (nil "one XYZwo three" 8 (5 8 5 5 buffer)) (nil "one XYZ three++" 8 (5 8 5 5)) (nil "one XYZ three++" 8 (5 8 5 5 buffer)) (nil "++one <two> three" 10 (5 7 6 7)) (nil "++one <two> three" 10 (5 7 6 7 buffer)) (nil "++one t<ww>o three" 10 (5 8 6 7)) (nil "++one t<ww>o three" 10 (5 8 6 7 buffer)))"#
    );
}

#[test]
fn replace_match_records_where_point_was_when_it_changes_case() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(mapcar (lambda (c)
          (with-temp-buffer
            (insert "-Two-THREE-")
            (setq buffer-undo-list nil)
            (goto-char (car c))
            (set-match-data (nth 1 c))
            (replace-match (nth 2 c) nil t)
            (let ((l buffer-undo-list) (text (buffer-string)) (at (point)))
              (setq buffer-undo-list nil)
              (primitive-undo 1 l)
              (list text at l (buffer-string) (point)))))
        '((1 (2 5) "abcd") (2 (2 5) "abcd") (3 (2 5) "abcd") (4 (2 5) "abcd") (5 (2 5) "abcd") (6 (2 5) "abcd") (12 (2 5) "abcd") (5 (2 5) "ab") (3 (2 5) "ab") (4 (2 5) "ab") (5 (2 5) "abc") (4 (2 5) "abc") (11 (6 11) "x") (8 (6 11) "x y")))"#,
    );
    assert_eq!(
        result,
        r#"OK (("-Abcd-THREE-" 6 ((2 . 6) ("abcd" . 2) ("Two" . 2) (5 . 9)) "-Two-THREE-" 5) ("-Abcd-THREE-" 6 ((2 . 6) ("abcd" . 2) ("Two" . 2) (5 . 9)) "-Two-THREE-" 5) ("-Abcd-THREE-" 6 ((2 . 6) ("abcd" . -2) ("Two" . 2) (5 . 9)) "-Two-THREE-" 5) ("-Abcd-THREE-" 6 ((2 . 6) ("abcd" . -2) ("Two" . 2) (5 . 9)) "-Two-THREE-" 5) ("-Abcd-THREE-" 6 ((2 . 6) ("abcd" . -2) ("Two" . -2) (5 . 9)) "-Two-THREE-" 5) ("-Abcd-THREE-" 6 ((2 . 6) ("abcd" . 2) ("Two" . 2) (5 . 9)) "-Two-THREE-" 5) ("-Abcd-THREE-" 6 ((2 . 6) ("abcd" . 2) ("Two" . 2) (5 . 9)) "-Two-THREE-" 5) ("-Ab-THREE-" 4 ((2 . 4) ("ab" . -2) ("Two" . -2) (5 . 7)) "-Two-THREE-" 5) ("-Ab-THREE-" 4 ((2 . 4) ("ab" . -2) ("Two" . 2) (5 . 7)) "-Two-THREE-" 5) ("-Ab-THREE-" 4 ((2 . 4) ("ab" . -2) ("Two" . 2) (5 . 7)) "-Two-THREE-" 5) ("-Abc-THREE-" 5 ((2 . 5) ("abc" . -2) ("Two" . -2) (5 . 8)) "-Two-THREE-" 5) ("-Abc-THREE-" 5 ((2 . 5) ("abc" . -2) ("Two" . 2) (5 . 8)) "-Two-THREE-" 5) ("-Two-X-" 7 ((6 . 7) ("x" . -6) ("THREE" . -6) (11 . 12)) "-Two-THREE-" 11) ("-Two-X Y-" 9 ((6 . 9) ("x y" . -6) ("THREE" . 6) (11 . 14)) "-Two-THREE-" 11))"#
    );
}

#[test]
fn replace_match_of_a_group_outside_of_group_0() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(mapcar (lambda (c)
          (with-temp-buffer
            (insert (car c))
            (setq buffer-undo-list nil)
            (set-match-data (nth 1 c))
            (apply #'replace-match (cddr c))
            (list (buffer-string) (point) (match-data t) buffer-undo-list)))
        '(("one two three" (1 4 5 8) "X" t t nil 1)
          ("one two three" (5 8 1 4) "XYZ" t t nil 1)
          ("ONE Two three" (1 4 5 8) "xy zz" nil t nil 1)
          ("one two three" (1 4 5 8) "<\\&>" t nil nil 1)
          ("one two three" (1 4 5 8) "<\\1>" t nil nil 1)
          ("one two three" (5 8 1 4 9 14) "\\2 \\1" t nil)
          ("one two three" (5 8 nil nil 9 14) "\\2-\\1-" t nil)))
"#,
    );
    assert_eq!(
        result,
        r#"OK (("one X three" 6 (1 4 5 6) (("two" . 5) (8 . 9))) ("XYZ two three" 4 (5 8 1 4) (("one" . 1) (4 . 7))) ("ONE Xy Zz three" 10 (1 4 5 10) ((5 . 10) ("xy zz" . 5) ("Two" . 5) (8 . 13))) ("one <two> three" 10 (1 4 5 10) (("two" . 5) (8 . 13))) ("one <two> three" 10 (1 4 5 10) (("two" . 5) (8 . 13))) ("one three one three" 14 (5 14 1 4 15 20) (("two" . 5) (8 . 17))) ("one three-- three" 12 (5 12 nil nil 13 18) (("two" . 5) (8 . 15))))"#
    );
}

#[test]
fn replace_match_takes_the_case_of_the_match() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(mapcar (lambda (match)
          (with-temp-buffer
            (insert "-" match "-")
            (setq buffer-undo-list nil)
            (set-match-data (list 2 (1- (point-max))))
            (replace-match "ab cd-éf" nil t)
            (cons (buffer-string) buffer-undo-list)))
        '("TWO" "Two" "two" "T" "t" "t3Wo" "T3wo" "Two Three" "Two three" "two Three"
          "TWO three" "É" "Éa" "éA" "123" "1A3" "1a3" "-AB" "-Ab" "aB" "AB cd" "AB 12" "" "_A" "ǅ" "ß"))
"#,
    );
    assert_eq!(
        result,
        r#"OK (("-AB CD-ÉF-" (2 . 10) ("ab cd-éf" . 2) ("TWO" . 2) (5 . 13)) ("-Ab Cd-Éf-" (2 . 10) ("ab cd-éf" . 2) ("Two" . 2) (5 . 13)) ("-ab cd-éf-" ("two" . 2) (5 . 13)) ("-AB CD-ÉF-" (2 . 10) ("ab cd-éf" . 2) ("T" . 2) (3 . 11)) ("-ab cd-éf-" ("t" . 2) (3 . 11)) ("-ab cd-éf-" ("t3Wo" . 2) (6 . 14)) ("-Ab Cd-Éf-" (2 . 10) ("ab cd-éf" . 2) ("T3wo" . 2) (6 . 14)) ("-Ab Cd-Éf-" (2 . 10) ("ab cd-éf" . 2) ("Two Three" . 2) (11 . 19)) ("-ab cd-éf-" ("Two three" . 2) (11 . 19)) ("-ab cd-éf-" ("two Three" . 2) (11 . 19)) ("-ab cd-éf-" ("TWO three" . 2) (11 . 19)) ("-AB CD-ÉF-" (2 . 10) ("ab cd-éf" . 2) ("É" . 2) (3 . 11)) ("-Ab Cd-Éf-" (2 . 10) ("ab cd-éf" . 2) ("Éa" . 2) (4 . 12)) ("-ab cd-éf-" ("éA" . 2) (4 . 12)) ("-ab cd-éf-" ("123" . 2) (5 . 13)) ("-AB CD-ÉF-" (2 . 10) ("ab cd-éf" . 2) ("1A3" . 2) (5 . 13)) ("-ab cd-éf-" ("1a3" . 2) (5 . 13)) ("-AB CD-ÉF-" (2 . 10) ("ab cd-éf" . 2) ("-AB" . 2) (5 . 13)) ("-ab cd-éf-" ("-Ab" . 2) (5 . 13)) ("-ab cd-éf-" ("aB" . 2) (4 . 12)) ("-ab cd-éf-" ("AB cd" . 2) (7 . 15)) ("-AB CD-ÉF-" (2 . 10) ("ab cd-éf" . 2) ("AB 12" . 2) (7 . 15)) ("-ab cd-éf-" ("" . 2) (2 . 10)) ("-ab cd-éf-" ("_A" . 2) (4 . 12)) ("-AB CD-ÉF-" (2 . 10) ("ab cd-éf" . 2) ("ǅ" . 2) (3 . 11)) ("-ab cd-éf-" ("ß" . 2) (3 . 11)))"#
    );
}

#[test]
fn looking_at_propertizes_only_when_it_reads_a_syntax() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(with-temp-buffer
  (insert "ab .cd ef\n" (make-string 3000 ?\s) "\n")
  (setq-local parse-sexp-lookup-properties t)
  (let (log out)
    (setq-local syntax-propertize-function
                (lambda (start end)
                  (push (list start end) log)
                  (goto-char start)
                  (while (search-forward "." end t)
                    (put-text-property (1- (point)) (point) 'syntax-table '(2)))))
    (dolist (regexp '("^\\|\\s." "a\\|\\s." "\\s.\\|\\w" "[[:space:]]\\|x" "\\w+" "\\s-*" "\\(?:$\\|\\_>\\)"))
      (dolist (at '(1 4))
        (dolist (function '(looking-at looking-at-p))
          (goto-char at)
          (insert "x") (syntax-propertize (point)) (delete-char -1)
          (setq log nil)
          (set-match-data '(7 8))
          (let ((value (funcall function regexp)))
            (push (list value (match-beginning 0) (match-end 0) (length log)) out)))))
    (nreverse out)))"#,
    );
    assert_eq!(
        result,
        "OK ((t 1 1 0) (t 7 8 0) (nil 7 8 1) (nil 7 8 1) (t 1 2 0) (t 7 8 0) (nil 7 8 1) (nil 7 8 1) (t 1 2 1) (t 7 8 1) (t 4 5 1) (t 7 8 1) (nil 7 8 0) (nil 7 8 0) (nil 7 8 0) (nil 7 8 0) (t 1 3 1) (t 7 8 1) (t 4 7 1) (t 7 8 1) (t 1 1 1) (t 7 8 1) (t 4 4 1) (t 7 8 1) (nil 7 8 0) (nil 7 8 0) (nil 7 8 0) (nil 7 8 0))"
    );
}

#[test]
fn posix_looking_at_drops_the_match_data_of_a_repeated_attempt() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(with-temp-buffer
  (insert "ab .cd ef\n" (make-string 3000 ?\s) "\n")
  (setq-local parse-sexp-lookup-properties t)
  (setq-local syntax-propertize-function
              (lambda (start end)
                (goto-char start)
                (while (search-forward "." end t)
                  (put-text-property (1- (point)) (point) 'syntax-table '(2)))))
  (goto-char 4)
  (setq-local syntax-propertize--done 5)
  (set-match-data '(1 2))
  (list (posix-looking-at ".\\_<") (match-data) syntax-propertize--done))"#,
    );
    assert_eq!(result, "OK (nil (1 2) 3012)");
}

#[test]
fn a_regexp_search_propertizes_only_what_it_reads() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(with-temp-buffer
  (insert "ab .cd ef\nab .cd ef\n" (make-string 100 ?\s) "x\n")
  (setq-local parse-sexp-lookup-properties t)
  (let (log out)
    (setq-local syntax-propertize-function
                (lambda (start end)
                  (push (list start end) log)
                  (goto-char start)
                  (while (search-forward "." end t)
                    (put-text-property (1- (point)) (point) 'syntax-table '(2)))))
    (dolist (function '(re-search-backward re-search-forward))
      (dolist (regexp '("^a\\|\\s." "\\s-*a" "\\w+ e" "[[:space:]]b\\|x\\s-" "\\s.\\|z" "\\w\\w\\w"))
        (dolist (count '(1 2))
          (goto-char (if (eq function 're-search-forward) 11 14))
          (insert "x") (syntax-propertize (point)) (delete-char -1)
          (goto-char (if (eq function 're-search-forward) 11 21))
          (setq log nil)
          (set-match-data '(7 8))
          (let ((value (funcall function regexp nil t count)))
            (push (list value (point) (match-beginning 0) (match-end 0) (and (= count 1) (length log))) out)))))
    (nreverse out)))"#,
    );
    assert_eq!(
        result,
        "OK ((11 11 11 12 1) (1 1 1 2 nil) (11 11 11 12 1) (1 1 1 2 nil) (16 16 16 19 1) (6 6 6 9 nil) (nil 21 7 8 0) (nil 21 7 8 nil) (nil 21 7 8 1) (nil 21 7 8 nil) (14 14 14 17 1) (4 4 4 7 nil) (12 12 11 12 0) (nil 11 11 12 nil) (12 12 11 12 1) (nil 11 11 12 nil) (19 19 14 19 1) (nil 11 14 19 nil) (123 123 121 123 1) (nil 11 121 123 nil) (nil 11 7 8 1) (nil 11 7 8 nil) (17 17 14 17 1) (nil 11 14 17 nil))"
    );
}

fn matches_of(eval: &mut crate::emacs_core::Context, text: &str, needle: &str) -> String {
    let result = eval
        .eval_str(&format!(
            "(progn
               (erase-buffer)
               (insert \"{text}\")
               (setq case-fold-search t)
               (let ((forward nil) (backward nil))
                 (goto-char (point-min))
                 (while (search-forward \"{needle}\" nil t)
                   (setq forward (cons (match-beginning 0) forward)))
                 (goto-char (point-max))
                 (while (search-backward \"{needle}\" nil t)
                   (setq backward (cons (point) backward)))
                 (format \"%S %S\" (nreverse forward) backward)))"
        ))
        .expect("search");
    result.as_utf8_str().expect("a string").to_owned()
}

#[test]
fn folded_search_finds_words_with_accents() {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::runtime_startup_context();
    let text = "Ação AÇÃO ação; Σίσυφος ΣΊΣΥΦΟΣ pão PÃO ú Ú é";
    for (needle, expected) in [
        ("ação", "(1 6 11) (1 6 11)"),
        ("ÇÃO", "(2 7 12) (2 7 12)"),
        ("ão", "(3 8 13 34 38) (3 8 13 34 38)"),
        ("ú", "(41 43) (41 43)"),
        ("σίσυφοσ", "(17 25) (17 25)"),
        ("ς", "(17 19 23 25 27 31) (17 19 23 25 27 31)"),
        ("pão", "(33 37) (33 37)"),
        ("não", "nil nil"),
        ("é", "(45) (45)"),
        ("é;", "nil nil"),
    ] {
        assert_eq!(matches_of(&mut eval, text, needle), expected, "{needle}");
    }
}

#[test]
fn folded_search_equals_a_comparison_at_each_character() {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::runtime_startup_context();
    let mut seed = 11u32;
    let mut random = |below: usize| {
        seed = seed.wrapping_mul(1103515245).wrapping_add(12345) & 0x7fff_ffff;
        (seed >> 8) as usize % below
    };
    let fold = |c: char| match c {
        'ς' => 'σ',
        c => c.to_lowercase().next().unwrap(),
    };
    let mut found = 0;
    for round in 0..600 {
        let letters: Vec<char> = ["aAãÃ", "çÇãoO", "éÉe£", "σςΣα ", "a日本ã"][round % 5]
            .chars()
            .collect();
        let mut word = |longest: usize| -> Vec<char> {
            (0..random(longest) + 1)
                .map(|_| letters[random(letters.len())])
                .collect()
        };
        let (text, needle) = (word(60), word(4));
        let mut starts = Vec::new();
        let mut at = 0;
        while at + needle.len() <= text.len() {
            if text[at..]
                .iter()
                .zip(&needle)
                .all(|(a, b)| fold(*a) == fold(*b))
            {
                starts.push((at + 1).to_string());
                at += needle.len();
            } else {
                at += 1;
            }
        }
        found += starts.len();
        let forward = if starts.is_empty() {
            "nil".to_owned()
        } else {
            format!("({})", starts.join(" "))
        };
        let (text, needle) = (String::from_iter(text), String::from_iter(needle));
        let result = matches_of(&mut eval, &text, &needle);
        assert!(
            result.starts_with(&format!("{forward} ")),
            "{text:?} {needle:?} {result}"
        );
    }
    assert!(found > 1000, "{found}");
}

#[test]
fn char_equal_folds_through_the_downcase_table() {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::runtime_startup_context();
    let result = eval
        .eval_str(
            "(progn
               (setq case-fold-search t)
               (let ((multibyte (mapcar #'(lambda (p) (char-equal (car p) (cdr p)))
                                        '((?k . #x212a) (?s . #x17f) (#xdf . #x1e9e)
                                          (#xc9 . #xe9) (?A . ?a) (#x3a3 . #x3c2)))))
                 (set-buffer-multibyte nil)
                 (format \"%S %S\" multibyte
                         (mapcar #'(lambda (p) (char-equal (car p) (cdr p)))
                                 '((#xc9 . #xe9) (?A . ?a) (#xe9 . #x3fffe9))))))",
        )
        .expect("char-equal");
    assert_eq!(result.as_utf8_str(), Some("(nil nil t t t nil) (nil t t)"));
}

#[test]
fn set_match_data_takes_many_groups_and_checks_the_list() {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::new_context();
    let result = eval
        .eval_str(
            "(format \"%S\"
               (list
                 (let ((md '(0 9 1 2 nil nil 2 3 3 4 4 5 5 6 6 7 7 8 8 9)))
                   (set-match-data md)
                   (list (equal (match-data) md) (match-end 9) (match-beginning 2)))
                 (progn (set-match-data '(1 2 nil nil)) (match-data))
                 (progn (set-match-data '(3)) (match-data))
                 (condition-case e (set-match-data '(1 2 . 3)) (error e))
                 (condition-case e (set-match-data 7) (error e))
                 (let ((l (list 1 2)))
                   (setcdr (cdr l) l)
                   (condition-case e (set-match-data l) (error (car e))))))",
        )
        .expect("set-match-data");
    assert_eq!(
        result.as_utf8_str(),
        Some(
            "((t 9 nil) (1 2) nil (wrong-type-argument listp 3) \
             (wrong-type-argument listp 7) circular-list)"
        )
    );
}

#[test]
fn a_replacement_in_a_string_keeps_its_properties_and_takes_the_case() {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::runtime_startup_context();
    let result = eval
        .eval_str(
            "(progn
               (setq case-fold-search t)
               (format \"%S\"
                 (mapcar #'(lambda (c)
                             (string-match (car c) (nth 1 c))
                             (replace-match (nth 2 c) nil nil (nth 1 c)))
                         (list '(\"é\" \"aéc\" \"z\") '(\"É\" \"aÉc\" \"z\")
                               (list \"b\" (propertize \"abc\" 'face 'italic)
                                     (propertize \"x\" 'face 'bold))
                               (list \"B\" (propertize \"aBc\" 'face 'italic)
                                     (propertize \"x\" 'face 'bold))))))",
        )
        .expect("replace-match");
    assert_eq!(
        result.as_utf8_str(),
        Some(
            "(\"azc\" \"aZc\" \
             #(\"axc\" 0 1 (face italic) 1 2 (face bold) 2 3 (face italic)) \
             #(\"aXc\" 0 1 (face italic) 1 2 (face bold) 2 3 (face italic)))"
        )
    );
}

#[test]
fn replace_match_on_a_string_orders_properties_like_gnu() {
    crate::test_utils::init_test_tracing();
    let form = |arguments: &str| {
        format!(
            r##"(let ((s (concat "ab" (propertize "cd" 'r 1 'q 2 'p 3) "ef"))
                      (new (propertize "zy" 'a 1 'b 2 'c 3))
                      (replace (lambda (new s regexp &rest flags)
                                 (string-match regexp s)
                                 (apply #'replace-match new (car flags) (cadr flags) s (cddr flags)))))
                  {arguments})"##
        )
    };
    for (arguments, expected) in [
        (
            r##"(funcall replace new s "c")"##,
            r##"#("abzydef" 2 4 (c 3 b 2 a 1) 4 5 (p 3 q 2 r 1))"##,
        ),
        (
            r##"(funcall replace new s "c" t t)"##,
            r##"#("abzydef" 2 4 (c 3 b 2 a 1) 4 5 (p 3 q 2 r 1))"##,
        ),
        (
            r##"(funcall replace new s ".*")"##,
            r##"#("zy" 0 2 (c 3 b 2 a 1))"##,
        ),
        (
            r##"(funcall replace (propertize "z\\&y\\&x" 'a 1 'b 2) s "cd" t)"##,
            r##"#("abzcdycdxef" 2 3 (b 2 a 1) 3 5 (r 1 q 2 p 3) 5 6 (a 1 b 2) 6 8 (p 3 q 2 r 1) 8 9 (b 2 a 1))"##,
        ),
        (
            r##"(funcall replace (propertize "\\1-\\\\-\\2" 'a 1 'b 2) s "\\(c\\)\\(d\\)" t)"##,
            r##"#("abc-\\-def" 2 3 (p 3 q 2 r 1) 3 5 (b 2 a 1) 5 6 (a 1 b 2) 6 7 (p 3 q 2 r 1))"##,
        ),
        (
            r##"(funcall replace "z" s "f")"##,
            r##"#("abcdez" 2 4 (p 3 q 2 r 1))"##,
        ),
        (
            r##"(replace-regexp-in-string "[c-e]+" new s)"##,
            r##"#("abzyf" 2 4 (a 1 b 2 c 3))"##,
        ),
    ] {
        assert_eq!(
            crate::test_utils::runtime_startup_eval_one(&form(arguments)),
            format!("OK {expected}"),
            "{arguments}"
        );
    }
}
