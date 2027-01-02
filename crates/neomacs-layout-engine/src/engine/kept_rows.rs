//! Row queries over a changed buffer that measure only what the last frame
//! does not show.
//!
//! A program that prints at the end of a long buffer asks after each piece
//! which rows fit above the end. All but the last few of them are on the
//! screen, unchanged.

use super::retained_rows_query::PartialDirtyTextExtentPolicy;
use super::*;
use crate::display_when::DisplayWhenRecord;
use crate::incremental_layout::{EditReplayPositions, OverlayChange, WindowDelta};
use neovm_core::buffer::LispCharPos1;
use neovm_core::window::{
    DisplayRowSnapshot, FrameId, SnapshotContentKind, WindowDisplaySnapshot, WindowId,
    WindowLayoutQuery, WindowLayoutQueryFailure, WindowLayoutQueryScope,
};
use std::num::NonZeroUsize;

/// Fewer rows than this are as quick to measure again.
const WORTH_KEEPING: usize = 6;

/// The rows of the last frame above everything that changed since.
struct KeptRows {
    shown: std::sync::Arc<WindowDisplaySnapshot>,
    /// Body rows in order, and whether each starts a line below a visible
    /// newline. Positions and heights are those of the last frame.
    rows: Vec<(DisplayRowSnapshot, bool)>,
}

impl KeptRows {
    fn same_up_to(&self, later: &Self, index: usize) -> bool {
        std::sync::Arc::ptr_eq(&self.shown, &later.shown) && later.rows.len() > index
    }
}

/// What the kept rows depend on.
#[derive(PartialEq, Eq)]
struct Ticks {
    text: i64,
    properties: i64,
    property_writes: u64,
    overlays: i64,
    faces: u64,
}

impl Ticks {
    fn now(
        evaluator: &neovm_core::emacs_core::Context,
        frame: FrameId,
        window: WindowId,
    ) -> Option<Self> {
        let buffer = evaluator
            .frame_manager()
            .get(frame)?
            .find_window(window)?
            .buffer_id()?;
        let buffer = evaluator.buffer_manager().get(buffer)?;
        Some(Self {
            text: buffer.chars_modified_tick(),
            properties: buffer.props_modified_tick(),
            property_writes: buffer.text_props_mutation_tick(),
            overlays: buffer.overlay_modified_tick(),
            faces: evaluator.face_change_count(),
        })
    }
}

