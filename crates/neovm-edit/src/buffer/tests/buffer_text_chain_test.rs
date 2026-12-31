use super::*;
use neovm_value::heap_types::LispMarker;
use neovm_value::tagged::gc::{TaggedHeap, set_tagged_heap};
use neovm_value::tagged::header::MarkerObj;

fn alloc_marker_for_test(heap: &mut TaggedHeap) -> *mut MarkerObj {
    let tv = heap.alloc_marker(LispMarker::new(
        neovm_value::heap_types::MarkerBuffer::DETACHED,
        crate::buffer::CharPos0::new(0),
        crate::buffer::EmacsBytePos::new(0),
        false,
        false,
    ));
    tv.as_veclike_ptr().unwrap() as *mut MarkerObj
}

#[test]
fn chain_splice_at_head_and_walk() {
    let mut heap = TaggedHeap::new();
    set_tagged_heap(&mut heap);

    let bt = BufferText::new();
    let m1 = alloc_marker_for_test(&mut heap);
    let m2 = alloc_marker_for_test(&mut heap);
    let m3 = alloc_marker_for_test(&mut heap);

    unsafe { bt.chain_splice_at_head(m1) };
    unsafe { bt.chain_splice_at_head(m2) };
    unsafe { bt.chain_splice_at_head(m3) };

    let walked = bt.chain_walk_collect();
    assert_eq!(walked, vec![m3, m2, m1]);
}

#[test]
fn chain_unlink_front_middle_back() {
    let mut heap = TaggedHeap::new();
    set_tagged_heap(&mut heap);

    let bt = BufferText::new();
    let m1 = alloc_marker_for_test(&mut heap);
    let m2 = alloc_marker_for_test(&mut heap);
    let m3 = alloc_marker_for_test(&mut heap);
    unsafe { bt.chain_splice_at_head(m1) };
    unsafe { bt.chain_splice_at_head(m2) };
    unsafe { bt.chain_splice_at_head(m3) };

    bt.chain_unlink(m2);
    assert_eq!(bt.chain_walk_collect(), vec![m3, m1]);

    bt.chain_unlink(m3);
    assert_eq!(bt.chain_walk_collect(), vec![m1]);

    bt.chain_unlink(m1);
    assert_eq!(bt.chain_walk_collect(), vec![]);
}

#[test]
fn chain_unlink_absent_is_noop() {
    let mut heap = TaggedHeap::new();
    set_tagged_heap(&mut heap);

    let bt = BufferText::new();
    let m1 = alloc_marker_for_test(&mut heap);
    let absent = alloc_marker_for_test(&mut heap);
    unsafe { bt.chain_splice_at_head(m1) };

    bt.chain_unlink(absent);
    assert_eq!(bt.chain_walk_collect(), vec![m1]);
}

/// `LispMarker::chained` must track chain membership exactly: it is the O(1)
/// answer that replaced walking the chain in `register_marker_in_buffers`, so
/// a stale `true` costs a pointless walk and a stale `false` skips a needed
/// unlink and corrupts the chain.
#[test]
fn chained_flag_tracks_chain_membership_through_splice_and_unlink() {
    let mut heap = TaggedHeap::new();
    set_tagged_heap(&mut heap);

    let bt = BufferText::new();
    let markers: Vec<*mut MarkerObj> = (0..3)
        .map(|_| {
            let ptr = alloc_marker_for_test(&mut heap);
            // A marker that has never been spliced is not chained.
            assert!(!unsafe { (*ptr).data.chained() });
            unsafe { bt.chain_splice_at_head(ptr) };
            assert!(
                unsafe { (*ptr).data.chained() },
                "splicing must flag the marker chained"
            );
            ptr
        })
        .collect();

    // Unlinking the TAIL is the case a null `next_marker` cannot tell apart
    // from "never chained", which is the whole reason the bit exists.
    let tail = markers[0];
    assert!(unsafe { (*tail).data.next_marker_ptr().is_null() });
    bt.chain_unlink(tail);
    assert!(
        !unsafe { (*tail).data.chained() },
        "unlinking the tail must clear the flag"
    );
    for &ptr in &markers[1..] {
        assert!(unsafe { (*ptr).data.chained() }, "survivors stay chained");
    }

    // Unlinking an absent marker leaves every flag alone.
    bt.chain_unlink(tail);
    assert!(!unsafe { (*tail).data.chained() });

    // And a cleared marker can be spliced again, which is what
    // `chain_splice_at_head`'s debug assertion checks.
    unsafe { bt.chain_splice_at_head(tail) };
    assert!(unsafe { (*tail).data.chained() });
}

/// The remap closure may read the marker it is remapping. The anchor is
/// copied out before the call and written back after, so that read does not
/// alias a live `&mut` of the same node.
#[test]
fn remap_marker_anchors_lets_the_closure_read_the_marker() {
    let mut heap = TaggedHeap::new();
    set_tagged_heap(&mut heap);

    let bt = BufferText::new();
    let ptr = alloc_marker_for_test(&mut heap);
    let before = crate::buffer::TextPositionAnchor::from_usize(2, 2);
    let after = crate::buffer::TextPositionAnchor::from_usize(5, 5);
    unsafe {
        super::set_marker_data_anchor(&mut (*ptr).data, before);
        bt.chain_splice_at_head(ptr);
    }
    // SAFETY: `ptr` is the live heap marker this test just allocated. The
    // heap stays live for the reads below.
    let marker = unsafe { crate::buffer::MarkerRef::new(ptr) };
    let mut saw = None;
    bt.remap_marker_anchors(|old| {
        saw = marker.anchor();
        assert_eq!(old, before);
        after
    });
    assert_eq!(saw, Some(before));
    assert_eq!(marker.anchor(), Some(after));
}

