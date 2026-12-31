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

#[test]
fn child_processes_receive_text_in_the_coding_system_for_sending_like_gnu() {
    let src = r#"(let* ((coding-system-for-read 'no-conversion)
       (text "a\u00e9\u65e5\n")
       (arguments (lambda ()
                    (with-temp-buffer
                      (call-process "printf" nil t nil "%s" text)
                      (buffer-string))))
       (input (lambda ()
                (with-temp-buffer
                  (insert text)
                  (call-process-region (point-min) (point-max) "cat" t t)
                  (buffer-string))))
       (process (lambda (coding)
                  (with-temp-buffer
                    (let ((process (make-process :name "p" :buffer (current-buffer)
                                                 :command (list "printf" "%s" text)
                                                 :connection-type 'pipe
                                                 :sentinel #'ignore :coding coding)))
                      (while (accept-process-output process 1)))
                    (buffer-string))))
       (all (lambda (coding)
              (mapcar (lambda (output) (string-to-list (string-to-unibyte output)))
                      (list (funcall arguments) (funcall input)
                            (funcall process coding))))))
  (list
   (mapcar (lambda (coding)
             (let ((coding-system-for-write coding)) (funcall all nil)))
           '(windows-1252 iso-8859-15-dos gbk utf-16le utf-8-dos nil))
   (let ((default-process-coding-system '(utf-8 . gbk-dos))) (funcall all nil))
   (let ((process-coding-system-alist
          '(("printf" . (nil . gbk)) ("cat" . (nil . euc-jp)))))
     (funcall all nil))
   (let ((coding-system-for-write 'latin-1)
         (last-coding-system-used 'unset))
     (call-process "true" nil nil nil text)
     last-coding-system-used)))"#;
    assert_eq!(
        eval(src),
        concat!(
            "OK ((",
            "((97 233 32 10) (97 233 32 10) (97 233 32 10))",
            " ((97 233 32 13 10) (97 233 32 13 10) (97 233 32 13 10))",
            " ((97 168 166 200 213 10) (97 168 166 200 213 10) (97 168 166 200 213 10))",
            " ((97 195 169 230 151 165 10) (97 0 233 0 229 101 10 0) (97))",
            " ((97 195 169 230 151 165 13 10) (97 195 169 230 151 165 13 10)",
            " (97 195 169 230 151 165 13 10))",
            " ((97 195 169 230 151 165 10) (97 195 169 230 151 165 10)",
            " (97 195 169 230 151 165 10)))",
            " ((97 168 166 200 213 13 10) (97 168 166 200 213 13 10) (97 168 166 200 213 13 10))",
            " ((97 168 166 200 213 10) (97 143 171 177 198 252 10) (97 168 166 200 213 10))",
            " unset)"
        )
    );
}

#[test]
fn process_arguments_end_at_the_first_nul_byte_like_gnu() {
    let src = r#"(list
  (with-temp-buffer
    (call-process "printf" nil t nil "%s|" "a\0b" "c")
    (buffer-string))
  (with-temp-buffer
    (let ((process (make-process :name "p" :buffer (current-buffer)
                                 :command '("printf" "%s|" "a\0b" "c")
                                 :sentinel #'ignore)))
      (while (accept-process-output process 1)))
    (buffer-string)))"#;
    assert_eq!(eval(src), r#"OK ("a|c|" "a|c|")"#);
}

#[test]
fn unconverted_process_output_is_a_unibyte_string_like_gnu() {
    let src = r#"(list
   (mapcar (lambda (coding)
             (let* ((seen "")
                    (process (make-process :name "p" :command '("printf" "a\\351\\n")
                                           :connection-type 'pipe
                                           :sentinel #'ignore :coding coding
                                           :filter (lambda (_ text)
                                                     (setq seen (concat seen text))))))
               (while (accept-process-output process 1))
               (list (multibyte-string-p seen) (string-to-list seen))))
           '(raw-text raw-text-unix no-conversion latin-1 utf-8))
   (with-temp-buffer
     (let ((process (make-process :name "p" :command '("printf" "a\\351\\n")
                                  :connection-type 'pipe :sentinel #'ignore
                                  :coding 'raw-text :buffer (current-buffer))))
       (while (accept-process-output process 1)))
     (string-to-list (buffer-string))))"#;
    assert_eq!(
        eval(src),
        concat!(
            "OK (((nil (97 233 10)) (nil (97 233 10)) (nil (97 233 10))",
            " (t (97 233 10)) (t (97 4194281 10))) (97 4194281 10))"
        )
    );
}

#[test]
fn input_and_output_can_have_different_connection_types_like_gnu() {
    let src = r#"(list
  (mapcar
   (lambda (types)
     (with-temp-buffer
       (let ((process (make-process
                       :name "p" :buffer (current-buffer) :connection-type types
                       :sentinel #'ignore
                       :command '("sh" "-c" "for i in 0 1 2; do test -t $i && echo $i; done; cat; echo end >&2"))))
         (process-send-string process "text\n")
         (process-send-eof process)
         (while (accept-process-output process 1))
         (list (mapcar (lambda (stream) (and (process-tty-name process stream) t))
                       '(stdin stdout stderr nil))
               (split-string (buffer-string))
               (process-status process)))))
   '(pipe pty (pipe . pty) (pty . pipe) (nil . pipe) (pipe . nil) (pipe . pipe)))
  (mapcar
   (lambda (types)
     (let* ((counted "")
            (process (make-process
                      :name "p" :connection-type types :sentinel #'ignore
                      :command '("wc" "-c")
                      :filter (lambda (_ text) (setq counted (concat counted text)))))
            (line (concat (make-string 99 ?x) "\n")))
       (process-send-string process (apply #'concat (make-list 3000 line)))
       (process-send-eof process)
       (while (accept-process-output process 1))
       (string-trim counted)))
   '((pipe . pty) (pty . pipe))))"#;
    assert_eq!(
        eval(src),
        concat!(
            r#"OK ((((nil nil nil nil) ("text" "end") exit)"#,
            r#" ((t t t t) ("0" "1" "2" "text" "end") exit)"#,
            r#" ((nil t t t) ("1" "2" "text" "end") exit)"#,
            r#" ((t nil nil t) ("0" "text" "end") exit)"#,
            r#" ((t nil nil t) ("0" "text" "end") exit)"#,
            r#" ((nil t t t) ("1" "2" "text" "end") exit)"#,
            r#" ((nil nil nil nil) ("text" "end") exit))"#,
            r#" ("300000" "300000"))"#
        )
    );
}

#[test]
fn make_process_signals_for_a_missing_directory_like_gnu() {
    let src = r#"(let ((default-directory "/no/such/folder/"))
  (condition-case err
      (make-process :name "p" :command '("true"))
    (error err)))"#;
    assert_eq!(
        eval(src),
        r#"OK (file-missing "Setting current directory" "No such file or directory" "/no/such/folder/")"#
    );
}

#[test]
fn call_process_names_the_reason_when_the_program_cannot_run_like_gnu() {
    let src = r##"(let* ((folder (file-name-as-directory (make-temp-file "programs" t)))
       (failure (lambda (text)
                  (let ((program (expand-file-name "program" folder)))
                    (write-region text nil program nil 0)
                    (set-file-modes program #o755)
                    (condition-case err
                        (call-process program)
                      (error err))))))
  (unwind-protect
      (list (funcall failure "#!/no/such/interpreter\n")
            (funcall failure "echo no interpreter\n"))
    (delete-directory folder t)))"##;
    assert_eq!(
        eval(src),
        concat!(
            r#"OK ((file-missing "Doing vfork" "No such file or directory") "#,
            r#"(file-error "Doing vfork" "Exec format error"))"#
        )
    );
}
