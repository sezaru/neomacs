use super::*;

use neovm_value::heap_types::byte_positions::EmacsByteRange;
use neovm_value::value::OrderedRuntimeBindingMap;
use neovm_value::value::Value;
use neovm_value::value::positions::CharLen;

use crate::emacs_core::identity_commands::{
    builtin_group_gid, builtin_group_real_gid, builtin_user_real_uid, builtin_user_uid,
};

use neovm_system::emacs_core::callproc::new_child_command_calls_for_test;
use neovm_system::test_support::authority::reset_new_child_command_calls_for_test;

#[test]
fn inhibited_buffer_changes_preserve_pending_mark_deactivation() {
    let mut ev = crate::test_utils::new_context();
    ev.eval_str("(progn (set-buffer (get-buffer-create \"silent-selection\")) (insert \"abc\"))")
        .unwrap();
    // GNU insdel.c returns before setting deactivate-mark for every kind of
    // inhibited modification, including actual character changes.
    for change in [
        "(put-text-property 1 2 'invisible t)",
        "(insert \"x\")",
        "(delete-region 1 2)",
    ] {
        for pending in ["nil", "t"] {
            let expression = format!(
                "(let ((inhibit-modification-hooks t) (deactivate-mark {pending}))
                   {change} deactivate-mark)"
            );
            let actual = ev.eval_str(&expression).unwrap();
            assert_eq!(
                actual,
                if pending == "nil" {
                    Value::NIL
                } else {
                    Value::T
                },
                "{expression}"
            );
        }
    }
    // The callback-free ordinary path must still request deactivation.
    assert_eq!(
        ev.eval_str(
            "(let ((inhibit-modification-hooks nil) (deactivate-mark nil))
           (put-text-property 1 2 'face 'bold) deactivate-mark)"
        )
        .unwrap(),
        Value::T
    );
}

#[test]
fn process_identity_queries_do_not_construct_child_commands() {
    crate::test_utils::init_test_tracing();
    reset_new_child_command_calls_for_test();

    builtin_user_uid(&[]).expect("user-uid should succeed");
    builtin_user_real_uid(&[]).expect("user-real-uid should succeed");
    builtin_group_gid(&[]).expect("group-gid should succeed");
    builtin_group_real_gid(&[]).expect("group-real-gid should succeed");

    assert_eq!(
        new_child_command_calls_for_test(),
        0,
        "credential queries are host syscalls, not subprocess operations"
    );
}

#[test]
fn erase_buffer_widens_before_deleting_current_contents() {
    crate::test_utils::init_test_tracing();
    install_test_runtime();

    let obarray = neovm_value::symbol::Obarray::new();
    let dynamic: Vec<OrderedRuntimeBindingMap> = Vec::new();
    let mut buffers = neovm_edit::buffer::BufferManager::new();
    let current = buffers.current_buffer_id().expect("current buffer");
    let _ = buffers.insert_into_buffer(current, "abcdef");
    {
        let buf = buffers.get_mut(current).expect("buffer");
        buf.narrow_to_emacs_byte_range(neovm_edit::buffer::EmacsByteRange::from_usize(2, 4));
        buf.goto_emacs_byte_pos(neovm_edit::buffer::EmacsBytePos::new(4));
        neovm_edit::test_support::authority::set_last_window_start_for_test(
            buf,
            neovm_edit::buffer::LispCharPos1::new(3),
        );
    }

    let permit = neovm_edit::buffer::ModificationPermit::fixture(current);
    let result = erase_buffer_impl(
        crate::emacs_core::eval::VariableView::canonical(
            neovm_value::symbol::CanonicalAccess::TEST,
            &obarray,
        ),
        &dynamic,
        &mut buffers,
        Some(&permit),
        &[],
    );
    assert!(result.as_ref().is_ok_and(|v| v.is_nil()));

    let buf = buffers.get(current).expect("buffer after erase");
    assert_eq!(buf.buffer_string(), "");
    assert_eq!(
        buf.last_window_start_for_test(),
        neovm_edit::buffer::LispCharPos1::ONE
    );
    assert_eq!(buf.accessible_char_len().get(), 0);
    assert_eq!(buf.point_emacs_byte_pos().get(), 0);
    assert_eq!(buf.point_min_emacs_byte_pos().get(), 0);
    assert_eq!(buf.point_max_emacs_byte_pos().get(), 0);
}

