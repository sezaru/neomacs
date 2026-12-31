use super::*;

fn identity_order(index: &OverlayIndex) -> Vec<usize> {
    index
        .all_ascending()
        .into_iter()
        .map(|overlay| overlay.bits())
        .collect()
}

#[test]
fn gde_review_erase_overlays_restore_each_record_once() {
    crate::test_utils::init_test_tracing();
    let mut index = OverlayIndex::new();
    for i in 0..257 {
        assert!(index.attach(overlay(i * 2, i * 2 + 1), range(i * 2, i * 2 + 1)));
    }
    let erased: Vec<_> = index.all_ascending();
    for i in 300..600 {
        assert!(index.attach(overlay(i * 2, i * 2 + 1), range(i * 2, i * 2 + 1)));
    }
    let before = identity_order(&index);
    index
        .intervals
        .read()
        .records()
        .reset_membership_mutation_count();
    index.adjust_for_text_edit(OverlayTextEdit::Delete {
        range: range(0, 514),
    });
    let mutations = index.intervals.read().records().membership_mutation_count();
    assert_eq!(
        mutations,
        257 * 2,
        "one removal and one restore per record, without a repair pass"
    );
    assert_eq!(
        identity_order(&index),
        before,
        "GNU deletion leaves structural in-order fixed"
    );
    assert!(
        erased
            .into_iter()
            .all(|o| index.range(o) == Some(range(0, 0)))
    );
    index.assert_invariants();
}

#[test]
fn gde_review_middle_delete_preserves_suffix_boundary_without_second_restore() {
    crate::test_utils::init_test_tracing();
    let mut index = OverlayIndex::new();
    for i in 0..400 {
        assert!(index.attach(overlay(i * 2, i * 2 + 1), range(i * 2, i * 2 + 1)));
    }
    let before = identity_order(&index);
    index
        .intervals
        .read()
        .records()
        .reset_membership_mutation_count();
    index.adjust_for_text_edit(OverlayTextEdit::Delete {
        range: range(128, 384),
    });
    let mutations = index.intervals.read().records().membership_mutation_count();
    assert_eq!(
        mutations,
        129 * 2,
        "including starts exactly at END in the single restore pass"
    );
    assert_eq!(identity_order(&index), before);
    index.assert_invariants();
}

