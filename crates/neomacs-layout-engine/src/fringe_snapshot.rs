//! Publish each laid-out row's fringe bitmaps into the per-window display
//! snapshot the evaluator reads.
//!
//! GNU answers `fringe-bitmaps-at-pos` straight out of the window's current
//! matrix (`src/fringe.c` `Ffringe_bitmaps_at_pos` → `row_containing_pos`).
//! Our matrices live on this side of the crate boundary and neovm-core cannot
//! see them, so the row's three fringe slots travel out with the snapshot that
//! already carries the row's buffer-position span. Re-deriving the bitmaps on
//! the Lisp side from text properties is not an option: it would see none of
//! the truncation, continuation, empty-line or overlay-arrow indicators that
//! redisplay itself puts in the fringe.

use crate::incremental_layout::RetainedWindowMatrix;
use neomacs_display_protocol::glyph_matrix::{GlyphRow, WindowMatrixEntry};
use neomacs_display_protocol::types::DisplayWindowId;
use neovm_core::window::{
    FringeBitmapIndex, RowFringeBitmaps, RowOverlayArrowBitmap, WindowPresentationSnapshot,
};
use rustc_hash::FxHashMap;
use std::sync::Arc;

/// Copy the fringe slots of every matrix row onto the snapshot row that shares
/// its output row index. A matrix in `retained` that shares the snapshot follows
/// it: position queries only trust the published snapshot while it is the very
/// one its matrix retains.
pub(crate) fn publish_row_fringe_bitmaps(
    entries: &[WindowMatrixEntry],
    snapshots: &mut [WindowPresentationSnapshot],
    retained: &mut FxHashMap<DisplayWindowId, RetainedWindowMatrix>,
) {
    for publication in snapshots.iter_mut() {
        let window_id = publication.display_snapshot().window_id;
        let Some(entry) = entries
            .iter()
            .find(|entry| entry.window_id.get() == window_id.0 as i64)
        else {
            continue;
        };
        let fringe_of = |row: &neovm_core::window::DisplayRowSnapshot| {
            usize::try_from(row.row)
                .ok()
                .and_then(|index| entry.matrix.rows.get(index))
                .filter(|matrix_row| matrix_row.enabled)
                .map(|matrix_row| row_fringe_bitmaps(matrix_row))
                .unwrap_or_default()
        };
        // The snapshot is shared with the retained matrix: copy it only when a
        // row's fringe actually changes.
        if publication
            .display_snapshot()
            .rows
            .iter()
            .all(|row| row.fringe == fringe_of(row))
        {
            continue;
        }
        let retained = retained.get_mut(&entry.window_id).filter(|retained| {
            Arc::ptr_eq(
                &retained.display_snapshot,
                publication.shared_display_snapshot(),
            )
        });
        for row in &mut publication.display_snapshot_mut().rows {
            row.fringe = fringe_of(row);
        }
        if let Some(retained) = retained {
            retained.display_snapshot = Arc::clone(publication.shared_display_snapshot());
        }
    }
}

fn row_fringe_bitmaps(row: &GlyphRow) -> RowFringeBitmaps {
    RowFringeBitmaps {
        left: row
            .left_fringe_bitmap
            .map(|info| FringeBitmapIndex(info.bitmap_index)),
        right: row
            .right_fringe_bitmap
            .map(|info| FringeBitmapIndex(info.bitmap_index)),
        // The layout always resolves an arrow to a concrete registry index
        // before stamping it, so GNU's negative "unresolved" encoding
        // (`RowOverlayArrowBitmap::Unresolved`) is never produced here.
        overlay_arrow: match row.overlay_arrow_bitmap {
            Some(info) => RowOverlayArrowBitmap::Bitmap(FringeBitmapIndex(info.bitmap_index)),
            None => RowOverlayArrowBitmap::Absent,
        },
    }
}
