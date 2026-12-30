//! The text property tables whose plist spines a capture read unobserved.
use crate::value::text_props::WatchedSpines;
use rustc_hash::FxHashSet;

/// Families up to this many are found by looking through the list.
const LINEAR_LIMIT: usize = 8;

#[derive(Debug, Default)]
pub(super) struct SpineSet {
    list: Vec<WatchedSpines>,
    /// The addresses of the families in `list`, once it is longer than
    /// [`LINEAR_LIMIT`]. A listed family keeps its address: `WatchedSpines`
    /// holds on to the allocation.
    addresses: FxHashSet<usize>,
    last: usize,
}

impl SpineSet {
    #[inline]
    pub(super) fn contains(&mut self, family_address: usize) -> bool {
        if self.last == family_address {
            return true;
        }
        let known = if self.list.len() <= LINEAR_LIMIT {
            self.list
                .iter()
                .any(|spines| spines.family_address() == family_address)
        } else {
            self.addresses.contains(&family_address)
        };
        if known {
            self.last = family_address;
        }
        known
    }

    /// Add SPINES, which the caller has found to be missing.
    pub(super) fn insert(&mut self, spines: WatchedSpines) {
        self.last = spines.family_address();
        self.list.push(spines);
        if self.list.len() > LINEAR_LIMIT {
            if self.addresses.is_empty() {
                self.addresses
                    .extend(self.list.iter().map(WatchedSpines::family_address));
            } else {
                self.addresses.insert(self.last);
            }
        }
    }

    pub(super) fn extend(&mut self, other: &Self) {
        for spines in &other.list {
            if !self.contains(spines.family_address()) {
                self.insert(spines.clone());
            }
        }
    }

    pub(super) fn unchanged(&self) -> bool {
        self.list.iter().all(WatchedSpines::unchanged)
    }

    pub(super) fn rebase(&mut self) {
        self.list.iter_mut().for_each(WatchedSpines::rebase);
    }

    pub(super) fn clear(&mut self) {
        self.list.clear();
        self.addresses.clear();
        self.last = 0;
    }
}
