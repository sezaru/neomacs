//! Text window row lifecycle and append surface construction.
//!
//! This module holds helpers that translate text-window geometry and chrome
//! reservation policy into a generic `DisplayRowAppendSurface`, then install
//! rendered rows, cursor effects, retry metadata, and final window snapshots.

use crate::display_row::append_context::{
    DisplayRowAppendArea, DisplayRowAppendSurface, DisplayRowLineWrap, RightEdgeMarkerColumn,
};
use crate::display_row::builder::DisplayTabPolicy;
use crate::display_row::geometry::{
    DisplayRowFlags, DisplayRowGeometryState, DisplayRowLimit, DisplayRowYPositions,
};
use crate::display_row::source_render::TextRowOutputRenderState;
use crate::display_row::special_glyphs::{
    TextWindowRightEdgeMarkers, TextWindowTerminalRightBorder,
    install_text_window_terminal_right_border,
};
use crate::display_row::walk_state::{
    DisplayRowSourceStart, TallPointRowScrollContext, TallPointRowScrollTarget,
    next_window_start_for_partially_visible_point_row,
    next_window_start_for_point_line_continuation,
    next_window_start_for_tall_partially_visible_point_row, next_window_start_from_visible_rows,
    row_next_window_start_charpos, scrollable_row_count,
};
use crate::display_status_line::ChromeRowRenderServices;
use crate::neovm_bridge::{ForwardScrollMeasurement, LayoutBufferView, RustBufferAccess};
use crate::scroll_policy::{
    ForwardScroll, HalfWindow, LineText, PartiallyVisiblePointRow, ScrollPolicy,
    count_lines_bounded, last_usable_row, line_start_above, line_start_below,
};
use crate::types::{LineWrapMode, WindowParams};
use crate::viewport_resolution::{
    ForwardViewportMeasurement, ViewportAttemptStart, ViewportDecision,
};
use crate::window_output::{
    DisplayTextRowBegin, TextWindowBegin, TextWindowBodyOutputInstall, TextWindowCursorEffects,
    TextWindowOutputTarget, TextWindowPendingRowFinish, TextWindowRedisplayPositions,
    WindowOutputEmitter, begin_text_window_output_and_row, close_text_window_output,
    finish_pending_text_window_row, install_text_window_body_output,
    install_text_window_cursor_effects,
};
use neomacs_display_protocol::effect_config::EffectsConfig;
use neomacs_display_protocol::types::FaceId;
use neovm_core::buffer::LispCharPos1;
use neovm_core::emacs_core::Context;
use neovm_core::window::ScrollMargin;
use neovm_core::window::{
    DisplayRowSnapshot, FrameId, PresentedWindowRegions, WindowDisplaySnapshot, WindowId,
    geometry::CellOrigin,
};

use crate::coords::layout_i64_char_pos_to_lisp_char_pos;
use crate::display_cursor::{
    CapturedTextWindowCursorPublishContext, CapturedTextWindowCursorPublishOutcome,
    CursorCaptureState, VisualTextWindowCursorPublishContext, VisualTextWindowCursorPublishSummary,
};
use crate::display_face_policy::EffectiveWindowDefaultFace;

/// Columns at the terminal right edge that body text must not consume.
///
/// Keeping the combinations as an enum makes the layout budget exhaustive:
/// adding a marker or border cannot silently leave its width out of the text
/// extent.  GNU applies the same policy by subtracting the continuation glyph
/// width from `last_visible_x` before producing body glyphs (`init_iterator`,
/// xdisp.c), and then separately reserving a non-rightmost TTY border.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextWindowRightEdgeReservation {
    None,
    EdgeMarker,
    TerminalBorder,
    EdgeMarkerAndTerminalBorder,
}

impl TextWindowRightEdgeReservation {
    const fn for_columns(reserve_edge_marker: bool, reserve_terminal_border: bool) -> Self {
        match (reserve_edge_marker, reserve_terminal_border) {
            (false, false) => Self::None,
            (true, false) => Self::EdgeMarker,
            (false, true) => Self::TerminalBorder,
            (true, true) => Self::EdgeMarkerAndTerminalBorder,
        }
    }

    const fn column_count(self) -> usize {
        match self {
            Self::None => 0,
            Self::EdgeMarker | Self::TerminalBorder => 1,
            Self::EdgeMarkerAndTerminalBorder => 2,
        }
    }

    /// Does the reservation cover the vertical border glyph's column?
    ///
    /// GNU leaves room for that glyph on a terminal frame by subtracting one
    /// column from `it->last_visible_x` for every window that is not the
    /// rightmost (`!FRAME_WINDOW_P (f) && !WINDOW_RIGHTMOST_P (w)`,
    /// src/xdisp.c:3524-3527), and `extend_face_to_end_of_line` fills exactly
    /// to that edge.
    const fn leaves_border_column(self) -> bool {
        matches!(
            self,
            Self::TerminalBorder | Self::EdgeMarkerAndTerminalBorder
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TextWindowAppendSurfaceRequest {
    content_x: f32,
    text_width: f32,
    line_number_width: f32,
    right_edge_reservation: TextWindowRightEdgeReservation,
    char_width: f32,
    tab_width: i32,
    /// GNU `it->line_wrap` for every row this window appends into the surface;
    /// see `DisplayRowLineWrap`.  Required, never defaulted: the glyph writer
    /// decides GNU's image-crop rule with it.
    line_wrap: DisplayRowLineWrap,
}

impl TextWindowAppendSurfaceRequest {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        content_x: f32,
        text_width: f32,
        line_number_width: f32,
        reserve_right_border_col: bool,
        reserve_right_special_col: bool,
        char_width: f32,
        tab_width: i32,
        line_wrap: DisplayRowLineWrap,
    ) -> Self {
        Self {
            content_x,
            text_width,
            line_number_width,
            right_edge_reservation: TextWindowRightEdgeReservation::for_columns(
                reserve_right_special_col,
                reserve_right_border_col,
            ),
            char_width,
            tab_width,
            line_wrap,
        }
    }

    fn reserved_width(self) -> f32 {
        self.char_width * self.right_edge_reservation.column_count() as f32
    }

    fn append_width(self) -> f32 {
        (self.text_width - self.line_number_width - self.reserved_width()).max(self.char_width)
    }

    fn right_edge_marker_column(self) -> RightEdgeMarkerColumn {
        match self.right_edge_reservation {
            TextWindowRightEdgeReservation::EdgeMarker
            | TextWindowRightEdgeReservation::EdgeMarkerAndTerminalBorder => {
                RightEdgeMarkerColumn::Reserved
            }
            TextWindowRightEdgeReservation::None
            | TextWindowRightEdgeReservation::TerminalBorder => RightEdgeMarkerColumn::NotReserved,
        }
    }

    pub(crate) fn into_surface(self) -> DisplayRowAppendSurface {
        let right_edge_marker_column = self.right_edge_marker_column();
        let line_end_border_width = if self.right_edge_reservation.leaves_border_column() {
            self.char_width
        } else {
            0.0
        };
        DisplayRowAppendSurface::new(
            DisplayRowAppendArea::new(
                self.content_x,
                self.append_width(),
                self.text_width,
                self.line_number_width,
                line_end_border_width,
            ),
            DisplayTabPolicy::from_origin_and_tab_width(self.content_x, self.tab_width),
            self.line_wrap,
        )
        .with_right_edge_marker_column(right_edge_marker_column)
    }
}

pub(crate) struct TextWindowCursorEffectsRequest {
    window_id: i64,
    effects: Option<EffectsConfig>,
}

impl TextWindowCursorEffectsRequest {
    pub(crate) fn new(window_id: i64, effects: Option<EffectsConfig>) -> Self {
        Self { window_id, effects }
    }

    pub(crate) fn install_and_apply(self, output: TextWindowOutputTarget<'_>) -> bool {
        let Some(effects) = self.effects else {
            return false;
        };
        install_text_window_cursor_effects(
            output,
            TextWindowCursorEffects {
                window_id: self.window_id,
                effects,
            },
        );
        true
    }
}

pub(crate) struct TextWindowTerminalRightBorderRequest {
    ch: char,
    face_name: &'static str,
    char_width: f32,
    margin_cols: usize,
    chrome_cols: Option<usize>,
}

impl TextWindowTerminalRightBorderRequest {
    pub(crate) fn new(char_width: f32) -> Self {
        Self {
            ch: '|',
            face_name: "vertical-border",
            char_width,
            margin_cols: 0,
            chrome_cols: None,
        }
    }

    /// The border also stands behind a right margin, and the mode line, header
    /// line and tab line are as wide as the window, not as its text.
    pub(crate) fn for_window(mut self, params: &crate::types::WindowParams) -> Self {
        let columns = |width: f32| (width / self.char_width.max(1.0)).round().max(0.0) as usize;
        self.margin_cols = columns(params.right_margin_width);
        self.chrome_cols = Some(columns(params.bounds.width));
        self
    }

    pub(crate) fn install_and_apply(
        self,
        mut output: TextWindowOutputTarget<'_>,
        render_services: ChromeRowRenderServices<'_, '_>,
        effective_default_face: &EffectiveWindowDefaultFace,
    ) -> FaceId {
        install_text_window_terminal_right_border(
            output.builder(),
            TextWindowTerminalRightBorder {
                ch: self.ch,
                face_name: self.face_name,
                char_width: self.char_width,
                margin_cols: self.margin_cols,
                chrome_cols: self.chrome_cols,
            },
            render_services,
            effective_default_face,
        )
    }
}

pub(crate) struct TextWindowBeginRequest {
    frame_id: FrameId,
    window_id: WindowId,
    display_text_row_base: usize,
    text_area_left: f32,
    window_top: f32,
    output_window_id: u64,
    output_rows: usize,
    output_cols: usize,
    bounds: neomacs_display_protocol::types::Rect,
    text_bounds: neomacs_display_protocol::types::Rect,
    text_clip_bounds: neomacs_display_protocol::types::Rect,
    selected: bool,
    first_row: DisplayTextRowBegin,
    source_extent: crate::types::WindowSourceExtent,
    growing_row_capacity: bool,
    bidi_paragraph_directions: crate::bidi::ParagraphDirections,
    /// Where the directions of the text rows are read from. `None` lets each
    /// row decide by its own text; only tests without a buffer do that.
    text_origin: Option<crate::row_directions::WindowTextOrigin>,
    text_geometry_units: neomacs_display_protocol::glyph_matrix::TextGeometryUnits,
    terminal_border: crate::output::window_request::TerminalBorderColumn,
    content_kind: neovm_core::window::SnapshotContentKind,
}

pub(crate) struct TextWindowTailFinalizeRequest<'a> {
    context: TextWindowTailFinalizeContext<'a>,
}

#[derive(Clone, Copy)]
pub(crate) struct TextWindowTailFinalizeContext<'a> {
    params: &'a WindowParams,
    text: crate::unicode::EmacsTextSlice<'a>,
    display_text_row_base: usize,
    text_area_left: f32,
    window_top: f32,
    text_y: f32,
    text_height: f32,
    char_w: f32,
    char_h: f32,
    window_start: i64,
    point_charpos: i64,
    charpos: i64,
    point_is_visible_eob: bool,
    row_limit: DisplayRowLimit,
    preceding_zv_byte: crate::window_output::MiniPrecedingZvByte,
}

