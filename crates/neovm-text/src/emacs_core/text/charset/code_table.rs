//! Sparse map from one kind of code point to another, for charset map files.
//!
//! A directory of 64-entry leaves: the codes of a charset and the characters
//! it covers come in runs, so this takes a third of a hash table's memory and
//! a lookup is two loads.

const LEAF_BITS: u32 = 6;
const LEAF: usize = 1 << LEAF_BITS;
const ABSENT: u32 = u32::MAX;
/// Larger keys (four-byte codes) are too far apart for the directory.
const MAX_LEAF_KEY: u32 = 0x3F_FFFF;

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "test-support", visibility::make(pub))]
pub(crate) struct CodeTable {
    /// Leaf number plus one for each `key >> LEAF_BITS`, 0 for no leaf.
    directory: Vec<u16>,
    leaves: Vec<u32>,
    far: rustc_hash::FxHashMap<u32, u32>,
}

impl CodeTable {
    #[inline]
    pub(crate) fn get(&self, key: i64) -> Option<i64> {
        let key = u32::try_from(key).ok()?;
        if let Some(&leaf) = self.directory.get((key >> LEAF_BITS) as usize)
            && leaf != 0
        {
            let value = self.leaves[(usize::from(leaf) - 1) * LEAF + key as usize % LEAF];
            if value != ABSENT {
                return Some(i64::from(value));
            }
        }
        if self.far.is_empty() {
            return None;
        }
        self.far.get(&key).copied().map(i64::from)
    }

    /// Map KEY to VALUE, over an earlier entry.
    pub(crate) fn insert(&mut self, key: i64, value: i64) {
        let (Ok(key), Ok(value)) = (u32::try_from(key), u32::try_from(value)) else {
            return;
        };
        match self.leaf_slot(key) {
            Some(slot) if value != ABSENT => {
                *slot = value;
                self.far.remove(&key);
            }
            slot => {
                if let Some(slot) = slot {
                    *slot = ABSENT;
                }
                self.far.insert(key, value);
            }
        }
    }

    fn leaf_slot(&mut self, key: u32) -> Option<&mut u32> {
        if key > MAX_LEAF_KEY {
            return None;
        }
        let index = (key >> LEAF_BITS) as usize;
        if self.directory.len() <= index {
            self.directory.resize(index + 1, 0);
        }
        if self.directory[index] == 0 {
            let number = u16::try_from(self.leaves.len() / LEAF + 1).ok()?;
            self.leaves.resize(self.leaves.len() + LEAF, ABSENT);
            self.directory[index] = number;
        }
        Some(
            &mut self.leaves[(usize::from(self.directory[index]) - 1) * LEAF + key as usize % LEAF],
        )
    }

    /// Every `(key, value)`, in no particular order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.directory
            .iter()
            .enumerate()
            .filter(|&(_, &leaf)| leaf != 0)
            .flat_map(|(index, &leaf)| {
                let start = (usize::from(leaf) - 1) * LEAF;
                (index * LEAF..)
                    .map(|key| key as u32)
                    .zip(self.leaves[start..start + LEAF].iter().copied())
            })
            .filter(|&(_, value)| value != ABSENT)
            .chain(self.far.iter().map(|(&key, &value)| (key, value)))
    }

    pub(crate) fn shrink_to_fit(&mut self) {
        self.directory.shrink_to_fit();
        self.leaves.shrink_to_fit();
        self.far.shrink_to_fit();
    }

    #[cfg(test)]
    fn heap_bytes(&self) -> usize {
        self.directory.capacity() * 2 + self.leaves.capacity() * 4 + self.far.capacity() * 8 / 7 * 9
    }
}

#[cfg(test)]
#[path = "code_table/tests/code_table_test.rs"]
mod tests;
