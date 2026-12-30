use super::super::TextExtent;
use super::*;
use crate::buffer::{CharLen, EmacsByteLen};

fn anchor(chars: usize, bytes: usize) -> TextPositionAnchor {
    TextPositionAnchor::new(CharPos0::new(chars), EmacsBytePos::new(bytes))
}

fn extent(chars: usize, bytes: usize) -> TextExtent {
    TextExtent::new(CharLen::new(chars), EmacsByteLen::new(bytes))
}

/// Anchors at every tenth character of text with three bytes per character.
fn table(count: usize) -> ScanAnchors {
    let mut anchors = ScanAnchors::new();
    for i in 0..count {
        anchors.insert(i, anchor(10 * i, 30 * i));
    }
    anchors
}

fn edit(at: usize, old: usize, new: usize) -> PositionEdit {
    PositionEdit {
        at_byte: EmacsBytePos::new(3 * at),
        at_char: (old > 0).then(|| CharPos0::new(at)),
        old: extent(old, 3 * old),
        new: extent(new, 3 * new),
    }
}

#[test]
fn anchors_follow_edits_like_anchors_moved_one_by_one() {
    let mut anchors = table(200);
    let mut expected: Vec<_> = anchors.iter().collect();
    let mut seed = 11usize;
    let mut random = |below: usize| {
        seed = (seed * 1103515245 + 12345) & 0x7fff_ffff;
        (seed >> 8) % below
    };
    let mut at = 1000;
    for step in 0..2000 {
        at = match random(4) {
            0 => random(2100),
            1 => at + random(40),
            _ => at.saturating_sub(random(40)),
        };
        let edit = edit(at, random(3) * random(12), random(3) * random(12));
        anchors.follow_edit(&edit);
        expected.retain_mut(|anchor| match edit.adjust(*anchor) {
            Some(moved) => {
                *anchor = moved;
                true
            }
            None => false,
        });
        let added = random(2100);
        let place = anchors.partition_point(|a| a.char_pos().get() < added);
        assert_eq!(
            place,
            expected.partition_point(|a| a.char_pos().get() < added),
            "step {step}"
        );
        match random(3) {
            0 => {
                anchors.insert(place, anchor(added, 3 * added));
                expected.insert(place, anchor(added, 3 * added));
            }
            1 if place < expected.len() => {
                let same = expected[place];
                anchors.set(place, same);
            }
            _ => {}
        }
        assert_eq!(
            anchors.iter().collect::<Vec<_>>(),
            expected,
            "step {step}: {edit:?}"
        );
    }
    anchors.drop_every_other();
    let expected: Vec<_> = expected.into_iter().skip(1).step_by(2).collect();
    assert_eq!(anchors.iter().collect::<Vec<_>>(), expected);
}

#[test]
fn an_edit_rewrites_only_the_anchors_between_it_and_the_last_one() {
    let mut anchors = table(1000);
    anchors.follow_edit(&edit(9005, 0, 2));
    let mut rewritten = 0;
    for at in (0..9000).rev().step_by(15) {
        let before = anchors.anchors.clone();
        anchors.follow_edit(&edit(at, 0, 1));
        rewritten += before
            .iter()
            .zip(&anchors.anchors)
            .filter(|(before, after)| before != after)
            .count();
    }
    assert!(rewritten <= 901, "{rewritten} anchors rewritten");
}