pub(crate) struct TextWindowTailFinalizeState<'a, 'emit> {
    cursor_info: &'emit mut CursorCaptureState,
    row_geometry: &'a DisplayRowGeometryState,
    row_y_positions: &'a DisplayRowYPositions,
    row_source_start: &'emit mut DisplayRowSourceStart,
    output_render: TextRowOutputRenderState<'emit>,
}

pub(crate) struct TextWindowBodyInstallRequest<'a> {
    context: TextWindowBodyInstallRenderContext<'a>,
    graphical_fringe_widths: Option<(f32, f32)>,
}

#[derive(Clone, Copy)]
pub(crate) struct TextWindowBodyInstallRenderContext<'a> {
    window_id: u64,
    window_start: i64,
    /// The walk's ZV (layout 0-based), for the truncated-last-row window end.
    accessible_end: i64,
    reserve_right_special_col: bool,
    reserve_right_border_col: bool,
    display_text_row_base: usize,
    output_cols: usize,
    row_flags: &'a DisplayRowFlags,
    right_edge_face_id: FaceId,
    right_edge_face: &'a crate::neovm_bridge::ResolvedFace,
    char_w: f32,
}

pub(crate) struct TextWindowBodyInstallState<'emit, 'output, 'face> {
    output: TextWindowOutputTarget<'output>,
    output_emitter: &'output mut WindowOutputEmitter,
    render_services: ChromeRowRenderServices<'emit, 'face>,
}

/// Attempt-local admission for the ordinary TTY EOB insertion row.
/// Source exhaustion alone is not a visible-row witness. Other source kinds
/// retain their existing explicit-cursor and partial-row policies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OrdinaryEobRowAdmission {
    ExistingPolicy,
    Visible,
    Unavailable,
}

static_assertions::assert_impl_all!(OrdinaryEobRowAdmission: Copy, Send, Sync);
const _: () = assert!(std::mem::size_of::<OrdinaryEobRowAdmission>() == 1);

/// Join the point-proven capture's absolute matrix row to its actual enabled
/// ZV row and insertion geometry. No physical cursor style is required.
/// With CUT_OFF_ROWS the row may go on below the window, as on a graphical
/// frame.
#[inline]
pub(crate) fn ordinary_eob_row_admission(
    row_index: neovm_core::window::MatrixRow0,
    row: &neomacs_display_protocol::glyph_matrix::GlyphRow,
    insertion: Option<neovm_core::window::DisplayPointSnapshot>,
    viewport: crate::buffer_source::tail_render::BufferSourceRetryBounds,
    cut_off_rows: bool,
) -> OrdinaryEobRowAdmission {
    let on_screen = if cut_off_rows {
        (row.pixel_y.round() as i64) < viewport.text_area_bottom()
    } else {
        insertion.is_some_and(|point| {
            i64::try_from(row_index.get()).ok() == Some(point.row)
                && point.height > 0
                && point.y >= viewport.text_area_top()
                && point.y.saturating_add(point.height) <= viewport.text_area_bottom()
        })
    };
    let visible = row.enabled
        && row.role == neomacs_display_protocol::frame_glyphs::GlyphRowRole::Text
        && row.ends_at_zv
        && on_screen;
    if visible {
        OrdinaryEobRowAdmission::Visible
    } else {
        OrdinaryEobRowAdmission::Unavailable
    }
}

/// Per-attempt scrolling mode for a tall partially visible point row.
///
/// Mirrors GNU `redisplay_window`'s `temp_scroll_step` flag (set by
/// `try_cursor_movement` on cursor-only motion, `src/xdisp.c:20116`) and
/// single-commit termination (once `try_scrolling` or `recenter:` commits a
/// start, `redisplay_window` jumps to `done:` without re-scrolling).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TallPointRowScrollMode {
    pub(crate) temp_scroll_step: bool,
    pub(crate) already_scrolled: bool,
    pub(crate) initial_extra_scroll_margin_lines: i64,
    /// Whether this redisplay has moved the window start.
    pub(crate) start_moved: bool,
    /// Whether it counted lines from point for it, to put point in the middle.
    pub(crate) start_recentered: bool,
}

pub(crate) struct TextWindowVisibilityRetryRequest<'a, 'buf, B: LayoutBufferView> {
    rows: &'a [DisplayRowSnapshot],
    window_start: i64,
    accessible_start: i64,
    accessible_end: i64,
    point_charpos: i64,
    charpos: i64,
    point_is_visible_eob: bool,
    ordinary_eob_row_admission: OrdinaryEobRowAdmission,
    text_area_top: i64,
    text_area_bottom: i64,
    scroll_policy: ScrollPolicy,
    scroll_margin: ScrollMargin,
    visible_point_keeps_margin: bool,
    wrap_mode: LineWrapMode,
    text_columns: Option<usize>,
    start_recentered: bool,
    point_row_missing: bool,
    default_line_height: Option<i64>,
    tall_point_row_context: Option<TallPointRowScrollContext>,
    forward_viewport_measurement: Option<&'a ForwardViewportMeasurement>,
    buf_access: &'a RustBufferAccess<'buf, B>,
}

pub(crate) struct TextWindowFinishRequest {
    cell_origin: CellOrigin,
    regions: PresentedWindowRegions,
    mode_line_height: i64,
    header_line_height: i64,
    tab_line_height: i64,
}

pub(crate) struct TextWindowFinishState<'a> {
    output: TextWindowOutputTarget<'a>,
    output_emitter: WindowOutputEmitter,
    evaluator: &'a mut Context,
}

pub(crate) struct TextWindowFinishOutput {
    snapshot: WindowDisplaySnapshot,
}