#[test]
fn a_new_layout_after_a_deletion_equals_moving_each_overlay() {
    crate::test_utils::init_test_tracing();
    let mut random = 7_usize;
    let mut next = |bound: usize| {
        random = (random * 1_103_515_245 + 12_345) % 2_147_483_648;
        (random >> 16) % bound
    };
    for round in 0..40 {
        let evaporates = Value::list(vec![Value::symbol("evaporate"), Value::T]);
        let mut indexes = [OverlayIndex::new(), OverlayIndex::new()];
        let mut overlays: [Vec<Value>; 2] = [Vec::new(), Vec::new()];
        for _ in 0..120 {
            let start = next(300);
            let end = start + next(9);
            let plist = if next(4) == 0 { evaporates } else { Value::NIL };
            for side in 0..2 {
                let value = overlay_with_plist(start, end, plist);
                assert!(indexes[side].attach(value, range(start, end)));
                overlays[side].push(value);
            }
        }
        for step in 0..12 {
            let number_in = |side: usize, value: Value| {
                overlays[side]
                    .iter()
                    .position(|known| known.bits() == value.bits())
                    .unwrap()
            };
            let start = next(200);
            let deleted = range(start, start + 1 + next(150));
            let effects: Vec<Vec<(usize, Option<EmacsByteRange>)>> = [true, false]
                .into_iter()
                .enumerate()
                .map(|(side, rebuild)| {
                    let index = &mut indexes[side];
                    if step % 3 == 0 {
                        index.publish_endpoints();
                    }
                    let exceptions = index.deletion_exceptions(deleted);
                    index
                        .adjust_exceptions_for_delete(deleted, exceptions, rebuild)
                        .into_iter()
                        .map(|effect| match effect {
                            OverlayEditEffect::Resized { overlay, range } => {
                                (number_in(side, overlay), Some(range))
                            }
                            OverlayEditEffect::Evaporated { overlay, .. } => {
                                (number_in(side, overlay), None)
                            }
                        })
                        .collect()
                })
                .collect();
            assert_eq!(effects[0], effects[1], "round {round} step {step}");

            let position = EmacsBytePos::new(next(200));
            let moved = next(120);
            let target = next(200);
            let state: Vec<_> = (0..2)
                .map(|side| {
                    let index = &mut indexes[side];
                    index.adjust_for_text_edit(OverlayTextEdit::Insert {
                        position,
                        length: EmacsByteLen::new(3),
                        before_markers: step % 2 == 0,
                    });
                    if index.contains(overlays[side][moved]) {
                        index.move_to(overlays[side][moved], range(target, target + 4));
                    }
                    index.assert_invariants();
                    let ascending = index.all_ascending();
                    let identities: Vec<_> =
                        ascending.iter().copied().map(OverlayIdentity::of).collect();
                    let preorder: Vec<_> = index
                        .gnu_order
                        .subset_in_preorder(&identities)
                        .into_iter()
                        .map(|identity| {
                            overlays[side]
                                .iter()
                                .position(|known| OverlayIdentity::of(*known) == identity)
                                .unwrap()
                        })
                        .collect();
                    let boundaries: Vec<_> = (0..40)
                        .map(|at| {
                            index.next_boundary_after(
                                EmacsBytePos::new(at * 9),
                                EmacsBytePos::new(10_000),
                            )
                        })
                        .collect();
                    let ranges: Vec<_> = ascending
                        .into_iter()
                        .map(|value| (number_in(side, value), index.range(value)))
                        .collect();
                    (ranges, preorder, boundaries)
                })
                .collect();
            assert_eq!(state[0], state[1], "round {round} step {step}");
        }
    }
}

#[test]
fn a_deletion_before_a_heap_of_overlays_equals_moving_each_of_them() {
    crate::test_utils::init_test_tracing();
    let mut random = 11_usize;
    let mut next = |bound: usize| {
        random = (random * 1_103_515_245 + 12_345) % 2_147_483_648;
        (random >> 16) % bound
    };
    let mut left_in_place = 0;
    for round in 0..60 {
        let evaporates = Value::list(vec![Value::symbol("evaporate"), Value::T]);
        let mut indexes = [OverlayIndex::new(), OverlayIndex::new()];
        let mut overlays: [Vec<Value>; 2] = [Vec::new(), Vec::new()];
        let heap = 100 + next(20);
        for _ in 0..150 {
            let (start, end) = match next(8) {
                0 => (heap - 1 - next(20), heap + next(4)),
                1 => (heap - next(4), heap + 1 + next(30)),
                2 => (next(200), 200 + next(9)),
                3 => (heap, heap + next(3)),
                _ => (heap, heap),
            };
            let plist = if round % 4 == 0 && next(3) == 0 {
                evaporates
            } else {
                Value::NIL
            };
            for side in 0..2 {
                let value = overlay_with_plist(start, end, plist);
                assert!(indexes[side].attach(value, range(start, end)));
                overlays[side].push(value);
            }
        }
        let mut heap = heap;
        for step in 0..12 {
            let start = heap - 1 - next(5);
            let deleted = range(start, heap);
            heap = start;
            if step % 3 == next(3) {
                for index in &mut indexes {
                    index.publish_endpoints();
                }
            }
            let exceptions = indexes[1].deletion_exceptions(deleted);
            let moved_one_by_one = exceptions.len();
            indexes[1].adjust_exceptions_for_delete(deleted, exceptions, false);
            let effects =
                indexes[0].adjust_for_text_edit(OverlayTextEdit::Delete { range: deleted });
            left_in_place += moved_one_by_one - effects.effects.len();

            let position = EmacsBytePos::new(heap + next(3));
            let target = next(200);
            let moved = next(150);
            let state: Vec<_> = (0..2)
                .map(|side| {
                    let index = &mut indexes[side];
                    index.assert_invariants();
                    let numbers = |index: &OverlayIndex| -> Vec<_> {
                        index
                            .all_ascending()
                            .into_iter()
                            .map(|value| {
                                let number = overlays[side]
                                    .iter()
                                    .position(|known| known.bits() == value.bits())
                                    .unwrap();
                                (number, index.range(value))
                            })
                            .collect()
                    };
                    let after_deletion = numbers(index);
                    let boundaries: Vec<_> = (0..120)
                        .map(|at| {
                            index.next_boundary_after(
                                EmacsBytePos::new(at * 2),
                                EmacsBytePos::new(10_000),
                            )
                        })
                        .collect();
                    if step % 4 == 3 {
                        index.adjust_for_text_edit(OverlayTextEdit::Insert {
                            position,
                            length: EmacsByteLen::new(2),
                            before_markers: step % 8 == 3,
                        });
                    }
                    if index.contains(overlays[side][moved]) {
                        index.move_to(overlays[side][moved], range(target, target + 4));
                    }
                    index.assert_invariants();
                    (after_deletion, boundaries, numbers(index))
                })
                .collect();
            assert_eq!(state[0], state[1], "round {round} step {step}");
        }
    }
    assert!(left_in_place > 10_000, "{left_in_place} left in place");
}

