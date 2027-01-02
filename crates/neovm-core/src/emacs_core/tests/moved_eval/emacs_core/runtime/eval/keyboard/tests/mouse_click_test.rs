//! Lisp events of buttons and wheels. The expected values come from pointer
//! input to GNU Emacs 31.

use super::emacs_core_runtime_eval_keyboard_tests_keyboard_test_rs::{
    feed, frame_with_a_divider, region_observed_at,
};
use crate::emacs_core::Context;
use crate::emacs_core::eval::data::command_loop::{PresentedMouseArea, PresentedMouseTarget};
use crate::emacs_core::print_value;
use crate::keyboard::*;
use crate::test_utils::runtime_startup_eval_one;
use crate::window::{DisplayFrameManagerExt, FrameId, WindowId};
use neomacs_display_protocol::frame_time::observe_platform_now;
use neovm_value::heap_types::LispString;
use neovm_value::heap_types::byte_positions::EmacsBytePos;
use neovm_value::system_vocab::input::TtyInputDecoding;
use neovm_value::value::positions::LispCharPos1;
use neovm_value::value::{Value, list_to_vec};

struct Pointer {
    eval: Context,
    frame: FrameId,
    modifiers: Modifiers,
}

impl Pointer {
    fn new() -> Self {
        let (eval, frame, _) = frame_with_a_divider();
        Self {
            eval,
            frame,
            modifiers: Modifiers::none(),
        }
    }

    fn feed(&mut self, event: InputEvent) -> Option<Value> {
        self.eval
            .handle_read_char_input_event(event, TtyInputDecoding::KeyboardCodingSystem)
            .unwrap()
    }

    fn press(&mut self, button: MouseButton, (x, y): (f32, f32)) -> Option<Value> {
        self.feed(InputEvent::MousePress {
            button,
            x,
            y,
            modifiers: self.modifiers,
            target_frame_id: self.frame.0,
            time: observe_platform_now(),
        })
    }

    fn release(&mut self, button: MouseButton, (x, y): (f32, f32)) -> Option<Value> {
        self.feed(InputEvent::MouseRelease {
            button,
            x,
            y,
            modifiers: self.modifiers,
            target_frame_id: self.frame.0,
            time: observe_platform_now(),
        })
    }

    fn wheel(&mut self, delta_y: f32) -> Option<Value> {
        self.feed(InputEvent::MouseScroll {
            delta_x: 0.0,
            delta_y,
            travel: None,
            x: 22.0,
            y: 12.0,
            modifiers: self.modifiers,
            target_frame_id: self.frame.0,
            time: observe_platform_now(),
        })
    }

    fn click(&mut self, button: MouseButton, at: (f32, f32)) -> Vec<Option<Value>> {
        vec![self.press(button, at), self.release(button, at)]
    }
}

/// The head of an event and its click count.
fn heads(events: &[Option<Value>]) -> Vec<(String, Option<i64>)> {
    events
        .iter()
        .map(|event| {
            let parts = list_to_vec(&event.expect("a Lisp event")).unwrap();
            (
                print_value(&parts[0]),
                parts.get(2).and_then(|count| count.as_fixnum()),
            )
        })
        .collect()
}

fn named(expected: &[(&str, Option<i64>)]) -> Vec<(String, Option<i64>)> {
    expected
        .iter()
        .map(|(head, count)| (head.to_string(), *count))
        .collect()
}

#[test]
fn a_release_has_the_modifiers_of_that_moment() {
    let mut pointer = Pointer::new();
    pointer.modifiers = Modifiers::ctrl();
    assert_eq!(
        heads(&pointer.click(MouseButton::Left, (22.0, 12.0))),
        named(&[("C-down-mouse-1", None), ("C-mouse-1", None)])
    );
    pointer.modifiers = Modifiers {
        ctrl: true,
        meta: true,
        shift: true,
        ..Modifiers::none()
    };
    assert_eq!(
        heads(&pointer.click(MouseButton::Middle, (22.0, 12.0))),
        named(&[("C-M-S-down-mouse-2", None), ("C-M-S-mouse-2", None)])
    );
}

