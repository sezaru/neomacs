//! Line motion among rows that overlay strings put newlines in.
//!
//! Such rows share their buffer positions, so the row of a position and the
//! number of rows between two positions depend on how the display iterator
//! gets there. This follows `Fvertical_motion` (src/indent.c) and
//! `move_it_by_lines` (src/xdisp.c) step by step.

use super::SnapshotTextRows;
use crate::window::{EobOverlayMotionCoverage, WindowDisplaySnapshot};
use neovm_edit::buffer::{AccessibleCharRange, LispCharPos1};

pub(super) enum OverlayRowMotion {
    /// No overlay string breaks a line on the way.
    Uninvolved,
    NeedsMoreRows,
    Stop(OverlayRowStop),
}

#[derive(Clone, Copy)]
pub(super) struct OverlayRowStop {
    pub(super) row: usize,
    pub(super) pos: LispCharPos1,
    pub(super) moved: i64,
    /// The motion ran out of rows; `pos` is the accessible end.
    pub(super) at_end: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowStart {
    /// Behind buffer text. Strings at the position are still to come.
    BufferText,
    /// Behind the last character of a string.
    StringEnd,
    /// In the middle of a string.
    StringMiddle,
}

/// The iterator at the start of a row, or at the position where it left the
/// string that the row starts in.
#[derive(Clone, Copy)]
enum Step {
    To { row: usize, pos: LispCharPos1 },
    End { row: usize },
}

pub(super) struct OverlayRows<'rows, 'a> {
    rows: &'rows SnapshotTextRows<'a>,
    start: LispCharPos1,
    end: LispCharPos1,
    /// The first row that reaches the accessible end.
    first_end_row: Option<usize>,
    /// The last row there is, which strings at the accessible end can put
    /// below the rows with a buffer position.
    last_row: Option<usize>,
}

impl<'rows, 'a> OverlayRows<'rows, 'a> {
    pub(super) fn new(
        snapshot: &WindowDisplaySnapshot,
        rows: &'rows SnapshotTextRows<'a>,
        accessible: AccessibleCharRange,
    ) -> Option<Self> {
        if !rows.iter().any(|row| row.end_source.is_overlay_string()) {
            return None;
        }
        let end = accessible.end_lisp();
        let first_end_row = rows.iter().position(|row| row.reaches_accessible_end(end));
        let last_row = first_end_row.and_then(|first| {
            let following = match snapshot.eob_overlay_motion {
                EobOverlayMotionCoverage::Complete(extent) if extent.anchor() == end => {
                    Some(extent.following_rows())
                }
                EobOverlayMotionCoverage::Incomplete { anchor } if anchor == end => None,
                _ => (!rows.at(first).end_source.is_overlay_string()).then_some(0),
            };
            Some((first + following?).max(rows.len() - 1))
        });
        Some(Self {
            rows,
            start: accessible.start_lisp(),
            end,
            first_end_row,
            last_row,
        })
    }

    pub(super) fn motion(&self, origin: LispCharPos1, lines: i64) -> OverlayRowMotion {
        if lines <= 0 {
            self.backward(origin, lines.unsigned_abs() as usize)
        } else {
            self.forward(origin, lines.unsigned_abs() as usize)
        }
    }

    /// Whether a goal column can end below the row it is looked for in. Not
    /// from the accessible end, where the strings are already passed.
    pub(super) fn leaves_strings(&self, origin: LispCharPos1, lines: i64) -> bool {
        lines > 0 || lines == 0 && self.row_inside_line_at_end(origin).is_none()
    }

    /// The first row that reaches the accessible end, when ORIGIN is there and
    /// the row has text in front of it.
    fn row_inside_line_at_end(&self, origin: LispCharPos1) -> Option<usize> {
        self.first_end_row
            .filter(|row| origin == self.end && self.start_pos(*row) < origin)
    }

    /// Where GNU goes on when a goal column ends in a string with a newline
    /// ahead: the row behind the string.
    pub(super) fn leave_string(
        &self,
        from: OverlayRowStop,
        landing: LispCharPos1,
    ) -> Option<OverlayRowMotion> {
        let row = self.rows.get(from.row)?;
        if from.at_end || !row.end_source.is_overlay_string() || row.end_buffer_pos != Some(landing)
        {
            return None;
        }
        Some(match self.down(from.row, 1) {
            None => OverlayRowMotion::NeedsMoreRows,
            Some(step) => self.stop(from.row, from.moved, step),
        })
    }

