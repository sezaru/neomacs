//! Finds a symbol name's id by its spelling.

use std::hash::{BuildHasher, Hash, Hasher};

use hashbrown::{HashTable, TryReserveError};
use rustc_hash::FxBuildHasher;

use super::{NameAtomStorage, NameId, SymbolNameCharacterCount};

/// The ids of all names, by the hash of their bytes and character count.
///
/// GNU `oblookup` compares character count and bytes and ignores whether the
/// string is multibyte (lread.c). The table holds ids only: a spelling is read
/// through its id, so a name costs four bytes here and not a key as well.
#[derive(Default)]
pub(super) struct NameIndex {
    ids: HashTable<NameId>,
}

/// A spelling that was looked up, with its hash.
pub(super) struct NameProbe<'a> {
    bytes: &'a [u8],
    chars: SymbolNameCharacterCount,
    hash: u64,
}

impl<'a> NameProbe<'a> {
    pub(super) fn new(bytes: &'a [u8], chars: SymbolNameCharacterCount) -> Self {
        let mut hasher = FxBuildHasher.build_hasher();
        bytes.hash(&mut hasher);
        chars.hash(&mut hasher);
        Self {
            bytes,
            chars,
            hash: hasher.finish(),
        }
    }
}

impl NameIndex {
    #[inline]
    pub(super) fn find(&self, names: &NameAtomStorage, probe: &NameProbe<'_>) -> Option<NameId> {
        self.ids
            .find(probe.hash, |id| {
                let name = names.get(*id);
                name.schars() == probe.chars.0 && name.as_bytes() == probe.bytes
            })
            .copied()
    }

    /// Add ID, whose spelling is PROBE's and is not in the index yet.
    pub(super) fn insert_new(
        &mut self,
        names: &NameAtomStorage,
        probe: &NameProbe<'_>,
        id: NameId,
    ) {
        self.ids
            .insert_unique(probe.hash, id, |id| Self::hash_of(names, *id));
    }

    pub(super) fn reserve(&mut self, names: &NameAtomStorage, additional: usize) {
        self.ids.reserve(additional, |id| Self::hash_of(names, *id));
    }

    pub(super) fn try_reserve(
        &mut self,
        names: &NameAtomStorage,
        additional: usize,
    ) -> Result<(), TryReserveError> {
        self.ids
            .try_reserve(additional, |id| Self::hash_of(names, *id))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn len(&self) -> usize {
        self.ids.len()
    }

    pub(super) fn retained_bytes(&self) -> usize {
        self.ids.capacity().saturating_mul(size_of::<NameId>())
    }

    fn hash_of(names: &NameAtomStorage, id: NameId) -> u64 {
        let name = names.get(id);
        NameProbe::new(name.as_bytes(), SymbolNameCharacterCount::from(name)).hash
    }
}