impl LayoutEngine {
    fn kept_rows(
        &mut self,
        evaluator: &mut neovm_core::emacs_core::Context,
        frame: FrameId,
        window: WindowId,
    ) -> Option<KeptRows> {
        let window_id = DisplayWindowId::new(window.0 as i64);
        let prev = self.retained_window_matrices.get(&window_id)?;
        if self.retained_frame != Some(frame)
            || prev.validity != crate::incremental_layout::MatrixValidity::Valid
            || prev.display_snapshot.content_kind != SnapshotContentKind::FullPresentation
            || prev.key.display_line_numbers.enabled()
            || prev.key.selective_display != 0
            || prev.key.hscroll != 0
        {
            return None;
        }
        {
            let live_frame = evaluator.frame_manager().get(frame)?;
            if live_frame.effective_window_system().is_none()
                || live_frame.minibuffer_window == Some(window)
            {
                return None;
            }
            let history = self.frame_visual_histories.get(frame)?;
            if history.display_when_for(window_id)?.record != DisplayWhenRecord::NoSites
                || !history
                    .cursor_sources_for(window_id)
                    .is_some_and(|sources| sources.can_replay() && sources.unchanged())
            {
                return None;
            }
        }
        let key = self.live_row_key(evaluator, frame, window)?;
        let prev = self.retained_window_matrices.get(&window_id)?;
        let delta = WindowDelta::between(&prev.key, &key);
        if delta.other_changed
            || matches!(
                delta.vscroll_change,
                crate::incremental_layout::VscrollChange::ViewportGeometryChanged
            )
        {
            return None;
        }
        let buffer = evaluator
            .buffer_manager()
            .get(neovm_core::buffer::BufferId(key.buffer_id))?;
        if Self::point_motion_breaks_composition(prev, &key, buffer) {
            return None;
        }
        let edit = if prev.buffer_ticks_unchanged(buffer) {
            None
        } else {
            let start = prev
                .prove_damage_baseline(buffer)?
                .live_dirty_char_start_0()?;
            let end = buffer
                .changed_char_range()
                .map_or(key.buffer_size, |(_, end)| end);
            Some(EditReplayPositions::new(
                start,
                end.max(start),
                key.buffer_size - prev.key.buffer_size,
            ))
        };
        let mut change = edit.map_or(i64::MAX, |edit| edit.start());
        if delta.overlays_changed {
            let looks =
                prev.shown_overlays
                    .as_ref()?
                    .change_since(buffer, edit, &|category, property| {
                        evaluator.obarray().get_property_id(category, property)
                    });
            if let OverlayChange::Shown(damage) = looks {
                change = change.min(damage.start);
            }
        }
        let mut rows: Vec<(DisplayRowSnapshot, bool)> = Vec::new();
        let mut next_line = None;
        for row in &prev.display_snapshot.rows {
            let glyphs = prev.matrix.rows.get(usize::try_from(row.row).ok()?)?;
            if !glyphs.enabled || RetainedWindowMatrix::is_chrome_role(glyphs.role) {
                continue;
            }
            let (Some(start), Some(_)) = (row.start_buffer_pos, row.end_buffer_pos) else {
                break;
            };
            if glyphs.height_px.fract() != 0.0
                || glyphs.line_spacing_px.fract() != 0.0
                || rows
                    .last()
                    .is_some_and(|(above, _)| above.y + above.height != row.y)
            {
                break;
            }
            let position = start.to_char_pos().get() as i64;
            if position > change {
                break;
            }
            let starts_line = next_line == Some(position)
                || (rows.is_empty() && start == buffer.accessible_char_region().start_lisp());
            rows.push((row.clone(), starts_line));
            let end = row
                .truncated_end_buffer_pos
                .map_or(glyphs.end_charpos, |end| end.to_char_pos().get());
            if glyphs.ends_at_zv || end as i64 >= change {
                break;
            }
            next_line = (!glyphs.continued
                && !glyphs.ends_in_ellipsis
                && !glyphs.ends_in_newline_from_string
                && row.end_source.is_buffer()
                && buffer
                    .char_after_emacs_byte_pos(buffer.char_pos_to_emacs_byte_pos_clamped(
                        neovm_core::buffer::CharPos0::new(end),
                    ))
                    == Some('\n'.into()))
            .then_some(end as i64 + 1);
        }
        Some(KeptRows {
            shown: prev.display_snapshot.clone(),
            rows,
        })
    }

    /// The key that this window's rows would have now, wherever the window
    /// starts.
    fn live_row_key(
        &mut self,
        evaluator: &mut neovm_core::emacs_core::Context,
        frame: FrameId,
        window: WindowId,
    ) -> Option<RetainedWindowKey> {
        let font_inputs = self.prepare_frame_font_inputs(evaluator, frame)?;
        let fonts = self.realize_frame_fonts(evaluator, frame, &font_inputs);
        let path = evaluator.frame_manager().leaf_window_path(frame, window)?;
        let accepted = WindowChromeMetricsScope::for_mode(
            FramePresentationMode::InertQuery { window_id: window },
            &self.retained_window_chrome_metrics,
        );
        let inputs = collect_live_window_layout_inputs(
            evaluator,
            frame,
            window,
            &path,
            fonts.default_metrics.map(|metrics| metrics.ascent),
            self.font_sizing,
            &accepted,
            None,
            WindowLayoutWalkPurpose::SynchronousQuery(WindowLayoutQueryScope::Viewport),
            crate::neovm_bridge::WindowParamsFaceResolver::PreparedFrame(&fonts.resolver),
            Some(&font_inputs.bootstrap),
            Some(&self.pending_sync_images),
        );
        self.park_prepared_gui_fonts(fonts.resolver, fonts.park_slot);
        let inputs = inputs?;
        let geometry = WindowFrameGeometryRequest::new(
            &inputs.window,
            &inputs.frame,
            inputs.main_area,
            inputs.divider_corner,
        )
        .resolve();
        let layout = WindowLayoutBox::resolve(
            &inputs.window,
            WindowChromeMetrics::from_params(&inputs.window),
            WindowDividerLayout::resolve(&inputs.window, &inputs.frame, geometry),
        );
        Some(RetainedWindowKey::from_params(
            &inputs.window,
            layout,
            evaluator,
        ))
    }