    fn stop(&self, from: usize, moved: i64, step: Step) -> OverlayRowMotion {
        let (row, pos, at_end) = match step {
            Step::To { row, pos } => (row, pos, false),
            Step::End { row } => (row, self.end, true),
        };
        OverlayRowMotion::Stop(OverlayRowStop {
            row,
            pos,
            moved: moved + (row as i64 - from as i64),
            at_end,
        })
    }

    fn start_pos(&self, index: usize) -> LispCharPos1 {
        self.rows
            .get(index)
            .and_then(|row| row.start_buffer_pos)
            .unwrap_or(self.end)
    }

    fn row_start(&self, index: usize) -> RowStart {
        let Some(previous) = index.checked_sub(1).and_then(|above| self.rows.get(above)) else {
            return RowStart::BufferText;
        };
        if !previous.end_source.is_overlay_string() {
            RowStart::BufferText
        } else if previous.end_source.is_overlay_string_end() {
            RowStart::StringEnd
        } else {
            RowStart::StringMiddle
        }
    }

    fn has_string_break(&self, rows: std::ops::Range<usize>) -> bool {
        rows.filter_map(|index| self.rows.get(index))
            .any(|row| row.end_source.is_overlay_string())
    }

    fn has_replacement(&self, rows: std::ops::Range<usize>) -> bool {
        rows.filter_map(|index| self.rows.get(index)).any(|row| {
            row.end_source.is_display_string() || row.end_source.continues_overlay_replacement()
        })
    }

    /// Whether the buffer character at POS is drawn on this row, behind the
    /// strings in front of it.
    fn shows(&self, index: usize, pos: LispCharPos1) -> bool {
        self.rows.get(index).is_some_and(|row| {
            row.start_buffer_pos.is_some_and(|start| start <= pos)
                && row.effective_end_buffer_pos().is_some_and(|end| {
                    pos < end || pos == end && !row.end_source.is_overlay_string()
                })
        })
    }

    /// `move_it_to (MOVE_TO_POS)` from the start of row FROM. It stops in
    /// front of the strings at POS only when POS starts a row.
    fn row_of(&self, from: usize, pos: LispCharPos1) -> Option<usize> {
        for index in from..self.rows.len() {
            if index > from
                && self.row_start(index) == RowStart::BufferText
                && self.start_pos(index) >= pos
            {
                return Some(index);
            }
            if self.shows(index, pos) {
                return Some(index);
            }
        }
        self.last_row.filter(|_| pos == self.end)
    }

    /// `move_it_by_lines` with a positive count from the start of row FROM.
    fn down(&self, from: usize, lines: usize) -> Option<Step> {
        let row = from.checked_add(lines)?;
        if let Some(last) = self.last_row
            && row > last
        {
            return Some(Step::End { row: last });
        }
        if row >= self.rows.len() && self.last_row.is_none() {
            return None;
        }
        let pos = self.start_pos(row);
        let row = match self.row_start(row) {
            RowStart::StringMiddle => self.row_of(row, pos)?,
            RowStart::BufferText | RowStart::StringEnd => row,
        };
        Some(Step::To { row, pos })
    }

    fn forward(&self, origin: LispCharPos1, lines: usize) -> OverlayRowMotion {
        let first = if self.start_pos(0) == origin {
            Some(0)
        } else {
            self.row_of(0, origin)
                .or(self.first_end_row.filter(|_| origin == self.end))
        };
        let Some(first) = first else {
            return OverlayRowMotion::NeedsMoreRows;
        };
        if self.start_pos(first) > origin {
            return OverlayRowMotion::Uninvolved;
        }
        // GNU starts from the last row that ORIGIN takes up and counts from
        // there.
        let mut base = first;
        let mut step = Some(Step::To {
            row: first,
            pos: origin,
        });
        if origin == self.end {
            step = Some(Step::End { row: first });
        }
        while let Some(Step::To { row, pos }) = step
            && pos == origin
        {
            base = row;
            step = self.down(row, 1);
        }
        if let Some(Step::To { row, .. }) = step
            && lines > 1
        {
            step = self.down(row, lines - 1);
        }
        let reached = match step {
            Some(Step::To { row, .. } | Step::End { row }) => row,
            None => self.rows.len(),
        };
        if !self.has_string_break(first..reached + 1) || self.has_replacement(first..reached + 1) {
            return OverlayRowMotion::Uninvolved;
        }
        match step {
            None => OverlayRowMotion::NeedsMoreRows,
            Some(step) => self.stop(base, 0, step),
        }
    }

