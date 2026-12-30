//! `kill-buffer` asks before it drops changes that are not in the file.

#[test]
fn kill_buffer_asks_about_unsaved_changes_and_the_auto_save_file() {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::runtime_startup_context();
    eval.assign("noninteractive", crate::emacs_core::value::Value::NIL);
    let result = eval.eval_str(
        r#"(let ((dir (make-temp-file "kill-buffer" t)) log)
  (fset 'yes-or-no-p (lambda (prompt) (push prompt log) t))
  (unwind-protect
      (mapcar
       (lambda (case)
         (let* ((answer (nth 0 case))
                (kill-buffer-delete-auto-save-files (nth 4 case))
                (buffer (if (nth 2 case)
                            (find-file-noselect (expand-file-name "f" dir))
                          (generate-new-buffer "kill")))
                auto-save)
           (setq log nil)
           (fset 'kill-buffer--possibly-save
                 (lambda (b)
                   (push 'asked log)
                   (when (eq answer 'save)
                     (with-current-buffer b (set-buffer-modified-p nil)))
                   answer))
           (with-current-buffer buffer
             (auto-save-mode 1)
             (insert "x")
             (setq auto-save buffer-auto-save-file-name)
             (do-auto-save t t)
             (unless (nth 1 case) (set-buffer-modified-p nil)))
           (prog1 (list (let ((executing-kbd-macro (nth 3 case)))
                          (kill-buffer buffer))
                        (buffer-live-p buffer) (file-exists-p auto-save)
                        (reverse log))
             (when (buffer-live-p buffer)
               (with-current-buffer buffer (set-buffer-modified-p nil))
               (kill-buffer buffer))
             (ignore-errors (delete-file auto-save)))))
       '((nil t t nil nil) (t t t nil nil) (t nil t nil nil) (t t nil nil nil)
         (nil t t [?x] nil) (t t t nil t) (save t t nil t) (nil t t nil t)))
    (delete-directory dir t)))"#,
    );
    assert_eq!(
        crate::emacs_core::format_eval_result(&result),
        "OK ((nil t t (asked)) (t nil t (asked)) (t nil t nil) (t nil t nil) \
         (t nil t nil) (t nil nil (asked \"Delete auto-save file? \")) \
         (t nil t (asked)) (nil t t (asked)))"
    );
}
