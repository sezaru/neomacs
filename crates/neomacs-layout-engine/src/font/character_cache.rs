//! Answers kept per realized face and character.

use rustc_hash::FxHashMap as HashMap;

/// A map keyed by a face and a character.
///
/// A face key owns the names of its family, foundry and fontset, which is
/// more than most answers take, so each face is stored once and not with
/// every character shown in it.
pub(crate) struct FaceCharacterCache<K, V> {
    faces: HashMap<K, HashMap<char, V>>,
}

impl<K, V> Default for FaceCharacterCache<K, V> {
    fn default() -> Self {
        Self {
            faces: HashMap::default(),
        }
    }
}

impl<K: Eq + std::hash::Hash, V> FaceCharacterCache<K, V> {
    pub(crate) fn get(&self, (face, ch): &(K, char)) -> Option<&V> {
        self.faces.get(face)?.get(ch)
    }

    pub(crate) fn get_mut(&mut self, (face, ch): &(K, char)) -> Option<&mut V> {
        self.faces.get_mut(face)?.get_mut(ch)
    }

    pub(crate) fn insert(&mut self, (face, ch): (K, char), value: V) {
        self.faces.entry(face).or_default().insert(ch, value);
    }

    pub(crate) fn clear(&mut self) {
        self.faces.clear();
    }

    pub(crate) fn retain_faces(&mut self, keep: impl Fn(&K) -> bool) {
        self.faces.retain(|face, _| keep(face));
    }

    #[cfg(test)]
    pub(crate) fn contains_key(&self, key: &(K, char)) -> bool {
        self.get(key).is_some()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.count_in_faces(|_| true)
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[cfg(test)]
    pub(crate) fn count_in_faces(&self, matches: impl Fn(&K) -> bool) -> usize {
        self.faces
            .iter()
            .filter(|(face, _)| matches(face))
            .map(|(_, characters)| characters.len())
            .sum()
    }
}

#[cfg(test)]
#[path = "character_cache/tests/character_cache_test.rs"]
mod tests;
