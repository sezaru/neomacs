//! Text that arrives below a window scrolled up, one piece after the other.
use super::*;

#[test]
fn text_arriving_below_the_window_never_lays_out_its_rows() {
    let text: String = (0..400)
        .map(|n| format!("line {n} of the buffer\n"))
        .collect();
    let (mut eval, frame, _, _) = incr_editing_frame(&text, 480, 320);
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    engine.layout_frame_rust(&mut eval, frame);

    let insert = r#"(save-excursion (goto-char (point-max)) (insert "one more\n"))"#;
    let delete = "(delete-region 2000 2040)";
    for form in [
        insert,
        insert,
        insert,
        r#"(save-excursion (goto-char 3000) (insert (propertize "bold" 'face 'bold)))"#,
        "(put-text-property 3000 3010 'face 'italic)",
        insert,
        delete,
        delete,
        insert,
    ] {
        eval.eval_str(form).expect(form);
        engine.layout_frame_rust(&mut eval, frame);
        let stats = engine.last_layout_stats();
        assert_eq!(stats.relaid_body_rows, 0, "{form}: {stats:?}");
        assert!(stats.reused_rows > 10, "{form}: {stats:?}");
    }

    for form in [
        "(put-text-property 30 40 'face 'bold)",
        "(put-text-property 60 70 'invisible t)",
    ] {
        eval.eval_str(form).expect(form);
        eval.eval_str(insert).expect(insert);
        engine.layout_frame_rust(&mut eval, frame);
        let shown = selected_window_layout_trace(&eval, &engine, frame);
        let mut fresh = crate::font::metrics::test_catalog::layout_engine();
        fresh.layout_frame_rust(&mut eval, frame);
        assert_eq!(
            shown,
            selected_window_layout_trace(&eval, &fresh, frame),
            "{form}"
        );
        engine.layout_frame_rust(&mut eval, frame);
    }
}
