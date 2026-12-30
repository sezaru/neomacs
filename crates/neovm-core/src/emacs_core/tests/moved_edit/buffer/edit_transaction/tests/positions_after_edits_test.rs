use crate::test_utils::runtime_startup_eval_one;

#[test]
fn positions_agree_with_the_text_after_random_edits() {
    assert_eq!(
        runtime_startup_eval_one(include_str!("positions_after_edits.el")),
        "OK (t)"
    );
}
