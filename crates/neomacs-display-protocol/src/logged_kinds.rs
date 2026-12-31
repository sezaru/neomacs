//! Errors that a frame can have again and again are logged once.

use std::mem::{Discriminant, discriminant};
use std::sync::{Mutex, PoisonError};

/// The variants of an error enum that have been logged.
#[derive(Debug)]
pub struct LoggedKinds<T>(Mutex<Vec<Discriminant<T>>>);

impl<T> LoggedKinds<T> {
    #[must_use]
    pub const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    /// Whether no error of this variant came before.
    pub fn is_first(&self, error: &T) -> bool {
        let kind = discriminant(error);
        let mut kinds = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let first = !kinds.contains(&kind);
        if first {
            kinds.push(kind);
        }
        first
    }
}

impl<T> Default for LoggedKinds<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "logged_kinds/tests/logged_kinds_test.rs"]
mod tests;
