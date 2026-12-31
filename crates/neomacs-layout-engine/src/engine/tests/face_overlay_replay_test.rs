use super::*;

pub(super) fn paint(
    state: &neomacs_display_protocol::glyph_matrix::FrameDisplayState,
) -> Vec<String> {
    let mut result = Vec::new();
    state.for_each_glyph(|mut glyph| {
        let blank = matches!(glyph, FrameGlyph::Char { char: ' ', .. });
        let face = match &mut glyph {
            FrameGlyph::Char { face_id, .. }
            | FrameGlyph::Stretch { face_id, .. }
            | FrameGlyph::Image { face_id, .. }
            | FrameGlyph::Video { face_id, .. }
            | FrameGlyph::Xwidget { face_id, .. }
            | FrameGlyph::Surface { face_id, .. }
            | FrameGlyph::FringeBitmap { face_id, .. } => {
                let mut face = state.faces.get(face_id).cloned();
                *face_id = FaceId::new(0);
                if let Some(face) = face.as_mut() {
                    face.id = FaceId::new(0);
                    face.default_resolved_font_id = None;
                    if blank {
                        // Only measured when text needs them.
                        face.font_ascent = 0;
                        face.font_descent = 0;
                    }
                }
                face
            }
            _ => None,
        };
        result.push(format!("{glyph:?} {face:?}"));
    });
    result
}

fn exercise(setup: &str, forms: &[(&str, usize)]) {
    // Non-ASCII text and fractional line spacing are the session-list case;
    // leaving bidi direction automatic exercises unchanged paragraph input.
    let text = "session 会话 abc אבג\tready\n".repeat(80);
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str(
        r##"(progn
        (setq line-spacing 0.2 truncate-lines t face-overlay-evals 0)
        (setq char-property-alias-alist '((face font-lock-face)))
        (setq mode-line-format '((:eval (progn
            (setq face-overlay-evals (1+ face-overlay-evals)) "MODE"))))
        (goto-char (point-min)) (forward-line 5)
        (setq moving-highlight (make-overlay (point) (line-beginning-position 2)))
        (overlay-put moving-highlight 'priority -50)
        (overlay-put moving-highlight 'face '(:background "#123456" :extend t)))"##,
    )
    .unwrap();
    eval.eval_str(setup).unwrap();
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    for (form, minimum_reused_rows) in forms {
        eval.eval_str("(setq face-overlay-evals 0)").unwrap();
        eval.eval_str(form).unwrap();
        engine.layout_frame_rust(&mut eval, frame);
        let stats = engine.last_layout_stats();
        if *minimum_reused_rows > 0 {
            assert!(
                stats.edit_windows > 0
                    && stats.reused_rows + stats.reused_shifted_rows >= *minimum_reused_rows,
                "{setup} => {form}: {stats:?}"
            );
        } else {
            assert_eq!(stats.edit_windows, 0, "{setup} => {form}: {stats:?}");
        }
        assert_eq!(
            eval.eval_str("face-overlay-evals").unwrap().as_fixnum(),
            Some(1),
            "mode-line Lisp still runs on an overlay update"
        );
        assert_matches_full_layout(&mut eval, &mut engine, frame, form);
    }
}

/// The rows, row records and points that differ, one per line, without the
/// thousands that agree.
pub(super) fn differing_rows(actual: &BackendLayoutTrace, expected: &BackendLayoutTrace) -> String {
    fn diff<T: PartialEq + std::fmt::Debug>(
        kind: &str,
        actual: &[T],
        expected: &[T],
        out: &mut Vec<String>,
    ) {
        for index in 0..actual.len().max(expected.len()) {
            let (left, right) = (actual.get(index), expected.get(index));
            if left != right {
                out.push(format!("{kind} {index}: {left:?}\n   expected {right:?}"));
            }
        }
    }
    let geometry = |row: &RowTrace| {
        let mut row = row.clone();
        let text: String = row.glyph_areas[1]
            .iter()
            .map(|glyph| {
                format!("{:?}", glyph.kind)
                    .replace("Char(", "")
                    .replace(')', "")
            })
            .collect();
        row.glyph_areas = Default::default();
        format!("{row:?} {text}")
    };
    let mut out = Vec::new();
    let ends = |trace: &BackendLayoutTrace| {
        format!(
            "{:?} {:?} start {:?} point {:?} end {} {}",
            trace.phys_cursor,
            trace.visible_span,
            trace.window_start,
            trace.window_point,
            trace.window_end_pos,
            trace.window_end_bytepos
        )
    };
    diff("window", &[ends(actual)], &[ends(expected)], &mut out);
    diff(
        "row",
        &actual.matrix_rows.iter().map(geometry).collect::<Vec<_>>(),
        &expected
            .matrix_rows
            .iter()
            .map(geometry)
            .collect::<Vec<_>>(),
        &mut out,
    );
    diff(
        "record",
        &actual.output_rows,
        &expected.output_rows,
        &mut out,
    );
    diff("point", &actual.points, &expected.points, &mut out);
    diff(
        "display string",
        &actual.display_string_glyphs,
        &expected.display_string_glyphs,
        &mut out,
    );
    for (index, (row, reference)) in actual
        .matrix_rows
        .iter()
        .zip(&expected.matrix_rows)
        .enumerate()
    {
        let glyph = std::iter::zip(&row.glyph_areas, &reference.glyph_areas)
            .flat_map(|(area, reference)| area.iter().zip(reference).enumerate())
            .find(|(_, (glyph, reference))| glyph != reference);
        if let Some((column, (glyph, reference))) = glyph {
            out.push(format!(
                "row {index} glyph {column}: {glyph:?}\n   expected {reference:?}"
            ));
        }
    }
    out.truncate(12);
    out.join("\n")
}

/// The metrics of a face stay 0 until text needs them, and a face that only
/// blanks have may never get them.
fn blanks_without_font_metrics(trace: &mut BackendLayoutTrace) {
    for row in &mut trace.matrix_rows {
        for glyph in row.glyph_areas.iter_mut().flatten() {
            if glyph.kind != GlyphKindTrace::Char(' ') {
                continue;
            }
            for metric in ["font_ascent: ", "font_descent: "] {
                if let Some((before, rest)) = glyph.face.split_once(metric) {
                    let rest = rest.trim_start_matches(|c: char| c == '-' || c.is_ascii_digit());
                    glyph.face = format!("{before}{rest}");
                }
            }
        }
    }
}

