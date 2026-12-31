//! The canonical symbols this thread looked up last by spelling.

use super::{NativeCacheQuery, SymId};

const SETS: usize = 4096;
const WAYS: usize = 2;

const _: () = assert!(SETS.is_power_of_two());

#[derive(Clone, Copy, Debug)]
struct CachedSpelling {
    name: &'static str,
    /// The upper half of the spelling's hash; the lower half picks the set.
    tag: u32,
    id: SymId,
}

const _: () = assert!(size_of::<Option<CachedSpelling>>() == 3 * size_of::<usize>());

/// A cache of fixed size: a session reads most of its symbols once and never
/// asks for them by spelling again, so a table of all of them would only be a
/// second copy of the registry's.
#[derive(Default)]
pub(super) struct SpellingCache {
    sets: Vec<[Option<CachedSpelling>; WAYS]>,
}

impl SpellingCache {
    pub(super) const fn new() -> Self {
        Self { sets: Vec::new() }
    }

    #[inline(always)]
    pub(super) fn get(&self, query: &NativeCacheQuery<'_>) -> Option<(&'static str, SymId)> {
        let set = self.sets.get(Self::set_of(query.hash))?;
        set.iter().flatten().find_map(|cached| {
            (cached.tag == Self::tag_of(query.hash) && cached.name == query.name)
                .then_some((cached.name, cached.id))
        })
    }

    /// Remember NAME as the latest of its set, in place of the older one.
    pub(super) fn insert(&mut self, name: &'static str, id: SymId) {
        let hash = NativeCacheQuery::from(name).hash;
        if self.sets.is_empty() {
            self.sets.resize(SETS, [None; WAYS]);
        }
        let set = &mut self.sets[Self::set_of(hash)];
        if !set[0].is_some_and(|cached| cached.name == name) {
            set[1] = set[0];
        }
        set[0] = Some(CachedSpelling {
            name,
            tag: Self::tag_of(hash),
            id,
        });
    }

    pub(super) fn clear(&mut self) {
        self.sets.clear();
    }

    #[cfg(test)]
    pub(super) fn remove(&mut self, name: &str) {
        let hash = NativeCacheQuery::from(name).hash;
        if let Some(set) = self.sets.get_mut(Self::set_of(hash)) {
            for cached in set {
                if cached.is_some_and(|cached| cached.name == name) {
                    *cached = None;
                }
            }
        }
    }

    #[inline(always)]
    fn set_of(hash: u64) -> usize {
        hash as usize & (SETS - 1)
    }

    #[inline(always)]
    fn tag_of(hash: u64) -> u32 {
        (hash >> 32) as u32
    }
}

#[cfg(test)]
#[path = "tests/spelling_cache_test.rs"]
mod tests;
