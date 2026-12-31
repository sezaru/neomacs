//! `dbus-call-method` through `read-event` / `dbus-event`.
//!
//! Skipped when the session bus is not available, same as `connection.rs`.

use neovm_eval::emacs_core::eval::Context;

fn load_dbus(eval: &mut Context) -> bool {
    match eval
        .eval_str("(progn (require 'dbus) (dbus-ignore-errors (dbus-get-unique-name :session)))")
    {
        Ok(name) if name.is_string() => true,
        Ok(_) => false,
        Err(err) => panic!("(require 'dbus) failed: {err:?}"),
    }
}

#[test]
fn session_bus_get_id_returns_through_read_event() {
    // Hermetic bus: this test needs a live session daemon, and the ambient
    // session bus is shared with every other process of the user (and can be
    // absent). Bring a private daemon and point both ambient buses at it; a
    // missing dbus-daemon fails here with the spawn error instead of being
    // skipped.
    let bus = crate::emacs_core::moved_system::private_bus::PrivateBus::start("get-id");
    let _bus_env = bus.install_env();
    crate::test_utils::init_test_tracing();
    crate::emacs_core::dbusbind::reset_thread_locals();
    let mut eval = crate::test_utils::runtime_startup_context();
    assert!(
        load_dbus(&mut eval),
        "the private session bus must accept the dbus client (no silent skip)"
    );

    let id = eval
        .eval_str(
            r#"(dbus-call-method
                :session "org.freedesktop.DBus" "/org/freedesktop/DBus"
                "org.freedesktop.DBus" "GetId" :timeout 2000)"#,
        )
        .unwrap_or_else(|err| {
            panic!("GetId through dbus-event failed (event loop or type mapping): {err:?}")
        });
    let text = id.as_utf8_str().unwrap_or("");
    assert!(
        !text.is_empty(),
        "GetId should return a non-empty machine-id string, got {id:?}"
    );

    crate::emacs_core::dbusbind::reset_thread_locals();
}

/// Emacs as a service: a method that it registered answers its caller, with
/// what the handler returned or with the error that it signaled.
#[test]
fn a_registered_method_answers_its_caller() {
    let bus = crate::emacs_core::moved_system::private_bus::PrivateBus::start("method-reply");
    let _bus_env = bus.install_env();
    crate::test_utils::init_test_tracing();
    crate::emacs_core::dbusbind::reset_thread_locals();
    let mut eval = crate::test_utils::runtime_startup_context();
    let result = eval
        .eval_str(
            r#"(progn
              (require 'dbus)
              (setq dbus-debug nil)
              (let ((bus :session) (path "/a/b") (iface "a.b.c") reply replies)
                (add-hook 'dbus-event-error-functions
                          (lambda (event err) (setq reply (list (nth 2 event) err))))
                (dolist (method '(("Echo" . identity) ("Two" . (lambda () '("a" :int32 -5)))
                                  ("Bad" . (lambda () (signal 'dbus-error '("No"))))))
                  (dbus-register-method bus (dbus-get-unique-name bus) path iface
                                        (car method) (cdr method) t))
                (dolist (call '(("Echo" "é") ("Echo" :uint64 7) ("Two") ("Bad")))
                  (setq reply nil)
                  (apply #'dbus-call-method-asynchronously
                         bus (dbus-get-unique-name bus) path iface (car call)
                         (lambda (&rest args) (setq reply args)) (cdr call))
                  (let ((end (+ (float-time) 10)))
                    (while (and (or (not reply) (eql (car reply) 1)) (< (float-time) end))
                      (let ((event (read-event nil nil 0.05)))
                        (when (eq (car-safe event) 'dbus-event) (dbus-handle-event event)))))
                  (push reply replies))
                (list (nreverse replies)
                      (condition-case e
                          (dbus-send-signal bus "no name!" path iface "Sig")
                        (dbus-error (car e))))))"#,
        )
        .expect("calls to itself");
    assert_eq!(
        crate::emacs_core::print::print_value(&result),
        r#"((("é") (7) ("a" -5) (3 (dbus-error "org.freedesktop.DBus.Error.Failed" "D-Bus error: \"No\""))) dbus-error)"#
    );
    crate::emacs_core::dbusbind::reset_thread_locals();
}
