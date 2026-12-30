//! Known pairs of character and byte position, sorted, that follow edits.
//!
//! An edit moves every anchor behind it by the same distance. The anchors
//! behind the last edit are stored without that distance, so the next edit
//! only rewrites the anchors between the two.

use super::{CharPos0, EmacsBytePos, PositionEdit, TextPositionAnchor};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Shift {
    chars: usize,
    bytes: usize,
}

impl Shift {
    fn apply(self, anchor: TextPositionAnchor) -> TextPositionAnchor {
        TextPositionAnchor::new(
            CharPos0::new(anchor.char_pos().get().wrapping_add(self.chars)),
            EmacsBytePos::new(anchor.emacs_byte_pos().get().wrapping_add(self.bytes)),
        )
    }

    fn undo(self, anchor: TextPositionAnchor) -> TextPositionAnchor {
        Self {
            chars: self.chars.wrapping_neg(),
            bytes: self.bytes.wrapping_neg(),
        }
        .apply(anchor)
    }
}

#[derive(Clone, Default)]
pub(super) struct ScanAnchors {
    anchors: Vec<TextPositionAnchor>,
    /// Index of the first anchor that still lacks `shift`.
    shifted_from: usize,
    shift: Shift,
}

impl ScanAnchors {
    pub(super) const fn new() -> Self {
        Self {
            anchors: Vec::new(),
            shifted_from: 0,
            shift: Shift { chars: 0, bytes: 0 },
        }
    }

    pub(super) fn len(&self) -> usize {
        self.anchors.len()
    }

    pub(super) fn capacity(&self) -> usize {
        self.anchors.capacity()
    }

    pub(super) fn clear(&mut self) {
        self.anchors.clear();
        self.shifted_from = 0;
        self.shift = Shift::default();
    }

    #[inline]
    pub(super) fn get(&self, index: usize) -> Option<TextPositionAnchor> {
        let anchor = *self.anchors.get(index)?;
        Some(if index < self.shifted_from {
            anchor
        } else {
            self.shift.apply(anchor)
        })
    }

    /// The first index whose anchor is not `before`, which holds for a prefix.
    #[inline]
    pub(super) fn partition_point(&self, before: impl Fn(TextPositionAnchor) -> bool) -> usize {
        let settled = self.shifted_from.min(self.anchors.len());
        if self.get(settled).is_some_and(&before) {
            settled + self.anchors[settled..].partition_point(|a| before(self.shift.apply(*a)))
        } else {
            self.anchors[..settled].partition_point(|a| before(*a))
        }
    }

    pub(super) fn set(&mut self, index: usize, anchor: TextPositionAnchor) {
        self.anchors[index] = if index < self.shifted_from {
            anchor
        } else {
            self.shift.undo(anchor)
        };
    }

    pub(super) fn insert(&mut self, index: usize, anchor: TextPositionAnchor) {
        if index <= self.shifted_from {
            self.shifted_from += 1;
            self.anchors.insert(index, anchor);
        } else {
            self.anchors.insert(index, self.shift.undo(anchor));
        }
    }

    pub(super) fn drop_every_other(&mut self) {
        self.settle_until(self.anchors.len());
        let mut i = 0usize;
        self.anchors.retain(|_| {
            i += 1;
            i.is_multiple_of(2)
        });
        self.shifted_from = self.anchors.len();
    }

    pub(super) fn follow_edit(&mut self, edit: &PositionEdit) {
        let at = edit.at_byte;
        let old_end = at.add_len(edit.old.emacs_bytes());
        let first = self.partition_point(|a| a.emacs_byte_pos() <= at);
        let behind = self.partition_point(|a| a.emacs_byte_pos() <= old_end);
        self.settle_until(behind);
        let mut kept = first;
        for index in first..behind {
            if let Some(moved) = edit.adjust(self.anchors[index]) {
                self.anchors[kept] = moved;
                kept += 1;
            }
        }
        self.anchors.drain(kept..behind);
        self.shifted_from = kept;
        self.shift = Shift {
            chars: self
                .shift
                .chars
                .wrapping_add(edit.new.chars().get())
                .wrapping_sub(edit.old.chars().get()),
            bytes: self
                .shift
                .bytes
                .wrapping_add(edit.new.emacs_bytes().get())
                .wrapping_sub(edit.old.emacs_bytes().get()),
        };
    }

    /// Give the anchors before `index` their real positions, and only them.
    fn settle_until(&mut self, index: usize) {
        let shift = self.shift;
        if index > self.shifted_from {
            for anchor in &mut self.anchors[self.shifted_from..index] {
                *anchor = shift.apply(*anchor);
            }
        } else if index < self.shifted_from {
            for anchor in &mut self.anchors[index..self.shifted_from] {
                *anchor = shift.undo(*anchor);
            }
        }
        self.shifted_from = index;
    }

    #[cfg(test)]
    pub(super) fn iter(&self) -> impl Iterator<Item = TextPositionAnchor> + '_ {
        (0..self.len()).filter_map(|index| self.get(index))
    }
}

#[cfg(test)]
#[path = "tests/scan_anchors_test.rs"]
mod tests;