impl TextWindowFinishOutput {
    pub(crate) fn into_snapshot(self) -> WindowDisplaySnapshot {
        self.snapshot
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ForcedStartPointTarget {
    pub(crate) charpos: i64,
    pub(crate) body_row_idx: usize,
    pub(crate) row_fully_visible: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TextWindowVisibilityRetryOutcome {
    /// The start the rows behind this outcome were laid out from: the
    /// publishable one, or a forward measurement probe and its origin.
    start: ViewportAttemptStart,
    visible_end_lisp: Option<LispCharPos1>,
    visible_progress: i64,
    point_beyond_visible_span: bool,
    forced_start_point_target: Option<ForcedStartPointTarget>,
    forced_start_whole_row_target: Option<ForcedStartPointTarget>,
    scroll_down: ViewportDecision,
    point_row_window_start: Option<i64>,
    point_line_window_start: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TextWindowTailFinalizeOutcome {
    cursor_requested: bool,
    cursor_publish_status: TextWindowCursorPublishStatus,
    visual_cursor_summary: VisualTextWindowCursorPublishSummary,
    pending_row_finished: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextWindowCursorPublishStatus {
    NotRequested,
    MissingCapture,
    NoWindowCursor,
    Clipped,
    Published,
}

impl From<CapturedTextWindowCursorPublishOutcome> for TextWindowCursorPublishStatus {
    fn from(outcome: CapturedTextWindowCursorPublishOutcome) -> Self {
        match outcome {
            CapturedTextWindowCursorPublishOutcome::NoWindowCursor => Self::NoWindowCursor,
            CapturedTextWindowCursorPublishOutcome::Clipped => Self::Clipped,
            CapturedTextWindowCursorPublishOutcome::Published => Self::Published,
        }
    }
}

impl TextWindowTailFinalizeOutcome {
    #[cfg(test)]
    pub(crate) fn cursor_requested(self) -> bool {
        self.cursor_requested
    }

    #[cfg(test)]
    pub(crate) fn cursor_published(self) -> bool {
        matches!(
            self.cursor_publish_status,
            TextWindowCursorPublishStatus::Published
        )
    }

    pub(crate) fn cursor_publish_status(self) -> TextWindowCursorPublishStatus {
        self.cursor_publish_status
    }

    #[cfg(test)]
    pub(crate) fn visual_cursor_summary(self) -> VisualTextWindowCursorPublishSummary {
        self.visual_cursor_summary
    }

    #[cfg(test)]
    pub(crate) fn pending_row_finished(self) -> bool {
        self.pending_row_finished
    }
}

impl<'a, 'emit> TextWindowTailFinalizeState<'a, 'emit> {
    pub(crate) fn new(
        cursor_info: &'emit mut CursorCaptureState,
        row_geometry: &'a DisplayRowGeometryState,
        row_y_positions: &'a DisplayRowYPositions,
        row_source_start: &'emit mut DisplayRowSourceStart,
        output_render: TextRowOutputRenderState<'emit>,
    ) -> Self {
        Self {
            cursor_info,
            row_geometry,
            row_y_positions,
            row_source_start,
            output_render,
        }
    }
}

impl<'emit, 'output, 'face> TextWindowBodyInstallState<'emit, 'output, 'face> {
    pub(crate) fn new(
        output: TextWindowOutputTarget<'output>,
        output_emitter: &'output mut WindowOutputEmitter,
        render_services: ChromeRowRenderServices<'emit, 'face>,
    ) -> Self {
        Self {
            output,
            output_emitter,
            render_services,
        }
    }
}

impl<'a> TextWindowFinishState<'a> {
    pub(crate) fn new(
        output: TextWindowOutputTarget<'a>,
        output_emitter: WindowOutputEmitter,
        evaluator: &'a mut Context,
    ) -> Self {
        Self {
            output,
            output_emitter,
            evaluator,
        }
    }

    fn finish_snapshot(
        self,
        cell_origin: CellOrigin,
        regions: PresentedWindowRegions,
        mode_line_height: i64,
        header_line_height: i64,
        tab_line_height: i64,
    ) -> WindowDisplaySnapshot {
        close_text_window_output(self.output);

        self.output_emitter.finish_snapshot_with_geometry(
            self.evaluator,
            cell_origin,
            regions,
            mode_line_height,
            header_line_height,
            tab_line_height,
        )
    }
}

impl TextWindowBeginRequest {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        frame_id: FrameId,
        window_id: WindowId,
        display_text_row_base: usize,
        text_area_left: f32,
        window_top: f32,
        output_window_id: u64,
        output_rows: usize,
        output_cols: usize,
        bounds: neomacs_display_protocol::types::Rect,
        text_bounds: neomacs_display_protocol::types::Rect,
        text_clip_bounds: neomacs_display_protocol::types::Rect,
        selected: bool,
        first_row: DisplayTextRowBegin,
    ) -> Self {
        Self {
            frame_id,
            window_id,
            display_text_row_base,
            text_area_left,
            window_top,
            output_window_id,
            output_rows,
            output_cols,
            bounds,
            text_bounds,
            text_clip_bounds,
            selected,
            first_row,
            source_extent: crate::types::WindowSourceExtent::Viewport,
            growing_row_capacity: false,
            bidi_paragraph_directions: crate::bidi::ParagraphDirections::default(),
            text_origin: None,
            text_geometry_units: neomacs_display_protocol::glyph_matrix::TextGeometryUnits::default(
            ),
            terminal_border: crate::output::window_request::TerminalBorderColumn::Absent,
            content_kind: neovm_core::window::SnapshotContentKind::FullPresentation,
        }
    }

    pub(crate) fn with_text_origin(
        mut self,
        origin: crate::row_directions::WindowTextOrigin,
    ) -> Self {
        self.text_origin = Some(origin);
        self
    }

    pub(crate) fn with_bidi_paragraph_directions(
        mut self,
        direction: crate::bidi::ParagraphDirections,
    ) -> Self {
        self.bidi_paragraph_directions = direction;
        self
    }

    pub(crate) fn with_text_geometry_units(
        mut self,
        units: neomacs_display_protocol::glyph_matrix::TextGeometryUnits,
    ) -> Self {
        self.text_geometry_units = units;
        self
    }

    pub(crate) fn with_terminal_border(
        mut self,
        border: crate::output::window_request::TerminalBorderColumn,
    ) -> Self {
        self.terminal_border = border;
        self
    }

    pub(crate) fn with_source_extent(mut self, extent: crate::types::WindowSourceExtent) -> Self {
        self.source_extent = extent;
        self
    }

    pub(crate) fn with_growing_row_capacity(mut self, growing: bool) -> Self {
        self.growing_row_capacity = growing;
        self
    }

    pub(crate) fn with_content_kind(
        mut self,
        content_kind: neovm_core::window::SnapshotContentKind,
    ) -> Self {
        self.content_kind = content_kind;
        self
    }

    pub(crate) fn begin_and_apply(
        self,
        output: TextWindowOutputTarget<'_>,
        evaluator: &mut Context,
    ) -> WindowOutputEmitter {
        let mut output_emitter = WindowOutputEmitter::new_speculative(
            self.frame_id,
            self.window_id,
            self.display_text_row_base,
            self.text_area_left,
            self.window_top,
        );
        #[cfg(any(test, feature = "redisplay-test-policy"))]
        output_emitter.set_posn_object_extent_mode_for_test(
            evaluator
                .frame_manager()
                .posn_object_extent_mode(self.frame_id),
        );
        output_emitter.set_source_extent(self.source_extent);
        output_emitter.set_content_kind(self.content_kind);
        if let Some(origin) = self.text_origin {
            output_emitter.set_row_directions(crate::row_directions::RowDirections::begin(
                evaluator, origin,
            ));
        }
        output_emitter.begin_update(evaluator);
        begin_text_window_output_and_row(
            output,
            &mut output_emitter,
            evaluator,
            TextWindowBegin {
                window_id: self.output_window_id,
                rows: self.output_rows,
                cols: self.output_cols,
                bounds: self.bounds,
                text_bounds: self.text_bounds,
                text_clip_bounds: self.text_clip_bounds,
                selected: self.selected,
                first_row: self.first_row,
                bidi_paragraph_directions: self.bidi_paragraph_directions,
                text_geometry_units: self.text_geometry_units,
                terminal_border: self.terminal_border,
                content_kind: self.content_kind,
                row_capacity: if self.growing_row_capacity
                    || self.source_extent == crate::types::WindowSourceExtent::AccessibleEnd
                {
                    crate::output::window_request::OutputWindowRowCapacity::Growing
                } else {
                    crate::output::window_request::OutputWindowRowCapacity::Fixed
                },
            },
        );
        output_emitter
    }

    pub(crate) fn frame_id(&self) -> FrameId {
        self.frame_id
    }

    pub(crate) fn window_id(&self) -> WindowId {
        self.window_id
    }
}

impl<'a> TextWindowTailFinalizeContext<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        params: &'a WindowParams,
        text: crate::unicode::EmacsTextSlice<'a>,
        display_text_row_base: usize,
        text_area_left: f32,
        window_top: f32,
        text_y: f32,
        text_height: f32,
        char_w: f32,
        char_h: f32,
        window_start: i64,
        point_charpos: i64,
        charpos: i64,
        point_is_visible_eob: bool,
        row_limit: DisplayRowLimit,
    ) -> Self {
        Self {
            params,
            text,
            display_text_row_base,
            text_area_left,
            window_top,
            text_y,
            text_height,
            char_w,
            char_h,
            window_start,
            point_charpos,
            charpos,
            point_is_visible_eob,
            row_limit,
            preceding_zv_byte: crate::window_output::MiniPrecedingZvByte::Unknown,
        }
    }

    pub(crate) fn with_preceding_zv_byte(
        mut self,
        byte: crate::window_output::MiniPrecedingZvByte,
    ) -> Self {
        self.preceding_zv_byte = byte;
        self
    }
}

impl<'a> TextWindowTailFinalizeRequest<'a> {
    pub(crate) fn new(context: TextWindowTailFinalizeContext<'a>) -> Self {
        Self { context }
    }

    pub(crate) fn finalize_and_apply(
        self,
        state: TextWindowTailFinalizeState<'_, '_>,
    ) -> TextWindowTailFinalizeOutcome {
        let TextWindowTailFinalizeState {
            cursor_info,
            row_geometry,
            row_y_positions,
            row_source_start,
            output_render,
        } = state;
        let context = self.context;

        let cursor_requested = context.point_charpos >= context.window_start
            && (context.point_charpos <= context.charpos || context.point_is_visible_eob);
        let initial_cursor_publish_status = if cursor_requested {
            TextWindowCursorPublishStatus::MissingCapture
        } else {
            TextWindowCursorPublishStatus::NotRequested
        };

        let (cursor_publish_status, pending_row_finished, visual_cursor_summary) =
            output_render.with_output_target_parts(|mut output, output_emitter, _evaluator| {
                // GNU resize_mini_window (xdisp.c:13355–13368) uses the
                // completed iterator's zero-current-metrics branch. The row's
                // structural prefix minimum is not produced glyph metrics.
                // A real prefix/glyph moves or marks emitter progress and must
                // retain its current-row height. X is in visible text-area
                // coordinates; hscroll skipping is already applied upstream.
                let source_exhausted = context.charpos
                    >= context.params.accessible_end_charpos().get();
                if context.params.is_minibuffer()
                    && !context.params.window_system
                    && source_exhausted
                    && row_geometry.is_within_row_limit(context.row_limit)
                {
                    use crate::output::window_state::AutomaticMiniTailHeight;
                    let height = if !output_emitter.current_row_has_output()
                        && match output_emitter.current_row_visible_start_position() {
                            crate::window_output::RowVisibleStartPosition::AtOrBefore => true,
                            crate::window_output::RowVisibleStartPosition::After
                            | crate::window_output::RowVisibleStartPosition::Unavailable => false,
                        }
                        && context.params.wrap_mode == crate::types::LineWrapMode::Truncate
                    {
                        context.preceding_zv_byte.automatic_tail_height(
                            output_emitter.previous_automatic_mini_row_end(),
                            neomacs_display_protocol::types::Px(row_geometry.current_row_y(
                                row_y_positions,
                                context.text_y,
                                context.char_h,
                            ) - context.window_top),
                        )
                    } else {
                        AutomaticMiniTailHeight::CurrentRow
                    };
                    output.builder().install_automatic_mini_tail_height(height);
                }

                let pending_row_finished = finish_pending_text_window_row(
                    output.reborrow(),
                    output_emitter,
                    TextWindowPendingRowFinish {
                        row_geometry,
                        source_exhausted,
                        row_limit: context.row_limit,
                        row_y_positions,
                        text_y: context.text_y,
                        char_height: context.char_h,
                        charpos: context.charpos,
                        extra_line_spacing: context.params.extra_line_spacing,
                        row_source_start,
                    },
                );

                // The last row is in display order by now, as every row above
                // it, so the cursor finds its place the same way on all rows.
                let mut cursor_publish_status = initial_cursor_publish_status;
                if cursor_requested {
                    if let Some(cursor) = cursor_info.captured() {
                        let cursor_row_metrics = output_emitter.row_metrics().to_vec();
                        cursor_publish_status = CapturedTextWindowCursorPublishContext::new(
                            context.params,
                            context.text,
                            context.display_text_row_base,
                            context.text_area_left,
                            context.window_top,
                            context.text_y,
                            context.text_height,
                            context.char_w,
                            context.char_h,
                            context.point_charpos,
                            context.point_is_visible_eob,
                        )
                        .publish_captured_cursor(
                            cursor,
                            &cursor_row_metrics,
                            row_geometry.row_metrics_snapshot(context.display_text_row_base),
                            output.reborrow(),
                            output_emitter,
                        )
                        .into();
                    } else {
                        tracing::debug!(
                            "layout_window_rust: no explicit cursor capture for point={} window_start={} charpos_end={}",
                            context.point_charpos,
                            context.window_start,
                            context.charpos
                        );
                    }
                }

                let visual_cursor_summary = VisualTextWindowCursorPublishContext::new(
                    context.params,
                    context.text_area_left,
                    context.window_top,
                    context.text_y,
                    context.text_height,
                    context.char_w,
                )
                .publish_visual_cursors(output.reborrow(), output_emitter);
                (
                    cursor_publish_status,
                    pending_row_finished,
                    visual_cursor_summary,
                )
            });

        TextWindowTailFinalizeOutcome {
            cursor_requested,
            cursor_publish_status,
            visual_cursor_summary,
            pending_row_finished,
        }
    }
}

impl<'a> TextWindowBodyInstallRenderContext<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        window_id: u64,
        window_start: i64,
        accessible_end: i64,
        reserve_right_special_col: bool,
        reserve_right_border_col: bool,
        display_text_row_base: usize,
        output_cols: usize,
        row_flags: &'a DisplayRowFlags,
        right_edge_face_id: FaceId,
        right_edge_face: &'a crate::neovm_bridge::ResolvedFace,
        char_w: f32,
    ) -> Self {
        Self {
            window_id,
            window_start,
            accessible_end,
            reserve_right_special_col,
            reserve_right_border_col,
            display_text_row_base,
            output_cols,
            row_flags,
            right_edge_face_id,
            right_edge_face,
            char_w,
        }
    }
}