#[test]
fn side_buttons_are_mouse_8_and_9() {
    let mut pointer = Pointer::new();
    assert_eq!(
        heads(&pointer.click(MouseButton::Button8, (22.0, 12.0))),
        named(&[("down-mouse-8", None), ("mouse-8", None)])
    );
    assert_eq!(
        heads(&pointer.click(MouseButton::Button9, (22.0, 12.0))),
        named(&[("down-mouse-9", None), ("mouse-9", None)])
    );
}

#[test]
fn clicks_count_on_past_three() {
    let mut pointer = Pointer::new();
    let events: Vec<_> = (0..5)
        .flat_map(|_| pointer.click(MouseButton::Left, (22.0, 12.0)))
        .collect();
    assert_eq!(
        heads(&events),
        named(&[
            ("down-mouse-1", None),
            ("mouse-1", None),
            ("double-down-mouse-1", Some(2)),
            ("double-mouse-1", Some(2)),
            ("triple-down-mouse-1", Some(3)),
            ("triple-mouse-1", Some(3)),
            ("triple-down-mouse-1", Some(4)),
            ("triple-mouse-1", Some(4)),
            ("triple-down-mouse-1", Some(5)),
            ("triple-mouse-1", Some(5)),
        ])
    );
}

#[test]
fn a_click_after_a_drag_is_a_single_click() {
    let mut pointer = Pointer::new();
    pointer.press(MouseButton::Left, (22.0, 12.0));
    let drag = pointer.release(MouseButton::Left, (60.0, 12.0));
    assert_eq!(heads(&[drag])[0].0, "drag-mouse-1");
    assert_eq!(
        heads(&pointer.click(MouseButton::Left, (22.0, 12.0))),
        named(&[("down-mouse-1", None), ("mouse-1", None)])
    );
}

#[test]
fn double_click_time_and_fuzz_limit_a_double_click() {
    let mut pointer = Pointer::new();
    pointer.click(MouseButton::Left, (22.0, 12.0));
    // A double click may move by `double-click-fuzz`, a click by less.
    assert_eq!(
        heads(&[pointer.press(MouseButton::Left, (25.0, 12.0))]),
        named(&[("double-down-mouse-1", Some(2))])
    );
    assert_eq!(
        heads(&[pointer.release(MouseButton::Left, (22.0, 12.0))])[0].0,
        "double-drag-mouse-1"
    );
    pointer.click(MouseButton::Left, (22.0, 12.0));
    assert_eq!(
        heads(&[pointer.press(MouseButton::Left, (26.0, 12.0))]),
        named(&[("down-mouse-1", None)])
    );
    pointer.release(MouseButton::Left, (26.0, 12.0));
    pointer
        .eval
        .eval_str("(setq double-click-time nil)")
        .unwrap();
    assert_eq!(
        heads(&pointer.click(MouseButton::Left, (26.0, 12.0))),
        named(&[("down-mouse-1", None), ("mouse-1", None)])
    );
}

#[test]
fn buttons_are_counted_and_stamped_by_the_time_they_were_pressed() {
    let mut pointer = Pointer::new();
    let start = observe_platform_now();
    let mut used = |milliseconds: u64, pressed: bool| {
        let (button, x, y) = (MouseButton::Left, 22.0, 12.0);
        let (modifiers, target_frame_id) = (Modifiers::none(), pointer.frame.0);
        let time = start.plus(std::time::Duration::from_millis(milliseconds));
        let event = if pressed {
            InputEvent::MousePress {
                button,
                x,
                y,
                modifiers,
                target_frame_id,
                time,
            }
        } else {
            InputEvent::MouseRelease {
                button,
                x,
                y,
                modifiers,
                target_frame_id,
                time,
            }
        };
        let event = pointer.feed(event).unwrap();
        let parts = list_to_vec(&event).unwrap();
        (
            print_value(&parts[0]),
            list_to_vec(&parts[1]).unwrap()[3].as_fixnum().unwrap(),
        )
    };
    let events = [
        used(0, true),
        used(450, false),
        used(470, true),
        used(480, false),
        used(1000, true),
        used(1100, false),
    ];
    let first = events[0].1;
    assert_eq!(
        events.map(|(head, time)| (head, time - first)),
        [
            ("down-mouse-1", 0),
            ("mouse-1", 450),
            ("double-down-mouse-1", 470),
            ("double-mouse-1", 480),
            ("down-mouse-1", 1000),
            ("mouse-1", 1100),
        ]
        .map(|(head, time)| (head.to_string(), time))
    );
}

