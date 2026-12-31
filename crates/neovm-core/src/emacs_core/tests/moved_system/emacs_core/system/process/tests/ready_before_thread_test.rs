//! Which goes first when a thread waits: what is ready, or another thread.
//!
//! GNU gives the global lock away around every `pselect` (`really_call_select`,
//! src/thread.c:613-643). When that returns at once, the waiting thread has the
//! lock back before another one wakes up, so it reads the output and runs the
//! sentinel first. A loop of polls lets the other thread in after a while.
//!
//! Each expected value is what Emacs 31.1 (`-Q --batch`) prints for the form,
//! the same five times out of five.

use neovm_eval::emacs_core::eval::Context;
use neovm_eval::emacs_core::print::print_value;

fn green_context() -> Context {
    crate::test_utils::init_test_tracing();
    #[cfg(feature = "jit")]
    neovm_eval::emacs_core::jit::force_jit_off_for_test(true);
    let mut context = crate::test_utils::runtime_startup_context();
    context.set_green_threading_mode_at_construction_for_test();
    context
}

fn eval_lexical(context: &mut Context, form: &str) -> String {
    let value = context
        .eval_str(&format!("(eval '{form} t)"))
        .expect("the form ends");
    print_value(&value)
}

/// A process ends while a timer runs that then makes a thread. The twelve
/// rounds also show that turns kept in one round don't count in the next.
#[cfg(target_os = "linux")]
#[test]
fn output_and_exit_are_served_before_a_thread_that_a_timer_makes() {
    let mut ev = green_context();
    assert_eq!(
        eval_lexical(
            &mut ev,
            r#"(let (rounds)
  (dotimes (_ 12)
    (let* ((events nil) (begun nil) worker
           (proc (make-process :name "rb-a" :command '("cat") :connection-type 'pipe
                               :noquery t
                               :filter (lambda (_p s) (push s events))
                               :sentinel (lambda (_p _m) (push 'exit events))))
           (pid (process-id proc)))
      (run-at-time
       0.05 nil
       (lambda ()
         (process-send-string proc "out")
         (process-send-eof proc)
         (let ((limit (+ (float-time) 10)) attributes)
           (while (and (setq attributes (process-attributes pid))
                       (not (equal (cdr (assq 'state attributes)) "Z"))
                       (< (float-time) limit)))
           (setq limit (+ (float-time) 0.1))
           (while (< (float-time) limit)))
         (setq worker (make-thread (lambda () (setq begun (reverse events)))))))
      (let ((limit (+ (float-time) 10)))
        (while (and (or (null worker) (thread-live-p worker)) (< (float-time) limit))
          (accept-process-output nil 5)))
      (push begun rounds)))
  (list (length rounds) (delete-dups rounds)))"#,
        ),
        r#"(12 (("out" exit)))"#,
    );
}

#[test]
fn a_loop_of_polls_lets_another_thread_run() {
    let mut ev = green_context();
    assert_eq!(
        eval_lexical(
            &mut ev,
            r#"(let ((worker (make-thread #'ignore)) (polls 0))
  (while (and (thread-live-p worker) (< polls 100000))
    (accept-process-output nil 0)
    (setq polls (1+ polls)))
  (list (thread-live-p worker) (< polls 100000)))"#,
        ),
        "(nil t)",
    );
}

#[cfg(unix)]
#[test]
fn endless_output_does_not_keep_a_thread_out() {
    let mut ev = green_context();
    assert_eq!(
        eval_lexical(
            &mut ev,
            r#"(let* ((count 0)
       (proc (make-process :name "rb-c" :command '("yes") :connection-type 'pipe :noquery t
                           :filter (lambda (_p _s) (setq count (1+ count)))))
       (limit (+ (float-time) 10)) worker)
  (while (and (< count 20) (< (float-time) limit)) (accept-process-output nil 0.05))
  (setq worker (make-thread #'ignore))
  (while (and (thread-live-p worker) (< (float-time) limit)) (accept-process-output nil 0.05))
  (delete-process proc)
  (list (< 19 count) (thread-live-p worker)))"#,
        ),
        "(t nil)",
    );
}