impl<'a> TextWindowBodyInstallRequest<'a> {
    pub(crate) fn new(context: TextWindowBodyInstallRenderContext<'a>) -> Self {
        Self {
            context,
            graphical_fringe_widths: None,
        }
    }

    pub(crate) fn with_graphical_fringe_widths(mut self, widths: Option<(f32, f32)>) -> Self {
        self.graphical_fringe_widths = widths;
        self
    }

    pub(crate) fn install_and_apply(
        self,
        state: TextWindowBodyInstallState<'_, '_, '_>,
        char_to_byte: impl FnOnce(neovm_core::buffer::CharPos0) -> neovm_core::buffer::EmacsBytePos,
    ) -> TextWindowRedisplayPositions {
        let context = self.context;
        let right_edge_markers = TextWindowRightEdgeMarkers::for_reserved_special_column(
            context.reserve_right_special_col,
            context.reserve_right_border_col,
            context.display_text_row_base,
            context.output_cols,
            context.row_flags,
            context.right_edge_face_id,
            context.right_edge_face,
            context.char_w,
        )
        .map(|mut markers| {
            markers.graphical_fringe_widths = self.graphical_fringe_widths;
            markers
        });

        install_text_window_body_output(
            state.output,
            state.output_emitter,
            TextWindowBodyOutputInstall {
                window_id: context.window_id,
                window_start: context.window_start,
                accessible_end: context.accessible_end,
                right_edge_markers,
            },
            Some(state.render_services),
            char_to_byte,
        )
    }
}

