//! Whether a row kept from an earlier frame still shows the glyphs that the
//! layout chose for its characters.
//!
//! A frame publishes the glyph of every character on it, so each new character
//! (a digit in a mode line, the next step of a spinner) makes its tables differ
//! from those of the frame before. The rows drawn earlier only depend on the
//! characters in them: they stay right until a character gets another answer.

use std::collections::hash_map::Entry;
use std::hash::Hash;

use neomacs_display_protocol::FaceId;
use neomacs_display_protocol::font::{
    FrameFontBindings, ResolvedCharGlyph, ResolvedFont, ResolvedFontId, ShapedClusterTable,
};
use rustc_hash::FxHashMap;

/// Characters and clusters remembered for one editor frame.
const MAX_BINDINGS: usize = 1 << 15;

/// Everything that the presentations of one editor frame published about its
/// fonts, as long as they agree with each other.
#[derive(Default)]
pub(super) struct FontBindingHistory {
    stamp: FontBindingStamp,
    fonts: FxHashMap<ResolvedFontId, ResolvedFont>,
    faces: FxHashMap<FaceId, Option<ResolvedFontId>>,
    chars: FxHashMap<(FaceId, char), ResolvedCharGlyph>,
    clusters: ShapedClusterTable,
}

/// What a row was drawn with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct FontBindingStamp {
    /// Counts the contradictions so far.
    pub(super) generation: u64,
    /// Characters and clusters known at that time.
    pub(super) known: usize,
}

impl FontBindingStamp {
    /// Whether a row with this stamp looks the same when it is drawn under
    /// `now`. A character without an answer may have got one since.
    pub(super) fn holds_under(self, now: Self, all_bound: bool) -> bool {
        self.generation == now.generation && (all_bound || self.known == now.known)
    }
}

impl FontBindingHistory {
    pub(super) fn starting_at(generation: u64) -> Self {
        Self {
            stamp: FontBindingStamp {
                generation,
                known: 0,
            },
            ..Self::default()
        }
    }

    pub(super) fn stamp(&self) -> FontBindingStamp {
        self.stamp
    }

    /// Take over what one presentation publishes. False when it contradicts an
    /// earlier one, or when there is too much to remember: then the history
    /// has to start again.
    #[must_use]
    pub(super) fn learn(&mut self, bindings: FrameFontBindings<'_>) -> bool {
        let agreed = bindings
            .fonts
            .iter()
            .all(|(id, font)| agree(&mut self.fonts, *id, font).is_some())
            && bindings.faces.iter().all(|(id, face)| {
                agree(&mut self.faces, *id, &face.default_resolved_font_id).is_some()
            })
            && bindings.char_fonts.iter().all(|(face, glyphs)| {
                glyphs.iter().all(|(ch, glyph)| {
                    agree(&mut self.chars, (*face, *ch), glyph)
                        .map(|new| self.stamp.known += usize::from(new))
                        .is_some()
                })
            })
            && bindings.shaped_clusters.iter().all(|(face, clusters)| {
                let known = self.clusters.entry(*face).or_default();
                clusters.iter().all(|(text, glyphs)| match known.get(text) {
                    Some(answer) => answer == glyphs,
                    None => {
                        known.insert(text.clone(), glyphs.clone());
                        self.stamp.known += 1;
                        true
                    }
                })
            });
        agreed && self.stamp.known <= MAX_BINDINGS
    }
}

/// Whether `value` is new for `key`; `None` when another one is known.
fn agree<K: Eq + Hash, V: Clone + PartialEq>(
    known: &mut FxHashMap<K, V>,
    key: K,
    value: &V,
) -> Option<bool> {
    match known.entry(key) {
        Entry::Occupied(entry) => (entry.get() == value).then_some(false),
        Entry::Vacant(entry) => {
            entry.insert(value.clone());
            Some(true)
        }
    }
}

#[cfg(test)]
#[path = "font_binding_history/tests/font_binding_history_test.rs"]
mod tests;
