//! Another cursor shape, another selected window or another pixel offset keeps
//! the rows.

use super::face_overlay_replay_test::assert_matches_full_layout;
use super::*;

fn session(text: &str) -> (Context, neovm_core::window::FrameId, LayoutEngine) {
    let (mut eval, frame, _, _) = incr_editing_frame(text, 640, 240);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str("(goto-char 12)").expect("point");
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    (eval, frame, engine)
}

#[test]
fn another_cursor_shape_keeps_the_rows() {
    let (mut eval, frame, mut engine) = session("first line\nsecond line\nthird 文字 line\n");
    let mut rows = |form: &str, reuse: fn(&LayoutStats) -> usize| {
        eval.eval_str(form)
            .unwrap_or_else(|error| panic!("{form}: {error:?}"));
        engine.layout_frame_rust(&mut eval, frame);
        let stats = engine.last_layout_stats();
        assert_eq!(
            (stats.full_windows, reuse(&stats)),
            (0, 1),
            "{form}: {stats:?}"
        );
        assert_matches_full_layout(&mut eval, &mut engine, frame, form);
    };
    for form in [
        "(setq cursor-type 'bar)",
        "(setq cursor-type 'box)",
        "(setq cursor-type 'hollow)",
        "(setq cursor-type '(hbar . 3))",
        "(setq cursor-type nil)",
        "(setq cursor-type '(bar . 3))",
        "(progn (goto-char 30) (setq cursor-type t))",
    ] {
        rows(form, |stats| stats.cursor_only_windows);
    }
    for form in [
        "(progn (insert \"x\") (setq cursor-type 'bar))",
        "(progn (delete-region 13 14) (setq cursor-type 'box))",
    ] {
        rows(form, |stats| stats.edit_windows);
    }
}

#[test]
fn another_cursor_shape_stays_on_the_string_that_asks_for_the_cursor() {
    let (mut eval, frame, mut engine) = session("first line\nsecond line\nthird line\n");
    eval.eval_str(
        "(overlay-put (make-overlay 12 12) 'before-string \
           (concat \"shown \" (propertize \"here\" 'cursor 1)))",
    )
    .expect("overlay");
    engine.layout_frame_rust(&mut eval, frame);
    for form in ["(setq cursor-type 'bar)", "(setq cursor-type 'box)"] {
        eval.eval_str(form).expect("cursor");
        engine.layout_frame_rust(&mut eval, frame);
        assert_matches_full_layout(&mut eval, &mut engine, frame, form);
    }
}

#[test]
fn another_selected_window_keeps_the_rows() {
    let (mut eval, frame, mut engine) = session("first line\nsecond line\nthird line\n");
    let first = eval.frame_manager().get(frame).unwrap().selected_window;
    let buffer = eval.buffer_manager().current_buffer().unwrap().id();
    eval.frame_manager_mut()
        .split_window(
            frame,
            first,
            neovm_core::window::SplitDirection::Vertical,
            buffer,
            None,
            neovm_core::window::SplitPlacement::AfterTarget,
        )
        .expect("split");
    engine.layout_frame_rust(&mut eval, frame);
    engine.layout_frame_rust(&mut eval, frame);
    for _ in 0..3 {
        eval.eval_str("(select-window (next-window))")
            .expect("select");
        engine.layout_frame_rust(&mut eval, frame);
        let stats = engine.last_layout_stats();
        assert_eq!(
            (stats.full_windows, stats.cursor_only_windows),
            (0, 2),
            "{stats:?}"
        );
        assert_matches_full_layout(&mut eval, &mut engine, frame, "select");
    }
}

/// The room for rows of the smallest font grows with the pixel offset.
#[test]
fn another_pixel_offset_keeps_the_rows() {
    let text = "first (small) line\n".repeat(120);
    for numbers in ["nil", "'relative", "t"] {
        let (mut eval, frame, mut engine) = session(&text);
        eval.eval_str(&format!(
            "(progn (setq display-line-numbers {numbers}) \
               (put-text-property 7 14 'face '(:height 60)) \
               (goto-char 200) (set-window-start nil 1))"
        ))
        .expect("small text");
        engine.layout_frame_rust(&mut eval, frame);
        engine.layout_frame_rust(&mut eval, frame);
        for offset in [3, 9, 14, 5, 0] {
            eval.eval_str(&format!("(set-window-vscroll nil {offset} t t)"))
                .expect("offset");
            engine.layout_frame_rust(&mut eval, frame);
            let stats = engine.last_layout_stats();
            let label = format!("offset {offset}, line numbers {numbers}");
            if numbers != "t" {
                assert_eq!(stats.full_windows, 0, "{label}: {stats:?}");
            }
            assert_matches_full_layout(&mut eval, &mut engine, frame, &label);
        }
    }
}

#[test]
fn the_cursor_of_a_line_scrolled_out_by_pixels_is_not_drawn() {
    let (mut eval, frame, mut engine) = session(&"some line\n".repeat(60));
    eval.eval_str("(progn (goto-char 3) (set-window-vscroll nil 45 t t))")
        .expect("offset");
    engine.layout_frame_rust(&mut eval, frame);
    engine.layout_frame_rust(&mut eval, frame);
    for form in [
        "(goto-char 5)",
        "(save-excursion (goto-char 52) (insert \"more\"))",
        "(goto-char 2)",
        "(save-excursion (goto-char 82) (delete-char 3))",
    ] {
        eval.eval_str(form).expect("form");
        engine.layout_frame_rust(&mut eval, frame);
        let shown = engine.last_frame_display_state.as_ref().expect("frame");
        assert!(
            shown.phys_cursor.is_none(),
            "{form}: {:?}",
            shown.phys_cursor
        );
        if form.starts_with("(goto-char") {
            assert_eq!(engine.last_layout_stats().full_windows, 0, "{form}");
        }
        assert_matches_full_layout(&mut eval, &mut engine, frame, form);
    }
}