#[test]
fn wheel_turns_count_like_clicks() {
    let mut pointer = Pointer::new();
    let turns = [1.0, 1.0, 1.0, 1.0, -1.0].map(|delta| pointer.wheel(delta));
    assert_eq!(
        heads(&turns),
        named(&[
            ("wheel-up", Some(1)),
            ("double-wheel-up", Some(2)),
            ("triple-wheel-up", Some(3)),
            ("triple-wheel-up", Some(4)),
            ("wheel-down", Some(1)),
        ])
    );
    pointer.modifiers = Modifiers::ctrl();
    let turns = [-1.0, 1.0].map(|delta| pointer.wheel(delta));
    assert_eq!(
        heads(&turns),
        named(&[("C-double-wheel-down", Some(2)), ("C-wheel-up", Some(1))])
    );
}

#[test]
fn a_finger_scrolls_whole_lines_when_scroll_events_coalesce() {
    let mut pointer = Pointer::new();
    let mut finger = |delta_x: f32, delta_y: f32| {
        let event = pointer.feed(InputEvent::PixelScroll {
            delta_x,
            delta_y,
            line_count: 1,
            x: 22.0,
            y: 12.0,
            modifiers: Modifiers::none(),
            target_frame_id: pointer.frame.0,
            time: observe_platform_now(),
        })?;
        let parts = list_to_vec(&event).unwrap();
        Some(format!(
            "{} {}",
            print_value(&parts[0]),
            print_value(&parts[3])
        ))
    };
    let some = |event: &str| Some(event.to_string());
    let small: Vec<_> = (0..11).map(|_| finger(0.0, -20.0)).collect();
    assert_eq!(
        small,
        [
            None,
            None,
            None,
            None,
            some("wheel-down 1"),
            None,
            None,
            None,
            None,
            some("double-wheel-down 1"),
            None
        ]
    );
    assert_eq!(finger(0.0, -300.0), some("triple-wheel-down 3"));
    assert_eq!(finger(0.0, 140.0), some("wheel-up 1"));
    assert_eq!(finger(-50.0, 0.0), None);
    assert_eq!(finger(-50.0, 0.0), some("wheel-right 1"));
}

#[test]
fn an_event_of_the_wheel_clears_the_echo_area() {
    let mut pointer = Pointer::new();
    let message = |pointer: &mut Pointer| pointer.eval.current_message_text();
    pointer
        .eval
        .set_current_message(Some(LispString::from_utf8("hello")));
    assert_eq!(message(&mut pointer).as_deref(), Some("hello"));
    // Nothing was pressed: no event.
    assert_eq!(pointer.release(MouseButton::Left, (22.0, 12.0)), None);
    assert_eq!(message(&mut pointer).as_deref(), Some("hello"));
    pointer.wheel(1.0).unwrap();
    assert_eq!(message(&mut pointer), None);
}

