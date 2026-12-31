//! The height of a prompt that a command, such as one that shows completions,
//! measured before the redisplay.

use super::*;
use neovm_core::emacs_core::eval::{RedisplayMiniGeometryRequest, RedisplayMiniGeometrySource};
use neovm_core::window::WindowLayoutQueryScope as Scope;

struct Prompt {
    eval: Context,
    engine: LayoutEngine,
    frame: neovm_core::window::FrameId,
    window: neovm_core::window::WindowId,
    buffer: neovm_core::buffer::BufferId,
}

impl Prompt {
    fn new() -> Self {
        let (mut eval, frame, _buffer, _window) = incr_editing_frame("text\n", 800, 600);
        realize_test_gui_frame(&mut eval, frame);
        let engine = crate::font::metrics::test_catalog::layout_engine();
        eval.eval_str(
            "(progn (setq resize-mini-windows 'grow-only max-mini-window-height 20)
                    (set-window-buffer (minibuffer-window) (get-buffer-create \" *Minibuf-1*\"))
                    (select-window (minibuffer-window))
                    (set-buffer \" *Minibuf-1*\"))",
        )
        .unwrap();
        let window = eval
            .frame_manager()
            .get(frame)
            .unwrap()
            .minibuffer_window
            .unwrap();
        let buffer = eval.buffer_manager().current_buffer().unwrap().id();
        Self {
            eval,
            engine,
            frame,
            window,
            buffer,
        }
    }

    fn number(&mut self, code: &str) -> i64 {
        self.eval.eval_str(code).unwrap().as_fixnum().unwrap()
    }

    /// What `window-text-pixel-size` asks for the whole prompt.
    fn measure(&mut self, geometry_only: bool) {
        let (buffer, start) = (self.buffer, LispCharPos1::new(1));
        let end = LispCharPos1::new(self.number("(point-max)"));
        let width = usize::try_from(self.number("(window-body-width nil t)")).ok();
        let scope = if geometry_only {
            Scope::TextExtentGeometry {
                buffer,
                start,
                end,
                width,
                height: None,
            }
        } else {
            Scope::TextExtent {
                buffer,
                start,
                end,
                width,
                height: None,
            }
        };
        self.engine
            .query_window_layout(&mut self.eval, self.frame, self.window, scope)
            .unwrap();
    }

    fn known_height(&self) -> Option<f32> {
        self.engine
            .query_cache
            .accessible_height(&self.eval, self.frame, self.window)
    }

    fn walked_height(&mut self) -> Option<f32> {
        self.engine
            .layout_frame_rust_for_purpose_inner(
                &mut self.eval,
                self.frame,
                LayoutPurpose::MiniPreparation {
                    window_id: self.window,
                },
                None,
                None,
            )
            .unwrap();
        self.engine.mini_preparation_height
    }

    /// Prepare a redisplay, and tell whether that laid out the prompt.
    fn prepare(&mut self) -> bool {
        let _ = crate::neovm_bridge::take_snapshot_work();
        self.engine
            .prepare_minibuffer_geometry(
                &mut self.eval,
                RedisplayMiniGeometryRequest {
                    frame: self.frame,
                    window: self.window,
                    buffer: self.buffer,
                    source: RedisplayMiniGeometrySource::ActiveMinibuffer,
                    exact: false,
                    paint: false,
                },
            )
            .unwrap();
        crate::neovm_bridge::take_snapshot_work().0 > 0
    }
}

#[test]
fn a_measured_prompt_is_as_high_as_the_redisplay_makes_it() {
    let mut prompt = Prompt::new();
    let mut wrong = Vec::new();
    for truncate in ["nil", "t"] {
        for text in [
            "(insert \"M-x org\")",
            "(insert \"M-x \" (make-string 300 ?a))",
            "(insert \"one\\ntwo\\n\")",
            "(insert \"M-x \" (propertize \"tall\" 'face '(:height 2.0)))",
            "(insert \"a\" (propertize \"b\" 'display \"x\\ny\\nz\") \"c\")",
            "(progn (insert \"M-x \") (overlay-put (make-overlay (point-max) (point-max)) 'after-string \"\\nfirst\\nsecond\\nthird\"))",
            "(progn (insert \"M-x \") (overlay-put (make-overlay (point-max) (point-max)) 'after-string \"\\nfirst\\nsecond\\n\"))",
            "(progn (insert \"M-x \") (overlay-put (make-overlay 1 1) 'before-string \"12/34 \") (overlay-put (make-overlay (point-max) (point-max)) 'after-string (concat \"\\n\" (make-string 300 ?b))))",
            "(progn (insert \"M-x \") (set (make-local-variable 'line-spacing) 3) (overlay-put (make-overlay (point-max) (point-max)) 'after-string \"\\nfirst\\nsecond\"))",
        ] {
            for geometry_only in [false, true] {
                prompt
                    .eval
                    .eval_str(&format!(
                        "(progn (delete-all-overlays) (erase-buffer) (kill-local-variable 'line-spacing)
                                (set (make-local-variable 'truncate-lines) {truncate}) {text})"
                    ))
                    .unwrap();
                prompt.measure(geometry_only);
                let known = prompt.known_height();
                let walked = prompt.walked_height();
                // Plain text is measured without a layout that tells a height.
                if known.map_or(text.contains("overlay-put"), |_| known != walked) {
                    wrong.push(format!(
                        "{text} {truncate} {geometry_only}: {known:?}, {walked:?}"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_measured_prompt_is_not_laid_out_again_for_its_height() {
    let mut prompt = Prompt::new();
    prompt
        .eval
        .eval_str(
            "(progn (insert \"M-x \") (setq shown (make-overlay (point-max) (point-max)))
                    (overlay-put shown 'after-string \"\\nfirst\\nsecond\"))",
        )
        .unwrap();
    assert!(prompt.prepare(), "nothing measured it");
    prompt.measure(false);
    assert!(!prompt.prepare(), "measured");
    for change in [
        "(insert \"o\")",
        "(overlay-put shown 'after-string \"\\nfirst\\nthird\")",
        "(put-text-property 1 3 'face '(:height 2.0))",
        "(set (make-local-variable 'truncate-lines) t)",
        "(goto-char 1)",
    ] {
        prompt.measure(false);
        prompt.eval.eval_str(change).unwrap();
        assert!(prompt.prepare(), "{change}");
    }
}
