//! Which part of a window has to be drawn again because overlays changed.
//!
//! A retained window remembers the overlays that its rows show. Comparing them
//! with the live ones tells apart a change somewhere else in the buffer, a
//! rebuilt set that looks the same, and a change on some of the rows. Text
//! typed in between only moves the overlays after it.

use super::EditReplayPositions;
use neovm_core::buffer::{Buffer, CharPos0, EmacsByteRange};
use neovm_core::emacs_core::Value;
use neovm_core::emacs_core::intern::SymId;

const MAX_ALIAS_ENTRIES: usize = 16;
const MAX_ALIASES_PER_ENTRY: usize = 16;

/// The standard `(face font-lock-face)` fallback only influences face
/// selection. An entry whose *own* property is not `face` may not reach
/// `face` through its aliases: `((display face))` would let a face-only
/// overlay supply a structural `display` value. Alias chains are followed to
/// the same conclusion. Malformed or cyclic user lists stay bounded through
/// the entry/alias caps and a visited set.
pub(crate) fn face_overlay_aliases_supported(aliases: Option<Value>) -> bool {
    let Some(aliases) = aliases.filter(|value| !value.is_nil()) else {
        return true;
    };
    let empty = (Value::NIL, [Value::NIL; MAX_ALIASES_PER_ENTRY], 0usize);
    let mut entries = [empty; MAX_ALIAS_ENTRIES];
    let mut count = 0;
    let mut tail = aliases;
    while !tail.is_nil() {
        if count == MAX_ALIAS_ENTRIES || !tail.is_cons() {
            return false;
        }
        let entry = tail.cons_car();
        if !entry.is_cons() {
            return false;
        }
        let property = entry.cons_car();
        if property.as_bare_symbol_name().is_none() {
            return false;
        }
        let mut aliases_of = [Value::NIL; MAX_ALIASES_PER_ENTRY];
        let mut alias_count = 0;
        let mut rest = entry.cons_cdr();
        while !rest.is_nil() {
            if alias_count == MAX_ALIASES_PER_ENTRY || !rest.is_cons() {
                return false;
            }
            let alias = rest.cons_car();
            if alias.as_bare_symbol_name().is_none() {
                return false;
            }
            aliases_of[alias_count] = alias;
            alias_count += 1;
            rest = rest.cons_cdr();
        }
        entries[count] = (property, aliases_of, alias_count);
        count += 1;
        tail = tail.cons_cdr();
    }

    for (property, aliases_of, alias_count) in entries.into_iter().take(count) {
        let name = property.as_bare_symbol_name().expect("validated above");
        if name == "face" {
            continue;
        }
        let mut visited = [false; MAX_ALIAS_ENTRIES];
        if property_reaches_face(
            name,
            &entries[..count],
            &aliases_of,
            alias_count,
            &mut visited,
        ) {
            return false;
        }
    }
    true
}

fn property_reaches_face(
    _name: &str,
    entries: &[(Value, [Value; MAX_ALIASES_PER_ENTRY], usize)],
    aliases: &[Value; MAX_ALIASES_PER_ENTRY],
    alias_count: usize,
    visited: &mut [bool; MAX_ALIAS_ENTRIES],
) -> bool {
    for alias in aliases.iter().take(alias_count) {
        let Some(alias) = alias.as_bare_symbol_name() else {
            continue;
        };
        if alias == "face" {
            return true;
        }
        let Some((index, (_, next, next_count))) =
            entries.iter().enumerate().find(|(_, (property, _, _))| {
                property
                    .as_bare_symbol_name()
                    .is_some_and(|property| property == alias)
            })
        else {
            continue;
        };
        if visited[index] {
            continue;
        }
        visited[index] = true;
        if property_reaches_face(alias, entries, next, *next_count, visited) {
            return true;
        }
    }
    false
}

/// Looks up a property of a `category` symbol.
pub(crate) type CategoryProperty<'a> = &'a dyn Fn(SymId, SymId) -> Option<Value>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    start: i64,
    end: i64,
    serial: u64,
    content: Option<u64>,
    moves_text: bool,
}

impl Entry {
    /// Overlays that look the same sort next to each other.
    fn order(&self) -> (i64, i64, Option<u64>, u64) {
        (self.start, self.end, self.content, self.serial)
    }
}

/// The overlays that the rows of one window were laid out with.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ShownOverlays {
    window_id: u64,
    /// The characters the rows depend on, from the one before the first row
    /// to the one after the last.
    first: i64,
    last: i64,
    /// Ticks of the overlays and the text at that time.
    overlay_tick: i64,
    chars_tick: i64,
    entries: Vec<Entry>,
}

/// The rows from `start` to `end` look different than before, apart from any
/// change of their text and those in `gap`. Positions before `start` are the
/// same in the old and the new text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LookDamage {
    pub(crate) start: i64,
    pub(crate) end: i64,
    /// The longest part in between that looks the same: the end of the change
    /// before it and the start of the one after it.
    gap: Option<(i64, i64)>,
    /// Text was added, hidden or replaced, not only colored.
    pub(crate) moves_text: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OverlayChange {
    /// Every retained row looks the same as before.
    NotShown,
    Shown(LookDamage),
}