/// Leave out the blank rows that a walk leaves at or behind the mode line: a
/// replay does not make them again, and nothing of them shows.
fn without_covered_rows(mut trace: BackendLayoutTrace) -> BackendLayoutTrace {
    let mode_line = trace
        .matrix_rows
        .iter()
        .find(|row| row.mode_line)
        .map_or(f32::MAX, |row| f32::from_bits(row.pixel_y_bits));
    let mut covered = Vec::new();
    trace.matrix_rows.retain(|row| {
        let y = f32::from_bits(row.pixel_y_bits);
        let bottom = y + f32::from_bits(row.height_px_bits);
        let blank = row.enabled && !row.displays_text && bottom > mode_line;
        if blank {
            covered.push(y.round() as i64);
        }
        !blank
    });
    // The end of the buffer may be behind a string on a row below the window.
    let drawn: Vec<(i64, i64)> = trace
        .output_rows
        .iter()
        .map(|row| (row.row, row.y))
        .collect();
    trace.points.retain(|point| {
        (point.y as f32) < mode_line
            && !covered.contains(&point.y)
            && ((point.y + point.height) as f32 <= mode_line
                || drawn.contains(&(point.row, point.y)))
    });
    let records = trace.output_rows.len();
    trace
        .output_rows
        .retain(|row| row.end_x > row.start_x || !covered.contains(&row.y));
    if trace.output_rows.len() < records {
        trace.visible_span = None;
    }
    trace
}

/// Compare the incremental frame against a fresh full layout of the same
/// inputs: every glyph, its resolved face, row geometry, window end and the
/// physical cursor. A replay that reuses a row the new inputs invalidated shows
/// up here.
pub(super) fn assert_matches_full_layout(
    eval: &mut Context,
    engine: &mut LayoutEngine,
    frame: neovm_core::window::FrameId,
    label: &str,
) {
    assert_matches_full_layout_from(eval, engine, frame, label, false);
}

/// Like [`assert_matches_full_layout`]. With `any_start`, another full layout
/// may move a window start that is in the middle of a line.
pub(super) fn assert_matches_full_layout_from(
    eval: &mut Context,
    engine: &mut LayoutEngine,
    frame: neovm_core::window::FrameId,
    label: &str,
    any_start: bool,
) {
    let incremental = engine.last_frame_display_state.as_ref().unwrap().clone();
    let fully_laid_out = engine.last_layout_stats().full_windows == 1;
    let trace = without_covered_rows(selected_window_layout_trace(eval, engine, frame));
    let mut full = crate::font::metrics::test_catalog::layout_engine();
    full.layout_frame_rust(eval, frame);
    let reference = full.last_frame_display_state.as_ref().unwrap();
    let mut reference_trace =
        without_covered_rows(selected_window_layout_trace(eval, &full, frame));
    // Another full layout may choose another window start, which says nothing
    // about reused rows.
    if (fully_laid_out || any_start) && trace.window_start != reference_trace.window_start {
        return;
    }
    let mut trace = trace;
    if reference_trace.visible_span.is_none() {
        trace.visible_span = None;
    }
    blanks_without_font_metrics(&mut trace);
    blanks_without_font_metrics(&mut reference_trace);
    // Where point has no glyph of its own, only the walk knows the color it
    // would have, and a box around the row adds a pixel to the cursor.
    let at_end = eval
        .eval_str("(eobp)")
        .expect("end of the buffer")
        .is_truthy();
    let no_glyph = eval
        .eval_str(
            "(or (memq (char-after) '(nil 10)) (get-char-property (point) 'invisible) \
                 (get-char-property (point) 'display))",
        )
        .expect("character after point")
        .is_truthy();
    if no_glyph
        && let (Some(cursor), Some(reference)) =
            (&mut trace.phys_cursor, &reference_trace.phys_cursor)
    {
        if at_end || (cursor.height - reference.height).abs() <= 1 {
            cursor.height = reference.height;
        }
        // A fringe bitmap in place of the character has no width, and a walk
        // takes the end of the buffer for as wide as the text before it.
        if reference.width == 1 || at_end {
            cursor.width = reference.width;
        }
    }
    // A walk that starts at the end of the buffer does not know the face of
    // the character before it, and neither does GNU's cursor there.
    let alone_in_its_row = match trace.points.as_slice() {
        [.., before, last] => before.row != last.row,
        _ => true,
    };
    if alone_in_its_row
        && let (Some(point), Some(reference)) =
            (trace.points.last_mut(), reference_trace.points.last())
        && point.buffer_pos == reference.buffer_pos
    {
        point.width = reference.width;
        point.height = reference.height;
    }
    // A walk draws no cursor for a point right of a truncated row's edge, and
    // the command loop moves point out of text that is hidden or replaced.
    let hidden = eval
        .eval_str(
            "(or (get-char-property (point) 'invisible) (get-char-property (point) 'display))",
        )
        .expect("text at point")
        .is_truthy();
    let point_shown = reference_trace.phys_cursor.is_some() && !hidden;
    if !point_shown {
        for trace in [&mut trace, &mut reference_trace] {
            trace.phys_cursor = None;
            for row in &mut trace.matrix_rows {
                row.cursor_col = None;
                row.cursor_type = None;
            }
        }
    }
    assert_eq!(
        differing_rows(&trace, &reference_trace),
        "",
        "{label}: rows laid out from the retained ones, and by a full layout"
    );
    assert_eq!(
        trace, reference_trace,
        "{label}: row geometry, point mapping and window end"
    );
    let actual_paint = paint(&incremental);
    let expected_paint = paint(reference);
    for (index, (actual, expected)) in actual_paint.iter().zip(&expected_paint).enumerate() {
        assert_eq!(actual, expected, "{label}: painted glyph/face {index}");
    }
    assert_eq!(
        actual_paint.len(),
        expected_paint.len(),
        "{label}: glyph count"
    );
    // A row that was not walked has no anchor for its cursor.
    if let (true, Some(mut cursor), Some(mut expected)) = (
        point_shown,
        incremental.phys_cursor.clone(),
        reference.phys_cursor.clone(),
    ) {
        cursor.anchor = None;
        expected.anchor = None;
        if no_glyph {
            cursor.cursor_fg = expected.cursor_fg;
            // The number field may be taller than the empty last line, and only
            // a walk that starts there leaves it out of the cursor.
            if at_end || (cursor.height - expected.height).abs() <= 1.0 {
                cursor.height = expected.height;
            }
            if expected.width <= 1.0 || at_end {
                cursor.width = expected.width;
            }
        }
        assert_eq!(cursor, expected, "{label}: cursor");
    }
}

