//! How far back a scan for a screen row's start may begin.

use crate::buffer::{Buffer, CharPos0, EmacsBytePos};
use std::num::NonZeroUsize;

/// How far back a source line start may lie when the buffer has long lines.
///
/// GNU backs up through `get_small_narrowing_begv` (src/xdisp.c:3784-3791),
/// which bounds the search to a few screen rows before the position.  Walking
/// a long wrapped line from its true start visits, and in layout also fontifies,
/// all of it.
#[derive(Clone, Copy, Debug)]
pub struct LineStartReach(Option<NonZeroUsize>);

impl LineStartReach {
    pub const WHOLE_LINE: Self = Self(None);

    /// GNU `get_narrowed_width` (src/xdisp.c:3717-3730): a whole number of
    /// COLUMNS-wide rows, so that rows of plain text begin where a scan from
    /// the line start would begin them.
    pub fn rows(columns: usize, graphical: bool) -> Self {
        let rows = if graphical { 3 } else { 2 };
        Self(NonZeroUsize::new(columns.max(1).saturating_mul(rows)))
    }

    pub fn is_whole_line(self) -> bool {
        self.0.is_none()
    }

    /// The start for a scan that must cover the BACK characters before POS and
    /// the row they belong to, when POS is on the line starting at LINE_START.
    pub fn bound(
        self,
        buffer: &Buffer,
        line_start: EmacsBytePos,
        pos: EmacsBytePos,
        back: usize,
    ) -> EmacsBytePos {
        let Some(reach) = self.0 else {
            return line_start;
        };
        let first = buffer.emacs_byte_pos_to_char_pos_clamped(line_start).get();
        let chars = buffer
            .emacs_byte_pos_to_char_pos_clamped(pos)
            .get()
            .saturating_sub(first)
            .saturating_sub(back);
        let skipped = (chars / reach).saturating_sub(1);
        if skipped == 0 {
            return line_start;
        }
        buffer.char_pos_to_emacs_byte_pos_clamped(CharPos0::new(first + skipped * reach.get()))
    }
}