impl<'a, 'buf, B: LayoutBufferView> TextWindowVisibilityRetryRequest<'a, 'buf, B> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        rows: &'a [DisplayRowSnapshot],
        window_start: i64,
        accessible_start: i64,
        accessible_end: i64,
        point_charpos: i64,
        charpos: i64,
        point_is_visible_eob: bool,
        text_area_top: i64,
        text_area_bottom: i64,
        scroll_policy: ScrollPolicy,
        scroll_margin: ScrollMargin,
        forward_viewport_measurement: Option<&'a ForwardViewportMeasurement>,
        buf_access: &'a RustBufferAccess<'buf, B>,
    ) -> Self {
        Self {
            rows,
            window_start,
            accessible_start,
            accessible_end,
            point_charpos,
            charpos,
            point_is_visible_eob,
            ordinary_eob_row_admission: OrdinaryEobRowAdmission::ExistingPolicy,
            text_area_top,
            text_area_bottom,
            scroll_policy,
            scroll_margin,
            visible_point_keeps_margin: true,
            wrap_mode: LineWrapMode::Wrap,
            text_columns: None,
            start_recentered: false,
            point_row_missing: false,
            default_line_height: None,
            tall_point_row_context: None,
            forward_viewport_measurement,
            buf_access,
        }
    }

    /// The tail producer supplies this only after inspecting actual row and
    /// insertion witnesses. It is not a retained viewport/invalidation key.
    #[inline]
    pub(crate) fn with_ordinary_eob_row_admission(
        mut self,
        admission: OrdinaryEobRowAdmission,
    ) -> Self {
        self.ordinary_eob_row_admission = admission;
        self
    }

    #[inline]
    pub(crate) fn with_wrap_mode(mut self, wrap_mode: LineWrapMode) -> Self {
        self.wrap_mode = wrap_mode;
        self
    }

    /// Characters of the default width that fit on a row.
    #[inline]
    pub(crate) fn with_text_columns(mut self, columns: usize) -> Self {
        self.text_columns = Some(columns);
        self
    }

    /// The window starts a number of lines above point that would put it in the
    /// middle if all of them had the default height.
    #[inline]
    pub(crate) fn with_recentered_start(mut self, recentered: bool) -> Self {
        self.start_recentered = recentered;
        self
    }

    /// The rows of a string before point end at point's position, but the row
    /// that would show point comes after them.
    pub(crate) fn with_unshown_point(mut self, unshown: bool) -> Self {
        self.point_row_missing = unshown
            && self.rows.last().is_some_and(|row| {
                row.end_source.is_overlay_before_string()
                    && row.end_buffer_pos
                        == Some(layout_i64_char_pos_to_lisp_char_pos(self.point_charpos))
            });
        self
    }

    #[inline]
    pub(crate) fn with_tall_point_row_context(
        mut self,
        context: TallPointRowScrollContext,
    ) -> Self {
        self.default_line_height = Some(context.default_line_height);
        self.tall_point_row_context = Some(context);
        self
    }

    #[inline]
    pub(crate) fn with_visible_point_keeping_margin(mut self, keeps_margin: bool) -> Self {
        self.visible_point_keeps_margin = keeps_margin;
        self
    }

    #[inline]
    pub(crate) fn with_default_line_height(mut self, line_height: i64) -> Self {
        self.default_line_height = Some(line_height);
        self
    }

    pub(crate) fn decide(self) -> TextWindowVisibilityRetryOutcome {
        let start = self.forward_viewport_measurement.map_or(
            ViewportAttemptStart::Semantic(self.window_start),
            |measurement| ViewportAttemptStart::MeasurementProbe {
                origin: measurement.origin_window_start().get(),
            },
        );
        let point_lisp = layout_i64_char_pos_to_lisp_char_pos(self.point_charpos);
        let visible_end_lisp = self.rows.iter().rev().find_map(|row| row.end_buffer_pos);
        let eob_row_unavailable =
            self.ordinary_eob_row_admission == OrdinaryEobRowAdmission::Unavailable;
        let visible_end_lisp = if self.point_is_visible_eob && !eob_row_unavailable {
            Some(visible_end_lisp.unwrap_or(point_lisp).max(point_lisp))
        } else {
            visible_end_lisp
        };
        let visible_progress = visible_end_lisp
            .map(LispCharPos1::as_i64)
            .unwrap_or(self.charpos);
        let point_beyond_visible_span = eob_row_unavailable
            || self.point_row_missing
            || visible_end_lisp
                .map(|end_lisp| point_lisp > end_lisp)
                .unwrap_or(self.point_charpos > self.charpos);

        // When point sits on a laid-out bottom-overflowing row at least as tall
        // as the text area, row-count `scroll_down_from_available_rows` would
        // shrink `laid_out_rows` and fire a bogus row-count scroll before
        // `next_window_start_for_tall_partially_visible_point_row` runs GNU's
        // pixel-accurate `try_scrolling` + `scroll_margin` loop.
        let text_area_height = self.text_area_bottom.saturating_sub(self.text_area_top);
        let point_on_tall_partially_visible_row = self.tall_point_row_context.is_some()
            && text_area_height > 0
            && self.rows.iter().any(|row| {
                row.start_buffer_pos
                    .zip(row.end_buffer_pos)
                    .is_some_and(|(start, end)| start <= point_lisp && point_lisp <= end)
                    && row.height >= text_area_height
                    && row.y.saturating_add(row.height) > self.text_area_bottom
            });

        // GNU `resize_mini_window` (src/xdisp.c:13361) scrolls a mini-window
        // whose measured content exceeds `max-mini-window-height` so the END
        // (where point sits in an active fido/vertico minibuffer) shows.  This
        // is the same point-driven scroll an ordinary window uses, so the
        // minibuffer is no longer excluded.  An inactive echo-area mini-window
        // has point reset to BEGV, so `point_beyond_visible_span` is false and
        // it never scrolls.
        let scroll_down = if !point_on_tall_partially_visible_row
            && (self.forward_viewport_measurement.is_some()
                || eob_row_unavailable
                || visible_progress > self.window_start)
        {
            self.scroll_down_decision(point_lisp, visible_end_lisp, point_beyond_visible_span)
        } else {
            ViewportDecision::Keep
        };
        let scroll_down = match self
            .start_centering_by_height(point_lisp, point_beyond_visible_span)
        {
            Some(window_start) => ViewportDecision::Commit {
                window_start:
                    crate::buffer_source::window_source::ResolvedWindowStart::from_layout_charpos(
                        window_start,
                    ),
            },
            // Counting lines again gives the same start.
            None if self.start_recentered && point_beyond_visible_span => ViewportDecision::Keep,
            None => scroll_down,
        };
        let point_row_may_be_cut_off = self
            .tall_point_row_context
            .is_some_and(|ctx| ctx.point_row_may_be_cut_off);
        let point_row_window_start = if point_row_may_be_cut_off {
            None
        } else {
            next_window_start_for_partially_visible_point_row(
                self.rows,
                self.point_charpos,
                self.text_area_top,
                self.text_area_bottom,
                self.window_start,
            )
            .map(|fitted| {
                match self
                    .scroll_policy
                    .partially_visible_point_row(self.window_row_capacity(), self.scroll_margin)
                {
                    PartiallyVisiblePointRow::FitRow => fitted,
                    // A recenter that would not move the start forward cannot
                    // bring the bottom row into view; keep the fitting start.
                    PartiallyVisiblePointRow::Recenter { lines_above_point } => {
                        let point_row_in_rows = self.rows.iter().position(|row| {
                            row.start_buffer_pos.zip(row.end_buffer_pos).is_some_and(
                                |(start, end)| start <= point_lisp && point_lisp <= end,
                            )
                        });
                        point_row_in_rows
                            .and_then(|row| self.measured_recenter_top_row(row, lines_above_point))
                            .and_then(|top_row| {
                                row_next_window_start_charpos(&self.rows[top_row - 1])
                            })
                            .or_else(|| {
                                (self.wrap_mode == LineWrapMode::Truncate).then(|| {
                                    line_start_above(
                                        self.point_charpos,
                                        lines_above_point,
                                        self.accessible_start,
                                        self.buf_access,
                                    )
                                })
                            })
                            .filter(|start| *start > self.window_start)
                            .unwrap_or(fitted)
                    }
                }
            })
            .or_else(|| {
                let ctx = self.tall_point_row_context?;
                match next_window_start_for_tall_partially_visible_point_row(
                    self.rows,
                    self.point_charpos,
                    self.text_area_top,
                    self.text_area_bottom,
                    self.window_start,
                    self.scroll_policy,
                    self.scroll_margin,
                    ctx,
                )? {
                    TallPointRowScrollTarget::WindowStart(pos) => Some(pos),
                    TallPointRowScrollTarget::LinesBeforeCurrentStart(lines) => {
                        Some(line_start_above(
                            self.window_start,
                            lines,
                            self.accessible_start,
                            self.buf_access,
                        ))
                        .filter(|&pos| pos != self.window_start)
                    }
                }
            })
        };
        // GNU cursor_row_fully_visible_p tests the screen row, not the
        // remainder of its physical source line. A wrapped line may continue
        // below the viewport while point's row is already completely visible.
        // Scrolling it again undoes a precision-scroll command's destination.
        let point_row_index = self
            .rows
            .iter()
            .position(|row| row.start_buffer_pos == Some(point_lisp))
            .or_else(|| {
                self.rows.iter().position(|row| {
                    row.start_buffer_pos
                        .is_some_and(|start| start <= point_lisp)
                        && row.end_buffer_pos.is_some_and(|end| point_lisp <= end)
                })
            })
            .or_else(|| self.cut_row_of(point_lisp));
        let point_row = point_row_index.map(|idx| &self.rows[idx]);
        let point_row_shown = point_row.is_some_and(|row| {
            row.y >= self.text_area_top
                && if point_row_may_be_cut_off {
                    row.y < self.text_area_bottom
                } else {
                    row.y.saturating_add(row.height) <= self.text_area_bottom
                }
        });
        // GNU `redisplay_window` `force_start` branch (src/xdisp.c:20837-20842):
        // when point IS visible on screen under a forced start, entering the top
        // `scroll-margin` still drops `force_start` and goes to `try_to_scroll`.
        // So does a point on a first row that vscroll cuts off.
        let scroll_down = if matches!(scroll_down, ViewportDecision::Keep)
            && !point_beyond_visible_span
            && self.window_start > self.accessible_start
            && (self.point_charpos < self.accessible_end
                || self.scroll_policy == ScrollPolicy::Recenter)
            && let Some(row_idx) = point_row_index
            && (self
                .tall_point_row_context
                .is_some_and(|ctx| ctx.force_start)
                || !self.visible_point_keeps_margin && self.rows[row_idx].y < self.text_area_top)
        {
            let capacity = self.window_row_capacity();
            let effective_margin = self.scroll_margin.lines(capacity as i64);
            if effective_margin > 0 && (row_idx as i64) < effective_margin {
                let lines_back = effective_margin - (row_idx as i64);
                let lines_above_point = self.scroll_policy.backward_scroll(
                    lines_back,
                    true,
                    capacity,
                    self.scroll_margin,
                );
                let fallback_window_start =
                    crate::buffer_source::window_source::ResolvedWindowStart::from_layout_charpos(
                        line_start_above(
                            self.point_charpos,
                            lines_above_point,
                            self.accessible_start,
                            self.buf_access,
                        ),
                    );
                ViewportDecision::PlaceRelativeToPoint {
                    lines_above_point,
                    fallback_window_start,
                }
            } else {
                scroll_down
            }
        } else {
            scroll_down
        };
        let point_line_window_start = if point_row_shown {
            None
        } else {
            next_window_start_for_point_line_continuation(
                self.rows,
                self.point_charpos,
                self.window_start,
                self.buf_access,
                self.accessible_end,
            )
        };

        let forced_start_point_target = self.forced_start_middle_row_start();
        let forced_start_whole_row_target = point_row
            .filter(|_| {
                self.tall_point_row_context
                    .is_some_and(|ctx| ctx.force_start && !ctx.point_row_may_be_cut_off)
            })
            .and_then(|row| self.forced_start_last_whole_row(row));

        TextWindowVisibilityRetryOutcome {
            start,
            visible_end_lisp,
            visible_progress,
            point_beyond_visible_span,
            forced_start_point_target,
            forced_start_whole_row_target,
            scroll_down,
            point_row_window_start,
            point_line_window_start,
        }
    }

    fn forced_start_middle_row_start(&self) -> Option<ForcedStartPointTarget> {
        forced_start_point_target_from_rows(
            self.rows,
            self.text_area_top,
            self.text_area_bottom,
            None,
        )
    }

    /// Where point goes from POINT_ROW, which is cut off below a start that a
    /// command chose. GNU moves it to the last whole line, but compares that
    /// line's place from the top of the text with POINT_ROW's from the top of
    /// the window, so it does so only below a header or tab line, and scrolls
    /// otherwise.
    fn forced_start_last_whole_row(
        &self,
        point_row: &DisplayRowSnapshot,
    ) -> Option<ForcedStartPointTarget> {
        let text_height = self.text_area_bottom.saturating_sub(self.text_area_top);
        (point_row.y > text_height
            && point_row.y < self.text_area_bottom
            && point_row.y.saturating_add(point_row.height) > self.text_area_bottom
            && point_row.height < text_height)
            .then(|| forced_start_point_target_at(self.rows, self.text_area_bottom, text_height))
            .flatten()
    }

    /// New window start when point laid out below the bottom scroll margin —
    /// GNU `try_scrolling` (src/xdisp.c:19487-19556) run against the rows we
    /// just measured, then its `recenter:` fallback (src/xdisp.c:21108).
    /// `None` when point is where it belongs and nothing should move.
    ///
    /// Scrolling to `visible_end` (a whole windowful) is what GNU never does:
    /// it is the "arbitrary page break" users see when walking down a buffer
    /// one line at a time.
    fn scroll_down_decision(
        &self,
        point_lisp: LispCharPos1,
        visible_end_lisp: Option<LispCharPos1>,
        point_beyond_visible_span: bool,
    ) -> ViewportDecision {
        if let Some(measurement) = self.forward_viewport_measurement {
            return measurement
                .clone()
                .observe(self.rows, point_lisp, point_beyond_visible_span);
        }
        if self.ordinary_eob_row_admission == OrdinaryEobRowAdmission::Unavailable {
            // The consumed newline/source endpoint cannot stand in for the
            // missing EOB row. Default recenter uses canonical display motion;
            // conservative/step policies measure rows through the same existing
            // bounded continuation, rather than inventing an endpoint offset.
            // The rows may hold an EOB row that is entirely below the window.
            let shown = self
                .rows
                .partition_point(|row| row.y < self.text_area_bottom);
            return ForwardViewportMeasurement::begin(
                &self.rows[..shown],
                self.rows_shown_whole(&self.rows[..shown]),
                crate::buffer_source::window_source::ResolvedWindowStart::from_layout_charpos(
                    self.window_start,
                ),
                self.scroll_policy,
                self.scroll_margin,
            );
        }
        // A point below the measured rows can be extrapolated in source lines
        // only when source and display progress monotonically together.  If an
        // intervening property may consume source text, advance solely through
        // rows this render actually measured and retry from that proven
        // boundary.  The next render can then walk the fold/replacement and
        // either place point or make another measured step.
        let first_unmeasured = visible_end_lisp
            .map(crate::coords::lisp_char_pos_to_layout_i64)
            .unwrap_or(self.charpos);
        let forward_measurement = point_beyond_visible_span.then(|| {
            self.buf_access
                .forward_scroll_measurement(first_unmeasured, self.point_charpos)
        });
        if forward_measurement == Some(ForwardScrollMeasurement::DisplayRowsRequired) {
            return ForwardViewportMeasurement::begin(
                self.rows,
                self.rows_shown_whole(self.rows),
                crate::buffer_source::window_source::ResolvedWindowStart::from_layout_charpos(
                    self.window_start,
                ),
                self.scroll_policy,
                self.scroll_margin,
            );
        }

        self.scroll_down_from_available_rows(
            point_lisp,
            visible_end_lisp,
            point_beyond_visible_span,
            self.buf_access,
        )
    }

    /// Rows the text area holds, for the scroll-margin and recenter
    /// arithmetic. GNU measures both against the window box: the forced and
    /// optional start checks compare `w->cursor.y` with `window_box_height (w)
    /// - margin * frame_line_height` (src/xdisp.c:20829-20856), `try_scrolling`
    /// stops at `it.last_visible_y - this_scroll_margin` (src/xdisp.c:19440),
    /// and `window_scroll_margin` caps the margin by `window_box_height (w) /
    /// frame_line_height` (src/window.c:6207). Blank space below ZV is still
    /// window height, so when the laid-out rows reach ZV the remaining text
    /// area counts in rows of the window's default line height (falling back
    /// to the last row's height when no context is supplied). Rows that stop
    /// short of ZV already fill the window and are counted as laid out.
    fn window_row_capacity(&self) -> usize {
        self.row_capacity_in_lines_of(
            self.tall_point_row_context
                .map(|ctx| ctx.default_line_height),
        )
    }

    /// [`Self::window_row_capacity`] with the window's default line height.
    fn row_capacity_in_lines_of(&self, default_line_height: Option<i64>) -> usize {
        let blank_rows = self
            .blank_below_text(default_line_height)
            .map_or(0, |(blank, row_height)| blank / row_height);
        self.rows_for_scroll_margin(self.rows)
            .saturating_add(usize::try_from(blank_rows).unwrap_or(0))
    }

    /// The height left below a text that ends in the window, and that of a row
    /// of it. Negative when the last row is cut off.
    fn blank_below_text(&self, default_line_height: Option<i64>) -> Option<(i64, i64)> {
        let accessible_end = layout_i64_char_pos_to_lisp_char_pos(self.accessible_end);
        if self.rows.iter().rev().find_map(|row| row.end_buffer_pos) != Some(accessible_end) {
            return None;
        }
        let last = self.rows.last()?;
        let row_height = default_line_height
            .filter(|&height| height > 0)
            .unwrap_or(last.height);
        let blank = self
            .text_area_bottom
            .saturating_sub(last.y.saturating_add(last.height));
        (row_height > 0).then_some((blank, row_height))
    }

    /// The lowest row that point may be on. The bottom margin is a height, and
    /// below a text that ends in the window it includes the part of a row at
    /// the bottom of the window (GNU `partial_line_height`). That holds for a
    /// cut-off last row too, unless it is empty.
    fn last_row_for_point(&self, window_rows: usize, default_line_height: Option<i64>) -> i64 {
        let part_of_a_row = self.scroll_margin.lines(window_rows as i64) > 0
            && self
                .blank_below_text(default_line_height)
                .is_some_and(|(blank, row_height)| {
                    if blank < 0 {
                        self.rows
                            .last()
                            .is_some_and(|last| last.start_buffer_pos < last.end_buffer_pos)
                    } else {
                        blank % row_height > 0
                    }
                });
        last_usable_row(window_rows, self.scroll_margin) + i64::from(part_of_a_row)
    }

    /// How many of ROWS the scroll margins are measured in. A last row that is
    /// cut off does not count (GNU `partial_line_height`): point would end up in
    /// the margin and make the window scroll once more.
    fn rows_for_scroll_margin(&self, rows: &[DisplayRowSnapshot]) -> usize {
        if self.scroll_margin.is_zero() {
            return rows.len();
        }
        self.rows_shown_whole(rows)
    }

    fn rows_shown_whole(&self, rows: &[DisplayRowSnapshot]) -> usize {
        let cut_off = rows
            .iter()
            .rev()
            .take_while(|row| row.y.saturating_add(row.height) > self.text_area_bottom)
            .count();
        (rows.len() - cut_off).max(rows.len().min(1))
    }

    /// Whether point is on a laid-out row outside both scroll margins, where
    /// a layout keeps the window start.
    pub(crate) fn point_row_clears_scroll_margins(&self, default_line_height: i64) -> bool {
        let capacity = self.row_capacity_in_lines_of(Some(default_line_height));
        let row = self.row_of(layout_i64_char_pos_to_lisp_char_pos(self.point_charpos));
        row.is_some_and(|row| {
            row as i64 <= self.last_row_for_point(capacity, Some(default_line_height))
                && (row as i64 >= self.scroll_margin.lines(capacity as i64)
                    || self.window_start <= self.accessible_start)
        })
    }

    /// Index of the new top row within `self.rows` for a recenter from
    /// `point_row`, by the height of the rows. `None` when that is no later
    /// start than the current one.
    fn measured_recenter_top_row(&self, point_row: usize, lines_above_point: i64) -> Option<usize> {
        let line_height = self
            .default_line_height
            .unwrap_or(self.rows[point_row].height);
        let half_window = HalfWindow::new(
            self.text_area_bottom.saturating_sub(self.text_area_top),
            line_height,
        )
        .filter(|_| !matches!(self.scroll_policy, ScrollPolicy::Unlimited));
        let Some(half_window) = half_window else {
            let top_row = point_row as i64 - lines_above_point;
            return (top_row > 0).then_some(top_row as usize);
        };
        let top_row = half_window.top_row(
            self.rows,
            point_row,
            layout_i64_char_pos_to_lisp_char_pos(self.point_charpos),
            |start| {
                self.buf_access
                    .begins_a_line(crate::coords::lisp_char_pos_to_layout_i64(start))
            },
        );
        (top_row > 0).then_some(top_row)
    }

    fn row_of(&self, point: LispCharPos1) -> Option<usize> {
        if self.point_row_missing {
            return None;
        }
        self.rows.iter().position(|row| {
            row.start_buffer_pos
                .zip(row.end_buffer_pos)
                .is_some_and(|(start, end)| start <= point && point <= end)
        })
    }

    /// The row of a cut line whose hidden rest holds `point`.
    fn cut_row_of(&self, point: LispCharPos1) -> Option<usize> {
        self.rows.iter().position(|row| {
            row.end_buffer_pos
                .zip(row.truncated_end_buffer_pos)
                .is_some_and(|(shown, end)| shown < point && point <= end)
        })
    }

    /// Whether the start was to put point in the middle, and a layout moves it
    /// down because the rows between them are taller or point's lines shorter
    /// than counted.
    pub(crate) fn recentered_start_moves(&self) -> bool {
        self.start_recentered
            && !matches!(self.scroll_policy, ScrollPolicy::Unlimited)
            && self
                .row_of(layout_i64_char_pos_to_lisp_char_pos(self.point_charpos))
                .is_some_and(|row| self.measured_recenter_top_row(row, 0).is_some())
    }

    /// A later start when taller rows, such as lines with an image, or rows of
    /// strings pushed point down from the place that the start was chosen for by
    /// counting lines. Point that is still below the window needs more than one
    /// step, or gets its line to the top when no row above it offers a start.
    fn start_centering_by_height(
        &self,
        point: LispCharPos1,
        point_beyond_visible_span: bool,
    ) -> Option<i64> {
        if !self.start_recentered {
            return None;
        }
        let to_bottom = matches!(self.scroll_policy, ScrollPolicy::Unlimited);
        let middle = self.text_area_top.saturating_add(self.text_area_bottom) / 2;
        let top_row = match self.row_of(point) {
            Some(row) if !to_bottom => self.measured_recenter_top_row(row, 0)?,
            None if point_beyond_visible_span && to_bottom => self.rows_to_point_below(),
            None if point_beyond_visible_span => self
                .rows
                .iter()
                .rposition(|row| row.y <= middle)
                .unwrap_or(0)
                .max(1),
            _ => return None,
        };
        self.rows
            .get(top_row.min(self.rows.len()).checked_sub(1)?..)?
            .iter()
            .filter_map(row_next_window_start_charpos)
            .find(|start| *start > self.window_start)
            .filter(|start| *start <= self.point_charpos)
            .or_else(|| {
                let line_above = |lines| {
                    line_start_above(
                        self.point_charpos,
                        lines,
                        self.accessible_start,
                        self.buf_access,
                    )
                };
                let line = Some(line_above(0))
                    .filter(|&line| line < self.accessible_end)
                    .unwrap_or_else(|| line_above(1));
                (point_beyond_visible_span && line > self.window_start).then_some(line)
            })
    }

    /// Rows that bring point up from below the last row, judging by the lines
    /// between them. A few at most: hidden text has more lines than rows.
    fn rows_to_point_below(&self) -> usize {
        const MAX_ROWS: i64 = 4;
        let first_hidden = self
            .rows
            .iter()
            .rev()
            .find_map(|row| row.truncated_end_buffer_pos.or(row.end_buffer_pos))
            .map_or(self.point_charpos, LispCharPos1::as_i64);
        let (lines, _) =
            count_lines_bounded(first_hidden, self.point_charpos, MAX_ROWS, self.buf_access);
        let by_lines = lines.saturating_add(1).min(MAX_ROWS) as usize;
        by_lines.max(self.rows_of_a_long_line_to(first_hidden))
    }

    /// Half the rows between FIRST_HIDDEN and point, when a line there needs
    /// many: a prefix or wide characters leave room for less text in a row than
    /// the count behind the start assumed. The rows below can hold more text
    /// than the ones measured, and point is to end up at the bottom.
    fn rows_of_a_long_line_to(&self, first_hidden: i64) -> usize {
        if !self.hidden_text_must_wrap(first_hidden, self.buf_access)
            || self
                .buf_access
                .forward_scroll_measurement(first_hidden, self.point_charpos)
                == ForwardScrollMeasurement::DisplayRowsRequired
        {
            return 0;
        }
        let chars_in_a_row = self
            .rows
            .iter()
            .filter_map(|row| {
                Some(row.end_buffer_pos?.as_i64() - row.start_buffer_pos?.as_i64() + 1)
            })
            .max()
            .unwrap_or(0)
            .max(1);
        let rows = (self.point_charpos - first_hidden) / chars_in_a_row / 2;
        usize::try_from(rows)
            .unwrap_or(0)
            .min(self.rows_shown_whole(self.rows))
    }

    /// Whether the text between the laid-out rows and point holds a line too
    /// long for one row. Its newlines then undercount its rows, and scrolling by
    /// that count would lay the window out again for every row or two on the way
    /// to point. GNU's `move_it_to` (src/xdisp.c:19437-19441) counts the rows.
    fn hidden_text_must_wrap(&self, first_hidden: i64, text: &(impl LineText + ?Sized)) -> bool {
        if self.wrap_mode != LineWrapMode::Wrap || self.scroll_policy.search_limit_lines() == 0 {
            return false;
        }
        let Some(columns) = self
            .text_columns
            .and_then(|columns| i64::try_from(columns).ok())
        else {
            return false;
        };
        let end = text.charpos_to_bytepos(self.point_charpos);
        let mut start = text.charpos_to_bytepos(first_hidden);
        while end - start > columns {
            let (next, newlines) = text.after_nth_newline(start, end, 1);
            let line_end = if newlines == 1 { next - 1 } else { end };
            if line_end - start > columns
                && text.bytepos_to_charpos(line_end) - text.bytepos_to_charpos(start) > columns
            {
                return true;
            }
            if newlines == 0 {
                return false;
            }
            start = next;
        }
        false
    }

    fn scroll_down_from_available_rows(
        &self,
        point_lisp: LispCharPos1,
        visible_end_lisp: Option<LispCharPos1>,
        point_beyond_visible_span: bool,
        text: &(impl LineText + ?Sized),
    ) -> ViewportDecision {
        // GNU measures display height, including rows entirely produced by a
        // string. Buffer anchors say where a later walk can resume; they do
        // not say how many display rows are visible. Keep those two measures
        // separate or a before-string at BOL spuriously shrinks the viewport.
        // A row that was only begun below the window counts as hidden text.
        let laid_out = self
            .rows
            .iter()
            .rposition(|row| row.end_buffer_pos.is_some() || row.y < self.text_area_bottom)
            .map_or(0, |last| last + 1);
        let laid_out_rows = laid_out as i64;
        // Which display row point landed on. Inside the laid-out rows this is
        // exact — it accounts for wrapped lines and for text the display hides.
        // Below them nothing was measured, so estimate one row per newline.
        let point_row_in_rows = self
            .row_of(point_lisp)
            .or_else(|| self.cut_row_of(point_lisp));
        let suspended_margin = !self.visible_point_keeps_margin && !self.scroll_margin.is_zero();
        if suspended_margin
            && point_row_in_rows.is_some_and(|row| {
                let row = &self.rows[row];
                row.y.saturating_add(row.height) <= self.text_area_bottom
            })
        {
            return ViewportDecision::Keep;
        }
        // Point on a cut-off last row may be fine. From further down it comes
        // up to the last whole one (GNU `partial_line_height`).
        let window_rows = if point_row_in_rows.is_none() && point_beyond_visible_span {
            self.rows_shown_whole(self.rows)
        } else {
            self.window_row_capacity()
        };
        let bottom_row = self.last_row_for_point(
            window_rows,
            self.tall_point_row_context
                .map(|ctx| ctx.default_line_height),
        );
        let (point_row, bounded) = match point_row_in_rows {
            Some(row) => (row as i64, true),
            None if point_beyond_visible_span => {
                // The rest of a line that is cut off belongs to its row.
                let cut_end = self.rows[..laid_out]
                    .iter()
                    .rfind(|row| row.end_buffer_pos.is_some())
                    .and_then(|row| row.truncated_end_buffer_pos);
                let first_hidden = visible_end_lisp
                    .max(cut_end)
                    .map_or(self.point_charpos, |end| end.as_i64());
                let (extra_lines, bounded) = count_lines_bounded(
                    first_hidden,
                    self.point_charpos,
                    self.scroll_policy.search_limit_lines(),
                    text,
                );
                if bounded && self.hidden_text_must_wrap(first_hidden, text) {
                    return ForwardViewportMeasurement::begin(
                        self.rows,
                        window_rows,
                        crate::buffer_source::window_source::ResolvedWindowStart::from_layout_charpos(
                            self.window_start,
                        ),
                        self.scroll_policy,
                        self.scroll_margin,
                    );
                }
                (laid_out_rows + extra_lines, bounded)
            }
            None => return ViewportDecision::Keep,
        };
        // GNU scrolls a line further for a row that was laid out but cut off
        // (`last_line_misfit`).
        let misfit = i64::from(suspended_margin && point_row_in_rows.is_some());
        let dy = point_row - bottom_row + misfit;
        if dy <= 0 {
            return ViewportDecision::Keep;
        }

        let advance = |lines: i64| {
            let start = next_window_start_from_visible_rows(self.rows, self.window_start, lines)?;
            // Rows below the window were never laid out; walk the remainder in
            // buffer lines. Under-shooting is safe — the retry runs again.
            let scrollable_rows = scrollable_row_count(self.rows, self.window_start);
            let unsatisfied = lines - scrollable_rows.min(lines);
            Some(line_start_below(
                start,
                unsatisfied,
                self.accessible_end,
                text,
            ))
        };

        let commit = |window_start: i64| ViewportDecision::Commit {
            window_start:
                crate::buffer_source::window_source::ResolvedWindowStart::from_layout_charpos(
                    window_start,
                ),
        };
        match self
            .scroll_policy
            .forward_scroll(dy, bounded, window_rows, self.scroll_margin)
        {
            ForwardScroll::Advance { lines } => {
                advance(lines).map_or(ViewportDecision::Keep, commit)
            }
            // GNU `recenter:` moves back from point by DISPLAY rows
            // (`move_it_vertically_backward`, src/xdisp.c:21128-21223).
            ForwardScroll::Recenter { lines_above_point } => {
                // A start that does not recenter still has to make progress,
                // as the measured display-row scroll does.
                let progress = advance(dy);
                let place_relative_to_point = ViewportDecision::PlaceRelativeToPoint {
                    lines_above_point,
                    fallback_window_start:
                        crate::buffer_source::window_source::ResolvedWindowStart::from_layout_charpos(
                            progress.unwrap_or(self.window_start),
                        ),
                };
                if let Some(row) = point_row_in_rows {
                    // Point's row was measured, so walk back across `self.rows`
                    // by display height (`window_box_height / 2` with GNU's
                    // 2/3-row-height threshold, src/xdisp.c:21208, 11386-11433).
                    // String-only rows occupy vertical space like any other row.
                    let Some(top_row) = self.measured_recenter_top_row(row, lines_above_point)
                    else {
                        return progress.map_or(ViewportDecision::Keep, commit);
                    };
                    // The walk resumes where the row above the new top row
                    // ends. A row that does not pass the start, such as a
                    // before-string row at the start, cannot be committed.
                    return row_next_window_start_charpos(&self.rows[top_row - 1])
                        .filter(|&start| start > self.window_start)
                        .map_or(place_relative_to_point, commit);
                }
                // Point is below the measured rows.
                match self.wrap_mode {
                    // Truncated lines never wrap (and `forward_measurement`
                    // already ruled out intervening display/invisible folds),
                    // matching GNU's truncated fast path (src/xdisp.c:21210-21221).
                    LineWrapMode::Truncate => Some(line_start_above(
                        self.point_charpos,
                        lines_above_point,
                        self.accessible_start,
                        text,
                    ))
                    .filter(|&start| start > self.window_start)
                    .map_or(place_relative_to_point, commit),
                    // Wrapped lines (including 2-row wrapped lines in odd-height
                    // windows, mixed prose, and long jumps) can advance past
                    // `window_start` under buffer-line arithmetic while still
                    // landing point at the bottom or off-screen. Always move
                    // backward by display rows as GNU `move_it_vertically_backward`
                    // does (src/xdisp.c:21223).
                    LineWrapMode::Wrap => place_relative_to_point,
                }
            }
        }
    }
}