#[test]
fn a_counted_wheel_turn_runs_the_plain_binding() {
    assert_eq!(
        runtime_startup_eval_one(
            r#"(let ((map (make-sparse-keymap)))
                 (define-key map [wheel-up] 'ignore)
                 (let ((overriding-terminal-local-map map)
                       (unread-command-events
                        (list (list 'triple-wheel-up (list (selected-window) 1 '(0 . 0) 0) 3 1))))
                   (list (key-description (read-key-sequence nil))
                         (event-modifiers 'triple-wheel-up)
                         (event-basic-type 'triple-wheel-up))))"#
        ),
        "OK (\"<wheel-up>\" (triple) wheel-up)"
    );
}

#[test]
fn a_hot_spot_of_an_image_map_is_found_by_its_shape() {
    assert_eq!(
        runtime_startup_eval_one(
            r#"(let ((points '((10 . 20) (30 . 40) (31 . 40) (9 . 20) (60 . 70) (60 . 71)
                               (67 . 67) (68 . 68) (72 . 60) (100 . 100) (101 . 101) (125 . 119)
                               (125 . 121) (125 . 120) (149 . 149) (150 . 120) (110 . 138)
                               (110 . 130)))
                     (map '(((rect . ((10 . 20) . (30 . 40))) r)
                            ((circle . ((60 . 60) . 10)) c)
                            ((circle . ((60 . 60) . 12.5)) c2)
                            ((poly . [100 100 150 100 150 150 125 120 100 150]) p
                             (help-echo "x"))))
                     (odd '(((rect . ((0 . 0) 5 . 5)) a) (bad) nil 7
                            ((poly . [0 0 10 0]) few) ((poly . [0 0 10 0 10]) odd)
                            ((poly . [0 0 10 0 5 10]) tri)
                            ((circle (5 . 5) . -3) neg) ((other 1 2) x))))
                 (list (mapcar (lambda (p) (cadr (lookup-image-map map (car p) (cdr p)))) points)
                       (mapcar (lambda (p) (cadr (lookup-image-map odd (car p) (cdr p))))
                               '((5 . 5) (5 . 6) (5 . 9) (5 . 10) (0 . 0) (9 . 1) (10 . 0) (-1 . 0)))
                       (lookup-image-map map 101 101)
                       (lookup-image-map nil 'a 'b)))"#
        ),
        "OK ((r r nil nil c c2 c c2 c2 nil p p nil nil nil p nil p) \
         (a tri tri nil a tri nil nil) \
         ((poly . [100 100 150 100 150 150 125 120 100 150]) p (help-echo \"x\")) nil)"
    );
}

#[test]
fn a_window_selection_queued_by_a_decoding_function_is_the_next_event() {
    assert_eq!(
        runtime_startup_eval_one(
            r#"(let ((read (lambda (keys can-return)
                   (let ((input-decode-map (make-sparse-keymap))
                         (unread-command-events (append keys nil)))
                     (define-key input-decode-map "\e[M"
                                 (lambda (_)
                                   (push '(select-window (window)) unread-command-events)
                                   []))
                     (list (read-key-sequence-vector nil nil nil can-return)
                           unread-command-events)))))
                 (list (funcall read "\e[M" t)
                       (funcall read "\e[Mz" t)
                       (funcall read "\e[Mz" nil)
                       (funcall read "\C-x\e[Mz" t)))"#
        ),
        "OK (([(select-window (window))] nil) ([(select-window (window))] (122)) \
         ([122] nil) ([24 122] nil))"
    );
}