impl LookDamage {
    pub(crate) fn new(start: i64, end: i64, moves_text: bool) -> Self {
        Self {
            start,
            end,
            gap: None,
            moves_text,
        }
    }

    fn add(this: &mut Option<Self>, start: i64, end: i64, moves_text: bool) {
        let added = Self::new(start, end, moves_text);
        *this = Some(this.map_or(added, |damage| damage.union(added)));
    }

    /// Changed properties of a text that stayed the same.
    pub(crate) fn of_properties(edit: EditReplayPositions) -> Option<Self> {
        (edit.delta() == 0).then(|| Self::new(edit.start(), edit.end_new(), true))
    }

    pub(crate) fn touches(self, (first, last): (i64, i64)) -> bool {
        self.start <= last && self.end >= first
    }

    /// The changed parts on both sides of the gap, in order.
    pub(crate) fn parts(self) -> impl Iterator<Item = (i64, i64)> {
        let (first, second) = match self.gap {
            Some((first_end, second_start)) => {
                ((self.start, first_end), Some((second_start, self.end)))
            }
            None => ((self.start, self.end), None),
        };
        std::iter::once(first).chain(second)
    }

    pub(crate) fn positions(self) -> EditReplayPositions {
        EditReplayPositions::new(self.start, self.end, 0)
    }

    pub(crate) fn union(self, other: Self) -> Self {
        let mut parts = [(0, 0); 4];
        let mut count = 0;
        for part in self.parts().chain(other.parts()) {
            parts[count] = part;
            count += 1;
        }
        let parts = &mut parts[..count];
        parts.sort_unstable();
        let (start, mut end) = parts[0];
        let mut gap: Option<(i64, i64)> = None;
        for &(next, next_end) in &parts[1..] {
            if next > end && gap.is_none_or(|(before, after)| next - end > after - before) {
                gap = Some((end, next));
            }
            end = end.max(next_end);
        }
        Self {
            start,
            end,
            gap,
            moves_text: self.moves_text | other.moves_text,
        }
    }

    /// The same change as far as it lies from `first` to `last`.
    fn clamp(self, first: i64, last: i64) -> Self {
        let within = |position: i64| position.clamp(first, last);
        Self {
            start: within(self.start),
            end: within(self.end),
            gap: self
                .gap
                .map(|(before, after)| (within(before), within(after)))
                .filter(|(before, after)| before < after),
            ..self
        }
    }

    /// The changed text and the changed look as one change.
    pub(crate) fn with_edit(self, edit: EditReplayPositions) -> EditReplayPositions {
        EditReplayPositions::new(
            self.start.min(edit.start()),
            self.end.max(edit.end_new()),
            edit.delta(),
        )
    }
}

impl ShownOverlays {
    pub(crate) fn capture(
        buffer: &Buffer,
        window_id: u64,
        (first, last): (i64, i64),
        category_property: CategoryProperty<'_>,
    ) -> Self {
        let byte = |position: i64| {
            buffer.char_pos_to_emacs_byte_pos_clamped(CharPos0::new(position.max(0) as usize))
        };
        let char = |position| buffer.emacs_byte_pos_to_char_pos_clamped(position).get() as i64;
        let mut entries: Vec<Entry> = if buffer.overlays().is_empty() {
            Vec::new()
        } else {
            buffer
                .overlays()
                .shown_overlays(
                    EmacsByteRange::new(byte(first), byte(last.max(first))),
                    window_id,
                    category_property,
                )
                .into_iter()
                .map(|overlay| Entry {
                    start: char(overlay.range.start()),
                    end: char(overlay.range.end()),
                    serial: overlay.serial,
                    content: overlay.content,
                    moves_text: overlay.moves_text,
                })
                .collect()
        };
        entries.sort_unstable_by_key(Entry::order);
        Self {
            window_id,
            first,
            last,
            overlay_tick: buffer.overlay_modified_tick(),
            chars_tick: buffer.chars_modified_tick(),
            entries,
        }
    }

    /// Whether a capture of the same range would give the same answer.
    pub(crate) fn is_current(&self, buffer: &Buffer, range: (i64, i64)) -> bool {
        (self.first, self.last) == range
            && self.overlay_tick == buffer.overlay_modified_tick()
            && self.chars_tick == buffer.chars_modified_tick()
    }