impl TextWindowFinishRequest {
    pub(crate) fn new(
        cell_origin: CellOrigin,
        regions: PresentedWindowRegions,
        mode_line_height: i64,
        header_line_height: i64,
        tab_line_height: i64,
    ) -> Self {
        Self {
            cell_origin,
            regions,
            mode_line_height,
            header_line_height,
            tab_line_height,
        }
    }

    pub(crate) fn finish_and_snapshot(
        self,
        state: TextWindowFinishState<'_>,
    ) -> TextWindowFinishOutput {
        let snapshot = state.finish_snapshot(
            self.cell_origin,
            self.regions,
            self.mode_line_height,
            self.header_line_height,
            self.tab_line_height,
        );
        TextWindowFinishOutput { snapshot }
    }
}

impl TextWindowVisibilityRetryOutcome {
    pub(crate) fn semantic_window_start(&self) -> i64 {
        self.start.semantic_window_start()
    }

    pub(crate) fn visible_end_lisp(&self) -> Option<LispCharPos1> {
        self.visible_end_lisp
    }

    pub(crate) fn point_beyond_visible_span(&self) -> bool {
        self.point_beyond_visible_span
    }

    pub(crate) fn forced_start_point_target(&self) -> Option<ForcedStartPointTarget> {
        self.forced_start_point_target
    }

