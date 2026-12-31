//! Prepare immutable presentations without occupying the native event loop.
//!
//! The active scene stays available while a worker materializes the next one.
//! The result owns glyphs, damage, and continuity metadata from one revision.

use super::frame_compositor::{ReflowImprintsByWindow, ScrollAnchorsByWindow};
use crossbeam_channel::{Receiver, Sender, after, bounded, never, select};
use neomacs_display_protocol::frame_time::observe_platform_now;
use neomacs_display_protocol::{FrameGlyphBuffer, FrameMediaInventory, SealedFramePresentation};
use std::sync::Arc;
use std::time::Duration;

/// A frame drawn again for a message alone waits this long after the last one.
/// A command that sends messages all the time would otherwise keep this thread
/// and the renderer busy with frames that nobody can see.
const REPETITION_INTERVAL: Duration = Duration::from_millis(8);

pub(super) struct PreparedFrame {
    pub state: Arc<SealedFramePresentation>,
    pub frame: FrameGlyphBuffer,
    pub media: FrameMediaInventory,
    pub damage: neomacs_renderer_wgpu::FrameRowDamage,
    pub scroll: ScrollAnchorsByWindow,
    pub reflow: ReflowImprintsByWindow,
    pub received: neomacs_display_protocol::frame_time::EventTime,
}

impl PreparedFrame {
    /// Damage is relative to the producer's preceding presentation. If that
    /// presentation was skipped, conservatively rebuild every row instead of
    /// treating a delta against an unseen scene as a delta against the active one.
    pub(super) fn invalidate_row_reuse(&mut self) {
        for window in self.damage.windows.values_mut() {
            for row in &mut window.rows {
                row.damage = neomacs_display_protocol::glyph_matrix::RowDamage::New;
            }
        }
    }

    pub(super) fn from_queued(queued: crate::thread_comm::QueuedPresentation) -> Self {
        let mut prepared = Self::new(queued.state);
        if queued.skipped_predecessor {
            prepared.invalidate_row_reuse();
        }
        prepared
    }

    pub(super) fn new(state: impl Into<Arc<SealedFramePresentation>>) -> Self {
        let state = state.into();
        let received = observe_platform_now();
        let scroll = super::frame_compositor::continuity::scroll::anchors_by_window(&state);
        let reflow = super::frame_compositor::continuity::reflow::imprints_by_window(&state);
        let damage = neomacs_renderer_wgpu::FrameRowDamage::from_display_state(&state);
        let (frame, media) = state.materialize_with_media();
        Self {
            state,
            frame,
            media,
            damage,
            scroll,
            reflow,
            received,
        }
    }
}

pub(super) struct FramePreparation {
    ready: Receiver<PreparedFrame>,
    stop: Sender<()>,
}

impl FramePreparation {
    /// Two materialized results may wait for the native loop. Upstream, the
    /// mailbox retains only the latest pending revision of each logical frame.
    pub(super) fn spawn(
        incoming: crate::thread_comm::FrameReceiver,
        wake: impl Fn() + Send + 'static,
    ) -> std::io::Result<Self> {
        let (completed, ready) = bounded(2);
        let (stop, stopped) = bounded(1);
        std::thread::Builder::new()
            .name("neomacs-frame-prepare".into())
            .spawn(move || {
                let mut next_repetition = observe_platform_now();
                let mut lost = std::collections::HashSet::new();
                loop {
                    if stopped.try_recv().is_ok() {
                        break;
                    }
                    let early = next_repetition.saturating_since(observe_platform_now());
                    let state = match incoming.try_recv_with(early.is_zero()) {
                        Ok(state) => state,
                        Err(crossbeam_channel::TryRecvError::Disconnected) => break,
                        Err(crossbeam_channel::TryRecvError::Empty) => {
                            let due = if early.is_zero() {
                                never()
                            } else {
                                after(early)
                            };
                            select! {
                                recv(stopped) -> _ => break,
                                recv(incoming.available()) -> _ => {},
                                recv(due) -> _ => {},
                            }
                            continue;
                        }
                    };
                    if state.is_repetition() {
                        next_repetition = observe_platform_now().plus(REPETITION_INTERVAL);
                    }
                    let frame = state.state.frame_placement.frame();
                    // Without this thread nothing would be drawn any more, so
                    // a frame that cannot be prepared is left out. The panic
                    // hook has reported it.
                    let Ok(mut prepared) =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            PreparedFrame::from_queued(state)
                        }))
                    else {
                        lost.insert(frame);
                        continue;
                    };
                    if lost.remove(&frame) {
                        prepared.invalidate_row_reuse();
                    }
                    select! {
                        recv(stopped) -> _ => break,
                        send(completed, prepared) -> sent => if sent.is_err() { break; },
                    }
                    wake();
                }
            })?;
        Ok(Self { ready, stop })
    }

    pub(super) fn ready(&self) -> impl Iterator<Item = PreparedFrame> + '_ {
        // A producer replenishing the queue must not keep one native-loop
        // poll running indefinitely. Each subsequent send wakes the loop.
        self.ready.try_iter().take(2)
    }
}

impl Drop for FramePreparation {
    fn drop(&mut self) {
        // Never join from the native event loop. The worker owns only immutable
        // data and exits after its current finite materialization, even if its
        // result queue is full or the evaluator still owns the input sender.
        let _ = self.stop.try_send(());
    }
}
