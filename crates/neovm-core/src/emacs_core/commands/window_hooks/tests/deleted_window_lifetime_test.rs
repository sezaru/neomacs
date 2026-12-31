//! How long the parameters of a window deleted from a living frame last.

fn eval(form: &str) -> String {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::new_context();
    neovm_display::test_support::window_deletion::define_test_delete_window(&mut eval);
    let result = eval.eval_str(
        r#"(progn
  (setq dw-split (lambda ()
                   (let* ((old (selected-window))
                          (size (/ (window-pixel-height old) 2)))
                     (set-window-new-pixel old (- (window-pixel-height old) size))
                     (split-window-internal old size nil nil))))
  (setq dw-weak (make-hash-table :test 'eq :weakness 'key)))"#,
    );
    assert!(result.is_ok());
    crate::emacs_core::format_eval_result(&eval.eval_str(form))
}

#[test]
fn a_deleted_window_nobody_holds_is_freed_with_its_parameters() {
    assert_eq!(
        eval(
            r#"(progn
  (let ((i 0))
    (while (< i 5)
      (let ((window (funcall dw-split))
            (buffer (get-buffer-create (concat "dw" (number-to-string i)))))
        (set-window-parameter window 'shown (list window buffer))
        (puthash window t dw-weak)
        (puthash buffer t dw-weak)
        (test-delete-window window)
        (kill-buffer buffer))
      (setq i (1+ i))))
  (let ((before (hash-table-count dw-weak)))
    (garbage-collect)
    (garbage-collect)
    (list before (< (hash-table-count dw-weak) 4))))"#
        ),
        "OK (10 t)"
    );
}

#[test]
fn a_deleted_window_somebody_holds_keeps_its_parameters() {
    assert_eq!(
        eval(
            r#"(progn
  (setq dw-held (funcall dw-split))
  (set-window-parameter dw-held 'mark (list "held"))
  (test-delete-window dw-held)
  (garbage-collect)
  (list (window-live-p dw-held) (window-parameter dw-held 'mark)))"#
        ),
        r#"OK (nil ("held"))"#
    );
}

#[test]
fn a_window_restored_from_a_configuration_keeps_its_parameters() {
    assert_eq!(
        eval(
            r#"(progn
  (let ((window (funcall dw-split)))
    (set-window-parameter window 'mark (list "saved"))
    (setq dw-configuration (current-window-configuration))
    (test-delete-window window))
  (garbage-collect)
  (garbage-collect)
  (let ((windows (length (window-list))))
    (set-window-configuration dw-configuration)
    (list windows
          (mapcar (lambda (window) (window-parameter window 'mark))
                  (window-list)))))"#
        ),
        r#"OK (1 (nil ("saved")))"#
    );
}

#[test]
fn a_window_deleted_by_a_configuration_is_still_a_window() {
    assert_eq!(
        eval(
            r#"(let ((configuration (current-window-configuration))
       (window (funcall dw-split)))
  (set-window-parameter window 'mark (list "gone"))
  (set-window-configuration configuration)
  (garbage-collect)
  (list (windowp window) (window-valid-p window)
        (window-parameter window 'mark) (window-buffer window)))"#
        ),
        r#"OK (t nil ("gone") nil)"#
    );
}

#[test]
fn windows_deleted_by_configurations_are_freed() {
    assert_eq!(
        eval(
            r#"(progn
  (let ((i 0))
    (while (< i 10)
      (let ((configuration (current-window-configuration)))
        (puthash (funcall dw-split) t dw-weak)
        (set-window-configuration configuration))
      (setq i (1+ i))))
  (garbage-collect)
  (garbage-collect)
  (< (hash-table-count dw-weak) 3))"#
        ),
        "OK t"
    );
}

#[test]
fn a_window_that_came_back_is_held_by_its_frame() {
    assert_eq!(
        eval(
            r#"(progn
  (let ((window (funcall dw-split)))
    (setq dw-configuration (current-window-configuration))
    (test-delete-window window)
    (set-window-configuration dw-configuration)
    (setq dw-configuration nil)
    (puthash window t dw-weak))
  (garbage-collect)
  (garbage-collect)
  (hash-table-count dw-weak))"#
        ),
        "OK 1"
    );
}