/// Edits near one place walk only the markers behind it. Whatever the order of
/// edits, attachments, moves and removals, every marker must end up where a
/// walk of the whole chain would have put it, and undo must hear of the same
/// adjustments in the chain's order.
#[test]
fn markers_follow_random_edits_like_a_full_walk() {
    use crate::buffer::{CharLen, EmacsByteLen, InsertionType, TextPositionAnchor};

    let mut heap = TaggedHeap::new();
    set_tagged_heap(&mut heap);
    let bt = BufferText::new();
    let anchor = |at: usize| TextPositionAnchor::from_usize(at, at);
    let extent = |len: usize| TextExtent::new(CharLen::new(len), EmacsByteLen::new(len));

    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut random = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    let mut len = 400;
    let mut near = 0;
    let mut model: Vec<(*mut MarkerObj, usize, bool)> = Vec::new();
    for step in 0..20_000 {
        if random(200) == 0 {
            near = random(len + 1);
        }
        let place = (near + random(9)).min(len);
        match random(10) {
            0..3 if model.len() < 300 => {
                let at = if random(2) == 0 {
                    place
                } else {
                    random(len + 1)
                };
                let after = random(2) == 0;
                let kind = if after {
                    InsertionType::After
                } else {
                    InsertionType::Before
                };
                let marker = alloc_marker_for_test(&mut heap);
                unsafe { bt.register_marker(marker, BufferId(1), anchor(at), kind) };
                model.push((marker, at, after));
            }
            3 if !model.is_empty() => {
                let (marker, ..) = model.remove(random(model.len()));
                bt.chain_unlink(marker);
            }
            4 if !model.is_empty() => {
                let which = random(model.len());
                let to = random(len + 1);
                unsafe { bt.move_marker_ptr_to_anchor(model[which].0, anchor(to)) };
                model[which].1 = to;
            }
            5 | 6 => {
                let end = (place + random(20)).min(len);
                let new = if random(2) == 0 { 0 } else { random(20) };
                let range = TextEditRange::new(
                    EmacsByteRange::new(EmacsBytePos::new(place), EmacsBytePos::new(end)),
                    CharPos0::new(place),
                    CharPos0::new(end),
                );
                if new == 0 {
                    let expected: Vec<_> = model
                        .iter()
                        .rev()
                        .filter_map(|&(marker, at, after)| {
                            let target = if after { end } else { place };
                            ((place..=end).contains(&at) && at != target)
                                .then_some((marker as usize, target as i64 - at as i64))
                        })
                        .collect();
                    let adjustments: Vec<_> = bt
                        .marker_adjustments_for_delete(range)
                        .into_iter()
                        .map(|(marker, by)| (marker.as_veclike_ptr().unwrap() as usize, by))
                        .collect();
                    assert_eq!(adjustments, expected, "step {step}");
                    bt.adjust_markers_for_delete_range(range);
                } else {
                    bt.adjust_markers_for_replace_range(range, extent(new));
                }
                for (_, at, after) in &mut model {
                    if new > 0 && place == end {
                        *at += if *at > end || (*at == end && *after) {
                            new
                        } else {
                            0
                        };
                    } else if *at > end || (new > 0 && *at == end) {
                        *at = *at - (end - place) + new;
                    } else if *at > place {
                        *at = place;
                    }
                }
                len = len - (end - place) + new;
                near = place;
            }
            _ => {
                let new = 1 + random(8);
                bt.adjust_markers_for_insert_extent(EmacsBytePos::new(place), extent(new));
                for (_, at, after) in &mut model {
                    if *at > place || (*at == place && *after) {
                        *at += new;
                    }
                }
                len += new;
                near = place + new;
            }
        }
        for &(marker, at, _) in &model {
            assert_eq!(
                super::marker_data_anchor(unsafe { &(*marker).data }),
                anchor(at),
                "step {step}"
            );
        }
        if step % 5_000 == 4_999 {
            bt.remap_marker_anchors(|old| old);
        }
    }
}

/// The markers an edit has passed are not walked by all the edits after it,
/// wherever they were when the first edit collected them.
#[test]
fn edits_moving_forward_leave_the_markers_behind() {
    use crate::buffer::{CharLen, EmacsByteLen, InsertionType, TextPositionAnchor};

    let mut heap = TaggedHeap::new();
    set_tagged_heap(&mut heap);
    let bt = BufferText::new();
    let extent = TextExtent::new(CharLen::new(1), EmacsByteLen::new(1));
    for at in [0, 500, 5_000] {
        for _ in 0..100 {
            let marker = alloc_marker_for_test(&mut heap);
            let anchor = TextPositionAnchor::from_usize(at, at);
            unsafe { bt.register_marker(marker, BufferId(1), anchor, InsertionType::Before) };
        }
    }
    let walked = |at: usize| {
        let at = EmacsBytePos::new(at);
        bt.adjust_markers_for_insert_extent(at, extent);
        let storage = bt.storage.borrow();
        let tail = storage.marker_tail.borrow();
        tail.covering(at).map(<[_]>::len)
    };
    assert_eq!(walked(0), Some(300));
    assert_eq!(walked(0), Some(300));
    for at in 1..=20 {
        walked(at);
    }
    assert_eq!(walked(21), Some(200));
    for at in 600..=620 {
        walked(at);
    }
    assert_eq!(walked(621), Some(100));
}
