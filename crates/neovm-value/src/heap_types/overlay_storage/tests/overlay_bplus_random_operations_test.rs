//! Random changes compared with a sorted list, and the work each one does.
use super::*;
use crate::heap_types::byte_positions::EmacsByteLen;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    identity: usize,
    start: EmacsBytePos,
    end: EmacsBytePos,
    mask: OrderedFilterMask,
}

impl Span {
    fn new(identity: usize, start: usize, end: usize) -> Self {
        Self {
            identity,
            start: EmacsBytePos::new(start),
            end: EmacsBytePos::new(end),
            mask: OrderedFilterMask::EMPTY.with_bit(identity % 200),
        }
    }
}

impl OrderedShiftRecord for Span {
    type Identity = usize;
    type Key = (EmacsBytePos, usize);

    fn identity(self) -> Self::Identity {
        self.identity
    }
    fn key(self) -> Self::Key {
        (self.start, self.identity)
    }
    fn key_position(self) -> EmacsBytePos {
        self.start
    }
    fn end_position(self) -> EmacsBytePos {
        self.end
    }
    fn filter_mask(self) -> OrderedFilterMask {
        self.mask
    }
    fn shifted(self, delta: EmacsByteDelta) -> Self {
        Self {
            start: delta.apply_to_pos(self.start),
            end: delta.apply_to_pos(self.end),
            ..self
        }
    }
    fn shifted_key(key: Self::Key, delta: EmacsByteDelta) -> Self::Key {
        (delta.apply_to_pos(key.0), key.1)
    }
}

#[derive(Clone, Copy)]
struct Covering(EmacsBytePos);
impl OrderedTreeQuery<Span> for Covering {
    fn subtree_may_match(
        self,
        minimum: EmacsBytePos,
        _: EmacsBytePos,
        maximum_end: EmacsBytePos,
    ) -> bool {
        minimum <= self.0 && self.0 < maximum_end
    }
    fn record_matches(self, record: Span) -> bool {
        record.start <= self.0 && self.0 < record.end
    }
}

struct Random(usize);
impl Random {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = (self.0 * 1_103_515_245 + 12_345) % 2_147_483_648;
        (self.0 >> 8) % bound
    }
}

fn check(tree: &OrderedShiftTree<Span>, model: &[Span], random: &mut Random) {
    tree.assert_invariants();
    assert_eq!(tree.len(), model.len());
    let far = EmacsBytePos::new(usize::MAX / 4);
    for _ in 0..6 {
        let place = EmacsBytePos::new(random.below(3_000));
        let covering: Vec<_> = model
            .iter()
            .copied()
            .filter(|span| Covering(place).record_matches(*span))
            .collect();
        assert_eq!(tree.matches(Covering(place)).collect::<Vec<_>>(), covering);
        let mut visited = Vec::new();
        tree.for_each_match(Covering(place), |span| visited.push(span));
        assert_eq!(visited, covering);
        assert_eq!(
            tree.next_key_position_after(place, far),
            model
                .iter()
                .map(|span| span.start)
                .find(|start| *start > place)
        );
        assert_eq!(
            tree.previous_position_before(place, EmacsBytePos::ZERO),
            model
                .iter()
                .rev()
                .map(|span| span.start)
                .find(|start| *start < place)
        );
    }
}

