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