#[test]
fn combine_after_change_still_updates_treesit_linecol_cache() {
    crate::test_utils::init_test_tracing();
    install_test_runtime();

    let mut eval = crate::test_utils::new_context();
    let current = eval
        .edit
        .buffers
        .current_buffer_id()
        .expect("current buffer");
    eval.edit
        .buffers
        .insert_into_buffer(current, "abcdef")
        .expect("insert test text");
    neovm_eval::test_support::authority::track_linecol_from_for_test(&mut eval, current, 3, 4, 5);
    eval.obarray_mut()
        .set_symbol_value("combine-after-change-calls", Value::T);

    signal_after_change(&mut eval, EmacsByteRange::from_usize(1, 2), CharLen::ZERO)
        .expect("after-change signal");

    let cache = eval.treesit().linecol_cache(current);
    assert_eq!((cache.line(), cache.col(), cache.bytepos()), (1, 0, 1));
    assert_eq!(eval.edit.combine_after_change_list().len(), 1);
}

#[test]
fn combine_after_change_special_case_uses_gnu_symbol_identity() {
    crate::test_utils::init_test_tracing();
    install_test_runtime();

    let mut eval = crate::test_utils::new_context();
    let current = eval
        .edit
        .buffers
        .current_buffer_id()
        .expect("current buffer");
    let before_sym = neovm_value::intern::intern("before-change-functions");
    eval.obarray_mut()
        .set_symbol_value("combine-after-change-calls", Value::T);
    eval.obarray_mut()
        .set_symbol_value("before-change-functions", Value::NIL);
    eval.set_buffer_local_binding_by_id(
        current,
        before_sym,
        Value::list(vec![Value::T, Value::symbol("syntax-ppss-flush-cache")]),
    )
    .expect("install canonical before-change-functions shape");

    assert_eq!(
        BeforeChangeSpecialFunction::SyntaxPpssFlushCache.name(),
        "syntax-ppss-flush-cache"
    );
    assert!(combine_after_change_calls_active(&eval));

    eval.set_buffer_local_binding_by_id(
        current,
        before_sym,
        Value::list(vec![
            Value::T,
            Value::symbol(neovm_value::intern::make_uninterned_symbol(
                "syntax-ppss-flush-cache",
            )),
        ]),
    )
    .expect("install uninterned same-name before-change function");

    assert!(!combine_after_change_calls_active(&eval));
}

#[test]
fn translate_region_accepts_real_char_table_translation_table() {
    crate::test_utils::init_test_tracing();
    install_test_runtime();

    let mut eval = crate::test_utils::new_context();
    let current = eval
        .edit
        .buffers
        .current_buffer_id()
        .expect("current buffer");
    eval.edit
        .buffers
        .insert_into_buffer(current, "abc")
        .expect("insert test text");

    let table = Value::make_char_table(Value::symbol("translation-table"), Value::NIL, 0);
    crate::emacs_core::chartable::builtin_set_char_table_range(
        &[table, Value::fixnum('b' as i64), Value::fixnum('x' as i64)],
        None,
    )
    .expect("set translation table entry");

    let changed =
        builtin_translate_region_internal(&mut eval, Value::fixnum(1), Value::fixnum(4), table)
            .expect("translate region through real char-table");

    assert_eq!(changed, Value::fixnum(1));
    let buf = eval.edit.buffers.get(current).expect("current buffer");
    assert_eq!(buf.buffer_string(), "axc");
}

