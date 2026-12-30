use crate::window::{DisplayFrameExt, DisplayFrameManagerExt};
use neovm_eval::emacs_core::print::format_eval_result;
use neovm_value::value::Value;

fn eval_with_frames(source: &str) -> String {
    let mut eval = crate::test_utils::new_context();
    let buffer = eval.buffer_manager_mut().create_buffer("*scratch*");
    eval.buffer_manager_mut().set_current(buffer);
    eval.frame_manager_mut()
        .create_frame("F1", 800, 600, buffer);
    crate::emacs_core::terminal::pure::mark_selected_terminal_usable_for_test(&eval);
    format_eval_result(&eval.eval_str(source))
}

#[test]
fn handle_switch_frame_selects_target_window_and_buffer_with_gnu_command_semantics() {
    // GNU src/frame.c: Fhandle_switch_frame preserves the prefix, runs the
    // leave hook in the old buffer, then do_switch_frame selects the target.
    assert_eq!(
        eval_with_frames(
            r#"(let* ((first (selected-frame))
                      (second (make-terminal-frame '((name . "second"))))
                      (target (get-buffer-create "target"))
                      (window (frame-selected-window second))
                      (current-prefix-arg '(4))
                      (prefix-arg nil)
                      (left nil)
                      (mouse-leave-buffer-hook
                       (list (lambda () (setq left (selected-frame))))))
                 (set-window-buffer window target)
                 (let ((result (handle-switch-frame (list 'switch-frame second))))
                   (list (eq result second)
                         (eq (selected-frame) second)
                         (eq (selected-window) window)
                         (eq (current-buffer) target)
                         (eq left first)
                         prefix-arg)))"#,
        ),
        "OK (t t t t t (4))"
    );
}

#[test]
fn handle_switch_frame_preserves_focus_redirection_and_window_points() {
    assert_eq!(
        eval_with_frames(
            r#"(let* ((first (selected-frame))
                      (old-window (selected-window))
                      (second (make-terminal-frame '((name . "second"))))
                      (new-window (frame-selected-window second))
                      (target (get-buffer-create "target")))
                 (insert "primary")
                 (goto-char 3)
                 (save-current-buffer (set-buffer target) (insert "secondary"))
                 (set-window-buffer new-window target)
                 (set-window-point new-window 5)
                 (redirect-frame-focus first first)
                 (handle-switch-frame (list 'switch-frame second))
                 (list (eq (selected-frame) second)
                       (eq (frame-focus first) first)
                       (window-point old-window)
                       (point)
                       (eq (car (buffer-list second)) target)
                       (eq (handle-switch-frame first) first)
                       (point)))"#,
        ),
        "OK (t t 3 5 t t 3)"
    );
}

#[test]
fn handle_switch_frame_ignores_deleted_frames_but_select_frame_rejects_them() {
    assert_eq!(
        eval_with_frames(
            r#"(let* ((first (selected-frame))
                      (dead (make-terminal-frame '((name . "dead"))))
                      (left 0)
                      (current-prefix-arg 7)
                      (prefix-arg nil)
                      (mouse-leave-buffer-hook (list (lambda () (setq left (1+ left))))))
                 (delete-frame dead)
                 (list (handle-switch-frame (list 'switch-frame dead))
                       (eq (selected-frame) first)
                       left prefix-arg
                       (condition-case err (select-frame dead)
                         (wrong-type-argument (car (cdr err))))
                       (condition-case err (handle-switch-frame '(switch-frame nil))
                         (wrong-type-argument err))
                       left))"#,
        ),
        "OK (nil t 1 7 frame-live-p (wrong-type-argument framep nil) 2)"
    );
}

#[test]
fn handle_switch_frame_rechecks_liveness_after_leave_hook() {
    assert_eq!(
        eval_with_frames(
            r#"(let* ((first (selected-frame))
                      (second (make-terminal-frame '((name . "second"))))
                      (mouse-leave-buffer-hook (list (lambda () (delete-frame second)))))
                 (list (handle-switch-frame (list 'switch-frame second))
                       (frame-live-p second)
                       (eq (selected-frame) first)))"#,
        ),
        "OK (nil nil t)"
    );
}

#[test]
fn select_frame_honors_norecord_and_publishes_consistent_selection_to_hooks() {
    assert_eq!(
        eval_with_frames(
            r#"(let* ((first (selected-frame))
                      (second (make-terminal-frame '((name . "second"))))
                      (target (get-buffer-create "target"))
                      (window (frame-selected-window second))
                      (seen nil))
                 (set-window-buffer window target)
                 (let ((buffer-list-update-hook
                        (list (lambda ()
                                (setq seen
                                      (list (eq (selected-window)
                                                (frame-selected-window (selected-frame)))
                                            (eq (current-buffer)
                                                (window-buffer (selected-window)))))))))
                   (select-frame second t)
                   (let ((suppressed (null seen)))
                     (select-frame first t)
                     (select-frame second)
                     (list suppressed seen (eq (car (buffer-list)) target)))))"#,
        ),
        "OK (t (t t) t)"
    );
}

#[test]
fn cross_frame_select_window_does_not_steal_the_next_physical_key() {
    use neovm_eval::emacs_core::eval::keyboard::{InputEvent, KeyEvent};

    let mut eval = crate::test_utils::new_context();
    let buffer = eval.buffer_manager_mut().create_buffer("*scratch*");
    eval.buffer_manager_mut().set_current(buffer);
    let first = eval
        .frame_manager_mut()
        .create_frame("first", 800, 600, buffer);
    let other_buffer = eval.buffer_manager_mut().create_buffer("target");
    let second = eval
        .frame_manager_mut()
        .create_frame("second", 800, 600, other_buffer);
    for id in [first, second] {
        eval.frame_manager_mut()
            .get_mut(id)
            .unwrap()
            .set_window_system(Some(Value::symbol("neo")));
    }
    eval.obarray_mut()
        .set_symbol_value("test-second-frame", Value::make_frame(second.0));
    let tx = crate::host_input::HostInputPublisher::install(&mut eval);
    eval.init_input_system();
    tx.send(InputEvent::key_press_in_frame(KeyEvent::char('a'), first.0))
        .unwrap();
    assert_eq!(eval.read_char().unwrap(), Value::fixnum('a' as i64));

    eval.eval_str("(select-window (frame-selected-window test-second-frame))")
        .unwrap();
    tx.send(InputEvent::key_press_in_frame(KeyEvent::char('b'), first.0))
        .unwrap();
    // No new native focus notification: the first window still owns the
    // keyboard. GNU do_switch_frame explicitly documents this select-window
    // case as the reason to clear its cached last event frame.
    assert_eq!(
        eval.read_char().unwrap(),
        Value::list(vec![
            Value::symbol("switch-frame"),
            Value::make_frame(first.0),
        ])
    );
    assert_eq!(eval.read_char().unwrap(), Value::fixnum('b' as i64));
}

/// GNU `do_switch_frame` calls `resize_mini_window` on the frame it leaves.
#[test]
fn leaving_a_frame_shrinks_a_mini_window_that_a_message_has_grown() {
    for (setup, expected) in [
        ("(setq resize-mini-windows 'grow-only)", 16.0),
        ("(setq resize-mini-windows nil)", 48.0),
        ("(setq resize-mini-windows t inhibit-redisplay t)", 48.0),
        (
            "(progn (setq resize-mini-windows t)
                    (save-current-buffer
                      (set-buffer (window-buffer (minibuffer-window)))
                      (insert (propertize \" \" 'invisible t))))",
            16.0,
        ),
        (
            "(progn (setq resize-mini-windows t)
                    (save-current-buffer
                      (set-buffer (window-buffer (minibuffer-window)))
                      (insert (propertize \" \" 'display \"one\\ntwo\"))))",
            48.0,
        ),
        (
            "(progn (setq resize-mini-windows t)
                    (save-current-buffer
                      (set-buffer (window-buffer (minibuffer-window)))
                      (insert \"one\\ntwo\")))",
            48.0,
        ),
    ] {
        let mut eval = crate::test_utils::new_context();
        let buffer = eval.buffer_manager_mut().create_buffer("*scratch*");
        eval.buffer_manager_mut().set_current(buffer);
        let first = eval
            .frame_manager_mut()
            .create_frame("F1", 800, 600, buffer);
        crate::emacs_core::terminal::pure::mark_selected_terminal_usable_for_test(&eval);
        eval.eval_str(setup).expect(setup);
        let frame = eval.frame_manager_mut().get_mut(first).unwrap();
        frame.char_height = 16.0;
        let mini = frame.minibuffer_leaf.as_mut().unwrap();
        let mut bounds = *mini.bounds();
        bounds.height = 48.0;
        mini.set_bounds(bounds);
        frame.sync_window_area_bounds();

        eval.eval_str("(select-frame (make-terminal-frame '((name . \"second\"))))")
            .expect("select the second frame");

        let frame = eval.frame_manager().get(first).unwrap();
        let mini = frame.minibuffer_leaf.as_ref().unwrap().bounds();
        assert_eq!(mini.height, expected, "{setup}");
        let root = frame.root_window().bounds();
        assert_eq!(root.y + root.height, mini.y, "{setup}");
    }
}

/// `set_window_buffer` gives the window's point markers the insertion type
/// that `window-point-insertion-type` has in the buffer it shows, and leaves
/// it alone afterwards (`src/window.c:4388-4395`). Process output follows in
/// windows that are not selected because of it.
#[test]
fn a_window_point_follows_inserted_text_as_the_shown_buffer_asks() {
    let mut eval = crate::test_utils::new_context();
    let buffer = eval.buffer_manager_mut().create_buffer("*scratch*");
    eval.buffer_manager_mut().set_current(buffer);
    let frames = eval.frame_manager_mut();
    let frame = frames.create_frame("F1", 800, 600, buffer);
    let window = frames.get(frame).unwrap().selected_window;
    let other = frames
        .split_window(
            frame,
            window,
            crate::window::SplitDirection::Vertical,
            buffer,
            None,
            crate::window::SplitPlacement::AfterTarget,
        )
        .expect("split");
    eval.set_variable("other", Value::make_window(other.0));
    eval.eval_str(
        r#"(progn
             (setq insert-at-point
                   (lambda (name local default)
                     (let ((buffer (get-buffer-create name))
                           (window-point-insertion-type default))
                       (save-current-buffer
                         (set-buffer buffer)
                         (if local
                             (set (make-local-variable 'window-point-insertion-type)
                                  (eq local 'yes)))
                         (insert "one\n"))
                       (set-window-buffer other buffer)
                       (save-current-buffer
                         (set-buffer buffer)
                         (goto-char (point-max))
                         (insert "two\n"))
                       (window-point other)))))"#,
    )
    .expect("fixture");
    for (local, default, expected) in [
        ("nil", "nil", 5),
        ("'yes", "nil", 9),
        ("nil", "t", 9),
        ("'no", "t", 5),
    ] {
        let point = eval
            .eval_str(&format!(
                "(funcall insert-at-point \"{local} {default}\" {local} {default})"
            ))
            .expect("insertion");
        assert_eq!(point, Value::fixnum(expected), "{local} {default}");
    }
}