#[test]
fn taking_an_overlay_out_builds_each_summary_it_changes_once() {
    crate::test_utils::init_test_tracing();
    let mut index = OverlayIndex::new();
    let entries: Vec<_> = (0..200)
        .map(|entry| {
            (
                overlay(entry * 5, entry * 5 + 3),
                range(entry * 5, entry * 5 + 3),
            )
        })
        .collect();
    assert!(index.attach_batch(&entries, OverlayBatchOrder::AttachmentSequence));
    index
        .intervals
        .read()
        .records()
        .reset_summary_refresh_count();
    index.detach(entries[7].0);
    assert_eq!(
        index.intervals.read().records().summary_refresh_count(),
        1,
        "its leaf still starts and ends where it did"
    );
    index.detach(entries[0].0);
    assert_eq!(index.intervals.read().records().summary_refresh_count(), 3);
    index.assert_invariants();
}

#[test]
fn deleting_after_overlays_that_end_at_the_place_leaves_them_alone() {
    crate::test_utils::init_test_tracing();
    let mut index = OverlayIndex::new();
    let before_place = overlay(4, 10);
    let around = overlay(2, 30);
    assert!(index.attach(before_place, range(4, 10)));
    assert!(index.attach(around, range(2, 30)));
    for _ in 0..200 {
        assert!(index.attach(overlay(10, 10), range(10, 10)));
    }
    let order = identity_order(&index);
    index
        .intervals
        .read()
        .records()
        .reset_membership_mutation_count();
    for _ in 0..5 {
        index.adjust_for_text_edit(OverlayTextEdit::Delete {
            range: range(10, 11),
        });
    }
    assert_eq!(
        index.intervals.read().records().membership_mutation_count(),
        0
    );
    assert_eq!(index.range(before_place), Some(range(4, 10)));
    assert_eq!(index.range(around), Some(range(2, 25)));
    assert_eq!(identity_order(&index), order);
    index.assert_invariants();
}

