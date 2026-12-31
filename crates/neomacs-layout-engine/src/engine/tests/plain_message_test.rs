//! Messages of one plain line, shown again and again while a command runs.

use super::super::LayoutEngine;
use neomacs_display_protocol::mini_window_update::MiniWindowUpdate;
use neovm_core::emacs_core::{Context, Value};
use neovm_core::window::{DisplayFrameExt, DisplayFrameManagerExt, FrameId};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// What one message put into the mini-window.
#[derive(Debug)]
struct Shown {
    update: MiniWindowUpdate,
    /// The text was laid out, not derived from the message before.
    laid_out: bool,
}

struct Messages {
    eval: Context,
    /// Forget the last message before the next one.
    forget: Rc<Cell<bool>>,
    shown: Rc<RefCell<Option<Shown>>>,
}

impl Messages {
    /// A frame of 80 columns.
    fn new(graphical: bool) -> Self {
        let mut eval = neovm_core::emacs_core::eval_hook_installers::new_context();
        eval.set_variable("noninteractive", Value::NIL);
        eval.set_variable("inhibit-redisplay", Value::NIL);
        let frame = test_frame(&mut eval, graphical);
        let mut engine = if graphical {
            let mut engine = crate::font::metrics::test_catalog::layout_engine();
            crate::font::metrics::test_catalog::enable_metrics(&mut engine);
            engine
        } else {
            LayoutEngine::new_without_font_metrics()
        };
        if graphical {
            super::realize_test_gui_frame(&mut eval, frame);
        }
        engine.layout_frame_rust(&mut eval, frame);
        let forget = Rc::new(Cell::new(false));
        let shown = Rc::new(RefCell::new(None));
        let (forgetting, seen) = (Rc::clone(&forget), Rc::clone(&shown));
        eval.redisplay_fn = Some(neovm_core::emacs_core::eval::redisplay_painting(|_| {}));
        eval.redisplay_prepare_fn = Some(Box::new(move |eval, request| {
            if forgetting.get() {
                engine.plain_message = None;
            }
            let _ = crate::neovm_bridge::take_snapshot_work();
            let result = engine.prepare_minibuffer_geometry(eval, request);
            let laid_out = crate::neovm_bridge::take_snapshot_work().0 > 0;
            if let Some(update) = engine.take_mini_window_update() {
                *seen.borrow_mut() = Some(Shown { update, laid_out });
            }
            result
        }));
        Self {
            eval,
            forget,
            shown,
        }
    }

    fn eval(&mut self, code: &str) -> Option<Shown> {
        self.shown.take();
        self.eval.eval_str(code).unwrap();
        self.shown.take()
    }

    fn send(&mut self, message: &str) -> Shown {
        self.eval(&format!("(message \"%s\" {message:?})"))
            .unwrap_or_else(|| panic!("nothing shown for {message:?}"))
    }

    /// Send MESSAGE as if it were the first one.
    fn send_first(&mut self, message: &str) -> Shown {
        self.forget.set(true);
        let shown = self.send(message);
        self.forget.set(false);
        assert!(shown.laid_out);
        shown
    }
}

fn test_frame(eval: &mut Context, graphical: bool) -> FrameId {
    let buffer = eval.buffer_manager().current_buffer().unwrap().id();
    let (width, height) = if graphical { (640, 400) } else { (80, 25) };
    let id = eval
        .frame_manager_mut()
        .create_frame("plain-messages", width, height, buffer);
    let frame = eval.frame_manager_mut().get_mut(id).unwrap();
    frame.initial = false;
    frame.visibility = neovm_core::window::FrameVisibility::Visible;
    if !graphical {
        frame.char_width = 1.0;
        frame.char_height = 1.0;
        frame.font_pixel_size = 1.0;
        frame.set_window_system(None);
        frame.set_window_layout_text_size(80, 25);
        frame.shrink_mini_window();
    }
    assert!(eval.frame_manager_mut().select_frame(id));
    id
}

/// UPDATE without the identities that every new row gets, and without the
/// fonts, whose order means nothing.
fn description(update: &MiniWindowUpdate) -> String {
    let text = format!("{update:?}");
    let (start, rest) = text.split_once(", fonts: ").unwrap();
    let (_, end) = rest.split_once("shaped_clusters: ").unwrap();
    let text = [start, end].concat();
    let mut parts = text.split("RowAppearance(");
    let first = parts.next().unwrap_or_default().to_owned();
    parts.fold(first, |mut all, part| {
        all.push_str(part.split_once(')').map_or(part, |(_, rest)| rest));
        all
    })
}

#[test]
fn a_message_is_shown_although_fontifying_it_sends_another() {
    for graphical in [true, false] {
        let mut messages = Messages::new(graphical);
        let shown = messages.eval(
            r#"(progn
                 (setq calls 0)
                 (setq fontification-functions
                       (list (lambda (_pos)
                               (setq calls (1+ calls))
                               (message "fontified\n%s" calls))))
                 (message "hello"))"#,
        );
        assert!(shown.is_some());
        messages.eval("(setq fontification-functions nil)");
        assert!(!description(&messages.send("bye").update).is_empty());
    }
}