#[test]
fn translate_region_keeps_point_char_position_when_char_grows() {
    // GNU translates one character at a time via `replace_range`, which moves
    // point only by the *character* delta of replacements ending at or before
    // point.  A char->char translation preserves the character count, so point
    // stays at the same character position even when the byte length grows.
    //
    // Oracle (GNU Emacs):
    //   (let ((tt (make-translation-table '((?a . ?é)))))
    //     (with-temp-buffer (insert "aaaa") (goto-char N)
    //       (translate-region (point-min) (point-max) tt)
    //       (list (point) (buffer-string))))
    //   N=1 => (1 "éééé")  N=2 => (2 "éééé")
    //   N=3 => (3 "éééé")  N=5 => (5 "éééé")
    crate::test_utils::init_test_tracing();
    install_test_runtime();

    // `?a` (1 byte) -> `?é` (2 bytes in multibyte text): a growing char->char
    // translation.  Point must keep its character position for every starting
    // point.
    for point_char in [1usize, 2, 3, 5] {
        let mut eval = crate::test_utils::new_context();
        let current = eval
            .edit
            .buffers
            .current_buffer_id()
            .expect("current buffer");
        eval.edit
            .buffers
            .insert_into_buffer(current, "aaaa")
            .expect("insert test text");
        {
            let buf = eval.edit.buffers.get_mut(current).expect("buffer");
            assert!(buf.get_multibyte(), "default buffer must be multibyte");
            // 1-based lisp char N for all-ASCII text is the 0-based byte N-1.
            buf.goto_emacs_byte_pos(neovm_edit::buffer::EmacsBytePos::new(point_char - 1));
        }

        let table = Value::make_char_table(Value::symbol("translation-table"), Value::NIL, 0);
        crate::emacs_core::chartable::builtin_set_char_table_range(
            &[table, Value::fixnum('a' as i64), Value::fixnum('é' as i64)],
            None,
        )
        .expect("set translation table entry");

        let changed =
            builtin_translate_region_internal(&mut eval, Value::fixnum(1), Value::fixnum(5), table)
                .expect("translate region");
        assert_eq!(changed, Value::fixnum(4));

        let buf = eval.edit.buffers.get(current).expect("buffer");
        assert_eq!(buf.buffer_string(), "éééé");
        assert_eq!(
            buf.point_lisp_char_pos().as_i64(),
            point_char as i64,
            "point char position must be preserved for goto-char {point_char}"
        );
    }
}

#[test]
fn translate_region_advances_point_by_char_delta_for_growing_vector() {
    // A vector translation `?a -> [?x ?y]` grows each source character into two
    // characters.  GNU advances point by the cumulative character delta of all
    // replacements ending at or before point.
    //
    // Oracle (GNU Emacs):
    //   (let ((tt (make-char-table 'translation-table)))
    //     (aset tt ?a (vector ?x ?y))
    //     (with-temp-buffer (insert "aaaa") (goto-char N)
    //       (translate-region (point-min) (point-max) tt)
    //       (list (point) (buffer-string))))
    //   N=1 => (1 "xyxyxyxy")  N=2 => (3 "xyxyxyxy")
    //   N=3 => (5 "xyxyxyxy")  N=5 => (9 "xyxyxyxy")
    crate::test_utils::init_test_tracing();
    install_test_runtime();

    for (point_char, expected_point) in [(1usize, 1i64), (2, 3), (3, 5), (5, 9)] {
        let mut eval = crate::test_utils::new_context();
        let current = eval
            .edit
            .buffers
            .current_buffer_id()
            .expect("current buffer");
        eval.edit
            .buffers
            .insert_into_buffer(current, "aaaa")
            .expect("insert test text");
        {
            let buf = eval.edit.buffers.get_mut(current).expect("buffer");
            buf.goto_emacs_byte_pos(neovm_edit::buffer::EmacsBytePos::new(point_char - 1));
        }

        let table = Value::make_char_table(Value::symbol("translation-table"), Value::NIL, 0);
        let replacement =
            Value::make_vector(vec![Value::fixnum('x' as i64), Value::fixnum('y' as i64)]);
        crate::emacs_core::chartable::builtin_set_char_table_range(
            &[table, Value::fixnum('a' as i64), replacement],
            None,
        )
        .expect("set translation table vector entry");

        let changed =
            builtin_translate_region_internal(&mut eval, Value::fixnum(1), Value::fixnum(5), table)
                .expect("translate region");
        assert_eq!(changed, Value::fixnum(8));

        let buf = eval.edit.buffers.get(current).expect("buffer");
        assert_eq!(buf.buffer_string(), "xyxyxyxy");
        assert_eq!(
            buf.point_lisp_char_pos().as_i64(),
            expected_point,
            "point must advance by char delta for goto-char {point_char}"
        );
    }
}