    /// Compare the overlays with the live ones. `edit` covers everything that
    /// changed in the text in the meantime.
    pub(crate) fn change_since(
        &self,
        buffer: &Buffer,
        edit: Option<EditReplayPositions>,
        category_property: CategoryProperty<'_>,
    ) -> OverlayChange {
        // Without an edit no position is inside of one.
        let edit = edit.unwrap_or(EditReplayPositions::new(-1, -1, 0));
        let start_now = |old: i64| {
            if old < edit.start() {
                old
            } else if old <= edit.end_old() {
                edit.start()
            } else {
                old + edit.delta()
            }
        };
        let end_now = |old: i64| {
            if old < edit.start() {
                old
            } else {
                old.max(edit.end_old()) + edit.delta()
            }
        };
        let live = Self::capture(
            buffer,
            self.window_id,
            (start_now(self.first), end_now(self.last)),
            category_property,
        );
        // The rows with changed text are laid out again in any case, so it is
        // enough to know that an overlay starts or ends somewhere in it.
        let settle = |mut entry: Entry| {
            for position in [&mut entry.start, &mut entry.end] {
                if (edit.start()..=edit.end_new()).contains(position) {
                    *position = edit.start();
                }
            }
            entry
        };
        let mut before: Vec<(Entry, Entry)> = self
            .entries
            .iter()
            .map(|old| {
                let mut entry = *old;
                entry.start = start_now(old.start);
                entry.end = start_now(old.end);
                (entry, *old)
            })
            .collect();
        let mut after: Vec<(Entry, Entry)> = live
            .entries
            .iter()
            .map(|new| (settle(*new), *new))
            .collect();
        before.sort_unstable_by_key(|(entry, _)| entry.order());
        after.sort_unstable_by_key(|(entry, _)| entry.order());

        let mut damage = None;
        let mut same = Vec::with_capacity(before.len().min(after.len()));
        let mut gone = Vec::new();
        let mut added = Vec::new();
        let look = |entry: &Entry| (entry.start, entry.end, entry.content);
        let (mut b, mut a) = (0, 0);
        while b < before.len() || a < after.len() {
            match (before.get(b), after.get(a)) {
                (Some((old, _)), Some((new, _)))
                    if old.content.is_some() && look(old) == look(new) =>
                {
                    same.push((before[b].1, after[a].1));
                    b += 1;
                    a += 1;
                }
                (Some((old, raw)), Some((new, _))) if look(old) <= look(new) => {
                    gone.push(*raw);
                    b += 1;
                }
                (Some((_, raw)), None) => {
                    gone.push(*raw);
                    b += 1;
                }
                (_, Some((_, raw))) => {
                    added.push(*raw);
                    a += 1;
                }
                (None, None) => break,
            }
        }

        // Precedence ties go to the overlay made last.
        same.sort_unstable_by_key(|(old, _)| old.serial);
        let in_order = same
            .windows(2)
            .all(|pair| pair[0].1.serial < pair[1].1.serial);
        for (old, new) in &same {
            if !in_order && old.serial != new.serial {
                gone.push(*old);
                added.push(*new);
            } else if (old.start == edit.end_old()) != (new.start == edit.end_new())
                || (old.end == edit.end_old()) != (new.end == edit.end_new())
            {
                // The edit made it start or end at the first unchanged
                // character, or no longer do so. Its strings go with that.
                LookDamage::add(
                    &mut damage,
                    edit.start(),
                    edit.end_new() + 1,
                    new.moves_text,
                );
            }
        }

        let mut draw_again = |entry: &Entry, start: i64, end: i64| {
            if start < end || entry.moves_text {
                // Its strings appear before the character it ends at.
                let end = end + i64::from(entry.moves_text);
                LookDamage::add(&mut damage, start, end, entry.moves_text);
            }
        };
        gone.sort_unstable_by_key(|entry| entry.serial);
        added.sort_unstable_by_key(|entry| entry.serial);
        for old in &gone {
            let (start, end) = (start_now(old.start), end_now(old.end));
            let new = added
                .binary_search_by_key(&old.serial, |entry| entry.serial)
                .ok()
                .map(|index| &added[index]);
            // Growing or shrinking a region changes the characters it gained
            // or lost, and those where its rank depends on what moved: of two
            // overlays the one that starts later wins, then the shorter one.
            let others = || {
                let before = self.entries.iter().map(|entry| Entry {
                    start: start_now(entry.start),
                    end: end_now(entry.end),
                    ..*entry
                });
                before
                    .chain(live.entries.iter().copied())
                    .filter(|entry| entry.serial != old.serial)
            };
            match new {
                Some(new) if old.content.is_none() || old.content != new.content => {
                    draw_again(old, start, end);
                    draw_again(new, new.start, new.end);
                }
                Some(new) if start == new.start => {
                    let low = if others().any(|other| other.start == start) {
                        start
                    } else {
                        end.min(new.end)
                    };
                    draw_again(old, low, end.max(new.end));
                }
                Some(new) if end == new.end => {
                    let (low, high) = (start.min(new.start), start.max(new.start));
                    let high = others()
                        .filter(|other| (low..=high).contains(&other.start))
                        .fold(high, |high, other| high.max(other.end));
                    draw_again(old, low, high);
                }
                Some(new) => {
                    draw_again(old, start, end);
                    draw_again(new, new.start, new.end);
                }
                None => draw_again(old, start, end),
            }
        }
        for new in &added {
            if gone
                .binary_search_by_key(&new.serial, |entry| entry.serial)
                .is_err()
            {
                draw_again(new, new.start, new.end);
            }
        }
        match damage {
            None => OverlayChange::NotShown,
            Some(damage) => {
                let start = damage.start.clamp(live.first, live.last);
                OverlayChange::Shown(damage.clamp(start, live.last + 1))
            }
        }
    }
}
