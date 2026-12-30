//! Where the output of a child process goes, and what the child receives.

fn eval(src: &str) -> String {
    crate::test_utils::init_test_tracing();
    crate::test_utils::runtime_startup_eval_one(src)
}

#[test]
fn call_process_keeps_output_and_errors_in_the_order_written_like_gnu() {
    let src = r#"(let* ((folder (file-name-as-directory (make-temp-file "outputs" t)))
       (default-directory folder)
       (contents (lambda (name)
                   (with-temp-buffer (insert-file-contents name) (buffer-string))))
       (run (lambda (destination)
              (with-temp-buffer
                (call-process "sh" nil destination nil
                              "-c" "echo 1; echo 2 >&2; echo 3; echo 4 >&2")
                (buffer-string)))))
  (unwind-protect
      (mapcar
       (lambda (text) (apply #'concat (split-string text)))
       (list (funcall run t)
             (funcall run '(t t))
             (funcall run '(t nil))
             (funcall run '(t "errors")) (funcall contents "errors")
             (funcall run '(nil "errors")) (funcall contents "errors")
             (funcall run '(:file "both")) (funcall contents "both")
             (funcall run '((:file "out") nil)) (funcall contents "out")
             (funcall run '((:file "out") "errors"))
             (funcall contents "out") (funcall contents "errors")
             (with-temp-buffer
               (insert "0\n")
               (call-process-region (point-min) (point-max) "sh" t t nil
                                    "-c" "cat; echo 1 >&2; echo 2")
               (buffer-string))))
    (delete-directory folder t)))"#;
    assert_eq!(
        eval(src),
        concat!(
            r#"OK ("1234" "1234" "13" "13" "24" "" "24" "" "1234" "" "13" "" "13" "24" "#,
            r#""012")"#
        )
    );
}

#[test]
fn call_process_does_not_wait_for_background_processes_without_a_buffer_like_gnu() {
    let src = r#"(let* ((default-directory temporary-file-directory)
       (started (float-time)))
  (dolist (destination '(nil (nil nil) (:file "/dev/null") (nil "/dev/null")))
    (call-process "sh" nil destination nil "-c" "sleep 30 &"))
  (< (- (float-time) started) 25))"#;
    assert_eq!(eval(src), "OK t");
}

#[test]
fn call_process_opens_output_files_before_the_program_starts_like_gnu() {
    let src = r#"(let* ((folder (file-name-as-directory (make-temp-file "outputs" t)))
       (default-directory folder)
       (failure (lambda (program destination)
                  (condition-case err
                      (call-process program nil destination nil "-c" "echo 1 > ran")
                    (error (list (car err) (nth 1 err) (nth 2 err)
                                 (and (nth 3 err)
                                      (file-relative-name (nth 3 err) folder))))))))
  (unwind-protect
      (list (funcall failure "sh" '(:file "missing/out"))
            (funcall failure "sh" '(t "missing/errors"))
            (funcall failure "sh" '(0 "missing/errors"))
            (funcall failure "sh" '((:file "out") "missing/errors"))
            (file-exists-p "out")
            (file-exists-p "ran")
            (car (funcall failure "no-such-program" '(:file "never")))
            (file-exists-p "never"))
    (delete-directory folder t)))"#;
    assert_eq!(
        eval(src),
        concat!(
            r#"OK ((file-missing "Opening process output file" "No such file or directory" "missing/out")"#,
            r#" (file-missing "Cannot redirect stderr" "No such file or directory" "missing/errors")"#,
            r#" (file-missing "Cannot redirect stderr" "No such file or directory" "missing/errors")"#,
            r#" (file-missing "Cannot redirect stderr" "No such file or directory" "missing/errors")"#,
            r#" t nil file-missing nil)"#
        )
    );
}