#[test]
fn translate_region_clamps_point_inside_shrinking_multi_char_source() {
    // Multi-character source translation `([?a ?b ?c ?d] . ?X)` consumes 4
    // characters and produces 1.  When point falls strictly inside a consumed
    // span, GNU's `replace_range` clamps it to the end of the replacement
    // (`adjust_point (from + inschars - PT)`); when the span ends at or before
    // point, point shifts by the net character delta.
    //
    // Oracle (GNU Emacs), buffer "abcdabcd":
    //   (let ((tt (make-char-table 'translation-table)))
    //     (aset tt ?a (list (cons (vector ?a ?b ?c ?d) ?X)))
    //     (with-temp-buffer (insert "abcdabcd") (goto-char N)
    //       (translate-region (point-min) (point-max) tt)
    //       (point)))
    //   N=1 => 1  N=2..5 => 2  N=6..9 => 3   (buffer becomes "XX")
    crate::test_utils::init_test_tracing();
    install_test_runtime();

    for (point_char, expected_point) in [
        (1usize, 1i64),
        (2, 2),
        (3, 2),
        (4, 2),
        (5, 2),
        (6, 3),
        (7, 3),
        (8, 3),
        (9, 3),
    ] {
        let mut eval = crate::test_utils::new_context();
        let current = eval
            .edit
            .buffers
            .current_buffer_id()
            .expect("current buffer");
        eval.edit
            .buffers
            .insert_into_buffer(current, "abcdabcd")
            .expect("insert test text");
        {
            let buf = eval.edit.buffers.get_mut(current).expect("buffer");
            buf.goto_emacs_byte_pos(neovm_edit::buffer::EmacsBytePos::new(point_char - 1));
        }

        let table = Value::make_char_table(Value::symbol("translation-table"), Value::NIL, 0);
        let from_vector = Value::make_vector(vec![
            Value::fixnum('a' as i64),
            Value::fixnum('b' as i64),
            Value::fixnum('c' as i64),
            Value::fixnum('d' as i64),
        ]);
        let entry = Value::list(vec![Value::cons(from_vector, Value::fixnum('X' as i64))]);
        crate::emacs_core::chartable::builtin_set_char_table_range(
            &[table, Value::fixnum('a' as i64), entry],
            None,
        )
        .expect("set translation table multi-char entry");

        let changed =
            builtin_translate_region_internal(&mut eval, Value::fixnum(1), Value::fixnum(9), table)
                .expect("translate region");
        assert_eq!(changed, Value::fixnum(2));

        let buf = eval.edit.buffers.get(current).expect("buffer");
        assert_eq!(buf.buffer_string(), "XX");
        assert_eq!(
            buf.point_lisp_char_pos().as_i64(),
            expected_point,
            "point must match GNU for goto-char {point_char}"
        );
    }
}

