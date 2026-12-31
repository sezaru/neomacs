//! Latest pending presentation per logical frame. Taking and replacing a
//! presentation use the same lock, so the producer can retire a replaced
//! revision knowing that no consumer has acquired it.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use crossbeam_channel::{Receiver, SendError, Sender, TryRecvError, TrySendError, bounded};
use neomacs_display_protocol::SealedFramePresentation;
use neomacs_display_protocol::mini_window_update::MiniWindowUpdate;

pub struct QueuedPresentation {
    pub(crate) state: Arc<SealedFramePresentation>,
    pub(crate) skipped_predecessor: bool,
    /// The consumer already has this revision, without the newest mini-window
    /// rows.
    acquired: bool,
}

impl QueuedPresentation {
    pub(crate) fn is_repetition(&self) -> bool {
        self.acquired
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MiniWindowSubmission {
    /// The frame has no such window to update.
    NoSuchWindow,
    /// The frame was waiting already, and whoever takes it knows of it.
    Joined,
    Queued,
}

/// Proof that a revision was replaced while still in the mailbox. It was
/// never acquired by the renderer and may be retired by the evaluator.
#[must_use = "retire the superseded evaluator presentation with discard"]
#[derive(Debug)]
pub struct SupersededPresentation(Arc<SealedFramePresentation>);

impl std::ops::Deref for SupersededPresentation {
    type Target = SealedFramePresentation;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::Deref for QueuedPresentation {
    type Target = SealedFramePresentation;
    fn deref(&self) -> &Self::Target {
        &self.state
    }
}

type Pending = Arc<Mutex<VecDeque<QueuedPresentation>>>;

#[derive(Clone)]
pub struct FrameSender {
    pending: Pending,
    wake: Arc<Sender<()>>,
}

#[derive(Clone)]
pub struct FrameReceiver {
    pending: Pending,
    wake: std::sync::Weak<Sender<()>>,
    available: Receiver<()>,
}

pub(super) fn channel() -> (FrameSender, FrameReceiver) {
    let pending = Pending::default();
    let (wake, available) = bounded(1);
    let wake = Arc::new(wake);
    (
        FrameSender {
            pending: pending.clone(),
            wake: wake.clone(),
        },
        FrameReceiver {
            pending,
            wake: Arc::downgrade(&wake),
            available,
        },
    )
}

impl FrameSender {
    /// Submit without waiting for rendering. The returned revision was never
    /// acquired by the consumer; the evaluator MUST retire its presentation
    /// and interaction records. Independent logical frames retain their own
    /// slots, ordered by their latest submission.
    ///
    /// Storage is bounded by pending logical frames, not scroll-event count.
    /// This is not a global byte limit or a limit on the number of windows.
    pub fn submit(
        &self,
        state: impl Into<Arc<SealedFramePresentation>>,
    ) -> Result<Option<SupersededPresentation>, SendError<Arc<SealedFramePresentation>>> {
        let state = state.into();
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        // Wake under the lock: the receiver cannot observe an empty slot
        // between notification and publication. A full notification channel
        // already carries a wake; it does not mean the presentation is lost.
        match self.wake.try_send(()) {
            Err(TrySendError::Disconnected(_)) => return Err(SendError(state)),
            Ok(()) | Err(TrySendError::Full(_)) => {}
        }
        let frame = state.frame_placement.frame();
        let old = pending
            .iter()
            .position(|queued| queued.frame_placement.frame() == frame)
            .and_then(|index| pending.remove(index));
        let superseded = old.filter(|queued| !queued.acquired);
        pending.push_back(QueuedPresentation {
            state,
            skipped_predecessor: superseded.is_some(),
            acquired: false,
        });
        Ok(superseded.map(|queued| SupersededPresentation(queued.state)))
    }

    /// Submit LATEST again with UPDATE in its mini-window. LATEST must be the
    /// last presentation submitted for its frame. The revision stays the
    /// same, because everything that is looked up by it does.
    ///
    /// A burst of updates therefore stays one frame until somebody takes it.
    pub fn submit_mini_window(
        &self,
        latest: &mut Arc<SealedFramePresentation>,
        update: &MiniWindowUpdate,
    ) -> Result<MiniWindowSubmission, SendError<()>> {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        let queued = pending
            .iter()
            .position(|queued| Arc::ptr_eq(&queued.state, latest))
            .and_then(|index| pending.remove(index));
        if queued.is_none()
            && let Err(TrySendError::Disconnected(_)) = self.wake.try_send(())
        {
            return Err(SendError(()));
        }
        // Dropping the queued handle leaves LATEST alone with its state, so a
        // burst of updates changes one state in place.
        let submission = match queued {
            Some(_) => MiniWindowSubmission::Joined,
            None => MiniWindowSubmission::Queued,
        };
        let (acquired, skipped_predecessor) = queued.map_or((true, false), |queued| {
            (queued.acquired, queued.skipped_predecessor)
        });
        let updated = Arc::make_mut(latest).update_mini_window(update, acquired);
        if updated || submission == MiniWindowSubmission::Joined {
            pending.push_back(QueuedPresentation {
                state: Arc::clone(latest),
                skipped_predecessor,
                acquired,
            });
        }
        Ok(if updated {
            submission
        } else {
            MiniWindowSubmission::NoSuchWindow
        })
    }
}

impl FrameReceiver {
    pub fn try_recv(&self) -> Result<QueuedPresentation, TryRecvError> {
        self.try_recv_with(true)
    }

    /// Like `try_recv`, but unless REPETITIONS leave a frame in the mailbox
    /// that only has newer mini-window rows than the one taken before. There
    /// it goes on collecting the messages of a busy command.
    pub(crate) fn try_recv_with(
        &self,
        repetitions: bool,
    ) -> Result<QueuedPresentation, TryRecvError> {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        let connected = self.wake.strong_count() > 0;
        let next = if repetitions || !connected {
            (!pending.is_empty()).then_some(0)
        } else {
            pending.iter().position(|queued| !queued.acquired)
        };
        if let Some(state) = next.and_then(|index| pending.remove(index)) {
            // More than one receiving handle may wait on the same mailbox.
            // Keep a notification available while any work remains. The weak
            // sender does not keep a disconnected producer artificially alive.
            if !pending.is_empty()
                && let Some(wake) = self.wake.upgrade()
            {
                let _ = wake.try_send(());
            }
            return Ok(state);
        }
        if connected {
            Err(TryRecvError::Empty)
        } else {
            Err(TryRecvError::Disconnected)
        }
    }

    pub fn recv(&self) -> Result<QueuedPresentation, crossbeam_channel::RecvError> {
        loop {
            match self.try_recv() {
                Ok(state) => return Ok(state),
                Err(TryRecvError::Disconnected) => return Err(crossbeam_channel::RecvError),
                Err(TryRecvError::Empty) => {}
            }
            // Recheck the queue even on disconnect: a producer can submit its
            // last frame and disconnect after the preceding empty check.
            let _ = self.available.recv();
        }
    }

    pub fn try_iter(&self) -> impl Iterator<Item = QueuedPresentation> + '_ {
        std::iter::from_fn(|| self.try_recv().ok())
    }

    /// One finite batch for the synchronous fallback. Submissions arriving
    /// while it materializes this batch wait for the next native-loop wake.
    pub(crate) fn drain_pending(&self) -> VecDeque<QueuedPresentation> {
        std::mem::take(&mut *self.pending.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub(crate) fn available(&self) -> &Receiver<()> {
        &self.available
    }
}
