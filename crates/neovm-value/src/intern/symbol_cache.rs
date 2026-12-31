//! What this thread has looked up about symbols, for the latest of them.

use super::{LispString, SymId};

const ENTRIES: usize = 4096;

const _: () = assert!(ENTRIES.is_power_of_two());

/// No symbol and no name has this number.
const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
pub(super) struct SymbolCacheEntry {
    symbol: u32,
    /// `NONE` until it is looked up.
    name_id: u32,
    pub(super) name: Option<&'static LispString>,
    /// `Some(true)` only after `as_utf8_str` accepted `name`. The hit path
    /// then rebuilds `&str` without scanning. `Some(false)` is a raw-byte
    /// name: `thread_local_resolve` misses and `resolve_sym` returns the
    /// lossy spelling instead of these bytes.
    pub(super) utf8: Option<bool>,
    pub(super) keyword: Option<bool>,
}

const _: () = assert!(size_of::<SymbolCacheEntry>() <= 3 * size_of::<u64>());

impl SymbolCacheEntry {
    const fn of(symbol: u32) -> Self {
        Self {
            symbol,
            name_id: NONE,
            name: None,
            utf8: None,
            keyword: None,
        }
    }

    pub(super) fn name_id(&self) -> Option<u32> {
        (self.name_id != NONE).then_some(self.name_id)
    }

    pub(super) fn set_name_id(&mut self, name_id: u32) {
        debug_assert_ne!(name_id, NONE);
        self.name_id = name_id;
    }
}

/// A cache of fixed size, one place per symbol number modulo its length. With
/// a place for every symbol, each thread had a second table of all of them for
/// the few that are asked about again.
pub(super) struct SymbolCache {
    entries: Vec<SymbolCacheEntry>,
}

impl SymbolCache {
    pub(super) const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    #[inline(always)]
    pub(super) fn get(&self, id: SymId) -> Option<&SymbolCacheEntry> {
        self.entries
            .get(Self::place_of(id))
            .filter(|entry| entry.symbol == id.0)
    }

    /// The entry of ID, which takes the place of another symbol's.
    #[inline]
    pub(super) fn entry(&mut self, id: SymId) -> &mut SymbolCacheEntry {
        self.prepare();
        let entry = &mut self.entries[Self::place_of(id)];
        if entry.symbol != id.0 {
            *entry = SymbolCacheEntry::of(id.0);
        }
        entry
    }

    pub(super) fn prepare(&mut self) {
        if self.entries.is_empty() {
            self.entries.resize(ENTRIES, SymbolCacheEntry::of(NONE));
        }
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }

    #[inline(always)]
    fn place_of(id: SymId) -> usize {
        id.0 as usize & (ENTRIES - 1)
    }
}

#[cfg(test)]
#[path = "tests/symbol_cache_test.rs"]
mod tests;
