//! The DISPLAY entry must read the same live coordinates as format-mode-line.

//! Re-homed from display::xdisp::tests (TEST-SUPPORT-DESIGN 1a, boot facade).
use crate::display_evaluation::DisplayEvaluationContextExt;
use crate::window::DisplayFrameManagerExt;
use neovm_value::value::Value;

#[test]
fn mode_line_display_point_tracks_eval_moves_and_restrictions() {
    crate::test_utils::init_test_tracing();
    let mut eval = crate::test_utils::new_context();
    eval.set_variable("noninteractive", Value::NIL);
    eval.eval_str(
        r#"(progn
             (erase-buffer)
             (insert "alpha\nbravo words\ncharlie\ndelta\necho\n")
             (goto-char (point-min)))"#,
    )
    .expect("point fixture");
    let buffer = eval
        .edit
        .buffers
        .current_buffer_id()
        .expect("current buffer");
    let frame = eval
        .frame_manager_mut()
        .create_frame("point-percent", 120, 40, buffer);
    assert!(eval.frame_manager_mut().select_frame(frame));
    let format = eval
        .eval_str(
            r#"'("start[%l/%c/%C]"
             (:eval (progn (forward-line 2) (forward-char 2) ""))
             "forward[%l/%c/%C][%l/%c/%C]"
             (:eval (progn (forward-line -1) (forward-char 4) ""))
             "backward[%l/%c/%C]"
             (:eval (progn (goto-char (point-min)) (forward-line 1)
                           (narrow-to-region (point) (point-max))
                           (forward-line 1) (forward-char 2) ""))
             "narrow[%l/%c/%C]"
             (:eval (progn (widen) ""))
             "widen[%l/%c/%C]"
             (:eval (save-excursion (goto-char (point-max)) ""))
             "excursion[%l/%c/%C]"
             (:eval (progn (goto-char (point-min)) ""))
             "restored[%l/%c/%C]")"#,
        )
        .expect("point format");
    let value = crate::emacs_core::xdisp::format_mode_line_for_display(
        &mut eval,
        format,
        Value::NIL,
        Value::NIL,
        120,
    );
    // Literal from interactive GNU31.1, same fields in mode_line_point_probe.el:
    // sandbox-run.sh <python> -B tmp/editpath-cont16/point-pty.py
    //   $GNU_EMACS_ORACLE_BIN -nw -Q -no-comp-spawn
    //   --eval="(setq native-comp-jit-compilation nil native-comp-async-report-warnings-errors 'silent)"
    //   -l crates/neomacs-tui-tests/tests/mode_line_point_probe.el
    // Original authority: tmp/editpath-cont16/point-gnu-r1/values.el.
    assert_eq!(
        value.as_utf8_str(),
        Some(
            "start[1/0/1]forward[3/2/3][3/2/3]backward[2/4/5]narrow[3/2/3]widen[3/2/3]excursion[3/2/3]restored[1/0/1]"
        )
    );
}

/// The column of the mode line is that of `current-column`.
#[test]
fn mode_line_column_counts_what_is_displayed() {
    let mut eval = crate::test_utils::new_context();
    eval.set_variable("noninteractive", Value::NIL);
    eval.eval_str(
        r#"(progn
             (erase-buffer)
             (setq tab-width 4 buffer-invisibility-spec t)
             (insert "one " (propertize "hidden" 'invisible t) " two\tx"
                     (propertize "yy" 'display "long string")
                     "end\u6f22\C-a!"))"#,
    )
    .expect("column fixture");
    let buffer = eval.edit.buffers.current_buffer_id().unwrap();
    let frame = eval
        .frame_manager_mut()
        .create_frame("columns", 120, 40, buffer);
    assert!(eval.frame_manager_mut().select_frame(frame));
    let columns = eval
        .eval_str(
            r#"(mapconcat (lambda (position)
                            (goto-char position)
                            (format-mode-line "%l:%c|%C"))
                          '(5 11 14 16 18 19 20 21 23 24 25) " ")"#,
        )
        .unwrap();
    assert_eq!(
        columns.as_utf8_str(),
        Some("1:4|5 1:4|5 1:7|8 1:12|13 1:24|25 1:24|25 1:25|26 1:26|27 1:29|30 1:31|32 1:32|33")
    );
}

/// GNU `redisplay_window` puts `PT` at `w->pointm` for every window but the
/// selected one (`src/xdisp.c:20614-20641`). The selected window of a frame
/// that is not selected is no exception.
#[test]
fn chrome_of_an_unselected_frame_sees_its_window_point() {
    let mut eval = crate::test_utils::new_context();
    eval.set_variable("noninteractive", Value::NIL);
    eval.eval_str(
        r#"(progn
             (insert "own\n")
             (set-buffer (get-buffer-create "shown"))
             (insert "alpha\nbravo\ncharlie\n")
             (goto-char 14))"#,
    )
    .expect("point fixture");
    let shown = eval.edit.buffers.current_buffer_id().unwrap();
    eval.eval_str(r#"(set-buffer "*scratch*")"#).unwrap();
    let own = eval.edit.buffers.current_buffer_id().unwrap();
    let mut create = |name, buffer| eval.frame_manager_mut().create_frame(name, 120, 40, buffer);
    let (selected, other) = (create("selected", own), create("other", shown));
    assert!(eval.frame_manager_mut().select_frame(selected));
    let window = eval.frame_manager().get(other).unwrap().selected_window;
    let window = Value::make_window(window.0);
    eval.set_variable("other-window", window);
    eval.eval_str("(set-window-point other-window 8)").unwrap();

    let format = eval
        .eval_str(r#"'("%l/%c " (:eval (format "%s %s" (point) (window-point))))"#)
        .expect("point format");
    let value = crate::emacs_core::xdisp::format_mode_line_for_display(
        &mut eval,
        format,
        window,
        Value::NIL,
        120,
    );
    assert_eq!(value.as_utf8_str(), Some("2/1 8 8"));
    let points = r#"(format "%s %s" (window-point other-window)
                            (save-current-buffer (set-buffer "shown") (point)))"#;
    let after = eval.eval_str(points).unwrap();
    assert_eq!(after.as_utf8_str(), Some("8 14"));

    let inside = eval
        .with_frame_display_context(other, |eval| eval.eval_str("(point)").unwrap())
        .expect("live frame");
    assert_eq!(inside, Value::fixnum(8));
    let after = eval.eval_str(points).unwrap();
    assert_eq!(after.as_utf8_str(), Some("8 14"));
}