    fn starts_line(&self, index: usize) -> bool {
        match index.checked_sub(1).map(|above| self.rows.at(above)) {
            None => self.start_pos(0) == self.start,
            Some(previous) => {
                previous.end_source == crate::window::DisplayRowEndSource::BufferNewline
                    || previous.truncated_end_buffer_pos.is_some()
            }
        }
    }

    fn backward(&self, origin: LispCharPos1, lines: usize) -> OverlayRowMotion {
        // Coming from inside a line, the strings at the accessible end are
        // passed once and not seen again.
        let end_row = self.row_inside_line_at_end(origin);
        let from = match end_row {
            Some(row) => Some(row),
            None if self.start_pos(0) == origin && origin > self.start => {
                if lines > 0 {
                    return OverlayRowMotion::NeedsMoreRows;
                }
                Some(0)
            }
            None => self.row_of(0, origin),
        };
        let Some(from) = from else {
            return OverlayRowMotion::NeedsMoreRows;
        };
        let from_pos = self.start_pos(from);
        let counted = from.saturating_sub(lines.max(1));
        let looked_at =
            from + usize::from(lines == 0 || origin == self.start || !self.shows(from, origin));
        if from_pos > origin || !self.has_string_break(counted..looked_at) {
            return OverlayRowMotion::Uninvolved;
        }
        let stop = |row: usize, pos: LispCharPos1, moved: usize| {
            if self.has_replacement(row.min(counted)..from + 1) {
                return OverlayRowMotion::Uninvolved;
            }
            OverlayRowMotion::Stop(OverlayRowStop {
                row,
                pos,
                moved: -(moved as i64),
                at_end: false,
            })
        };
        if lines == 0 {
            return stop(from, from_pos, 0);
        }
        if origin == self.start {
            return stop(0, origin, 0);
        }
        // Go back by lines of the buffer first, then down again by the rows
        // that were too many.
        let mut line = (0..=from).rev().find(|row| self.starts_line(*row));
        let mut left = lines - usize::from(line.is_some_and(|row| self.start_pos(row) < from_pos));
        while left > 0
            && let Some(row) = line
            && self.start_pos(row) > self.start
        {
            line = (0..row).rev().find(|above| self.starts_line(*above));
            left -= 1;
        }
        // The iterator that has just left a string does not look for strings
        // where it is put next.
        let skips_strings = self.row_start(from) == RowStart::StringEnd
            || end_row.is_some_and(|row| {
                self.rows.at(row).end_source.is_overlay_string() && self.starts_line(row)
            });
        if skips_strings && let Some(row) = line {
            line = (row..=from).find(|index| self.shows(*index, self.start_pos(row)));
        }
        // Coming from above, GNU stops in front of the strings that the row
        // starts behind.
        let reached = self
            .row_of(line.unwrap_or(0), from_pos)
            .map_or(from, |row| row.min(from));
        let above = line.map(|row| reached.saturating_sub(row));
        if above.is_none()
            && (reached < lines || skips_strings && self.rows.at(0).end_source.is_overlay_string())
        {
            return OverlayRowMotion::NeedsMoreRows;
        }
        if above.is_none_or(|above| above > lines) {
            let row = reached - lines;
            let pos = self.start_pos(row);
            if pos != origin {
                return stop(row, pos, lines);
            }
        }
        let (Some(row), Some(above)) = (line, above) else {
            return OverlayRowMotion::NeedsMoreRows;
        };
        stop(row, self.start_pos(row), above)
    }
}