#[test]
fn random_changes_equal_a_sorted_list() {
    let mut random = Random(5);
    for (size, steps) in [(8, 200), (60, 400), (1_500, 400)] {
        let mut tree = OrderedShiftTree::<Span>::new();
        let mut model: Vec<Span> = Vec::new();
        let mut identity = 0;
        for step in 0..steps + size {
            let choice = if step < size { 0 } else { random.below(12) };
            match choice {
                0..=3 => {
                    let start = random.below(2_000);
                    let span = Span::new(identity, start, start + random.below(40));
                    identity += 1;
                    assert!(tree.insert(span));
                    let at = model.partition_point(|other| other.key() < span.key());
                    model.insert(at, span);
                }
                4..=6 if !model.is_empty() => {
                    let removed = model.remove(random.below(model.len()));
                    assert_eq!(tree.remove(removed.identity), Some(removed));
                }
                7..=8 if !model.is_empty() => {
                    let at = random.below(model.len());
                    let length = random.below(60);
                    let previous = model[at];
                    model[at].end = EmacsBytePos::new(previous.start.get() + length);
                    let end = model[at].end;
                    assert_eq!(
                        tree.update_same_key(previous.identity, |span| Span { end, ..span }),
                        Some(previous)
                    );
                }
                9 if !model.is_empty() => {
                    let at = random.below(model.len());
                    let start = random.below(2_000);
                    let moved = Span {
                        start: EmacsBytePos::new(start),
                        end: EmacsBytePos::new(start + random.below(40)),
                        ..model[at]
                    };
                    let stays = (at == 0 || model[at - 1].key() < moved.key())
                        && model
                            .get(at + 1)
                            .is_none_or(|next| moved.key() < next.key());
                    match tree.replace_between_neighbors(moved) {
                        OrderedRecordRelocation::Replaced { previous } => {
                            assert!(stays);
                            assert_eq!(previous, model[at]);
                            model[at] = moved;
                        }
                        OrderedRecordRelocation::OutsideNeighbors => assert!(!stays),
                        OrderedRecordRelocation::Missing => panic!("the record is there"),
                    }
                }
                _ => {
                    let place = EmacsBytePos::new(random.below(2_200));
                    let inclusive = random.below(2) == 0;
                    let affected =
                        |start: EmacsBytePos| start > place || (inclusive && start == place);
                    let first = model.partition_point(|span| !affected(span.start));
                    let room = model.get(first).map_or(0, |span| {
                        let before = first
                            .checked_sub(1)
                            .map_or(0, |last| model[last].start.get() + 1);
                        span.start.get().saturating_sub(before)
                    });
                    let delta = if random.below(2) == 0 {
                        EmacsByteDelta::insertion(EmacsByteLen::new(random.below(9)))
                    } else {
                        EmacsByteDelta::deletion(EmacsByteLen::new(random.below(room + 1)))
                    };
                    tree.shift_at_or_after(place, inclusive, delta);
                    for span in &mut model[first..] {
                        *span = span.shifted(delta);
                    }
                }
            }
            if step >= size || step % 97 == 0 {
                check(&tree, &model, &mut random);
            }
        }
        while let Some(span) = model.pop() {
            assert_eq!(tree.remove(span.identity), Some(span));
        }
        tree.assert_invariants();
    }
}

#[test]
fn a_change_inside_a_leaf_builds_at_most_its_own_summary() {
    let mut tree = OrderedShiftTree::<Span>::new();
    for identity in 0..2_000 {
        assert!(tree.insert(Span::new(identity, identity * 10, identity * 10 + 5)));
    }
    assert!(tree.height() > 2);
    let between = Span::new(5_000, 10_006, 10_008);
    let leaf = tree.leaf_records(tree.by_identity[&1_000]);
    assert!(
        leaf.first().is_some_and(|first| first.identity < 1_000)
            && leaf.last().is_some_and(|last| last.identity > 1_001)
            && leaf.len() < MAX_ENTRIES
    );
    // An insertion adds its record to what the summary already says.
    let changes: [(&dyn Fn(&mut OrderedShiftTree<Span>), usize); 3] = [
        (&|tree| assert!(tree.insert(between)), 0),
        (
            &|tree| {
                let end = EmacsBytePos::new(10_009);
                assert!(
                    tree.update_same_key(between.identity, |span| Span { end, ..span })
                        .is_some()
                );
            },
            1,
        ),
        (&|tree| assert!(tree.remove(between.identity).is_some()), 1),
    ];
    for (change, rebuilt) in changes {
        tree.reset_summary_refresh_count();
        change(&mut tree);
        assert_eq!(tree.summary_refresh_count(), rebuilt);
        tree.assert_invariants();
    }
}
