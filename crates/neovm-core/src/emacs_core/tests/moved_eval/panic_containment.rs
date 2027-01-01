use crate::emacs_core::Value;
use crate::emacs_core::eval::panic_guard::contain_panics_on_this_thread;
use crate::emacs_core::eval::{Context, redisplay_painting};
use crate::emacs_core::keyboard::CommandLoopHost;
use crate::emacs_core::subr::SubrSpec;
use crate::host_input::HostInputPublisher;
use crate::test_utils::runtime_startup_context;
use neovm_display::window::DisplayFrameManagerExt;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

const KEYS: &str = r#"(progn
  (defun test-panicking-command ()
    (interactive)
    (let ((case-fold-search 'bound))
      (with-temp-buffer (insert "scratch") (test-panic))))
  (keymap-set global-map "p" 'test-panicking-command)
  (keymap-set global-map "q" 'exit-recursive-edit)
  (keymap-set global-map "e" (lambda () (interactive) (test-end-loop))))"#;

/// A context that contains panics, with a modified file buffer "one".
struct Panicking {
    ev: Context,
    dir: tempfile::TempDir,
    /// Without it an interactive command loop returns at once.
    _input: HostInputPublisher,
}

impl Panicking {
    fn new() -> Self {
        crate::test_utils::init_test_tracing();
        let mut ev = runtime_startup_context();
        ev.set_variable("noninteractive", Value::NIL);
        contain_panics_on_this_thread();
        let dir = tempfile::tempdir().unwrap();
        let buffer = ev.buffer_manager_mut().create_buffer("notes");
        ev.buffer_manager_mut().set_current(buffer);
        let frame = ev.frame_manager_mut().create_frame("F1", 640, 384, buffer);
        assert!(ev.frame_manager_mut().select_frame(frame));
        ev.register_subr(SubrSpec::fixed0("test-panic", |_| panic!("native trouble")));
        ev.register_subr(SubrSpec::fixed0("test-end-loop", |ctx| {
            ctx.command_loop_mut().running = false;
            Ok(Value::NIL)
        }));
        ev.eval_str(KEYS).unwrap();
        let input = HostInputPublisher::install(&mut ev);
        let mut this = Self {
            ev,
            dir,
            _input: input,
        };
        let file = this.dir.path().join("notes");
        this.eval(&format!(
            "(progn (setq buffer-file-name {file:?} \
             buffer-auto-save-file-name {:?}) (insert \"one\"))",
            this.saved_path()
        ));
        this
    }

    fn eval(&mut self, form: &str) -> Value {
        self.ev
            .eval_str(form)
            .unwrap_or_else(|error| panic!("{form}: {error:?}"))
    }

    fn holds(&mut self, form: &str) {
        assert!(self.eval(form).is_truthy(), "{form}");
    }

    fn saved_path(&self) -> PathBuf {
        self.dir.path().join("#notes#")
    }

    /// What the last panic saved; the file is gone afterwards.
    fn take_saved(&self) -> Option<String> {
        let saved = std::fs::read_to_string(self.saved_path()).ok()?;
        std::fs::remove_file(self.saved_path()).unwrap();
        Some(saved)
    }

    /// Run the outermost command loop on `keys`, of which `e` ends it.
    fn type_keys(&mut self, keys: &str) {
        for key in keys.chars() {
            self.ev
                .command_loop_mut()
                .unread_event(Value::fixnum(key as i64));
        }
        self.ev.command_loop_mut().running = true;
        self.ev
            .recursive_edit_inner()
            .expect("the keys end the loop");
    }

    fn is_reported_and_saved(&mut self, text: &str) {
        assert_eq!(self.take_saved().as_deref(), Some(text));
        self.holds(
            r#"(with-current-buffer "*Messages*"
                 (goto-char (point-min))
                 (re-search-forward
                  "internal error: native trouble (.*panic_containment.rs:[0-9]+"))"#,
        );
        self.eval(
            r#"(with-current-buffer "*Messages*" (let ((inhibit-read-only t)) (erase-buffer)))"#,
        );
    }
}

#[test]
fn a_panic_in_a_command_leaves_the_buffer_and_the_next_command() {
    let mut test = Panicking::new();
    test.type_keys("xpye");
    test.is_reported_and_saved("onex");
    test.holds(r#"(equal (buffer-name) "notes")"#);
    test.holds(r#"(equal (buffer-string) "onexy")"#);
    test.holds("(eq case-fold-search t)");
    test.holds("(equal (recursion-depth) 0)");
}

#[test]
fn a_panic_in_a_nested_command_loop_stays_in_it() {
    let mut test = Panicking::new();
    test.eval(
        r#"(progn
             (setq test-depths nil)
             (defun test-nested () (interactive) (recursive-edit)
               (push (list 'left (recursion-depth)) test-depths))
             (defun test-depth () (interactive) (push (recursion-depth) test-depths))
             (keymap-set global-map "r" 'test-nested)
             (keymap-set global-map "d" 'test-depth))"#,
    );
    test.type_keys("drdpdqde");
    test.is_reported_and_saved("one");
    test.holds("(equal test-depths '(0 (left 0) 1 1 0))");
}

#[test]
fn a_panic_while_reading_from_the_minibuffer_leaves_the_prompt() {
    let mut test = Panicking::new();
    test.eval(
        r#"(progn
             (setq test-answer nil)
             (defun test-ask () (interactive)
               (setq test-answer (read-from-minibuffer "Say: ")))
             (keymap-set minibuffer-local-map "p" 'test-panicking-command)
             (keymap-set global-map "a" 'test-ask))"#,
    );
    test.type_keys("aupv\re");
    test.is_reported_and_saved("one");
    test.holds(r#"(equal test-answer "uv")"#);
}

#[test]
fn a_panic_in_a_timer_ends_the_timer_only() {
    let mut test = Panicking::new();
    test.holds(
        r#"(let ((ran nil))
             (run-at-time 0 nil 'test-panic)
             (run-at-time 0.01 nil (lambda () (setq ran t)))
             (sleep-for 0.1)
             ran)"#,
    );
    test.is_reported_and_saved("one");
    test.holds(r#"(equal (buffer-string) "one")"#);
}

#[test]
fn a_panic_in_a_process_filter_leaves_the_process() {
    let mut test = Panicking::new();
    test.holds(
        r#"(let* ((output nil)
                  (process (make-process
                            :name "cat" :command '("cat") :connection-type 'pipe
                            :filter (lambda (_process string)
                                      (setq output string)
                                      (when (equal string "a") (test-panic))))))
             (process-send-string process "a")
             (while (null output) (accept-process-output process 1))
             (process-send-string process "b")
             (while (equal output "a") (accept-process-output process 1))
             (prog1 (and (equal output "b") (process-live-p process))
               (delete-process process)))"#,
    );
    test.is_reported_and_saved("one");
}

#[test]
fn a_redisplay_that_panics_is_tried_again_with_the_next_input() {
    let mut test = Panicking::new();
    let (runs, broken) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(true)));
    let (count, fails) = (Rc::clone(&runs), Rc::clone(&broken));
    test.ev.redisplay_fn = Some(redisplay_painting(move |_| {
        count.set(count.get() + 1);
        if fails.get() {
            panic!("native trouble");
        }
    }));
    test.eval("(redisplay t)");
    assert_eq!(
        runs.get(),
        2,
        "once more with every frame drawn from nothing"
    );
    test.is_reported_and_saved("one");
    test.eval("(redisplay t)");
    assert_eq!(runs.get(), 2);

    broken.set(false);
    test.eval("(setq num-nonmacro-input-events (1+ num-nonmacro-input-events))");
    test.eval("(redisplay t)");
    assert_eq!(runs.get(), 3);
    test.holds(r#"(equal (buffer-string) "one")"#);
}

#[test]
fn an_evaluator_that_panicked_is_as_after_an_error() {
    let mut test = Panicking::new();
    test.ev
        .register_subr(SubrSpec::fixed0("test-contain", |ctx| {
            ctx.contain_panic(|ctx| ctx.apply(Value::symbol("test-body"), vec![]))
        }));
    test.eval("(setq test-body-end nil)");
    test.eval(
        r#"(defun test-body ()
             (save-restriction
               (narrow-to-region 2 3)
               (save-excursion
                 (goto-char 3)
                 (let ((inhibit-quit t) (gc-cons-percentage 0.3))
                   (string-match "a+" "baa")
                   (unwind-protect (funcall test-body-end) (push 'unwound test-left))))))"#,
    );
    let after = |test: &mut Panicking, end: &str| {
        test.eval(&format!("(setq test-left nil test-body-end {end})"));
        let state = |test: &Panicking| {
            (
                test.ev.specpdl_len_for_test(),
                test.ev.condition_stack_len(),
                test.ev.module_boundary_snapshot().scratch_gc_roots_len(),
            )
        };
        let before = state(test);
        let left = test.eval(
            r#"(progn
                 (string-match "b" "ab")
                 (condition-case nil (test-contain) (error (push 'caught test-left)))
                 (format "%S" (list test-left (match-data) (point) (point-min) (point-max)
                                    inhibit-quit (= gc-cons-percentage 0.3))))"#,
        );
        assert_eq!(state(test), before);
        left.as_utf8_str().unwrap().to_owned()
    };
    let after_error = after(&mut test, "(lambda () (error \"No\"))");
    let after_panic = after(&mut test, "'test-panic");
    assert_eq!(after_error, after_panic);
}

#[test]
fn a_command_loop_that_only_panics_saves_and_ends() {
    let mut test = Panicking::new();
    // With input in between the panics are not in a row.
    test.eval(
        r#"(progn
             (defun test-panicking-command () (interactive)
               (setq num-nonmacro-input-events 0) (test-panic))
             (setq unread-command-events (list ?p ?p ?p) command-error-function 'ignore))"#,
    );
    test.ev.command_loop_mut().running = true;
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        test.ev.recursive_edit_inner()
    }));
    assert!(ended.is_err());
    assert_eq!(test.take_saved().as_deref(), Some("one"));
}

#[test]
fn a_thread_that_does_not_contain_panics_lets_them_through() {
    let mut ev = runtime_startup_context();
    ev.register_subr(SubrSpec::fixed0("test-panic", |_| panic!("native trouble")));
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        ev.contain_panic(|ctx| ctx.apply(Value::symbol("test-panic"), vec![]))
    }));
    assert!(ended.is_err());
}
