//! The markers after a buffer position, for edits that repeat near one place.
//!
//! Every insertion and deletion moves the markers behind it. Text is mostly
//! written at one place at a time, often the end of the buffer, so the markers
//! behind that place are few even when the buffer holds thousands.

use neovm_value::heap_types::LispMarker;
use neovm_value::tagged::gc::marker_chain_sweeps;
use neovm_value::tagged::header::MarkerObj;

use super::position::EmacsBytePos;

/// The fewest markers worth dropping when an edit moves forward.
const TRIM_FLOOR: usize = 64;

/// Exactly the chained markers whose byte position is at least `from`.
///
/// The set is known only while `sweeps` is current: a collection takes dead
/// markers off the chain without telling the buffer.
#[derive(Debug, Default)]
pub(super) struct MarkerTail {
    from: EmacsBytePos,
    markers: Vec<*mut MarkerObj>,
    /// How large the set may grow before `from` follows the edits.
    trim_at: usize,
    sweeps: Option<u64>,
}

impl MarkerTail {
    fn known(&self) -> bool {
        self.sweeps == Some(marker_chain_sweeps())
    }

    fn holds(&self, position: EmacsBytePos) -> bool {
        self.known() && position >= self.from
    }

    pub(super) fn forget(&mut self) {
        self.sweeps = None;
        self.markers.clear();
    }

    /// The markers at or after `start`, and maybe some before it, if the set
    /// is known to include them all.
    pub(super) fn covering(&self, start: EmacsBytePos) -> Option<&[*mut MarkerObj]> {
        self.holds(start).then_some(&self.markers)
    }

    /// Start a new set, to be filled with every marker at or after `start`.
    pub(super) fn restart(&mut self, start: EmacsBytePos) -> &mut Vec<*mut MarkerObj> {
        self.markers.clear();
        self.from = start;
        self.trim_at = TRIM_FLOOR;
        self.sweeps = Some(marker_chain_sweeps());
        &mut self.markers
    }

    /// Drop the markers before `start` once the set has grown.
    ///
    /// # Safety
    /// The set is known, so its markers are live.
    pub(super) unsafe fn follow(&mut self, start: EmacsBytePos) {
        debug_assert!(self.holds(start));
        if self.markers.len() < self.trim_at {
            return;
        }
        if start > self.from {
            self.markers
                // SAFETY: the caller's contract; one position is read.
                .retain(|&marker| unsafe { (*marker).data.bytepos } >= start);
            self.from = start;
        }
        self.trim_at = TRIM_FLOOR.max(self.markers.len() * 2);
    }

    pub(super) fn added(&mut self, marker: *mut MarkerObj, data: &LispMarker) {
        if self.holds(data.bytepos) {
            self.markers.push(marker);
        }
    }

    pub(super) fn removed(&mut self, marker: *mut MarkerObj, data: &LispMarker) {
        if self.holds(data.bytepos) {
            self.drop_marker(marker);
        }
    }

    /// A chained marker is about to go from `data`'s position to `to`.
    pub(super) fn moved(&mut self, marker: *mut MarkerObj, data: &LispMarker, to: EmacsBytePos) {
        match (self.holds(data.bytepos), self.holds(to)) {
            (true, false) => self.drop_marker(marker),
            (false, true) => self.markers.push(marker),
            _ => {}
        }
    }

    fn drop_marker(&mut self, marker: *mut MarkerObj) {
        let place = self.markers.iter().rposition(|&other| other == marker);
        debug_assert!(place.is_some(), "a marker after `from` is missing");
        if let Some(place) = place {
            self.markers.swap_remove(place);
        }
    }
}
