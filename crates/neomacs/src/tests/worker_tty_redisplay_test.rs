//! C4b-redisplay R4 review S1: a TTY pass on a worker's OS thread would
//! realize faces against that thread's unconfigured terminal runtime and write
//! them into the World face table. Until the terminal runtime is reached
//! through the World, the TTY seam reports Busy off the display thread, and
//! main's next redisplay paints (the busy frame is not recorded).

use super::*;
use neovm_core::emacs_core::print::print_value;
use std::sync::Mutex;
use std::thread::ThreadId;

static RENDERS: Mutex<Vec<ThreadId>> = Mutex::new(Vec::new());

struct RecordingTerminal;

impl AuxiliaryTerminals for RecordingTerminal {
    fn try_render_selected(&self, _evaluator: &mut Context) -> bool {
        RENDERS.lock().unwrap().push(std::thread::current().id());
        true
    }

    fn try_update_mini_window(
        &self,
        _evaluator: &mut Context,
        _frame: FrameId,
        _update: &neomacs_display_protocol::mini_window_update::MiniWindowUpdate,
    ) -> bool {
        true
    }
}

#[test]
fn a_worker_tty_pass_is_busy_and_main_paints_next() {
    let mut eval = neovm_core::emacs_core::eval_hook_installers::new_context();
    install_headless_tty_redisplay(&mut eval, Some(Rc::new(RecordingTerminal)));
    // The worker's redisplay does not reach the TTY renderer. (Were this a
    // simulated thread on main's OS thread, the renderer would run here and
    // the assertion below would fail, so a pass also proves a real worker.)
    let worker = eval
        .eval_str("(thread-join (make-thread (lambda () (redisplay t))))")
        .unwrap();
    assert_eq!(print_value(&worker), "t");
    assert!(
        RENDERS.lock().unwrap().is_empty(),
        "no TTY pass ran on the worker's thread"
    );
    // Main's next, non-forced redisplay still paints: the worker's Busy pass
    // recorded nothing.
    eval.eval_str("(redisplay)").unwrap();
    let renders = RENDERS.lock().unwrap().clone();
    assert_eq!(
        renders,
        vec![std::thread::current().id()],
        "main painted once"
    );
}