/// `buffer-substring-no-properties` now takes its character count from the
/// positions it already resolved instead of re-walking the copied bytes, so
/// the count has to be right for every shape of multibyte text: pure ASCII,
/// multi-byte characters, a region that starts and ends mid-buffer, reversed
/// arguments, an empty region, and a narrowed buffer.
#[test]
fn buffer_substring_no_properties_reports_the_right_length_for_multibyte_text() {
    crate::test_utils::init_test_tracing();
    let mut ev = crate::test_utils::new_context();
    // Mixed widths: ASCII, 2-byte, 3-byte and 4-byte characters.
    ev.eval_str(
        "(progn (set-buffer (get-buffer-create \"substr-probe\"))
                (insert \"abcé日本語x😀z\"))",
    )
    .expect("fill the probe buffer");

    for expr in [
        "(buffer-substring-no-properties (point-min) (point-max))",
        "(buffer-substring-no-properties 4 8)",
        "(buffer-substring-no-properties 8 4)",
        "(buffer-substring-no-properties 3 3)",
        "(buffer-substring-no-properties (point-min) 5)",
    ] {
        let got = neovm_eval::emacs_core::print::format_eval_result(&ev.eval_str(expr));
        // `length` walks the string's own character count, so it disagrees
        // with the bytes exactly when the cached count is wrong.
        let len = neovm_eval::emacs_core::print::format_eval_result(
            &ev.eval_str(&format!("(length {expr})")),
        );
        let via_chars = neovm_eval::emacs_core::print::format_eval_result(
            &ev.eval_str(&format!("(length (append {expr} nil))")),
        );
        assert_eq!(
            len, via_chars,
            "{expr}: stored length disagrees with the characters ({got})"
        );
    }

    // Narrowing moves point-min/point-max; the count must follow.
    let narrowed = neovm_eval::emacs_core::print::format_eval_result(&ev.eval_str(
        "(progn (narrow-to-region 4 9)
                (let ((s (buffer-substring-no-properties (point-min) (point-max))))
                  (prog1 (list (length s) (length (append s nil))) (widen))))",
    ));
    let parts: Vec<&str> = narrowed
        .trim_start_matches("OK (")
        .trim_end_matches(')')
        .split(' ')
        .collect();
    assert_eq!(parts.len(), 2, "narrowed probe returned {narrowed}");
    assert_eq!(
        parts[0], parts[1],
        "narrowed: stored length disagrees ({narrowed})"
    );
}

fn install_test_runtime() {
    // Tagged heap is auto-created in test mode; no manual setup needed.
}

