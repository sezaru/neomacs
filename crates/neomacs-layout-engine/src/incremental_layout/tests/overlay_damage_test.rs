use super::overlay_damage::{LookDamage, OverlayChange, ShownOverlays};
use super::*;

/// What `change` does to the overlays that the characters from 20 to 60 show,
/// with Lisp positions in the forms and offsets everywhere else.
fn change(setup: &str, change: &str, edit: Option<(i64, i64, i64)>) -> OverlayChange {
    let mut eval = neovm_core::emacs_core::eval_hook_installers::new_context();
    let buffer = eval.buffer_manager_mut().create_buffer("*overlays*");
    eval.buffer_manager_mut().set_current(buffer);
    eval.eval_str(&format!(
        "(progn (insert (make-string 100 ?a)) \
           (setq o (make-overlay 31 41)) (overlay-put o 'face 'bold) {setup})"
    ))
    .expect("setup");
    let shown = |eval: &neovm_core::emacs_core::Context| {
        ShownOverlays::capture(
            eval.buffer_manager().get(buffer).expect("buffer"),
            1,
            (20, 60),
            &|_, _| None,
        )
    };
    let before = shown(&eval);
    eval.eval_str(change).expect("change");
    let live = eval.buffer_manager().get(buffer).expect("buffer");
    before.change_since(
        live,
        edit.map(|(start, end, delta)| EditReplayPositions::new(start, end, delta)),
        &|_, _| None,
    )
}

fn colors(start: i64, end: i64) -> OverlayChange {
    OverlayChange::Shown(LookDamage::new(start, end, false))
}

#[test]
fn overlays_that_look_the_same_change_nothing() {
    for form in [
        "nil",
        "(overlay-put o 'evaporate t)",
        "(overlay-put (make-overlay 1 10) 'face 'italic)",
        "(overlay-put (make-overlay 70 90) 'before-string \"x\")",
        "(progn (delete-overlay o) (setq o (make-overlay 31 41)) (overlay-put o 'face 'bold))",
    ] {
        assert_eq!(change("nil", form, None), OverlayChange::NotShown, "{form}");
    }
}

#[test]
fn a_change_covers_the_characters_that_look_different() {
    assert_eq!(change("nil", "(delete-overlay o)", None), colors(30, 40));
    assert_eq!(
        change("nil", "(overlay-put o 'face 'italic)", None),
        colors(30, 40)
    );
    assert_eq!(
        change("nil", "(move-overlay o 51 56)", None),
        OverlayChange::Shown(LookDamage::new(30, 40, false).union(LookDamage::new(50, 55, false)))
    );
    assert_eq!(
        change("nil", "(move-overlay o 31 46)", None),
        colors(40, 45),
        "only what it gained"
    );
    assert_eq!(
        change("nil", "(move-overlay o 36 41)", None),
        colors(30, 35),
        "only what it lost"
    );
}

#[test]
fn changes_apart_from_each_other_keep_the_longest_gap() {
    let part = |start, end| LookDamage::new(start, end, false);
    let parts = |damage: LookDamage| damage.parts().collect::<Vec<_>>();
    let two = part(50, 55).union(part(10, 20));
    assert_eq!(parts(two), [(10, 20), (50, 55)]);
    assert_eq!(parts(two.union(part(15, 30))), [(10, 30), (50, 55)]);
    assert_eq!(parts(two.union(part(70, 75))), [(10, 20), (50, 75)]);
    assert_eq!(parts(two.union(part(100, 105))), [(10, 55), (100, 105)]);
    assert_eq!(parts(two.union(part(15, 50))), [(10, 55)]);
}

#[test]
fn a_string_moves_the_text_and_belongs_to_the_character_after_it() {
    assert_eq!(
        change("nil", "(overlay-put o 'after-string \"x\")", None),
        OverlayChange::Shown(LookDamage::new(30, 41, true))
    );
}

#[test]
fn swapping_two_overlays_of_equal_rank_shows() {
    let again =
        "(progn (delete-overlay o) (setq o (make-overlay 31 41)) (overlay-put o 'face 'bold))";
    let other = "(overlay-put (make-overlay 31 41) 'face 'italic)";
    assert_eq!(change(other, again, None), colors(30, 40));
    assert_eq!(
        change(
            &format!("{other} (overlay-put o 'priority 5)"),
            "(progn (delete-overlay o) (setq o (make-overlay 31 41)) \
                  (overlay-put o 'priority 5) (overlay-put o 'face 'bold))",
            None
        ),
        colors(30, 40),
        "the comparison does not look at priorities to tell that this is the same"
    );
}

#[test]
fn text_typed_before_an_overlay_only_moves_it() {
    let insert = "(progn (goto-char 26) (insert \"bb\"))";
    assert_eq!(
        change("nil", insert, Some((25, 27, 2))),
        OverlayChange::NotShown
    );
    assert_eq!(
        change(
            "nil",
            "(progn (goto-char 26) (insert \"bb\") (move-overlay o 33 48))",
            Some((25, 27, 2))
        ),
        colors(42, 47)
    );
}

#[test]
fn text_typed_inside_an_overlay_keeps_it() {
    assert_eq!(
        change(
            "nil",
            "(progn (goto-char 36) (insert \"b\"))",
            Some((35, 36, 1))
        ),
        OverlayChange::NotShown
    );
}

#[test]
fn deleting_text_around_the_start_of_an_overlay_lays_out_where_it_starts() {
    assert_eq!(
        change("nil", "(delete-region 26 31)", Some((25, 25, -5))),
        OverlayChange::NotShown,
        "it starts at the same character as before"
    );
    assert_eq!(
        change("nil", "(delete-region 26 33)", Some((25, 25, -7))),
        colors(25, 26),
        "it lost characters"
    );
}
