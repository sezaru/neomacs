use super::{CharLen, CharPos0, CharRange, clip_char_pos_for_delete};

type Range = (CharPos0, CharPos0);

/// Sorted, disjoint ranges that follow the text through edits.
///
/// The ranges from `settled` on are `shift` characters away from their text.
/// An edit only settles the ranges between it and the edit before it, so
/// editing in one place does not cost a pass over every range of the buffer.
#[derive(Clone, Debug, Default)]
pub(crate) struct SyntaxRanges {
    ranges: Vec<Range>,
    settled: usize,
    shift: isize,
}

impl SyntaxRanges {
    pub(super) fn new(ranges: Vec<Range>) -> Self {
        Self {
            ranges,
            settled: 0,
            shift: 0,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.ranges.len()
    }

    #[cfg(feature = "gc-memory-telemetry")]
    pub(super) fn capacity(&self) -> usize {
        self.ranges.capacity()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    #[inline]
    pub(super) fn get(&self, index: usize) -> Option<Range> {
        let &range = self.ranges.get(index)?;
        Some(if index < self.settled {
            range
        } else {
            shifted(range, self.shift)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn iter(&self) -> impl Iterator<Item = Range> + '_ {
        (0..self.len()).filter_map(|index| self.get(index))
    }

    /// The number of leading ranges that satisfy `before`.
    #[inline]
    pub(super) fn partition_point(&self, before: impl Fn(Range) -> bool) -> usize {
        let (settled, rest) = self.ranges.split_at(self.settled);
        match settled.last() {
            Some(&last) if !before(last) => settled.partition_point(|&range| before(range)),
            _ => self.settled + rest.partition_point(|&range| before(shifted(range, self.shift))),
        }
    }

    /// Make exactly the ranges before `index` hold their true positions.
    fn settle(&mut self, index: usize) {
        if self.shift != 0 {
            let (moved, by) = if index > self.settled {
                (self.settled..index, self.shift)
            } else {
                (index..self.settled, self.shift.wrapping_neg())
            };
            for range in &mut self.ranges[moved] {
                *range = shifted(*range, by);
            }
        }
        self.settled = index;
        if index == self.ranges.len() {
            self.shift = 0;
        }
    }

    /// Text of `len` characters was inserted at `pos`.
    pub(super) fn insert(&mut self, pos: CharPos0, len: CharLen) {
        let mut index = self.partition_point(|(_, end)| end <= pos);
        if self.get(index).is_some_and(|(start, _)| start < pos) {
            self.settle(index + 1);
            let end = &mut self.ranges[index].1;
            *end = end.add_len(len);
            index += 1;
        } else {
            self.settle(index);
        }
        if index < self.ranges.len() {
            self.shift = self.shift.wrapping_add_unsigned(len.get());
        }
    }

    /// The text of `range` was deleted. Ranges it emptied disappear.
    pub(super) fn delete(&mut self, range: CharRange) {
        let first = self.partition_point(|(_, end)| end <= range.start());
        let after = self.partition_point(|(start, _)| start < range.end());
        self.settle(after);
        let mut kept = first;
        for index in first..after {
            let (start, end) = self.ranges[index];
            let start = clip_char_pos_for_delete(start, range, range.len());
            let end = clip_char_pos_for_delete(end, range, range.len());
            if end > start {
                self.ranges[kept] = (start, end);
                kept += 1;
            }
        }
        if kept < after {
            self.ranges.drain(kept..after);
            self.settled = kept;
        }
        if self.settled < self.ranges.len() {
            self.shift = self.shift.wrapping_sub_unsigned(range.len().get());
        } else {
            self.shift = 0;
        }
    }

    /// Cover `put`, and go on covering what was covered on its two sides.
    pub(super) fn cover(&mut self, put: CharRange) {
        let first = self.partition_point(|(_, end)| end <= put.start());
        let after = self.partition_point(|(start, _)| start < put.end());
        self.settle(after);
        let overlapped = &self.ranges[first..after];
        let before_put = overlapped
            .first()
            .filter(|&&(start, _)| start < put.start())
            .map(|&(start, _)| (start, put.start()));
        let after_put = overlapped
            .last()
            .filter(|&&(_, end)| end > put.end())
            .map(|&(_, end)| (put.end(), end));
        let covered = 1 + usize::from(before_put.is_some()) + usize::from(after_put.is_some());
        self.ranges.splice(
            first..after,
            before_put
                .into_iter()
                .chain([(put.start(), put.end())])
                .chain(after_put),
        );
        self.settled = first + covered;
    }
}

/// Only a range moved to where its text is has a meaningful position, so a
/// range still waiting for a large shift may wrap below zero.
#[inline]
fn shifted((start, end): Range, by: isize) -> Range {
    (
        CharPos0::new(start.get().wrapping_add_signed(by)),
        CharPos0::new(end.get().wrapping_add_signed(by)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(start: usize, end: usize) -> CharRange {
        CharRange::new(CharPos0::new(start), CharPos0::new(end))
    }

    /// The same operations over a plain list, one range at a time.
    #[derive(Default)]
    struct Plain(Vec<(usize, usize)>);

    impl Plain {
        fn insert(&mut self, pos: usize, len: usize) {
            for (start, end) in &mut self.0 {
                if *start >= pos {
                    *start += len;
                    *end += len;
                } else if *end > pos {
                    *end += len;
                }
            }
        }

        fn delete(&mut self, from: usize, to: usize) {
            let clip = |pos: usize| {
                if pos >= to {
                    pos - (to - from)
                } else {
                    pos.min(from)
                }
            };
            for (start, end) in &mut self.0 {
                (*start, *end) = (clip(*start), clip(*end));
            }
            self.0.retain(|(start, end)| end > start);
        }

        fn cover(&mut self, from: usize, to: usize) {
            let mut covered = Vec::new();
            for &(start, end) in &self.0 {
                if end <= from || start >= to {
                    covered.push((start, end));
                    continue;
                }
                if start < from {
                    covered.push((start, from));
                }
                if end > to {
                    covered.push((to, end));
                }
            }
            covered.push((from, to));
            covered.sort_unstable();
            self.0 = covered;
        }
    }

    #[test]
    fn ranges_follow_random_edits_like_a_plain_list() {
        for seed in 1..200u64 {
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut random = |below: usize| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state % below as u64) as usize
            };
            let mut plain = Plain((0..40).map(|i| (i * 5, i * 5 + 1 + i % 5)).collect());
            let mut ranges = SyntaxRanges::new(
                plain
                    .0
                    .iter()
                    .map(|&(start, end)| (CharPos0::new(start), CharPos0::new(end)))
                    .collect(),
            );
            let mut text = 220;
            for step in 0..120 {
                let from = random(text);
                match random(3) {
                    0 => {
                        let len = 1 + random(if step % 9 == 0 { 400 } else { 4 });
                        plain.insert(from, len);
                        ranges.insert(CharPos0::new(from), CharLen::new(len));
                        text += len;
                    }
                    1 => {
                        let to = (from + 1 + random(12)).min(text - 1);
                        if from < to {
                            plain.delete(from, to);
                            ranges.delete(range(from, to));
                            text -= to - from;
                        }
                    }
                    _ => {
                        let to = from + 1 + random(12);
                        plain.cover(from, to);
                        ranges.cover(range(from, to));
                        text = text.max(to + 1);
                    }
                }
                let actual: Vec<_> = ranges
                    .iter()
                    .map(|(start, end)| (start.get(), end.get()))
                    .collect();
                assert_eq!(actual, plain.0, "seed {seed} step {step}");
                let pos = random(text);
                assert_eq!(
                    ranges.partition_point(|(_, end)| end.get() <= pos),
                    plain.0.partition_point(|&(_, end)| end <= pos),
                    "seed {seed} step {step}"
                );
            }
        }
    }

    #[test]
    fn typing_in_one_place_leaves_the_ranges_behind_it_alone() {
        let mut ranges = SyntaxRanges::new(
            (0..1000)
                .map(|i| (CharPos0::new(i * 10), CharPos0::new(i * 10 + 1)))
                .collect(),
        );
        ranges.insert(CharPos0::new(5005), CharLen::new(1));
        let waiting = ranges.ranges[501..].to_vec();
        for typed in 1..50 {
            ranges.insert(CharPos0::new(5005 + typed), CharLen::new(1));
        }
        assert_eq!(ranges.ranges[501..], waiting);
        assert_eq!(
            ranges.get(501),
            Some((CharPos0::new(5060), CharPos0::new(5061)))
        );
    }
}
