//! A shared handle that is allocated when something first asks for it.

use std::marker::PhantomData;
use std::sync::atomic::{AtomicPtr, Ordering};

/// A handle [`OnDemand`] can make.
///
/// # Safety
/// `Option<Self>` is one word, null for `None`, and a handle is never the
/// address 1.
#[doc(hidden)]
pub unsafe trait OnDemandHandle: Clone {
    fn make() -> Self;
}

/// One word: null (no handle and none wanted), [`WANTED`], or the handle.
///
/// A function that was read but never run needs neither its decode cell nor
/// its profile, and most functions of a loaded library are never run.
///
/// All-zero bytes are the null state, which a dumped stub relies on.
#[repr(transparent)]
pub struct OnDemand<T: OnDemandHandle> {
    word: AtomicPtr<()>,
    handle: PhantomData<T>,
}

const WANTED: *mut () = std::ptr::without_provenance_mut(1);

impl<T: OnDemandHandle> OnDemand<T> {
    pub(crate) const fn absent() -> Self {
        Self::from_word(std::ptr::null_mut())
    }

    pub(crate) const fn wanted() -> Self {
        Self::from_word(WANTED)
    }

    const fn from_word(word: *mut ()) -> Self {
        Self {
            word: AtomicPtr::new(word),
            handle: PhantomData,
        }
    }

    /// The storage as the handle it holds.
    ///
    /// # Safety
    /// The word is not [`WANTED`].
    unsafe fn slot(&mut self) -> &mut Option<T> {
        const { assert!(size_of::<Option<T>>() == size_of::<*mut ()>()) };
        const { assert!(align_of::<Option<T>>() == align_of::<*mut ()>()) };
        // SAFETY: `OnDemandHandle` says a null word is `None` and any other
        // but `WANTED` is a handle.
        unsafe { &mut *std::ptr::from_mut(&mut self.word).cast::<Option<T>>() }
    }

    /// Whether there is a handle or one will be made when asked for.
    #[inline(always)]
    pub(crate) fn is_set(&self) -> bool {
        !self.word.load(Ordering::Relaxed).is_null()
    }

    /// The handle if it was made already.
    #[inline]
    pub(crate) fn made(&self) -> Option<&T> {
        let word = self.word.load(Ordering::Acquire);
        if word == WANTED {
            return None;
        }
        self.get().as_ref()
    }

    /// The handle, made now if it is wanted and does not exist yet.
    #[inline(always)]
    pub(crate) fn get(&self) -> &Option<T> {
        if self.word.load(Ordering::Acquire) == WANTED {
            self.make();
        }
        // SAFETY: the word is null or a published handle. Neither changes
        // while `self` is shared: `make` only replaces `WANTED`.
        unsafe { &*std::ptr::from_ref(&self.word).cast::<Option<T>>() }
    }

    /// The address the handle is stored as, 0 without one.
    #[inline(always)]
    pub(crate) fn identity_word(&self) -> usize {
        let word = self.word.load(Ordering::Acquire);
        if word == WANTED {
            self.make();
            return self.word.load(Ordering::Acquire).addr();
        }
        word.addr()
    }

    #[cold]
    #[inline(never)]
    fn make(&self) {
        let mut made = Self::from(Some(T::make()));
        let word = *made.word.get_mut();
        if self
            .word
            .compare_exchange(WANTED, word, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            std::mem::forget(made);
        }
    }
}

impl<T: OnDemandHandle> From<Option<T>> for OnDemand<T> {
    fn from(handle: Option<T>) -> Self {
        let mut cell = Self::absent();
        // SAFETY: the word is null.
        unsafe { *cell.slot() = handle };
        cell
    }
}

/// A clone shares the handle, so it is made first: two copies that each made
/// their own later would not see each other's decode and profile.
impl<T: OnDemandHandle> Clone for OnDemand<T> {
    #[inline]
    fn clone(&self) -> Self {
        self.get().clone().into()
    }
}

impl<T: OnDemandHandle> Drop for OnDemand<T> {
    #[inline]
    fn drop(&mut self) {
        let word = *self.word.get_mut();
        if word.is_null() || word == WANTED {
            return;
        }
        // SAFETY: the word was just compared with `WANTED`.
        unsafe { *self.slot() = None };
    }
}

impl<T: OnDemandHandle + std::fmt::Debug> std::fmt::Debug for OnDemand<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.made() {
            Some(handle) => handle.fmt(f),
            None if self.is_set() => f.write_str("Wanted"),
            None => f.write_str("None"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[derive(Clone)]
    struct Handle(Arc<u64>);

    // SAFETY: one `Arc`.
    unsafe impl OnDemandHandle for Handle {
        fn make() -> Self {
            Self(Arc::new(7))
        }
    }

    #[test]
    fn nothing_is_made_before_it_is_asked_for() {
        let cell = OnDemand::<Handle>::wanted();
        assert!(cell.is_set());
        assert!(cell.made().is_none());
        assert_eq!(*cell.get().as_ref().expect("wanted").0, 7);
        assert_eq!(Arc::strong_count(&cell.made().expect("made").0), 1);
        assert_ne!(cell.identity_word(), 0);
    }

    #[test]
    fn absent_stays_absent() {
        let cell = OnDemand::<Handle>::absent();
        assert!(!cell.is_set());
        assert!(cell.get().is_none());
        assert!(cell.made().is_none());
        assert_eq!(cell.identity_word(), 0);
        assert!(cell.clone().get().is_none());
    }

    #[test]
    fn a_clone_of_an_unmade_cell_shares_the_handle() {
        let cell = OnDemand::<Handle>::wanted();
        let clone = cell.clone();
        assert_eq!(cell.identity_word(), clone.identity_word());
        let kept = Arc::clone(&cell.get().as_ref().expect("made").0);
        assert_eq!(Arc::strong_count(&kept), 3);
        drop(clone);
        drop(cell);
        assert_eq!(Arc::strong_count(&kept), 1);
    }

    #[test]
    fn threads_that_ask_at_once_get_the_same_handle() {
        for _ in 0..200 {
            let cell = OnDemand::<Handle>::wanted();
            let words = std::thread::scope(|scope| {
                [(); 4]
                    .map(|()| scope.spawn(|| cell.identity_word()))
                    .map(|thread| thread.join().expect("no panic"))
            });
            assert!(words.iter().all(|word| *word == words[0]));
            let handle = &cell.made().expect("made").0;
            assert_eq!(Arc::strong_count(handle), 1);
        }
    }
}