#[test]
fn a_mouse_event_decoded_from_terminal_input_gets_its_area_as_a_prefix() {
    assert_eq!(
        runtime_startup_eval_one(
            r#"(let ((read (lambda (keys event)
                   (let* ((posn (list (selected-window) (car event) '(3 . 10) 0))
                          (event (cons (cadr event) (cons posn (cddr event))))
                          (input-decode-map (make-sparse-keymap))
                          (unread-command-events (append keys "\e[Mz" nil)))
                     (dolist (name '(down-mouse-1 mouse-1 double-mouse-1 drag-mouse-1))
                       (put name 'event-kind 'mouse-click))
                     (define-key input-decode-map "\e[M" (lambda (_) (vector event)))
                     (mapcar (lambda (key)
                               (if (consp key)
                                   (cons (car key)
                                         (mapcar (lambda (part) (if (consp part) 'posn part))
                                                 (cdr key)))
                                 key))
                             (append (read-key-sequence-vector nil) nil))))))
                 (list (funcall read "" '(mode-line down-mouse-1))
                       (funcall read "" '(5 down-mouse-1))
                       (funcall read "" '(vertical-line mouse-1))
                       (funcall read "\C-x" '(mode-line mouse-1))
                       (funcall read "" '(mode-line mouse-movement))
                       (funcall read "" '(tab-bar mouse-1))
                       (funcall read "" '(5 double-mouse-1 2))))"#
        ),
        "OK ((mode-line (down-mouse-1 posn)) ((down-mouse-1 posn)) (vertical-line (mouse-1 posn)) \
         (24 mode-line (mouse-1 posn)) ((mouse-movement posn)) (tab-bar (mouse-1 posn)) \
         ((mouse-1 posn)))"
    );
}

#[test]
fn the_pointer_selects_a_window_that_it_enters() {
    let mut eval = crate::test_utils::new_context();
    let buffer = eval.buffer_manager_mut().create_buffer("left");
    let frame = eval
        .frame_manager_mut()
        .create_frame("two windows", 960, 640, buffer);
    let left = eval.frame_manager().get(frame).unwrap().selected_window;
    let right = eval
        .frame_manager_mut()
        .split_window(
            frame,
            left,
            neovm_display::window::SplitDirection::Horizontal,
            buffer,
            None,
            neovm_display::window::SplitPlacement::AfterTarget,
        )
        .unwrap();
    let mut move_to = |x: f32, variable: &str| {
        eval.eval_str(&format!("(setq mouse-autoselect-window {variable})"))
            .unwrap();
        eval.handle_read_char_input_event(
            InputEvent::MouseMove {
                x,
                y: 100.0,
                modifiers: Modifiers::none(),
                target_frame_id: frame.0,
                time: observe_platform_now(),
            },
            TtyInputDecoding::KeyboardCodingSystem,
        )
        .unwrap()
        .map(|event| list_to_vec(&event).unwrap())
    };
    let selects_the_right_one = Some(vec![
        Value::symbol("select-window"),
        Value::list(vec![Value::make_window(right.0)]),
    ]);
    assert_eq!(move_to(700.0, "nil"), None);
    assert_eq!(move_to(100.0, "t"), None);
    assert_eq!(move_to(700.0, "t"), selects_the_right_one);
    assert_eq!(move_to(710.0, "t"), None);
    assert_eq!(move_to(100.0, "t"), None);
    assert_eq!(move_to(700.0, "-0.2"), selects_the_right_one);

    assert_eq!(move_to(100.0, "t"), None);
    let queue = &mut eval.command_loop_mut().keyboard.pending_input_events;
    queue.push_back(InputEvent::MouseMove {
        x: 700.0,
        y: 100.0,
        modifiers: Modifiers::none(),
        target_frame_id: frame.0,
        time: observe_platform_now(),
    });
    eval.service_wait_request_special_input_events().unwrap();
    assert_eq!(
        eval.read_char_with_timeout(Some(std::time::Duration::ZERO))
            .unwrap()
            .map(|event| list_to_vec(&event).unwrap()),
        selects_the_right_one,
        "a move that arrives while the editor waits"
    );
}

#[test]
fn an_event_that_was_read_knows_its_base_modifiers_and_kind() {
    let mut pointer = Pointer::new();
    let turn = |modifiers| InputEvent::MouseScroll {
        delta_x: 0.0,
        delta_y: 1.0,
        travel: None,
        x: 22.0,
        y: 12.0,
        modifiers,
        target_frame_id: pointer.frame.0,
        time: observe_platform_now(),
    };
    let control_shift = Modifiers {
        ctrl: true,
        shift: true,
        ..Modifiers::none()
    };
    let events = [
        turn(Modifiers::ctrl()),
        turn(Modifiers::ctrl()),
        InputEvent::key_press(KeyEvent::named_with_mods(NamedKey::F(6), control_shift)),
    ];
    for event in events {
        let queue = &mut pointer
            .eval
            .command_loop_mut()
            .keyboard
            .pending_input_events;
        queue.push_back(event);
        let read = pointer
            .eval
            .read_char_with_timeout(Some(std::time::Duration::ZERO));
        assert!(read.unwrap().is_some());
    }
    let known = pointer
        .eval
        .eval_str(
            "(mapcar (lambda (head) (cons (get head 'event-kind) (get head 'event-symbol-elements)))
                     '(C-wheel-up C-double-wheel-up C-S-f6))",
        )
        .unwrap();
    assert_eq!(
        print_value(&known),
        "((mouse-click wheel-up control click) (mouse-click wheel-up control double) \
         (function-key f6 control shift))"
    );
}

#[test]
fn every_button_works_on_the_tab_bar_and_a_tab_can_be_dragged() {
    let mut pointer = Pointer::new();
    let presentation = pointer.eval.begin_interaction_presentation();
    let tabs = ["a", "b"].map(|name| {
        let posn_string = Value::cons(Value::string(name), Value::fixnum(0));
        let target = PresentedMouseTarget {
            area: PresentedMouseArea::TabBar,
            posn_string,
        };
        pointer
            .eval
            .register_presented_mouse_target(presentation, target)
    });
    let mut use_tab = |tab: usize, x: f32, button: u8, pressed: bool| {
        let event = InputEvent::PresentedPointer {
            presentation,
            interaction: tabs[tab],
            pressed,
            button,
            x,
            y: 8.0,
            emacs_frame_id: pointer.frame.0,
            time: observe_platform_now(),
        };
        let mut parts = list_to_vec(&pointer.feed(event).unwrap()).unwrap();
        let head = print_value(&parts.remove(0));
        let places: Vec<_> = parts
            .iter()
            .filter_map(list_to_vec)
            .map(|position| [1, 2, 4].map(|part| print_value(&position[part])).join(" "))
            .collect();
        format!("{head} {}", places.join(" / "))
    };
    assert_eq!(
        [
            use_tab(0, 24.0, 2, true),
            use_tab(0, 24.0, 2, false),
            use_tab(0, 24.0, 1, true),
            use_tab(1, 124.0, 1, false),
        ],
        [
            "down-mouse-2 tab-bar (24 . 8) (\"a\" . 0)",
            "mouse-2 tab-bar (24 . 8) (\"a\" . 0)",
            "down-mouse-1 tab-bar (24 . 8) (\"a\" . 0)",
            "drag-mouse-1 tab-bar (24 . 8) (\"a\" . 0) / tab-bar (124 . 8) (\"b\" . 0)",
        ]
    );
}

/// Expected: Emacs 31, `--batch`.
#[test]
fn a_dropped_down_event_stays_among_the_raw_keys_of_a_click_in_the_fringe() {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::runtime_startup_context();
    let mut print = |form: &str| {
        let result = eval.eval_str(form).expect("click in the fringe");
        crate::emacs_core::print::print_value(&result)
    };
    print(
        "(progn
           (put 'mouse-1 'event-kind 'mouse-click)
           (put 'down-mouse-1 'event-kind 'mouse-click)
           (setq fringe-posn (list (selected-window) 'left-fringe '(5 . 5) 0 nil 1)
                 fringe-clicks (list (list 'down-mouse-1 fringe-posn) (list 'mouse-1 fringe-posn))
                 fringe-log nil)
           (defun fringe-heads (keys) (mapcar (lambda (key) (or (car-safe key) key)) keys))
           (defun fringe-keys ()
             (interactive)
             (push (list (fringe-heads (this-command-keys-vector))
                         (fringe-heads (this-single-command-raw-keys)))
                   fringe-log)))",
    );
    assert_eq!(
        print(
            "(let ((overriding-local-map (make-sparse-keymap)))
               (define-key overriding-local-map [left-fringe mouse-1] 'fringe-keys)
               (execute-kbd-macro (vconcat fringe-clicks))
               fringe-log)"
        ),
        "(((left-fringe mouse-1) (down-mouse-1 mouse-1)))"
    );
    // Without a binding the click must not become a part of the next key.
    assert_eq!(
        print(
            "(let ((pre-command-hook '(fringe-keys)))
               (setq fringe-log nil)
               (execute-kbd-macro (vconcat fringe-clicks [?a]))
               (car fringe-log))"
        ),
        "((97) (97))"
    );
}

#[test]
fn rows_for_a_later_scroll_are_not_laid_out_during_a_drag() {
    let mut pointer = Pointer::new();
    let runs = std::rc::Rc::new(std::cell::Cell::new(0));
    let counter = std::rc::Rc::clone(&runs);
    pointer.eval.display_idle_maintenance_fn = Some(Box::new(move |_| {
        counter.set(counter.get() + 1);
        Default::default()
    }));
    let waits = |pointer: &mut Pointer| {
        runs.set(0);
        pointer
            .eval
            .display_idle_maintenance_deadline(true, false)
            .unwrap();
        runs.get()
    };
    assert_eq!(waits(&mut pointer), 1);
    pointer.press(MouseButton::Left, (22.0, 12.0));
    assert_eq!(waits(&mut pointer), 0);
    pointer.release(MouseButton::Left, (60.0, 12.0));
    assert_eq!(waits(&mut pointer), 1);
}

/// Pointer input to the scroll bar of a window that shows the first of 1,000
/// characters. Its thumb is 20 pixels high and can go down by 180.
#[test]
fn a_scroll_bar_scrolls_like_that_of_gtk() {
    let (mut eval, frame, window) = frame_with_a_divider();
    let buffer = eval.buffer_manager().current_buffer_id().unwrap();
    eval.buffer_manager_mut()
        .get_mut(buffer)
        .unwrap()
        .insert(&"x".repeat(1000));
    eval.frame_manager_mut()
        .get_mut(frame)
        .unwrap()
        .find_window_mut(WindowId(window))
        .unwrap()
        .set_window_end_from_positions(
            LispCharPos1::new(1001),
            EmacsBytePos::new(1000),
            LispCharPos1::new(2),
            EmacsBytePos::new(1),
            0,
        );
    let mut pointer = Pointer {
        eval,
        frame,
        modifiers: Modifiers::none(),
    };
    let bounds = neomacs_display_protocol::FrameRect::new(180.0, 10.0, 16.0, 200.0).unwrap();
    let mut scroll = |modifiers: Modifiers, button: MouseButton, ys: &[f32]| {
        pointer.modifiers = modifiers;
        let observe = |y: f32| {
            let kind = neomacs_display_protocol::PresentedRegionKind::RightScrollBar;
            region_observed_at(window, kind, bounds, 188.0, 10.0 + y)
        };
        feed(&mut pointer.eval, observe(ys[0]), frame);
        let mut events = vec![pointer.press(button, (188.0, 10.0 + ys[0]))];
        for y in &ys[1..] {
            let motion = InputEvent::MouseMove {
                x: 188.0,
                y: 10.0 + y,
                modifiers: Modifiers::none(),
                target_frame_id: frame.0,
                time: observe_platform_now(),
            };
            assert!(
                !pointer
                    .eval
                    .input_event_is_wait_request_special_now(&motion),
                "a motion that scrolls is a command"
            );
            events.push(pointer.feed(motion));
        }
        events.push(pointer.release(button, (188.0, 10.0 + ys.last().unwrap())));
        events
            .iter()
            .flatten()
            .map(|event| {
                let event = list_to_vec(event).unwrap();
                assert_eq!(print_value(&event[0]), "mouse-1");
                let position = list_to_vec(&event[1]).unwrap();
                assert_eq!(position[0], Value::make_window(window));
                assert_eq!(print_value(&position[1]), "vertical-scroll-bar");
                format!(
                    "{} {}",
                    print_value(&position[4]),
                    print_value(&position[2])
                )
            })
            .collect::<Vec<_>>()
    };
    let plain = Modifiers::none();
    let shift = Modifiers {
        shift: true,
        ..plain
    };
    let (left, middle, right) = (MouseButton::Left, MouseButton::Middle, MouseButton::Right);
    let end = "end-scroll (0 . 0)";
    // Beside the thumb: its middle goes to the pointer and follows it.
    assert_eq!(
        scroll(plain, left, &[100.0, 118.0, 118.0, 900.0]),
        [
            "handle (4995000 . 9990000)",
            "handle (5994000 . 9990000)",
            "handle (9990000 . 9990000)",
            end
        ]
    );
    // On the thumb: it is held where it was taken.
    assert_eq!(scroll(plain, left, &[5.0]), [""; 0]);
    assert_eq!(
        scroll(plain, middle, &[5.0, 23.0]),
        ["handle (999000 . 9990000)", end]
    );
    assert_eq!(
        scroll(plain, middle, &[100.0]),
        ["below-handle (0 . 0)", end]
    );
    assert_eq!(scroll(shift, left, &[100.0]), ["below-handle (0 . 0)", end]);
    assert_eq!(scroll(plain, right, &[100.0]), [""; 0]);
    // The next click elsewhere is an ordinary one.
    assert_eq!(
        heads(&pointer.click(MouseButton::Left, (22.0, 12.0))),
        named(&[("down-mouse-1", None), ("mouse-1", None)])
    );
}