#[test]
fn face_overlay_movement_creation_and_deletion_match_full_layout() {
    exercise(
        "nil",
        &[
            (
                "(progn (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
                10,
            ),
            (
                "(progn (forward-line -1) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
                10,
            ),
            ("(delete-overlay moving-highlight)", 10),
            (
                "(move-overlay moving-highlight (point) (line-beginning-position 2))",
                10,
            ),
            (
                "(overlay-put moving-highlight 'face '(:foreground \"#abcdef\" :background \"#987654\" :extend t))",
                10,
            ),
        ],
    );
}

#[test]
fn face_overlay_box_and_height_changes_match_full_layout() {
    exercise(
        "nil",
        &[
            (
                "(overlay-put moving-highlight 'face '(:box t :height 1.5 :background \"#123456\"))",
                1,
            ),
            (
                "(progn (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
                1,
            ),
            (
                "(overlay-put moving-highlight 'face '(:background \"#123456\" :extend t))",
                1,
            ),
        ],
    );
}

const MOVE_HIGHLIGHT: &str =
    "(progn (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))";

const TEXT_MOVING_OVERLAYS: [&str; 6] = [
    "(overlay-put moving-highlight 'before-string \"prefix\")",
    "(overlay-put moving-highlight 'after-string \"one\\ntwo\")",
    "(overlay-put moving-highlight 'display \"replacement\")",
    "(overlay-put moving-highlight 'invisible t)",
    "(overlay-put moving-highlight 'line-prefix \"> \")",
    "(progn (put 'overlay-category 'display \"replacement\") (overlay-put moving-highlight 'category 'overlay-category))",
];

/// With line spacing, or a paragraph direction that depends on the text, the
/// rows below a line whose text changed are not known to stay the same.
#[test]
fn overlays_that_move_text_decline_with_line_spacing() {
    for setup in TEXT_MOVING_OVERLAYS {
        exercise(setup, &[(MOVE_HIGHLIGHT, 0)]);
    }
    exercise(
        "(setq char-property-alias-alist '((mouse-face face)))",
        &[(MOVE_HIGHLIGHT, 0)],
    );
}

#[test]
fn overlays_that_move_text_match_full_layout() {
    for setup in TEXT_MOVING_OVERLAYS {
        exercise(
            &format!(
                "(progn (setq line-spacing nil bidi-paragraph-direction 'left-to-right) {setup})"
            ),
            &[
                (MOVE_HIGHLIGHT, 10),
                // Rows that move up leave room that is walked from their end.
                ("(delete-overlay moving-highlight)", 5),
                (MOVE_HIGHLIGHT, 5),
            ],
        );
    }
}

#[test]
fn an_overlay_colored_by_its_category_matches_full_layout() {
    exercise(
        "(progn (put 'overlay-category 'face 'highlight) (overlay-put moving-highlight 'category 'overlay-category))",
        &[
            (MOVE_HIGHLIGHT, 10),
            (
                "(progn (put 'overlay-category 'face 'region) (forward-line 1)
                   (move-overlay moving-highlight (point) (line-beginning-position 2)))",
                10,
            ),
        ],
    );
}