    pub(crate) fn forced_start_whole_row_target(&self) -> Option<ForcedStartPointTarget> {
        self.forced_start_whole_row_target
    }

    pub(crate) fn scroll_down_window_start(&self) -> Option<i64> {
        match self.scroll_down {
            ViewportDecision::Commit { window_start } => Some(window_start.get()),
            // A forced start never resolves the placement; its fallback still
            // says point is below the window, so point moves into it.
            ViewportDecision::PlaceRelativeToPoint {
                fallback_window_start,
                ..
            } => Some(fallback_window_start.get()),
            ViewportDecision::Keep | ViewportDecision::NeedMoreMeasurement(_) => None,
        }
    }

    pub(crate) fn viewport_decision(&self) -> ViewportDecision {
        self.scroll_down.clone()
    }

    pub(crate) fn start(&self) -> ViewportAttemptStart {
        self.start
    }

    pub(crate) fn point_row_window_start(&self) -> Option<i64> {
        self.point_row_window_start
    }

    pub(crate) fn point_line_window_start(&self) -> Option<i64> {
        self.point_line_window_start
    }

    pub(crate) fn retry_window_start(&self) -> Option<i64> {
        self.scroll_down_window_start()
            .or(self.point_row_window_start)
            .or(self.point_line_window_start)
    }
}