const ALPHABET: &str = " !\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ";

#[test]
fn a_plain_message_follows_from_the_last_one_without_a_layout() {
    for graphical in [true, false] {
        let mut messages = Messages::new(graphical);
        assert!(messages.send(ALPHABET).laid_out);
        for text in [
            "A",
            "COMPILING FILE 12 OF 300...",
            "->",
            "  B",
            "C  ",
            ALPHABET,
        ] {
            let followed = messages.send(text);
            assert!(!followed.laid_out, "{graphical} {text:?}");
            let complete = messages.send_first(text);
            assert_eq!(
                description(&followed.update),
                description(&complete.update),
                "{graphical} {text:?}"
            );
            let (shown, expected) = (&followed.update, &complete.update);
            assert_eq!(shown.char_fonts(), expected.char_fonts(), "{text:?}");
            assert_eq!(expected.char_fonts().is_empty(), !graphical);
            for (id, font) in expected.fonts() {
                assert_eq!(shown.fonts().get(id), Some(font), "{text:?}");
            }
            messages.send(ALPHABET);
        }
    }
}

#[test]
fn a_message_is_laid_out_when_it_does_not_follow_from_the_last_one() {
    for graphical in [true, false] {
        let mut messages = Messages::new(graphical);
        messages.send(ALPHABET);
        for text in [
            "a",
            "\u{e9}",
            "A\tB",
            "A\nB",
            &"A".repeat(80),
            &"A".repeat(200),
        ] {
            messages.send(ALPHABET);
            // A message that needs more lines is shown by a complete redisplay.
            let code = format!("(message \"%s\" {text:?})");
            assert!(
                messages.eval(&code).is_none_or(|shown| shown.laid_out),
                "{graphical} {text:?}"
            );
        }
        for code in [
            "(message \"%s\" (propertize \"A\" 'face 'bold))",
            "(progn (set-default 'line-prefix \"B\") (message \"A\"))",
            "(progn (set-default 'line-prefix nil) \
               (setq glyphless-char-display (make-char-table 'glyphless-char-display)) \
               (set-char-table-range glyphless-char-display ?B 'thin-space) (message \"AB\"))",
            "(progn (setq glyphless-char-display nil) \
               (set-char-table-range composition-function-table ?- \
                 (list (vector \"->\" 0 'font-shape-gstring))) (message \"->\"))",
        ] {
            messages.send(ALPHABET);
            assert!(
                messages.eval(code).is_none_or(|shown| shown.laid_out),
                "{graphical} {code}"
            );
        }
    }
}

#[test]
fn a_message_fits_the_frame_that_showed_a_taller_mini_window() {
    use super::FrameLayoutAttempt;
    use neomacs_display_protocol::SealedFramePresentation;

    let mut eval = neovm_core::emacs_core::eval_hook_installers::new_context();
    eval.set_variable("noninteractive", Value::NIL);
    eval.set_variable("inhibit-redisplay", Value::NIL);
    eval.set_variable("resize-mini-windows", Value::T);
    let frame = test_frame(&mut eval, true);
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    crate::font::metrics::test_catalog::enable_metrics(&mut engine);
    super::realize_test_gui_frame(&mut eval, frame);
    let engine = Rc::new(RefCell::new(engine));
    let shown = Rc::new(RefCell::new(None));
    let (preparing, seen) = (Rc::clone(&engine), Rc::clone(&shown));
    eval.redisplay_fn = Some(neovm_core::emacs_core::eval::redisplay_painting(|_| {}));
    eval.redisplay_prepare_fn = Some(Box::new(move |eval, request| {
        let mut engine = preparing.borrow_mut();
        let result = engine.prepare_minibuffer_geometry(eval, request);
        *seen.borrow_mut() = engine.take_mini_window_update();
        result
    }));

    eval.eval_str("(message \"A\\nB\\nC\\nD\")").unwrap();
    let attempt = engine
        .borrow_mut()
        .redisplay_frame_attempt(&mut eval, frame);
    let FrameLayoutAttempt::Prepared(mut on_screen) = attempt else {
        panic!("the frame was not laid out");
    };
    let mini = |frame: &SealedFramePresentation| {
        let mut infos = frame.state().window_infos.iter();
        infos.find(|info| info.is_minibuffer).unwrap().bounds
    };
    let tall = mini(&on_screen);

    // The end of a minibuffer session does this, and nothing is laid out yet.
    let live = eval.frame_manager_mut().get_mut(frame).unwrap();
    live.shrink_mini_window();
    eval.eval_str("(message \"A\")").unwrap();
    let update = shown.take().expect("the message is shown at once");
    assert!(on_screen.update_mini_window(&update, true));
    let short = mini(&on_screen);
    assert!(short.height < tall.height, "{short:?} {tall:?}");
    assert_eq!(short.bottom(), tall.bottom());
    SealedFramePresentation::seal(on_screen.into_state()).unwrap();
}