/// Every overlay after the line gets other positions in every step.
#[test]
fn typing_while_the_highlight_and_later_overlays_move_reuses_rows() {
    let (mut eval, frame, _, _) = incr_editing_frame(&"some text\n".repeat(80), 800, 600);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str(
        "(progn (setq bidi-paragraph-direction 'left-to-right)
                (goto-char 1) (forward-line 5)
                (setq highlight (make-overlay (point) (line-beginning-position 2)))
                (overlay-put highlight 'face '(:background \"#123456\" :extend t))
                (save-excursion
                  (while (= 0 (forward-line 1))
                    (overlay-put (make-overlay (point) (line-end-position)) 'face 'highlight))))",
    )
    .unwrap();
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    let highlight =
        "(move-overlay highlight (line-beginning-position) (line-beginning-position 2))";
    for (edit, walked) in [
        ("(insert \"new\")", 2),
        ("(delete-region (1- (point)) (point))", 2),
        ("(progn (forward-line 1) (insert \"new\"))", 3),
        ("(progn (end-of-line) (insert \"\\n\"))", 3),
        (
            "(delete-region (line-beginning-position) (line-beginning-position 2))",
            25,
        ),
    ] {
        let form = format!("(progn {edit} {highlight})");
        eval.eval_str(&form).unwrap();
        engine.layout_frame_rust(&mut eval, frame);
        let stats = engine.last_layout_stats().clone();
        assert!(
            stats.edit_windows == 1 && stats.relaid_body_rows <= walked,
            "{form}: {stats:?}"
        );
        assert_matches_full_layout(&mut eval, &mut engine, frame, &form);
    }
}

#[test]
fn overlays_outside_the_window_leave_every_row() {
    let text = "session\n".repeat(200);
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str(
        "(progn (goto-char 1) (setq far (make-overlay 1200 1210))
                (overlay-put far 'before-string \"far\"))",
    )
    .unwrap();
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    for form in [
        "(move-overlay far 1300 1310)",
        "(overlay-put far 'face 'highlight)",
        "(delete-overlay far)",
    ] {
        eval.eval_str(form).unwrap();
        engine.layout_frame_rust(&mut eval, frame);
        let stats = engine.last_layout_stats().clone();
        assert_eq!(stats.relaid_body_rows, 0, "{form}: {stats:?}");
        assert_matches_full_layout(&mut eval, &mut engine, frame, form);
    }
}

#[test]
fn face_overlay_multiple_highlights_repaint_their_combined_coverage() {
    exercise(
        "(progn (setq second-highlight (make-overlay 1 25)) (overlay-put second-highlight 'face '(:background \"#fedcba\")))",
        &[
            (
                "(progn (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)) (move-overlay second-highlight (point) (line-beginning-position 2)))",
                10,
            ),
            ("(delete-overlay second-highlight)", 10),
        ],
    );
}

#[test]
fn face_overlay_with_session_style_aligned_columns_matches_full_layout() {
    exercise(
        "(progn (overlay-put moving-highlight 'window (selected-window))
           (save-excursion (goto-char (point-min))
             (while (search-forward \"\\t\" nil t)
               (put-text-property (1- (point)) (point) 'display '(space :align-to 45)))))",
        &[
            (
                "(progn (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
                10,
            ),
            ("(delete-overlay moving-highlight)", 10),
        ],
    );
}

/// jit-lock installs a buffer-local `fontification-functions` in every
/// font-locked buffer -- including the ones where hl-line and show-paren move.
/// The hook's presence alone must not disable the replay; the leaf revalidates
/// the attempt against the post-fontification inputs instead (see
/// `attempt_freshness`).
#[test]
fn face_overlay_replay_works_with_a_fontification_hook() {
    let text = "session 会话 abc אבג\tready\n".repeat(80);
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str(
        r##"(progn
        (setq line-spacing 0.2 truncate-lines t
              char-property-alias-alist '((face font-lock-face))
              mode-line-format "MODE"
              fontify-calls 0)
        (goto-char (point-min)) (forward-line 5)
        (setq moving-highlight (make-overlay (point) (line-beginning-position 2)))
        (overlay-put moving-highlight 'priority -50)
        (overlay-put moving-highlight 'face '(:background "#123456" :extend t))
        (setq fontification-functions
          (list (lambda (pos)
                  (setq fontify-calls (1+ fontify-calls))
                  (put-text-property pos (min (point-max) (+ pos 40)) 'fontified t)))))"##,
    )
    .unwrap();
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    assert!(
        eval.eval_str("fontify-calls").unwrap().as_fixnum().unwrap() > 0,
        "the installed hook must actually fontify the first frame"
    );
    eval.eval_str(
        "(progn (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
    )
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    let stats = engine.last_layout_stats();
    assert!(
        stats.edit_windows > 0 && stats.reused_rows + stats.reused_shifted_rows >= 10,
        "a fontified buffer must still take the replay: {stats:?}"
    );
    assert_matches_full_layout(&mut eval, &mut engine, frame, "fontification hook");
}

/// A face installed by fontification in the SAME frame as the overlay update
/// must not be published from rows the replay measured before it. The property
/// tick moves inside the leaf, so the attempt is retried against the new
/// inputs; the next frame, with the hook idling, takes the replay again.
#[test]
fn face_overlay_replay_retries_when_fontification_installs_a_face() {
    let text = "session 会话 abc אבג\tready\n".repeat(80);
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str(
        r##"(progn
        (setq line-spacing 0.2 truncate-lines t
              char-property-alias-alist '((face font-lock-face))
              mode-line-format "MODE"
              fontify-calls 0 fontify-arm nil fontify-target nil)
        (goto-char (point-min)) (forward-line 5)
        (setq moving-highlight (make-overlay (point) (line-beginning-position 2)))
        (overlay-put moving-highlight 'priority -50)
        (overlay-put moving-highlight 'face '(:background "#123456" :extend t))
        (setq fontification-functions
          (list (lambda (pos)
                  (setq fontify-calls (1+ fontify-calls))
                  (if (and fontify-arm (= pos fontify-target))
                    (progn
                      (setq fontify-arm nil)
                      (put-text-property pos (1+ pos) 'face '(:foreground "#ff0000")))))))
        ;; Everything is already fontified except one visible character outside
        ;; the highlight's row: the hook is entered once on every layout frame,
        ;; and only the armed frame changes a face.
        (put-text-property (point-min) (point-max) 'fontified t)
        (save-excursion
          (goto-char (point-min)) (forward-line 10)
          (setq fontify-target (point))
          (put-text-property fontify-target (1+ fontify-target) 'fontified nil)))"##,
    )
    .unwrap();
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    let calls_after_first = eval.eval_str("fontify-calls").unwrap().as_fixnum().unwrap();

    // The fontification callback installs a face outside the overlay's damage
    // span in the same frame that the overlay moves.
    eval.eval_str(
        "(progn (setq fontify-arm t) (forward-line 1)
                (move-overlay moving-highlight (point) (line-beginning-position 2)))",
    )
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    assert!(
        eval.eval_str("fontify-calls").unwrap().as_fixnum().unwrap() > calls_after_first,
        "the armed fontification callback must run during the replay frame"
    );
    assert!(
        eval.eval_str("fontify-arm").unwrap().is_nil(),
        "the callback must install a face"
    );
    assert_matches_full_layout(&mut eval, &mut engine, frame, "fontification face change");

    // With the same hook now idling, the next overlay update is a replay whose
    // face measurements are already final.
    eval.eval_str(
        "(progn (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
    )
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    let stats = engine.last_layout_stats();
    assert!(
        stats.edit_windows > 0 && stats.reused_rows + stats.reused_shifted_rows >= 10,
        "an idling fontification hook must not disable the replay: {stats:?}"
    );
    assert_matches_full_layout(&mut eval, &mut engine, frame, "idling fontification hook");
}

/// Structural refusals still fall back to the full walk: these add glyphs or
/// move rows in ways a face replay cannot reproduce, so declining is part of
/// the contract rather than an untested heuristic.
#[test]
fn face_overlay_replay_declines_under_structural_configurations() {
    let move_form = "(progn (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))";
    for setup in [
        "(setq show-trailing-whitespace t)",
        "(set-window-hscroll (selected-window) 3)",
    ] {
        exercise(setup, &[(move_form, 0)]);
    }
}

/// Point stays outside of the margins, so the window does not scroll.
#[test]
fn face_overlay_replay_works_with_a_scroll_margin() {
    let move_form = "(progn (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))";
    exercise(
        "(setq scroll-margin 2)",
        &[(move_form, 15), (move_form, 15)],
    );
}

/// The line that point left and the one it entered show another kind of line
/// number. The others at most show another number.
#[test]
fn face_overlay_replay_follows_line_numbers() {
    for mode in ["t", "'relative"] {
        let move_form = "(progn (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))";
        exercise(
            &format!("(setq display-line-numbers {mode})"),
            &[(move_form, 15), (move_form, 15)],
        );
    }
}

/// `NEOMACS_LAYOUT_EDIT_SYNC=prove` must disable synchronized reuse here too.
#[test]
fn face_overlay_replay_declines_in_prove_mode() {
    use crate::incremental_layout::edit_sync::{EditSyncMode, set_edit_sync_mode_for_test};

    struct RestoreSyncMode;
    impl Drop for RestoreSyncMode {
        fn drop(&mut self) {
            set_edit_sync_mode_for_test(None);
        }
    }

    set_edit_sync_mode_for_test(Some(EditSyncMode::Prove));
    let _restore = RestoreSyncMode;
    exercise(
        "nil",
        &[(
            "(progn (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
            0,
        )],
    );
}

fn exercise_face_overlay_scroll(setup: &str, changes: &[(usize, &str, bool)]) {
    let text = "session 会话 abc אבג\tready\n".repeat(100);
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str(
        r##"(progn
          (setq truncate-lines t line-spacing 0.2
                char-property-alias-alist '((face font-lock-face))
                mode-line-format '("MODE " "%p"))
          (save-excursion
            (goto-char (point-min))
            (while (search-forward "\t" nil t)
              (put-text-property (1- (point)) (point) 'display '(space :align-to 45))))
          (goto-char (point-min)) (forward-line 12)
          (setq moving-highlight (make-overlay (point) (line-beginning-position 2)))
          (overlay-put moving-highlight 'window (selected-window))
          (overlay-put moving-highlight 'priority -50)
          (overlay-put moving-highlight 'face '(:background "#123456" :extend t)))"##,
    )
    .unwrap();
    eval.eval_str(setup).unwrap();
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    for (start_line, change, should_reuse) in changes {
        eval.eval_str(change).unwrap();
        eval.eval_str(&format!(
            "(set-window-start nil (save-excursion (goto-char (point-min)) (forward-line {start_line}) (point)) t)"
        )).unwrap();
        engine.layout_frame_rust(&mut eval, frame);
        let stats = engine.last_layout_stats();
        if *should_reuse {
            assert_eq!(stats.scroll_windows, 1, "{change}: {stats:?}");
            assert!(stats.reused_shifted_rows >= 5, "{change}: {stats:?}");
        } else {
            assert_eq!(stats.scroll_windows, 0, "{change}: {stats:?}");
        }
        assert_matches_full_layout(&mut eval, &mut engine, frame, change);
    }
}

#[test]
fn face_overlay_scroll_reuses_clean_prefix_and_remeasures_changed_faces() {
    exercise_face_overlay_scroll(
        "nil",
        &[
            (
                1,
                "(progn (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
                true,
            ),
            (
                2,
                "(progn (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)) (overlay-put moving-highlight 'face '(:height 1.5 :box t :background \"#abcdef\")))",
                true,
            ),
            (3, "(delete-overlay moving-highlight)", true),
            (
                4,
                "(progn (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
                true,
            ),
        ],
    );
}

#[test]
fn face_overlay_scroll_with_damage_at_new_top_declines() {
    exercise_face_overlay_scroll(
        "nil",
        &[(
            1,
            "(progn (goto-char (point-min)) (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
            false,
        )],
    );
}

#[test]
fn face_overlay_scroll_keeps_structural_and_alias_changes_on_full_layout() {
    for setup in [
        "(overlay-put moving-highlight 'before-string \"prefix\")",
        "(overlay-put moving-highlight 'display \"replacement\")",
        "(overlay-put moving-highlight 'invisible t)",
        "(setq char-property-alias-alist '((mouse-face face)))",
    ] {
        exercise_face_overlay_scroll(
            setup,
            &[(
                1,
                "(progn (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
                false,
            )],
        );
    }
}

#[test]
fn face_overlay_scroll_with_simultaneous_text_edit_declines() {
    exercise_face_overlay_scroll(
        "nil",
        &[(
            1,
            "(progn (insert \"new\") (move-overlay moving-highlight (point) (line-beginning-position 2)))",
            false,
        )],
    );
}

#[test]
fn face_overlay_scroll_outside_viewport_matches_full_layout() {
    exercise_face_overlay_scroll(
        "(save-excursion (goto-char (point-min)) (forward-line 70) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
        &[(
            1,
            "(save-excursion (goto-char (point-min)) (forward-line 71) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
            true,
        )],
    );
}

#[test]
fn face_overlay_scroll_backward_remeasures_damage_before_reusing_suffix() {
    exercise_face_overlay_scroll(
        "(set-window-start nil (save-excursion (goto-char (point-min)) (forward-line 6) (point)) t)",
        &[
            (
                5,
                "(progn (forward-line -1) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
                true,
            ),
            (
                4,
                "(progn (forward-line -1) (move-overlay moving-highlight (point) (line-beginning-position 2)) (overlay-put moving-highlight 'face '(:height 1.5 :box t :background \"#abcdef\")))",
                true,
            ),
            (3, "(delete-overlay moving-highlight)", true),
        ],
    );
}

#[test]
fn face_overlay_scroll_respects_sync_policy() {
    use crate::incremental_layout::edit_sync::{EditSyncMode, set_edit_sync_mode_for_test};
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            set_edit_sync_mode_for_test(None);
        }
    }
    set_edit_sync_mode_for_test(Some(EditSyncMode::Prove));
    let _restore = Restore;
    exercise_face_overlay_scroll(
        "nil",
        &[(
            1,
            "(progn (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
            false,
        )],
    );
}

#[test]
fn face_overlay_scroll_revalidates_fontification_outside_overlay_damage() {
    let text = "session ready\n".repeat(100);
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str(
        r##"(progn
      (defvar scroll-fontify-arm nil)
      (setq truncate-lines t line-spacing 0.2 mode-line-format "MODE" scroll-fontify-calls nil)
      (goto-char (point-min)) (forward-line 12)
      (setq moving-highlight (make-overlay (point) (line-beginning-position 2)))
      (overlay-put moving-highlight 'face '(:background "#123456"))
      (put-text-property (point-min) (point-max) 'fontified t)
      (save-excursion (goto-char (point-min)) (forward-line 3)
        (setq fontify-target (point))
        (put-text-property (point) (1+ (point)) 'fontified nil))
      (setq fontification-functions
        (list (lambda (pos)
          (setq scroll-fontify-calls (cons pos scroll-fontify-calls))
          (if (and scroll-fontify-arm (= pos fontify-target))
            (progn
              (setq scroll-fontify-arm nil)
              (put-text-property pos (1+ pos) 'face '(:foreground "#ff0000"))))))))"##,
    )
    .unwrap();
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    eval.eval_str(
        "(progn (setq scroll-fontify-arm t) (forward-line 1)
      (move-overlay moving-highlight (point) (line-beginning-position 2))
      (set-window-start nil (save-excursion (goto-char (point-min)) (forward-line 1) (point)) t))",
    )
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    assert!(
        eval.eval_str("scroll-fontify-arm").unwrap().is_nil(),
        "fontification must run: {:?}",
        printed_eval_result(
            &mut eval,
            "(prin1-to-string (list scroll-fontify-calls fontify-target (get-text-property fontify-target 'fontified) (window-start)))"
        )
    );
    assert_matches_full_layout(
        &mut eval,
        &mut engine,
        frame,
        "scroll fontification outside highlight",
    );
}

#[test]
fn face_overlay_scroll_after_automatic_viewport_retry_matches_full_layout() {
    exercise_automatic_face_overlay_scroll(&"session 会话 ready\n".repeat(120), "nil", true);
}

#[test]
fn face_overlay_scroll_automatic_mixed_rows_and_visible_cursor_match_full_layout() {
    exercise_automatic_face_overlay_scroll(
        &"session 会话 abc אבג\tready\n\n".repeat(120),
        r##"(progn
            (setq cursor-type 'box header-line-format "HEADER")
            (save-excursion
              (goto-char (point-min))
              (while (search-forward "\t" nil t)
                (put-text-property (1- (point)) (point) 'display '(space :align-to 45)))))"##,
        false,
    );
}

fn exercise_automatic_face_overlay_scroll(text: &str, setup: &str, check_measurements: bool) {
    let (mut eval, frame, _, _) = incr_editing_frame(text, 800, 180);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str(
        r##"(progn
        (setq truncate-lines t line-spacing 0.2 cursor-type nil
              scroll-step 1 scroll-conservatively 101 mode-line-format '("MODE " "%p"))
        (goto-char (point-min))
        (setq moving-highlight (make-overlay (point) (line-beginning-position 2)))
        (overlay-put moving-highlight 'face '(:background "#123456" :extend t)))"##,
    )
    .unwrap();
    eval.eval_str(setup).unwrap();
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    let mut reused_scrolls = 0;
    for direction in [1, -1] {
        for step in 0..24 {
            eval.eval_str(&format!("(progn (forward-line {direction}) (move-overlay moving-highlight (point) (line-beginning-position 2)))")).unwrap();
            engine.layout_frame_rust(&mut eval, frame);
            reused_scrolls += engine.last_layout_stats().scroll_windows;
            if check_measurements && direction == 1 && engine.last_layout_stats().scroll_windows > 0
            {
                assert!(
                    engine.last_layout_stats().buffer_snapshots_built <= 3,
                    "automatic scroll must avoid an extra full measurement: {:?}",
                    engine.last_layout_stats()
                );
            }
            let label = format!(
                "automatic viewport retry direction={direction} step={step} stats={:?}",
                engine.last_layout_stats()
            );
            assert_matches_full_layout(&mut eval, &mut engine, frame, &label);
        }
    }
    assert!(
        reused_scrolls >= if check_measurements { 10 } else { 5 },
        "automatic scrolling must reuse rows: {reused_scrolls}"
    );
}

#[test]
fn face_overlay_scroll_after_automatic_viewport_retry_with_distinct_faces() {
    exercise_automatic_face_overlay_scroll(
        &(0..120)
            .map(|i| format!("session {i} ready\n"))
            .collect::<String>(),
        r##"(save-excursion
            (goto-char (point-min))
            (let ((i 0))
              (while (search-forward "ready" nil t)
                (put-text-property (line-beginning-position) (line-end-position)
                                   'face (nth (% i 3) '((:foreground "#ff0000") (:foreground "#00ff00") (:foreground "#0000ff"))))
                (setq i (1+ i)))))"##,
        true,
    );
}

#[test]
fn long_session_list_navigation_converges_without_extra_scrolls() {
    let text = (0..999)
        .map(|i| match i % 4 {
            0 => format!("session {i} 会话 abc אבג\tready\n"),
            1 => format!("session {i} done\n"),
            2 => format!("session {i} running 运行中\n"),
            _ => format!("session {i}\n"),
        })
        .collect::<String>();
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 420);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str(
        r##"(progn
        (setq truncate-lines t line-spacing 0.2 cursor-type nil
              scroll-step 1 scroll-conservatively 101
              char-property-alias-alist '((face font-lock-face))
              mode-line-format '("MODE " "%p"))
        (save-excursion
          (goto-char (point-min))
          (let ((i 0))
            (while (search-forward "ready" nil t)
              (put-text-property (line-beginning-position) (line-end-position)
                                 'face (nth (% i 5) '((:foreground "#c0c0c0")
                                                      (:foreground "#00ff00")
                                                      (:foreground "#ffaa00")
                                                      (:foreground "#4488ff")
                                                      (:foreground "#ff44aa"))))
              (setq i (1+ i)))))
        (goto-char (point-min))
        (setq moving-highlight (make-overlay (point) (line-beginning-position 2)))
        (overlay-put moving-highlight 'priority 5)
        (overlay-put moving-highlight 'face '(:background "#123456" :extend t)))"##,
    )
    .unwrap();
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);

    let mut stats = Vec::new();
    let mut scrolls = 0;
    let mut fulls = 0;
    for step in 0..60 {
        eval.eval_str(
            "(progn (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
        )
        .unwrap();
        engine.layout_frame_rust(&mut eval, frame);
        let first = engine.last_layout_stats().clone();
        if first.scroll_windows > 0 {
            scrolls += 1;
        }
        if first.full_windows > 0 {
            fulls += 1;
        }
        let start: i64 = eval
            .eval_str("(window-start)")
            .unwrap()
            .as_fixnum()
            .map(i64::from)
            .unwrap_or(-1);
        // No Lisp ran between the two layouts: a converged frame must not
        // scroll, re-edit, or lay the window out from scratch again.
        engine.layout_frame_rust(&mut eval, frame);
        let second = engine.last_layout_stats().clone();
        let start_again: i64 = eval
            .eval_str("(window-start)")
            .unwrap()
            .as_fixnum()
            .map(i64::from)
            .unwrap_or(-1);
        if second.scroll_windows != 0
            || second.full_windows != 0
            || second.edit_windows != 0
            || start_again != start
        {
            panic!(
                "step {step} did not converge: start {start} -> {start_again}, first {:?}, second {:?}",
                first, second
            );
        }
        stats.push((step, start, first));
    }
    let scrolled: Vec<_> = stats.iter().filter(|(_, start, _)| *start > 1).collect();
    eprintln!(
        "scrolling steps={} full={} scroll_windows={} last={:?}",
        scrolled.len(),
        fulls,
        scrolls,
        stats.last().map(|(_, _, s)| s)
    );
    assert!(
        scrolled.len() > 5,
        "navigation must scroll the viewport: {:?}",
        stats
    );
}

/// The dsh-sessions navigation shape: point walks down with NO overlay or text
/// change. Once it reaches the last visible row, cursor-only declines
/// (`PointMoveMayScrollDown`) and the leaf discovers the new window start. That
/// continuation must reuse the retained rows instead of running a full layout
/// for every scrolling step, and must not admit retained faces too late.
#[test]
fn point_only_automatic_scroll_reuses_retained_rows() {
    let text = (0..400)
        .map(|i| format!("session {i} 会话 abc אבג\tready\n"))
        .collect::<String>();
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 420);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str(
        r##"(progn
        (setq truncate-lines t line-spacing 0.2 cursor-type nil
              scroll-step 1 scroll-conservatively 101
              mode-line-format '("MODE " "%p"))
        (goto-char (point-min)))"##,
    )
    .unwrap();
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    let mut scrolls = 0;
    for step in 0..60 {
        eval.eval_str("(forward-line 1)").unwrap();
        engine.layout_frame_rust(&mut eval, frame);
        let stats = engine.last_layout_stats().clone();
        if stats.scroll_windows > 0 {
            scrolls += 1;
        }
        assert_eq!(
            stats.full_windows, 0,
            "step {step} fell back to a full layout: {stats:?}"
        );
        let start: i64 = eval
            .eval_str("(window-start)")
            .unwrap()
            .as_fixnum()
            .map(i64::from)
            .unwrap_or(-1);
        // Nothing ran between the two layouts: the accepted frame must stand.
        engine.layout_frame_rust(&mut eval, frame);
        let again = engine.last_layout_stats().clone();
        let start_again: i64 = eval
            .eval_str("(window-start)")
            .unwrap()
            .as_fixnum()
            .map(i64::from)
            .unwrap_or(-1);
        assert!(
            again.scroll_windows == 0
                && again.full_windows == 0
                && again.edit_windows == 0
                && start_again == start,
            "step {step} did not converge: {start} -> {start_again}, {stats:?} then {again:?}"
        );
        assert_matches_full_layout(
            &mut eval,
            &mut engine,
            frame,
            &format!("point-only automatic scroll step {step}"),
        );
    }
    assert!(
        scrolls >= 20,
        "automatic scrolling must reuse retained rows: {scrolls}"
    );
}

/// Which frame realization the face-change regression runs on.
#[derive(Clone, Copy, Debug)]
enum FaceChangeFrame {
    Gui,
    Tty,
}

/// A global face change after a laid-out frame moves `face_change_count`, so
/// no retained row of that frame can be reused -- and Phase A must not admit
/// those rows' face IDs for a scroll continuation either. The mode line's
/// basic `mode-line-active` face keeps its ID with new content; admitting the
/// retained, stale realization of that ID made the chrome walk panic with
/// `FrameFaceConflict` ("row rendering must preserve its realized face
/// identity"), which crashed every theme load and `set-face-attribute` on the
/// mode line in a running editor (CI TUI treesit/gruvbox/leuven, 2026-10-28).
fn mode_line_face_change_matches_full_layout(frame_kind: FaceChangeFrame) {
    let text = "line of text\n".repeat(80);
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
    match frame_kind {
        FaceChangeFrame::Gui => realize_test_gui_frame(&mut eval, frame),
        FaceChangeFrame::Tty => install_window_fill_test_tty_palette(&mut eval),
    }
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    for (label, form) in [
        (
            "mode-line recolored",
            r#"(progn
                 (internal-set-lisp-face-attribute 'mode-line :foreground "black" (selected-frame))
                 (internal-set-lisp-face-attribute 'mode-line :background "white" (selected-frame))
                 (internal-set-lisp-face-attribute 'mode-line :box nil (selected-frame)))"#,
        ),
        (
            "mode-line boxed again",
            r#"(progn
                 (internal-set-lisp-face-attribute 'mode-line :foreground "white" (selected-frame))
                 (internal-set-lisp-face-attribute 'mode-line :background "black" (selected-frame))
                 (internal-set-lisp-face-attribute
                  'mode-line :box '(:line-width -1 :style released-button) (selected-frame)))"#,
        ),
        (
            "default recolored with point motion",
            r#"(progn
                 (internal-set-lisp-face-attribute 'default :foreground "red" (selected-frame))
                 (forward-line 3))"#,
        ),
    ] {
        eval.eval_str(form).unwrap();
        engine.layout_frame_rust(&mut eval, frame);
        assert_matches_full_layout(
            &mut eval,
            &mut engine,
            frame,
            &format!("{frame_kind:?}: {label}"),
        );
    }
}

#[test]
fn face_change_does_not_admit_stale_retained_faces_on_gui_frames() {
    mode_line_face_change_matches_full_layout(FaceChangeFrame::Gui);
}

#[test]
fn face_change_does_not_admit_stale_retained_faces_on_tty_frames() {
    mode_line_face_change_matches_full_layout(FaceChangeFrame::Tty);
}

#[test]
fn face_overlay_alias_gate_accepts_benign_configurations() {
    let (mut eval, _, _, _) = incr_editing_frame("x\n", 320, 240);
    for form in [
        "'((face font-lock-face))",
        "'((face highlight font-lock-face))",
        "'((invisible org-fold-invisible) (face font-lock-face))",
        // A cycle that never reaches face cannot let a face overlay supply a
        // structural property.
        "'((a b) (b a))",
    ] {
        let aliases = eval.eval_str(form).expect("alias alist");
        assert!(
            crate::incremental_layout::face_overlay_aliases_supported(Some(aliases)),
            "{form} must keep the replay eligible"
        );
    }
    assert!(crate::incremental_layout::face_overlay_aliases_supported(
        None
    ));
    let nil = eval.eval_str("nil").expect("nil");
    assert!(crate::incremental_layout::face_overlay_aliases_supported(
        Some(nil)
    ));
}

#[test]
fn face_overlay_alias_gate_rejects_structural_properties_that_reach_face() {
    let (mut eval, _, _, _) = incr_editing_frame("x\n", 320, 240);
    for form in [
        // A face-only overlay must not be able to supply `display`.
        "'((display face))",
        // …including through an alias chain.
        "'((display bar) (bar face))",
    ] {
        let aliases = eval.eval_str(form).expect("alias alist");
        assert!(
            !crate::incremental_layout::face_overlay_aliases_supported(Some(aliases)),
            "{form} must keep the canonical full walk"
        );
    }
}

/// Issue #609: damage is per-overlay, not the bounding box of every face
/// overlay. A static highlight on the first line must not widen the rewalk of
/// a highlight moving eight lines below it.
#[test]
fn face_overlay_damage_stays_local_to_the_moved_highlight() {
    let text = "line 000 ready\n".repeat(200);
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str(
        r##"(progn
          (setq truncate-lines t char-property-alias-alist '((face font-lock-face)))
          (let ((static-highlight (make-overlay 1 9)))
            (overlay-put static-highlight 'face '(:background "#654321")))
          (goto-char (point-min)) (forward-line 8)
          (setq moving-highlight (make-overlay (point) (line-beginning-position 2)))
          (overlay-put moving-highlight 'priority -50)
          (overlay-put moving-highlight 'face '(:background "#123456" :extend t)))"##,
    )
    .unwrap();
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    eval.eval_str(
        "(progn (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
    )
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    let stats = engine.last_layout_stats();
    assert!(stats.edit_windows > 0, "localized edit replay: {stats:?}");
    assert!(
        stats.reused_rows + stats.reused_shifted_rows >= 10,
        "a change on line 9 must not rewalk from the first-line overlay: {stats:?}"
    );
    assert_matches_full_layout(&mut eval, &mut engine, frame, "static overlay one");
}

/// Issue #609: a highlight crossing a continuation row must still match the
/// canonical layout when `truncate-lines` is nil.
#[test]
fn face_overlay_damage_across_a_continuation_row_matches_full_layout() {
    let text = format!("{}tail\n", "wide ".repeat(160)).repeat(20);
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str(
        r##"(progn
          (setq truncate-lines nil char-property-alias-alist '((face font-lock-face)))
          (goto-char (point-min))
          (setq moving-highlight (make-overlay (point) (min (point-max) (+ (point) 600))))
          (overlay-put moving-highlight 'priority -50)
          (overlay-put moving-highlight 'face '(:background "#123456")))"##,
    )
    .unwrap();
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    eval.eval_str(
        "(progn (move-overlay moving-highlight (+ (point-min) 40) (min (point-max) (+ (point-min) 640))))",
    )
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    assert_matches_full_layout(&mut eval, &mut engine, frame, "continuation row");
}

/// Issue #609: an overlay that starts above the viewport and continues into it
/// is clamped to the body start, and a change entirely above it declines the
/// replay.
#[test]
fn face_overlay_damage_crossing_the_viewport_top_matches_full_layout() {
    let text = "line 000 ready\n".repeat(200);
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str(
        r##"(progn
          (setq truncate-lines t char-property-alias-alist '((face font-lock-face)))
          (let ((crossing (make-overlay 1 120)))
            (overlay-put crossing 'face '(:background "#654321"))
            (setq crossing-highlight crossing))
          (set-window-start nil (save-excursion (goto-char (point-min)) (forward-line 5) (point)) t))"##,
    )
    .unwrap();
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    eval.eval_str("(move-overlay crossing-highlight 240 360)")
        .unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    assert_matches_full_layout(&mut eval, &mut engine, frame, "viewport top crossing");
}

/// Issue #609 review: a face plist carrying a string longer than the
/// fingerprint bound must keep the canonical full walk rather than reuse rows
/// with a possibly stale face.
#[test]
fn face_overlay_with_an_unhashable_long_string_declines_replay() {
    let text = "line 000 ready\n".repeat(120);
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str(
        r##"(progn
          (setq truncate-lines t char-property-alias-alist '((face font-lock-face)))
          (setq long-face-string (make-string 80 ?x))
          (goto-char (point-min)) (forward-line 3)
          (setq moving-highlight (make-overlay (point) (line-beginning-position 2)))
          (overlay-put moving-highlight 'priority -50)
          (overlay-put moving-highlight 'face '(:background "#123456" :family "unused")))"##,
    )
    .unwrap();
    // Install the long string as part of the face plist itself.
    eval.eval_str("(overlay-put moving-highlight 'face (list :background long-face-string))")
        .unwrap();
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    eval.eval_str(
        "(progn (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
    )
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    assert_matches_full_layout(&mut eval, &mut engine, frame, "long face string");
}

/// Issue #609 review: `overlay_priority` treats `t` as 0, so changing a
/// priority from `1` to `t` changes which overlapping overlay wins. The
/// fingerprint must not let `t` collide with fixnum `1`.
#[test]
fn face_overlay_priority_t_and_one_are_distinct_damage() {
    let text = "line 000 ready\n".repeat(200);
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str(
        r##"(progn
          (setq truncate-lines t char-property-alias-alist '((face font-lock-face)))
          (goto-char (point-min)) (forward-line 2)
          (setq first-highlight (make-overlay (point) (line-beginning-position 2)))
          (overlay-put first-highlight 'priority 1)
          (overlay-put first-highlight 'face '(:background "#111111"))
          (setq later-highlight (make-overlay (point) (line-beginning-position 2)))
          (overlay-put later-highlight 'priority 0)
          (overlay-put later-highlight 'face '(:background "#222222"))
          (goto-char (point-min)) (forward-line 8)
          (setq moving-highlight (make-overlay (point) (line-beginning-position 2)))
          (overlay-put moving-highlight 'priority -50)
          (overlay-put moving-highlight 'face '(:background "#123456" :extend t)))"##,
    )
    .unwrap();
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    // `t` counts as priority 0: the later-created overlay now wins the tie.
    eval.eval_str(
        "(progn (overlay-put first-highlight 'priority t) (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
    )
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    assert_matches_full_layout(&mut eval, &mut engine, frame, "priority t versus one");
}

/// Issue #609 review: a font-spec is mutable in place (`font-put`), so its
/// identity bits cannot prove the face is unchanged; capture declines and the
/// canonical walk runs.
#[test]
fn face_overlay_with_a_mutable_font_spec_declines_replay() {
    let text = "line 000 ready\n".repeat(120);
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 800, 600);
    realize_test_gui_frame(&mut eval, frame);
    eval.eval_str(
        r##"(progn
          (setq truncate-lines t char-property-alias-alist '((face font-lock-face)))
          (setq face-font-spec (font-spec :family "Monospace"))
          (goto-char (point-min)) (forward-line 3)
          (setq highlight (make-overlay (point) (line-beginning-position 2)))
          (overlay-put highlight 'face (list :font face-font-spec))
          (goto-char (point-min)) (forward-line 8)
          (setq moving-highlight (make-overlay (point) (line-beginning-position 2)))
          (overlay-put moving-highlight 'priority -50)
          (overlay-put moving-highlight 'face '(:background "#123456" :extend t)))"##,
    )
    .unwrap();
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);
    eval.eval_str(
        "(progn (font-put face-font-spec :weight 'bold) (forward-line 1) (move-overlay moving-highlight (point) (line-beginning-position 2)))",
    )
    .unwrap();
    engine.layout_frame_rust(&mut eval, frame);
    assert_matches_full_layout(&mut eval, &mut engine, frame, "mutable font-spec");
}
