//! `set-window-configuration` gives a restored window whose saved buffer was
//! killed a live buffer from `other_buffer_safely`.  When that call signals,
//! the saved tree is installed already.  GNU signals out of the middle of its
//! restore loop and leaves such a window with no buffer
//! (src/window.c:7971); Neomacs shows a live buffer there first, so this is a
//! Neomacs invariant test, not an oracle row.

#[test]
fn set_window_configuration_leaves_no_window_on_a_dead_buffer_when_the_substitute_signals() {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::new_context();
    neovm_display::test_support::window_deletion::define_test_delete_window(&mut eval);
    let result = eval.eval_str(
        r#"(progn
  (setq wk-keep (get-buffer-create "wk-keep"))
  (setq wk-gone (get-buffer-create "wk-gone"))
  (set-window-buffer (selected-window) wk-keep)
  (set-buffer wk-keep)
  (let ((tail (buffer-list)))
    (while tail
      (let ((buffer (car tail)))
        (if (or (eq buffer wk-keep) (eq buffer wk-gone)
                (eq (aref (buffer-name buffer) 0) ?\s))
            nil
          (kill-buffer buffer)))
      (setq tail (cdr tail))))
  (setq wk-w2 (let* ((old (selected-window))
                     (size (/ (window-pixel-height old) 2)))
                (set-window-new-pixel old (- (window-pixel-height old) size))
                (split-window-internal old size nil nil)))
  (set-window-buffer wk-w2 wk-gone)
  (setq wk-cfg (current-window-configuration))
  (test-delete-window wk-w2)
  (kill-buffer wk-gone)
  (fset 'get-scratch-buffer-create (lambda () nil))
  (setq initial-major-mode (lambda () (signal 'error '("mode-boom"))))
  (list (condition-case e (set-window-configuration wk-cfg) (error e))
        (length (window-list))
        (mapcar (lambda (w) (buffer-live-p (window-buffer w))) (window-list))
        (buffer-name (window-buffer wk-w2))))"#,
    );
    assert_eq!(
        crate::emacs_core::format_eval_result(&result),
        r#"OK ((error "mode-boom") 2 (t t) "*scratch*")"#
    );
}

/// What a window shows after its saved buffer was killed and AWAY took the
/// window off the frame while it showed `wk-other`.
fn restored_after(away: &str) -> String {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::new_context();
    neovm_display::test_support::window_deletion::define_test_delete_window(&mut eval);
    let result = eval.eval_str(&format!(
        r#"(progn
  (setq wk-w1 (selected-window))
  (setq wk-single (current-window-configuration))
  (setq wk-gone (get-buffer-create "wk-gone"))
  (setq wk-other (get-buffer-create "wk-other"))
  (save-current-buffer (set-buffer wk-other) (insert "0123456789"))
  (setq wk-w2 (let* ((old (selected-window))
                     (size (/ (window-pixel-height old) 2)))
                (set-window-new-pixel old (- (window-pixel-height old) size))
                (split-window-internal old size nil nil)))
  (set-window-buffer wk-w2 wk-gone)
  (setq wk-cfg (current-window-configuration))
  (set-window-buffer wk-w2 wk-other)
  (set-window-point wk-w2 4)
  {away}
  (kill-buffer wk-gone)
  (setq wk-reported nil)
  (setq window-restore-killed-buffer-windows
        (lambda (_frame windows _kind) (setq wk-reported windows)))
  (set-window-configuration wk-cfg)
  (list (eq (window-buffer wk-w2) wk-other)
        (window-point wk-w2)
        (mapcar (lambda (entry) (nth 5 entry)) wk-reported)))"#
    ));
    crate::emacs_core::format_eval_result(&result)
}

#[test]
fn a_window_deleted_with_others_gets_its_last_buffer_back() {
    assert_eq!(
        restored_after("(delete-other-windows-internal wk-w1)"),
        "OK (t 4 (t))"
    );
    assert_eq!(
        restored_after("(set-window-configuration wk-single)"),
        "OK (t 4 (t))"
    );
}

#[test]
fn a_window_that_gets_its_last_buffer_back_has_the_point_of_the_buffer() {
    assert_eq!(
        restored_after(
            "(delete-other-windows-internal wk-w1)
             (save-current-buffer (set-buffer wk-other) (goto-char 8))"
        ),
        "OK (t 8 (t))"
    );
}

#[test]
fn a_window_deleted_alone_or_with_a_dead_last_buffer_gets_a_substitute() {
    assert_eq!(
        restored_after("(test-delete-window wk-w2)"),
        "OK (t 1 (nil))"
    );
    assert_eq!(
        restored_after(
            "(get-buffer-create \"wk-spare\")
             (delete-other-windows-internal wk-w1) (kill-buffer wk-other)"
        ),
        "OK (nil 1 (nil))"
    );
}

#[test]
fn windows_on_one_buffer_restored_in_place_share_its_point() {
    assert_eq!(
        restored_after("(set-window-buffer wk-w1 wk-other) (set-window-point wk-w1 9)"),
        "OK (t 9 (t))"
    );
}

#[test]
fn a_window_deleted_with_others_remembers_its_buffer() {
    assert_eq!(
        restored_after(
            "(delete-other-windows-internal wk-w1)
             (setq wk-old (window-old-buffer wk-w2))
             (signal 'error (list (or (eq wk-old t) (eq wk-old wk-other))))"
        ),
        "ERR (error (t))"
    );
}