#[test]
fn translate_region_keeps_properties_markers_and_overlays_like_gnu() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(let ((up (make-string 128 0)) (tab (make-char-table 'translation-table)) (log nil) r)
  (dotimes (i 128) (aset up i i))
  (aset up ?b ?B) (aset up ?d ?D)
  (set-char-table-range tab ?b ?é) (set-char-table-range tab ?c [?x ?y ?z]) (set-char-table-range tab ?e '(([?e ?f] . ?_)))
  (dolist (table (list up tab))
    (with-temp-buffer
      (buffer-enable-undo)
      (insert "abcdefg") (put-text-property 1 5 'face 'bold) (put-text-property 5 8 'face 'italic)
      (undo-boundary)
      (let ((markers (mapcar #'copy-marker '(1 2 3 4 5 6 7 8))) (late (copy-marker 3 t)) (o (make-overlay 2 4)) (p (make-overlay 4 8)))
        (goto-char 4)
        (add-hook 'before-change-functions (lambda (b e) (push (list 'b b e) log)) nil t)
        (add-hook 'after-change-functions (lambda (b e l) (push (list 'a b e l) log)) nil t)
        (push (list (translate-region 1 8 table) (buffer-string) (point) (mapcar #'marker-position markers) (marker-position late)
                    (overlay-start o) (overlay-end o) (overlay-start p) (overlay-end p) (nreverse log)
                    (seq-take-while #'identity buffer-undo-list))
              r)
        (setq log nil)
        (undo-boundary)
        (primitive-undo 2 buffer-undo-list)
        (push (buffer-string) r))))
  (nreverse r))"#,
    );
    assert_eq!(
        result,
        r#"OK ((2 #("aBcDefg" 0 4 (face bold) 4 7 (face italic)) 4 (1 2 3 4 5 6 7 8) 3 2 4 4 8 ((b 1 8) (a 2 3 1) (a 4 5 1)) ((4 . 5) (#("d" 0 1 (face bold)) . 4) (2 . 3) (#("b" 0 1 (face bold)) . 2) 8)) #("abcdefg" 0 1 (face bold) 1 2 (face bold) 2 3 (face bold) 3 4 (face bold) 4 7 (face italic)) (5 #("aéxyzd_g" 0 1 (face bold) 5 6 (face bold) 7 8 (face italic)) 6 (1 2 3 6 7 7 8 9) 3 2 6 6 9 ((b 4 5) (a 4 4 1) (b 4 4) (a 4 5 0) (b 2 3) (a 2 2 1) (b 2 2) (a 2 3 0) (b 1 8) (b 2 3) (a 2 3 1) (b 3 4) (a 3 6 1) (b 7 9) (a 7 8 2)) ((#("ef" 0 2 (face italic)) . 7) (9 . 10) (#("c" 0 1 (face bold)) . -3) (4 . 7) (#("b" 0 1 (face bold)) . 2) (3 . 4) 8)) #("abcdefg" 0 1 (face bold) 1 2 (face bold) 2 3 (face bold) 3 4 (face bold) 4 6 (face italic) 6 7 (face italic)))"#
    );
}

#[test]
fn translate_region_leaves_latin_characters_a_byte_table_does_not_change() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(let ((bytes (apply #'unibyte-string (number-sequence 0 255))))
  (mapcar (lambda (change)
            (let ((table (copy-sequence bytes)))
              (pcase-dolist (`(,from . ,to) change) (aset table from to))
              (mapcar (lambda (multibyte)
                        (with-temp-buffer
                          (set-buffer-multibyte multibyte)
                          (insert "xa\u00e9\240\351b")
                          (list (translate-region 1 (point-max) table) (append (buffer-string) nil))))
                      '(t nil))))
          '(nil ((?a . ?b)) ((?a . #xe9)) ((#xe9 . #xe8)) ((#xe9 . ?e) (?b . #xa0)))))"#,
    );
    assert_eq!(
        result,
        "OK (((0 (120 97 233 4194208 4194281 98)) (0 (120 97 233 160 233 98))) ((1 (120 98 233 4194208 4194281 98)) (1 (120 98 233 160 233 98))) ((1 (120 4194281 233 4194208 4194281 98)) (1 (120 233 233 160 233 98))) ((1 (120 97 4194280 4194208 4194281 98)) (2 (120 97 232 160 232 98))) ((2 (120 97 101 4194208 4194281 4194208)) (3 (120 97 101 160 101 160))))"
    );
}

#[test]
fn inhibit_read_only_text_property_allows_a_change_of_a_read_only_buffer() {
    // Values from GNU Emacs 31: all the text that changes needs the property.
    let form = r#"(mapcar
      (lambda (change)
        (with-temp-buffer
          (insert (propertize "12345" 'inhibit-read-only t) "6789")
          (goto-char 1)
          (setq buffer-read-only t)
          (condition-case err
              (progn (funcall change)
                     (buffer-substring-no-properties 1 (point-max)))
            (error (list (car err) (bufferp (cadr err)))))))
      (list (lambda () (insert "x"))
            (lambda () (goto-char 6) (insert "x"))
            (lambda () (delete-region 2 4))
            (lambda () (delete-region 4 8))
            (lambda () (delete-region 7 8))
            (lambda () (upcase-region 7 8))
            (lambda () (indent-to 3))
            (lambda () (subst-char-in-region 1 10 ?2 ?z))
            (lambda () (subst-char-in-region 1 10 ?7 ?z))
            (lambda () (call-interactively (lambda () (interactive "*") (insert "y"))))
            (lambda () (goto-char 7) (call-interactively (lambda () (interactive "*"))))
            (lambda () (replace-region-contents 6 8 "x"))
            (lambda () (erase-buffer))))"#;
    assert_eq!(
        crate::test_utils::runtime_startup_eval_one(form),
        r#"OK ("x123456789" (buffer-read-only t) "1456789" (buffer-read-only t) (buffer-read-only t) (buffer-read-only t) "   123456789" (buffer-read-only t) (buffer-read-only t) "y123456789" (buffer-read-only t) (buffer-read-only t) (buffer-read-only t))"#
    );
}

#[test]
fn edits_refuse_read_only_text_after_the_undo_hook() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(mapcar (lambda (edit)
          (cons (car edit) (mapcar (lambda (how)
          (with-temp-buffer
            (insert "one two three")
            (buffer-enable-undo)
            (goto-char 6)
            (set-match-data '(6 7))
            (if (eq how 'text)
                (put-text-property 5 8 'read-only 'no)
              (setq buffer-read-only t))
            (let* ((calls 0)
                   (old (symbol-function 'undo-auto--undoable-change)))
              (unwind-protect
                  (progn
                    (fset 'undo-auto--undoable-change
                          (lambda () (setq calls (1+ calls))))
                    (condition-case e
                        (apply edit)
                      (error (list (car e) (if (bufferp (cadr e)) 'buffer (cadr e)) (cddr e) calls))))
                (fset 'undo-auto--undoable-change old)))))
           '(text buffer))))
        '((delete-region 6 7) (delete-and-extract-region 6 7) (delete-char 1) (delete-char -1)
          (insert "x") (upcase-region 5 8) (upcase-word 1) (capitalize-region 5 8) (erase-buffer)
          (replace-match "x") (transpose-regions 1 2 6 7) (indent-to 20)
          (put-text-property 6 7 face bold) (delete-region 7 7) (upcase-region 6 6)
          (move-to-column 40 t) (barf-if-buffer-read-only)
          (call-interactively (lambda () (interactive "*") nil))))"#,
    );
    assert_eq!(
        result,
        "OK ((delete-region (text-read-only nil nil 1) (buffer-read-only buffer nil 0)) (delete-and-extract-region (text-read-only nil nil 1) (buffer-read-only buffer nil 0)) (delete-char (text-read-only nil nil 1) (buffer-read-only buffer nil 0)) (delete-char (text-read-only nil nil 1) (buffer-read-only buffer nil 0)) (insert (text-read-only nil nil 1) (buffer-read-only buffer nil 0)) (upcase-region (text-read-only nil nil 1) (buffer-read-only buffer nil 0)) (upcase-word (text-read-only nil nil 1) (buffer-read-only buffer nil 0)) (capitalize-region (text-read-only nil nil 1) (buffer-read-only buffer nil 0)) (erase-buffer (text-read-only nil nil 1) (buffer-read-only buffer nil 0)) (replace-match (text-read-only nil nil 1) (buffer-read-only buffer nil 0)) (transpose-regions (text-read-only nil nil 1) (buffer-read-only buffer nil 0)) (indent-to (text-read-only nil nil 1) (buffer-read-only buffer nil 0)) (put-text-property (text-read-only nil nil 1) (buffer-read-only buffer nil 0)) (delete-region nil nil) (upcase-region nil nil) (move-to-column 40 (buffer-read-only buffer nil 0)) (barf-if-buffer-read-only nil (buffer-read-only buffer nil 0)) (call-interactively nil (buffer-read-only buffer nil 0)))"
    );
}