/// GNU `row_containing_pos (w, alt_pt, w->desired_matrix->rows, NULL, 0)`
/// (`src/xdisp.c:20797-20798, 22445-22515, 24941-25021`) on laid-out text rows.
///
/// Rejects partially visible rows (`row.y + row.height > text_area_bottom`,
/// matching GNU `MATRIX_ROW_BOTTOM_Y (row) > last_y`) and skips non-buffer
/// overlay string rows when
/// `alt_pt == end` so the subsequent buffer row owns the anchor.
fn row_containing_pos_for_force_start(
    rows: &[DisplayRowSnapshot],
    text_area_bottom: i64,
    alt_pt: LispCharPos1,
) -> Option<&DisplayRowSnapshot> {
    for (idx, row) in rows.iter().enumerate() {
        if row.y.saturating_add(row.height) > text_area_bottom {
            return None;
        }
        let Some(start) = row.start_buffer_pos else {
            continue;
        };
        let Some(end) = row.truncated_end_buffer_pos.or(row.end_buffer_pos) else {
            continue;
        };
        if alt_pt < start || alt_pt > end {
            continue;
        }
        if alt_pt == end
            && row.end_source.is_overlay_string()
            && rows
                .get(idx + 1)
                .and_then(|next| next.start_buffer_pos)
                .is_some_and(|next_start| next_start <= alt_pt)
        {
            continue;
        }
        return Some(row);
    }
    None
}

/// GNU `redisplay_window` `force_start` point target (`src/xdisp.c:3522-3523,
/// 20774-20804, 20866-20872`): when `w->cursor.vpos < 0` on a forced window
/// start, if `invisible_alt_pt` is `Some(alt_pt)` and lies on a fully visible
/// row `r`, use `new_vpos = MATRIX_ROW_BOTTOM_Y (r)`; otherwise fall back to
/// `new_vpos = window_box_height (w) / 2` (excluding header/tab/mode lines).
/// Walk from the first text row while `MATRIX_ROW_BOTTOM_Y (row) < new_vpos`
/// and move point to `MATRIX_ROW_START_CHARPOS (row)`.
pub(crate) fn forced_start_point_target_from_rows(
    rows: &[DisplayRowSnapshot],
    text_area_top: i64,
    text_area_bottom: i64,
    invisible_alt_pt: Option<LispCharPos1>,
) -> Option<ForcedStartPointTarget> {
    let text_area_height = text_area_bottom.saturating_sub(text_area_top);
    let new_vpos = invisible_alt_pt
        .and_then(|alt_pt| row_containing_pos_for_force_start(rows, text_area_bottom, alt_pt))
        .map(|row| row.y.saturating_add(row.height))
        .unwrap_or(text_area_height / 2);
    forced_start_point_target_at(rows, text_area_bottom, new_vpos)
}

/// The first row that ends at NEW_VPOS or below.
fn forced_start_point_target_at(
    rows: &[DisplayRowSnapshot],
    text_area_bottom: i64,
    new_vpos: i64,
) -> Option<ForcedStartPointTarget> {
    if rows.is_empty() {
        return None;
    }
    let mut idx = 0usize;
    while idx + 1 < rows.len() && rows[idx].y.saturating_add(rows[idx].height) < new_vpos {
        idx += 1;
    }
    let (matched_idx, start_pos) = rows
        .get(idx)
        .and_then(|row| row.start_buffer_pos.map(|pos| (idx, pos)))
        .or_else(|| {
            rows[..=idx]
                .iter()
                .enumerate()
                .rev()
                .find_map(|(row_idx, row)| row.start_buffer_pos.map(|pos| (row_idx, pos)))
        })
        .or_else(|| {
            rows.iter()
                .enumerate()
                .find_map(|(row_idx, row)| row.start_buffer_pos.map(|pos| (row_idx, pos)))
        })?;
    let row = &rows[matched_idx];
    Some(ForcedStartPointTarget {
        charpos: crate::coords::lisp_char_pos_to_layout_i64(start_pos),
        body_row_idx: matched_idx,
        row_fully_visible: row.y.saturating_add(row.height) <= text_area_bottom,
    })
}

#[cfg(test)]
#[path = "display_text_window_row_lifecycle/tests/display_text_window_row_lifecycle_test.rs"]
mod tests;