    /// The rows from `start` through the one at `stop_after`, when the last
    /// frame shows most of them. The lines above and below the shown ones are
    /// measured as usual.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn query_rows_around_kept(
        &mut self,
        in_scope: InFrameFontScope,
        evaluator: &mut neovm_core::emacs_core::Context,
        frame: FrameId,
        window: WindowId,
        policy: &RowsQueryPolicy,
        start: LispCharPos1,
        height: NonZeroUsize,
        stop_after: LispCharPos1,
    ) -> Result<Option<WindowLayoutQuery>, WindowLayoutQueryFailure> {
        #[cfg(test)]
        if self.kept_rows_off {
            return Ok(None);
        }
        evaluator.sync_runtime_faces_for_frame(frame);
        let Some(before) = Ticks::now(evaluator, frame, window) else {
            return Ok(None);
        };
        let Some(kept) = self.kept_rows(evaluator, frame, window) else {
            return Ok(None);
        };
        let lines = |range: std::ops::Range<usize>| {
            range.filter(|&index| kept.rows[index].1).map(|index| {
                (
                    index,
                    kept.rows[index].0.start_buffer_pos.expect("a kept row"),
                )
            })
        };
        // The first row of a window scrolled by pixels is cut off.
        let whole = usize::from(kept.shown.rows.first().is_some_and(|row| {
            row.y != (kept.shown.regions.text_body.y - kept.shown.regions.outer.y).round() as i64
        }));
        let Some((first, first_start)) =
            lines(whole..kept.rows.len()).find(|&(_, position)| position >= start)
        else {
            return Ok(None);
        };
        let Some((last, last_start)) = lines(first..kept.rows.len())
            .take_while(|&(_, position)| position <= stop_after)
            .last()
        else {
            return Ok(None);
        };
        if last - first < WORTH_KEEPING {
            return Ok(None);
        }
        let limit = i64::try_from(height.get()).unwrap_or(i64::MAX);
        let kept_height = kept.rows[last].0.y - kept.rows[first].0.y;

        let mut rows: Vec<DisplayRowSnapshot> = Vec::new();
        let mut above = 0;
        if first_start != start {
            let query = self.query_window_layout_observed_with_policy_and_prefix_mode(
                in_scope,
                evaluator,
                frame,
                window,
                WindowLayoutQueryScope::PixelsGeometryUntil {
                    start,
                    height,
                    stop_after: first_start,
                    retain: false,
                },
                policy,
                PartialDirtyTextExtentPolicy::CanonicalTailOnly,
                #[cfg(test)]
                None,
            )?;
            let Some(snapshot) = query.into_geometry() else {
                return Ok(None);
            };
            rows = snapshot.rows;
            let Some(joint) = rows
                .iter()
                .position(|row| row.start_buffer_pos == Some(first_start))
            else {
                return Ok(None);
            };
            above = rows[joint].y - rows[0].y;
            rows.truncate(joint);
        }
        let Some(rest) = usize::try_from(limit - above - kept_height)
            .ok()
            .and_then(NonZeroUsize::new)
        else {
            return Ok(None);
        };
        let below = self.query_window_layout_observed_with_policy_and_prefix_mode(
            in_scope,
            evaluator,
            frame,
            window,
            WindowLayoutQueryScope::PixelsGeometryUntil {
                start: last_start,
                height: rest,
                stop_after,
                retain: false,
            },
            policy,
            PartialDirtyTextExtentPolicy::CanonicalTailOnly,
            #[cfg(test)]
            None,
        )?;
        let end = below.end();
        let Some(below) = below.into_geometry() else {
            return Ok(None);
        };

        // Measuring runs Lisp, such as the functions that color the text.
        if Ticks::now(evaluator, frame, window) != Some(before)
            && !self
                .kept_rows(evaluator, frame, window)
                .is_some_and(|later| kept.same_up_to(&later, last))
        {
            return Ok(None);
        }

        let Some((top, number)) = below.rows.first().map(|row| (row.y, row.row)) else {
            return Ok(None);
        };
        let mut append = |part: &mut dyn Iterator<Item = DisplayRowSnapshot>, offset: i64| {
            let mut shift = None;
            for mut row in part {
                let shift = *shift.get_or_insert(top + offset - row.y);
                row.y += shift;
                row.row = number + rows.len() as i64;
                rows.push(row);
            }
        };
        append(
            &mut kept.rows[first..last].iter().map(|(row, _)| row.clone()),
            above,
        );
        append(&mut below.rows.into_iter(), above + kept_height);
        #[cfg(test)]
        {
            self.kept_rows_hits += 1;
        }
        Ok(Some(WindowLayoutQuery::new(
            end,
            Some(WindowDisplaySnapshot::gui_row_geometry_only(window, rows)),
        )))
    }
}
