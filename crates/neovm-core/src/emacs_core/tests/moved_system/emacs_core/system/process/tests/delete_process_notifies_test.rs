//! `delete-process` and `continue-process` call GNU's `status_notify`
//! (src/process.c:1129, :1149, :7181), which runs the sentinel of every
//! process whose status changed, not only of the one they are called for.
//!
//! Each expected value is what Emacs 31.1 (`-Q --batch`) prints for the form.

use neovm_eval::emacs_core::print::print_value;

fn eval_lexical(form: &str) -> String {
    crate::test_utils::init_test_tracing();
    crate::emacs_core::os_signal::install();
    let mut context = crate::test_utils::runtime_startup_context();
    let value = context
        .eval_str(&format!("(eval '{form} t)"))
        .expect("the form ends");
    print_value(&value)
}

/// The events of BODY, which runs when the process `ended` has ended and no
/// wait has seen that yet. `other` is a `cat` that still runs. The processes
/// are made in the order BEFORE, AFTER.
#[cfg(target_os = "linux")]
fn events_of(before: &str, after: &str, body: &str) -> String {
    let ended = r#"(setq ended (make-process :name "dn-e" :noquery t :connection-type 'pipe
                         :command '("sh" "-c" "echo hi; exit 3") :buffer (get-buffer-create "dn-e")
                         :sentinel (lambda (p m) (push (list 'ended m (process-exit-status p)
                                                             (with-current-buffer "dn-e" (buffer-string)))
                                                       events))))"#;
    let other = r#"(setq other (make-process :name "dn-o" :noquery t :connection-type 'pipe
                         :command '("cat")
                         :sentinel (lambda (_p m) (push (list 'other m) events))))"#;
    let order = |name: &str| match name {
        "ended" => ended.to_string(),
        _ => other.to_string(),
    };
    eval_lexical(&format!(
        r#"(let (events ended other (limit (+ (float-time) 20)))
  {}
  {}
  (while (and (not (member (cdr (assq 'state (process-attributes (process-id ended)))) '(nil "Z")))
              (< (float-time) limit)))
  (setq limit (+ (float-time) 0.1))
  (while (< (float-time) limit))
  {body}
  (reverse events))"#,
        order(before),
        order(after),
    ))
}

#[cfg(target_os = "linux")]
#[test]
fn deleting_a_process_runs_the_sentinel_of_another_that_ended() {
    assert_eq!(
        events_of("ended", "other", "(delete-process other)"),
        "((other \"killed\n\") (ended \"exited abnormally with code 3\n\" 3 \"hi\n\"))",
    );
    assert_eq!(
        events_of("other", "ended", "(delete-process other)"),
        "((ended \"exited abnormally with code 3\n\" 3 \"hi\n\") (other \"killed\n\"))",
    );
}

#[cfg(target_os = "linux")]
#[test]
fn deleting_a_pipe_process_runs_the_sentinel_of_another_that_ended() {
    assert_eq!(
        events_of(
            "ended",
            "other",
            "(delete-process (make-pipe-process :name \"dn-p\" :noquery t :sentinel #'ignore))",
        ),
        "((ended \"exited abnormally with code 3\n\" 3 \"hi\n\"))",
    );
}

#[cfg(target_os = "linux")]
#[test]
fn continuing_a_process_runs_the_sentinel_of_another_that_ended() {
    assert_eq!(
        events_of("ended", "other", "(continue-process other)"),
        "((other \"run\") (ended \"exited abnormally with code 3\n\" 3 \"hi\n\"))",
    );
}

/// `update_status` moves a recorded status into the process when Lisp asks for
/// it, and `delete-process` throws away only what nobody asked for.
#[cfg(target_os = "linux")]
#[test]
fn a_deleted_process_keeps_the_exit_status_that_lisp_has_seen() {
    for look in [
        "(process-status ended)",
        "(process-live-p ended)",
        "(process-exit-status ended)",
        "(ignore-errors (process-send-string ended \"x\n\"))",
    ] {
        assert_eq!(
            events_of(
                "other",
                "ended",
                &format!(
                    "{look} (delete-process ended) (push (list (process-status ended) \
                     (process-exit-status ended)) events)"
                ),
            ),
            "((ended \"exited abnormally with code 3\n\" 3 \"\") (exit 3))",
            "{look}",
        );
    }
    assert_eq!(
        events_of("other", "ended", "(delete-process ended)"),
        "((ended \"killed\n\" 9 \"\"))",
    );
}