#[test]
fn an_overlay_that_shrinks_to_the_place_goes_behind_those_already_there() {
    crate::test_utils::init_test_tracing();
    let mut index = OverlayIndex::new();
    for _ in 0..200 {
        assert!(index.attach(overlay(10, 10), range(10, 10)));
    }
    let longer = overlay(10, 40);
    let before_line = overlay(10, 11);
    assert!(index.attach(longer, range(10, 40)));
    assert!(index.attach(before_line, range(10, 11)));
    let lines: Vec<_> = (0..5)
        .map(|line| {
            let place = (12 + line * 4, 15 + line * 4);
            let value = overlay(place.0, place.1);
            assert!(index.attach(value, range(place.0, place.1)));
            value
        })
        .collect();
    let order = identity_order(&index);
    index
        .intervals
        .read()
        .records()
        .reset_membership_mutation_count();
    for _ in 0..6 {
        index.adjust_for_text_edit(OverlayTextEdit::Delete {
            range: range(10, 14),
        });
        index.assert_invariants();
        assert_eq!(identity_order(&index), order);
    }
    assert!(
        index.intervals.read().records().membership_mutation_count() <= 24,
        "only the overlays that shrink move"
    );
    assert!(
        lines
            .into_iter()
            .all(|line| index.range(line) == Some(range(10, 10)))
    );
    assert_eq!(index.range(longer), Some(range(10, 16)));
    let newest = overlay(10, 10);
    assert!(index.attach(newest, range(10, 10)));
    assert_eq!(identity_order(&index)[0], newest.bits());
}

#[test]
fn an_insertion_takes_out_only_overlays_whose_front_advances() {
    crate::test_utils::init_test_tracing();
    let mut random = 11_usize;
    let mut next = |bound: usize| {
        random = (random * 1_103_515_245 + 12_345) % 2_147_483_648;
        (random >> 16) % bound
    };
    for round in 0..60 {
        let mut index = OverlayIndex::new();
        let mut known: Vec<(Value, usize, usize, bool, bool)> = Vec::new();
        for _ in 0..150 {
            let start = next(60);
            let end = start + next(6);
            let (front, rear) = (next(4) == 0, next(3) == 0);
            let value = overlay(start, end);
            value.with_overlay_data_mut(|data| {
                data.front_advance = front;
                data.rear_advance = rear;
            });
            assert!(index.attach(value, range(start, end)));
            known.push((value, start, end, front, rear));
        }
        for step in 0..20 {
            if step == 5 {
                index.publish_endpoints();
            }
            let position = next(80);
            let before_markers = next(3) == 0;
            let mut reinserted = 0;
            for (_, start, end, front, rear) in &mut known {
                let whole = *start > position || (before_markers && *start == position);
                let advances =
                    !before_markers && *start == position && *front && (*end > position || *rear);
                reinserted += usize::from(advances);
                if *end > position || (*end == position && (before_markers || *rear)) {
                    *end += 2;
                }
                if whole || advances {
                    *start += 2;
                }
            }
            index
                .intervals
                .read()
                .records()
                .reset_membership_mutation_count();
            let outcome = index.adjust_for_text_edit(OverlayTextEdit::Insert {
                position: EmacsBytePos::new(position),
                length: EmacsByteLen::new(2),
                before_markers,
            });
            assert_eq!(
                index.intervals.read().records().membership_mutation_count(),
                2 * reinserted
            );
            assert_eq!(
                outcome.order == OverlayEditOrder::Reinserted,
                reinserted > 0
            );
            index.assert_invariants();
            for (value, start, end, ..) in &known {
                assert_eq!(
                    index.range(*value),
                    Some(range(*start, *end)),
                    "round {round} step {step}"
                );
            }
            for at in 0..100 {
                let boundary = known
                    .iter()
                    .flat_map(|(_, start, end, ..)| [*start, *end])
                    .filter(|boundary| *boundary > at)
                    .min();
                assert_eq!(
                    index
                        .next_boundary_after(EmacsBytePos::new(at), EmacsBytePos::new(10_000))
                        .map(|boundary| boundary.get()),
                    boundary
                );
            }
        }
    }
}
