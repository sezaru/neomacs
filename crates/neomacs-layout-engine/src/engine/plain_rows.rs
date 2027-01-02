//! Row geometry for screen lines that need no display iterator.
//!
//! GNU's `move_it_by_lines` and `window_text_pixel_size` run the display
//! iterator with no glyph row, so moving over or measuring a short line costs
//! a few microseconds. The canonical query lays the window out. When a run of
//! buffer lines holds nothing but printable ASCII and tabs, fits the width it
//! is given or wraps, and carries nothing that adds, hides or replaces text, its
//! geometry follows from the font metrics alone. That includes characters of
//! other scripts which the font has and nothing composes. Anything else is left
//! to the canonical layout.

use super::{LayoutEngine, ParkedGuiFrameFonts, scroll_coverage};
use crate::buffer_source::window_geometry::line_number_field_columns;
use crate::composition::base_width_cols;
use crate::display_row::builder::{
    DisplayRowPosition, DisplayRowVerticalMetrics, DisplayTabPolicy,
};
use crate::display_row::face_environment::FrameFaces;
use crate::display_row::face_state::{
    DisplayRowMeasurementMode, gui_face_space_width, resolve_gui_ascii_face_metrics,
    resolve_gui_char_metrics,
};
use crate::display_row::geometry::CurrentDisplayRowMetrics;
use crate::display_row::walk_state::LineNumberTextPrefixFace;
use crate::display_spec::parse_display_fringe_layout;
use crate::font::metrics::{FontMetricsService, FrameCellGeometry};
use crate::neovm_bridge::{
    BorrowedLayoutBuffer, FaceResolver, LayoutVar, OrderedFaceSources, ResolvedFace,
    RustBufferAccess, effective_wrap_mode, live_display_table, resolve_single_layout_var,
};
use crate::types::{DisplayLineNumbersMode, LineWrapMode};
use neomacs_display_protocol::face::BasicFaceId;
use neomacs_display_protocol::types::{DisplayWindowId, FaceId};
use neovm_core::buffer::{Buffer, BufferId, CharPos0, CharRange, EmacsBytePos, EmacsByteRange};
use neovm_core::emacs_core::eval::VariableView;
use neovm_core::emacs_core::intern::WellKnown;
use neovm_core::emacs_core::invisibility::{Invisibility, text_prop_means_invisible};
use neovm_core::emacs_core::xdisp::{ProbeRow, RedisplayFontificationRequest};
use neovm_core::emacs_core::{Context, Value};
use neovm_core::window::{
    DisplayFrameExt, DisplayFrameManagerExt, DisplayPointRole, DisplayPointSnapshot,
    DisplayRowEndSource, DisplayRowLeadingSkip, DisplayRowSnapshot, FrameDivider, FrameId,
    FrameParam, PresentedBodyRowSnapshot, SnapshotContentKind, Window, WindowChromeLine,
    WindowChromePresence, WindowDisplaySnapshot, WindowId, WindowLayoutQuery,
    WindowLayoutQueryScope,
};

/// Text properties besides `face` that can change what a line shows, how wide
/// or tall it is, or which font draws it.
const HAZARD_TEXT_PROPERTIES: &[&WellKnown] = &[
    &crate::fixed_symbols::COMPOSITION,
    &crate::fixed_symbols::LINE_HEIGHT,
    &crate::fixed_symbols::LINE_SPACING,
    &crate::fixed_symbols::CHARSET,
];

/// Text properties that the rows can follow where the text has them itself.
const FOLLOWED_TEXT_PROPERTIES: &[&WellKnown] = &[
    &crate::fixed_symbols::DISPLAY,
    &crate::fixed_symbols::INVISIBLE,
    &crate::fixed_symbols::LINE_PREFIX,
    &crate::fixed_symbols::WRAP_PREFIX,
];

const HAZARD_OVERLAY_PROPERTIES: &[&WellKnown] = &[
    &crate::fixed_symbols::DISPLAY,
    &crate::fixed_symbols::LINE_PREFIX,
    &crate::fixed_symbols::WRAP_PREFIX,
    &crate::fixed_symbols::LINE_HEIGHT,
    &crate::fixed_symbols::LINE_SPACING,
    &crate::fixed_symbols::CHARSET,
];

fn is_nil_or_zero_spacing(value: Option<Value>) -> bool {
    match value {
        None => true,
        Some(v) if v.is_nil() => true,
        Some(v) if v.as_fixnum() == Some(0) => true,
        Some(v) if v.as_float() == Some(0.0) => true,
        _ => false,
    }
}

/// Whether `table` maps every one of `chars` to `nil`, looking at its runs of
/// equal entries and not at every character.
fn char_table_is_nil_over(
    table: Value,
    chars: std::ops::RangeInclusive<i64>,
    symbol_mode: neovm_core::tagged::SymbolMode,
) -> bool {
    if table.is_nil() {
        return true;
    }
    if !table.is_char_table() {
        return false;
    }
    let mut ch = *chars.start();
    while ch <= *chars.end() {
        match neovm_core::emacs_core::chartable::char_table_ref_and_range_with_symbols(
            &table,
            ch,
            symbol_mode,
        ) {
            Ok((val, _range_start, range_end)) if val.is_nil() && range_end >= ch => {
                ch = range_end.saturating_add(1);
            }
            _ => return false,
        }
    }
    true
}

/// Whether the display table in effect changes none of `chars`.
pub(super) fn display_table_keeps(
    buffer: &Buffer,
    window_table: Value,
    vars: VariableView<'_>,
    symbol_mode: neovm_core::tagged::SymbolMode,
    chars: std::ops::RangeInclusive<i64>,
) -> bool {
    live_display_table(buffer, vars, Some(window_table))
        .is_none_or(|table| char_table_is_nil_over(table.value(), chars, symbol_mode))
}

/// Whether `composition-function-table` has no rule for any of `chars`.
fn no_automatic_compositions(
    buffer: &Buffer,
    vars: VariableView<'_>,
    symbol_mode: neovm_core::tagged::SymbolMode,
    mut chars: impl Iterator<Item = std::ops::RangeInclusive<i64>>,
) -> bool {
    if !buffer.get_multibyte() {
        return true;
    }
    let auto_mode = resolve_single_layout_var(buffer, vars, LayoutVar::AutoCompositionMode);
    let auto_fn = resolve_single_layout_var(buffer, vars, LayoutVar::AutoCompositionFunction);
    if crate::neovm_bridge::AutoCompositionPolicy::from_vars(auto_mode, auto_fn)
        != crate::neovm_bridge::AutoCompositionPolicy::Active
    {
        return true;
    }
    let Some(table) = vars.value_in_buffer(
        Some(buffer),
        crate::fixed_symbols::COMPOSITION_FUNCTION_TABLE.id(),
    ) else {
        return true;
    };
    chars.all(|chars| char_table_is_nil_over(table, chars, symbol_mode))
}

/// Whether `glyphless-char-display` changes none of `chars`.
fn no_glyphless_overrides(
    buffer: &Buffer,
    vars: VariableView<'_>,
    symbol_mode: neovm_core::tagged::SymbolMode,
    mut chars: impl Iterator<Item = std::ops::RangeInclusive<i64>>,
) -> bool {
    let Some(table) = resolve_single_layout_var(buffer, vars, LayoutVar::GlyphlessCharDisplay)
    else {
        return true;
    };
    chars.all(|chars| char_table_is_nil_over(table, chars, symbol_mode))
}

/// The text of BUFFER if it is one line of printable ASCII without text
/// properties, and no table shows such characters as something else.
pub(super) fn plain_line_text(
    evaluator: &Context,
    buffer: &Buffer,
    window: &Window,
) -> Option<String> {
    let range = buffer.accessible_emacs_byte_range();
    if range.is_empty() || range.end().get() - range.start().get() > 1000 {
        return None;
    }
    if !buffer.text_props_is_empty() || !buffer.overlays().is_empty() {
        return None;
    }
    let Window::Leaf { display, .. } = window else {
        return None;
    };
    let vars = evaluator.variables();
    let symbol_mode = evaluator.symbol_mode();
    let chars = 0x20..=0x7E;
    if !display_table_keeps(buffer, display.display_table, vars, symbol_mode, chars)
        || !no_automatic_compositions(buffer, vars, symbol_mode, std::iter::once(0x20..=0x7E))
        || !no_glyphless_overrides(buffer, vars, symbol_mode, std::iter::once(0x20..=0x7E))
    {
        return None;
    }
    let mut text = Vec::new();
    buffer.copy_emacs_byte_range_to(range, &mut text);
    text.iter()
        .all(|byte| (0x20..=0x7E).contains(byte))
        .then(|| String::from_utf8(text).ok())?
}

/// Whether nothing in the settings of `buffer`, its window and its frame
/// changes the geometry or the glyphs of plain lines, which hold `others`
/// besides ASCII. Faces, text properties, overlays and fontification are the
/// caller's to check.
fn buffer_shows_text_plainly(
    evaluator: &Context,
    frame_id: FrameId,
    window: &Window,
    buffer: &Buffer,
    with_tabs: bool,
    others: &[char],
) -> bool {
    let Window::Leaf {
        bounds,
        vscroll,
        display,
        ..
    } = window
    else {
        return false;
    };
    let vars = evaluator.variables();
    let symbol_mode = evaluator.symbol_mode();
    let unset = |var| resolve_single_layout_var(buffer, vars, var).is_none_or(|v| v.is_nil());
    let blanks = if with_tabs { 0x09..=0x0A } else { 0x0A..=0x0A };
    let shown = || {
        let others = others.iter().map(|&ch| i64::from(u32::from(ch)));
        std::iter::once(0x20..=0x7E).chain(others.map(|ch| ch..=ch))
    };
    std::iter::once(blanks)
        .chain(shown())
        .all(|chars| display_table_keeps(buffer, display.display_table, vars, symbol_mode, chars))
        && *vscroll == 0
        && bounds.height > 0.0
        && evaluator
            .frame_manager()
            .get(frame_id)
            .is_some_and(|frame| {
                is_nil_or_zero_spacing(frame.known_parameter(FrameParam::LineSpacing))
            })
        && scroll_coverage::inactive_overlay_arrows(evaluator, Some(buffer.id()))
        && unset(LayoutVar::SelectiveDisplay)
        && unset(LayoutVar::LinePrefix)
        && unset(LayoutVar::WrapPrefix)
        && is_nil_or_zero_spacing(
            resolve_single_layout_var(buffer, vars, LayoutVar::LineSpacing)
                .or_else(|| vars.value_in_buffer(Some(buffer), LayoutVar::LineSpacing.sym_id())),
        )
        && unset(LayoutVar::DefaultTextProperties)
        && no_automatic_compositions(buffer, vars, symbol_mode, shown())
        && no_glyphless_overrides(buffer, vars, symbol_mode, shown())
}

fn overline_margin(buffer: &Buffer, vars: VariableView<'_>) -> crate::types::OverlineMargin {
    crate::types::OverlineMargin::from_gnu(
        resolve_single_layout_var(buffer, vars, LayoutVar::OverlineMargin)
            .or_else(|| vars.value_in_buffer(Some(buffer), LayoutVar::OverlineMargin.sym_id()))
            .and_then(|v| v.as_fixnum())
            .unwrap_or(2),
    )
}

/// Characters outside ASCII that a row shows one by one from left to right, one
/// column wide: letters, punctuation, arrows and symbols. The spaces and hyphens
/// that `nobreak-char-display` highlights are not among them.
const LONE_CHARS: [std::ops::RangeInclusive<char>; 13] = [
    '\u{a1}'..='\u{ac}',
    '\u{ae}'..='\u{2ff}',
    '\u{37a}'..='\u{3ff}',
    '\u{400}'..='\u{481}',
    '\u{48a}'..='\u{52f}',
    '\u{1e00}'..='\u{1eff}',
    '\u{2012}'..='\u{2027}',
    '\u{2030}'..='\u{205e}',
    '\u{2070}'..='\u{209c}',
    '\u{20a0}'..='\u{20bf}',
    '\u{2100}'..='\u{218b}',
    '\u{2190}'..='\u{23ff}',
    '\u{2460}'..='\u{2bff}',
];

fn is_lone_char(ch: char) -> bool {
    LONE_CHARS.iter().any(|range| range.contains(&ch)) && base_width_cols(ch) == 1
}

/// Puts the characters of a text together from its bytes.
#[derive(Default)]
struct CharBytes {
    code: u32,
    missing: u8,
}

impl CharBytes {
    /// Take a byte outside ASCII. The character it completes, when it is one
    /// that lines can hold.
    fn push(&mut self, byte: u8) -> Result<Option<char>, ()> {
        match byte {
            0x80..=0xBF if self.missing > 0 => {
                self.code = self.code << 6 | u32::from(byte & 0x3F);
                self.missing -= 1;
            }
            0xC2..=0xDF => (self.code, self.missing) = (u32::from(byte & 0x1F), 1),
            0xE0..=0xEF => (self.code, self.missing) = (u32::from(byte & 0x0F), 2),
            _ => return Err(()),
        }
        if self.missing > 0 {
            return Ok(None);
        }
        char::from_u32(self.code).map(Some).ok_or(())
    }
}

/// How one face draws a character outside ASCII.
#[derive(Clone, Copy, PartialEq)]
struct LoneGlyph {
    ch: char,
    advance: f32,
    vertical: DisplayRowVerticalMetrics,
}

/// How one face draws plain text.
struct PlainRunFace {
    ascii_widths: [f32; 128],
    /// The characters outside ASCII whose font is certain.
    others: Vec<LoneGlyph>,
    vertical: DisplayRowVerticalMetrics,
    /// GNU gives a newline and a tab the font's own height, without the room
    /// that an overline takes above a character.
    blank: DisplayRowVerticalMetrics,
    char_width: f32,
    space_width: f32,
}

impl PlainRunFace {
    fn measure(
        service: &mut FontMetricsService,
        face_id: FaceId,
        face: &ResolvedFace,
        frame_char_width: f32,
        overline_margin: crate::types::OverlineMargin,
        with_tabs: bool,
        others: &[char],
    ) -> Option<Self> {
        // A box with lines inside its characters takes no room.
        let box_takes_room = face.box_type != 0
            && (face.box_line_width.horizontal_gnu_value() > 0
                || face.box_line_width.vertical_gnu_value() > 0);
        if box_takes_room || face.preferred_charset.is_some() {
            return None;
        }
        let metrics = resolve_gui_ascii_face_metrics(
            service,
            face_id,
            face,
            DisplayRowMeasurementMode::ConcreteFont,
            overline_margin,
        )?;
        let char_width = if face_id == FaceId::from(BasicFaceId::Default) || face.frame_font {
            frame_char_width
        } else {
            metrics.ascii_widths[b' ' as usize].max(1.0)
        };
        let vertical = metrics.vertical?;
        let blank = if face.overline {
            resolve_gui_ascii_face_metrics(
                service,
                face_id,
                face,
                DisplayRowMeasurementMode::ConcreteFont,
                crate::types::OverlineMargin::ZERO,
            )?
            .vertical?
        } else {
            vertical
        };
        let others = others
            .iter()
            .filter_map(|&ch| {
                let (width, vertical) =
                    resolve_gui_char_metrics(service, face_id, face, ch, overline_margin)?;
                Some(LoneGlyph {
                    ch,
                    advance: DisplayRowMeasurementMode::ConcreteFont.resolve_ascii_byte_advance_px(
                        width,
                        frame_char_width.max(char_width),
                        char_width,
                    ),
                    vertical,
                })
            })
            .collect();
        Some(Self {
            ascii_widths: metrics.ascii_widths,
            others,
            vertical,
            blank,
            char_width,
            space_width: if with_tabs {
                gui_face_space_width(service, face_id, face)
                    .unwrap_or(metrics.ascii_widths[usize::from(b' ')])
            } else {
                0.0
            },
        })
    }

    fn same_metrics(&self, other: &Self) -> bool {
        self.ascii_widths == other.ascii_widths
            && self.others == other.others
            && self.vertical == other.vertical
            && self.char_width == other.char_width
    }

    fn lone_glyph(&self, ch: char) -> Option<LoneGlyph> {
        self.others.iter().copied().find(|glyph| glyph.ch == ch)
    }
}

/// Rows of plain text, built run by run.
/// The place of the first row of text, below the tab line and header line and
/// behind the line numbers.
#[derive(Clone, Copy, Default)]
struct RowOrigin {
    row: i64,
    y: f32,
    col: i64,
    x: f32,
}

struct PlainRowWalk {
    rows: Vec<DisplayRowSnapshot>,
    /// Where each character is, as tall as its row. Empty unless the query asks
    /// for columns.
    points: Vec<DisplayPointSnapshot>,
    reached: CharPos0,
    /// The rows are as many as the query wants.
    stopped: bool,
    limits: RowLimits,
    max_width: f32,
    edge: Option<RowEdge>,
    /// Where the edge cut the line the walk is in.
    cut: Option<CharPos0>,
    /// How many characters of a line were prepared for being drawn.
    line_capacity: usize,
    /// The last character on the row.
    row_end: Option<CharPos0>,
    /// The characters of the row, kept for its points and to move the last word
    /// to the next row.
    cells: Vec<Cell>,
    /// Where the row may end instead of at its last character.
    word_break: Option<WordBreak>,
    after_blank: bool,
    has_space: bool,
    leading_skip: DisplayRowLeadingSkip,
    frame_char_width: f32,
    tab_policy: Option<DisplayTabPolicy>,
    line_start: CharPos0,
    row_start: CharPos0,
    origin: RowOrigin,
    y: f32,
    x: f32,
    col: i64,
    with_points: bool,
    metrics: CurrentDisplayRowMetrics,
    /// The metrics of the characters behind the last break.
    word_metrics: CurrentDisplayRowMetrics,
    head: RowHead,
    /// The head of a row whose text has no prefix.
    bare_head: RowHead,
    head_runs: Vec<HeadRun>,
}

/// What a row begins with, in front of its text.
#[derive(Clone, Copy)]
struct RowHead {
    advance: f32,
    columns: i64,
    metrics: CurrentDisplayRowMetrics,
}

/// The heads of the rows that start in a stretch of text.
struct HeadRun {
    end: CharPos0,
    /// Which prefixes the text has.
    prefixes: [Option<usize>; 2],
    line: RowHead,
    wrap: RowHead,
}

/// One character on a row.
#[derive(Clone, Copy)]
struct Cell {
    pos: CharPos0,
    advance: f32,
    columns: i64,
}

#[derive(Clone, Copy)]
struct WordBreak {
    /// The first cell of the next row.
    cell: usize,
    metrics: CurrentDisplayRowMetrics,
}

/// How a line goes on when it reaches the right edge.
#[derive(Clone, Copy)]
struct RowEdge {
    /// The width of a row up to the edge itself.
    width: f32,
    overflow: RowOverflow,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowOverflow {
    /// The rest of the line is not shown.
    Cut,
    Wrap {
        at_words: bool,
    },
}

impl RowEdge {
    fn wraps(self) -> bool {
        self.overflow != RowOverflow::Cut
    }
}

/// A character shown as blank space, by its `display` property.
#[derive(Clone, Copy)]
enum PlainSpace {
    Width(f32),
    /// The space reaches this far behind the start of the text.
    AlignTo(f32),
}

impl PlainSpace {
    fn from_display(value: Value, column_width: f32) -> Option<Self> {
        let items = neovm_core::emacs_core::value::list_to_vec(&value)?;
        let &[space, key, amount] = items.as_slice() else {
            return None;
        };
        let number = |value: Value| {
            let number = match value.as_fixnum() {
                Some(number) => number as f64,
                None if value.is_float() => value.xfloat(),
                None => return None,
            };
            (0.0..10_000.0).contains(&number).then_some(number)
        };
        if space.as_bare_symbol_name() != Some("space") {
            return None;
        }
        let columns = || Some((number(amount)? * f64::from(column_width)) as f32);
        match key.as_bare_symbol_name()? {
            ":width" if amount.is_cons() => {
                let count = number(amount.cons_car())?;
                let unit = match amount.cons_cdr() {
                    unit if unit.is_nil() => 1.0,
                    // The font of such a space is as wide as the frame's.
                    unit if unit.as_bare_symbol_name() == Some("width") => {
                        f64::from(column_width.round().max(1.0))
                    }
                    _ => return None,
                };
                Some(Self::Width((count * unit) as f32))
            }
            ":width" => columns().map(Self::Width),
            ":align-to" => columns().map(Self::AlignTo),
            _ => None,
        }
    }
}

/// Find the characters in `range` shown as blank space. `None` when a `display`
/// property there does something else.
fn plain_spaces(
    buffer: &Buffer,
    range: EmacsByteRange,
    column_width: f32,
    spaces: &mut Vec<(EmacsBytePos, PlainSpace)>,
) -> Option<()> {
    const MANY: usize = 512;
    let display = Value::from_sym_id(crate::fixed_symbols::DISPLAY.id());
    if !buffer.text_props_has_property_anywhere(display) {
        return Some(());
    }
    let value_at = |pos| {
        buffer
            .text_props_get_property_at_emacs_byte_pos(pos, display)
            .filter(|value| !value.is_nil())
    };
    let mut pos = range.start();
    while pos < range.end() {
        let end = buffer
            .text_props_next_single_change_after_emacs_byte_pos_bounded(pos, display, range.end())
            .map_or(range.end(), |change| change.min(range.end()));
        if let Some(value) = value_at(pos) {
            let one_character = end.get() == pos.get() + 1
                && buffer
                    .emacs_byte_at_pos(pos)
                    .is_some_and(|byte| matches!(byte, 0x20..0x7f))
                && (end < range.end()
                    || value_at(end).is_none_or(|next| next.bits() != value.bits()));
            if !one_character || spaces.len() == MANY {
                return None;
            }
            spaces.push((pos, PlainSpace::from_display(value, column_width)?));
        }
        pos = end;
    }
    Some(())
}

/// What ends the rows of a query before its text does.
#[derive(Clone, Copy)]
struct RowLimits {
    count: usize,
    stop_after: Option<CharPos0>,
    y: Option<f32>,
}

impl PlainRowWalk {
    fn new(
        start: CharPos0,
        origin: RowOrigin,
        cell: &crate::font::metrics::FontMetrics,
        lines: &QueryLines,
        limits: RowLimits,
        line_number: Option<DisplayRowVerticalMetrics>,
    ) -> Self {
        let default_height = cell.line_height.max(1.0);
        let mut empty_row =
            CurrentDisplayRowMetrics::new(default_height, cell.ascent.max(0.0).min(default_height));
        if let Some(digits) = line_number {
            empty_row.include_glyph(digits.height_px(), digits.ascent_px());
        }
        let bare_head = RowHead {
            advance: 0.0,
            columns: 0,
            metrics: empty_row,
        };
        Self {
            rows: Vec::with_capacity(4),
            points: Vec::new(),
            reached: start,
            stopped: false,
            limits,
            max_width: lines.max_width - origin.x,
            edge: lines.edge.map(|edge| RowEdge {
                width: edge.width - origin.x,
                ..edge
            }),
            cut: None,
            line_capacity: lines.line_capacity,
            row_end: None,
            cells: Vec::new(),
            word_break: None,
            after_blank: false,
            has_space: false,
            leading_skip: DisplayRowLeadingSkip::None,
            frame_char_width: cell.char_width.max(1.0),
            tab_policy: lines
                .has_tab
                .then(|| DisplayTabPolicy::from_origin_and_tab_width(0.0, lines.tab_width)),
            line_start: start,
            row_start: start,
            origin,
            y: origin.y,
            x: 0.0,
            col: 0,
            metrics: empty_row,
            word_metrics: empty_row,
            head: bare_head,
            bare_head,
            head_runs: Vec::new(),
            with_points: lines.with_points,
        }
    }

    /// Take the prefixes of the rows. `None` when the first one has no room.
    fn set_heads(&mut self, head_runs: Vec<HeadRun>) -> Option<()> {
        self.head_runs = head_runs;
        self.set_head(self.head_at(self.row_start, false)).ok()
    }

    fn head_at(&self, start: CharPos0, wrapped: bool) -> RowHead {
        let run = self.head_runs.partition_point(|run| run.end <= start);
        match self.head_runs.get(run) {
            Some(run) if wrapped => run.wrap,
            Some(run) => run.line,
            None => self.bare_head,
        }
    }

    /// Begin the row with `head`.
    fn set_head(&mut self, head: RowHead) -> Result<(), ()> {
        self.head = head;
        self.x = head.advance;
        self.col = head.columns;
        self.metrics = head.metrics;
        self.word_metrics = head.metrics;
        if head.advance > self.max_width {
            return Err(());
        }
        Ok(())
    }

    fn add_cells_to_head(&mut self) {
        self.x = self
            .cells
            .iter()
            .fold(self.head.advance, |x, cell| x + cell.advance);
        self.col = self.head.columns + self.cells.iter().map(|cell| cell.columns).sum::<i64>();
    }

    fn include_glyph(&mut self, glyph: DisplayRowVerticalMetrics) {
        self.metrics
            .include_glyph(glyph.height_px(), glyph.ascent_px());
        self.word_metrics
            .include_glyph(glyph.height_px(), glyph.ascent_px());
    }

    /// Add the characters of `run`. `None` when a row cannot be told from the
    /// metrics.
    fn measure_run(&mut self, buffer: &Buffer, run: CharRange, face: &PlainRunFace) -> Option<()> {
        let bytes = EmacsByteRange::new(
            buffer.char_pos_to_emacs_byte_pos_clamped(run.start()),
            buffer.char_pos_to_emacs_byte_pos_clamped(run.end()),
        );
        let mode = DisplayRowMeasurementMode::ConcreteFont;
        let fallback_advance = self.frame_char_width.max(face.char_width);
        let keeps_cells = self.with_points || self.wraps();
        let breaks_words = self
            .edge
            .is_some_and(|edge| matches!(edge.overflow, RowOverflow::Wrap { at_words: true }));
        let mut pos = run.start().get();
        let mut included = false;
        let mut other = CharBytes::default();
        let walked = buffer.try_for_each_emacs_byte_range_chunk(bytes, |chunk| {
            for &byte in chunk {
                let lone = match byte {
                    ..0x80 => None,
                    _ => match other.push(byte)? {
                        Some(ch) => Some(face.lone_glyph(ch).ok_or(())?),
                        None => continue,
                    },
                };
                if byte != b'\n' && pos - self.line_start.get() >= self.line_capacity {
                    return Err(());
                }
                if byte == b'\n' {
                    self.end_line(CharPos0::new(pos), DisplayRowEndSource::BufferNewline, face)?;
                    pos += 1;
                    self.start_row(CharPos0::new(pos), false)?;
                    included = false;
                    continue;
                }
                let blank = matches!(byte, b' ' | b'\t');
                if self.after_blank && !blank {
                    self.word_break = Some(WordBreak {
                        cell: self.cells.len(),
                        metrics: self.metrics,
                    });
                    self.word_metrics = self.bare_head.metrics;
                    included = false;
                }
                let (advance, columns, vertical) = match (byte, self.tab_policy) {
                    _ if let Some(glyph) = lone => (glyph.advance, 1, glyph.vertical),
                    (0x20..0x7f, _) => (
                        mode.resolve_ascii_byte_advance_px(
                            face.ascii_widths[usize::from(byte)],
                            fallback_advance,
                            face.char_width,
                        ),
                        1,
                        face.vertical,
                    ),
                    (b'\t', Some(policy)) => {
                        let advance = policy.advance_from(
                            DisplayRowPosition::new(self.x, self.col as usize),
                            face.space_width,
                        );
                        (advance.pixel_width, advance.width_cols as i64, face.blank)
                    }
                    _ => return Err(()),
                };
                let clipped_tab = byte == b'\t'
                    && self
                        .edge
                        .is_some_and(|edge| !edge.wraps() && self.x < edge.width);
                // A word that moves to a row with a wider prefix can fill it.
                while self.x + advance > self.max_width && !clipped_tab {
                    let Some(edge) = self
                        .edge
                        .filter(|edge| !edge.wraps() || self.tab_policy.is_none())
                    else {
                        return Err(());
                    };
                    // The glyph that reaches the edge stays on a cut line.
                    let end = if edge.wraps() {
                        self.x + advance
                    } else {
                        self.x
                    };
                    // A sum of fractions could round to either side.
                    if end != edge.width && (end - edge.width).abs() < 0.01 {
                        return Err(());
                    }
                    if !edge.wraps() {
                        if end >= edge.width {
                            self.cut = Some(CharPos0::new(pos));
                            return Err(());
                        }
                        break;
                    }
                    if end <= edge.width {
                        break;
                    }
                    self.wrap_row(CharPos0::new(pos), breaks_words)?;
                    included = false;
                }
                if blank || !included || lone.is_some() {
                    self.include_glyph(vertical);
                    included = !blank && (included || lone.is_none());
                }
                let at = CharPos0::new(pos);
                if keeps_cells {
                    self.cells.push(Cell {
                        pos: at,
                        advance,
                        columns,
                    });
                }
                self.row_end = Some(at);
                self.after_blank = blank && breaks_words;
                self.x += advance;
                self.col += columns;
                pos += 1;
                self.reached = CharPos0::new(pos);
            }
            Ok(())
        });
        (walked.is_ok() || self.stopped || self.cut.is_some()).then_some(())
    }

    fn add_run(
        &mut self,
        buffer: &Buffer,
        run: CharRange,
        space: Option<PlainSpace>,
        face: &PlainRunFace,
    ) -> Option<()> {
        match space {
            Some(space) => self.add_space(run.start(), space, face),
            None => self.measure_run(buffer, run, face),
        }
    }

    /// Add the character at `pos`, which is shown as `space`.
    fn add_space(&mut self, pos: CharPos0, space: PlainSpace, face: &PlainRunFace) -> Option<()> {
        let advance = match space {
            PlainSpace::Width(width) => width,
            // Such a target counts from the start of the line.
            PlainSpace::AlignTo(_) if self.row_start != self.line_start => return None,
            PlainSpace::AlignTo(target) => (target - self.x).max(0.0),
        };
        // Its columns are counted in characters of its own font.
        if self.x + advance > self.max_width || face.char_width != self.frame_char_width {
            return None;
        }
        self.include_glyph(DisplayRowVerticalMetrics::new(
            face.blank.height_px(),
            face.blank.ascent_px().trunc(),
        ));
        let columns = (advance / self.frame_char_width).ceil() as i64;
        if self.with_points || self.wraps() {
            self.cells.push(Cell {
                pos,
                advance,
                columns,
            });
        }
        self.row_end = Some(pos);
        self.has_space = true;
        if advance <= 0.0 && pos == self.row_start {
            self.leading_skip = DisplayRowLeadingSkip::Invisible;
        }
        self.after_blank = false;
        self.x += advance;
        self.col += columns;
        self.reached = CharPos0::new(pos.get() + 1);
        Some(())
    }

    /// Pass over text that is not shown.
    fn skip_hidden(&mut self, hidden: CharRange) -> Option<()> {
        if hidden.start() == self.row_start {
            self.leading_skip = DisplayRowLeadingSkip::Invisible;
            // Which of two prefixes shows is not worked out here.
            let [before, behind] = [hidden.start(), hidden.end()].map(|pos| {
                let run = self.head_runs.partition_point(|run| run.end <= pos);
                self.head_runs
                    .get(run)
                    .map_or([None; 2], |run| run.prefixes)
            });
            if before != behind {
                return None;
            }
        }
        // Only shown characters count towards the capacity of the line.
        self.line_start = CharPos0::new(self.line_start.get() + hidden.len().get());
        self.reached = hidden.end();
        Some(())
    }

    /// End the row at the newline or the end of the text at `end`.
    fn end_line(
        &mut self,
        end: CharPos0,
        source: DisplayRowEndSource,
        face: &PlainRunFace,
    ) -> Result<(), ()> {
        if self.cut.take().is_some() {
            let last = self.row_end.ok_or(())?;
            self.push_row(last, DisplayRowEndSource::Buffer);
            let row = self.rows.last_mut().expect("the row just ended");
            row.truncated_end_buffer_pos = Some(end.to_lisp());
            self.begin_row();
            return Ok(());
        }
        // The place behind the text could need a row of its own.
        let room = match self.edge {
            Some(edge) if !edge.wraps() => f32::INFINITY,
            _ => self.max_width,
        };
        if self.x > room {
            return Err(());
        }
        if source == DisplayRowEndSource::BufferNewline {
            self.include_glyph(face.blank);
        }
        let sticks_out = self
            .edge
            .is_some_and(|edge| !edge.wraps() && self.x > edge.width);
        self.push_row(end, source);
        let row = self.rows.last_mut().expect("the row just ended");
        if sticks_out {
            row.truncated_end_buffer_pos = Some(end.to_lisp());
        }
        if self.with_points {
            self.points.push(DisplayPointSnapshot {
                buffer_pos: end.to_lisp(),
                role: DisplayPointRole::InsertionBoundary,
                x: row.end_x,
                y: row.y,
                width: face.char_width.round() as i64,
                height: row.height,
                row: row.row,
                col: row.end_col,
            });
        }
        self.begin_row();
        Ok(())
    }

    fn begin_row(&mut self) {
        self.cells.clear();
        self.row_end = None;
        self.word_break = None;
        self.after_blank = false;
        self.has_space = false;
        self.leading_skip = DisplayRowLeadingSkip::None;
    }

    fn wraps(&self) -> bool {
        self.edge.is_some_and(RowEdge::wraps)
    }

    /// Where to go on after the run ending at `run_end`: behind it, or at the
    /// end of the line when the edge cut the line.
    fn next_run(&self, buffer: &Buffer, run_end: CharPos0, lines: &QueryLines) -> CharPos0 {
        let Some(cut) = self.cut else {
            return run_end;
        };
        let mut from = buffer.char_pos_to_emacs_byte_pos_clamped(cut);
        loop {
            let end = line_end(buffer, from, lines.range.end());
            match lines.hidden.iter().find(|hidden| holds(hidden, end)) {
                Some(hidden) => from = hidden.end(),
                None => return buffer.emacs_byte_pos_to_char_pos_clamped(end),
            }
        }
    }

    /// Begin the next row at `start`, unless the query has all its rows.
    fn start_row(&mut self, start: CharPos0, wrapped: bool) -> Result<(), ()> {
        self.reached = start;
        self.row_start = start;
        if !wrapped {
            self.line_start = start;
        }
        let RowLimits {
            count,
            stop_after,
            y,
        } = self.limits;
        // Hidden text between two rows belongs to neither of them.
        let covered = self
            .rows
            .last()
            .and_then(|row| row.truncated_end_buffer_pos.or(row.end_buffer_pos));
        self.stopped = self.rows.len() == count
            || stop_after.is_some_and(|stop| covered >= Some(stop.to_lisp()))
            || y.is_some_and(|limit| self.y >= limit);
        let begun = self.set_head(self.head_at(start, wrapped));
        if self.stopped { Err(()) } else { begun }
    }

    /// End the row before the character at `pos`, which has no room on it, and
    /// take the word it belongs to along to the next row.
    fn wrap_row(&mut self, pos: CharPos0, at_words: bool) -> Result<(), ()> {
        // How words break at such a space is not worked out here.
        if self.has_space {
            return Err(());
        }
        let word_break = self.word_break.take().filter(|_| at_words);
        let taken = match word_break {
            Some(word) => {
                // The row was as tall as the word that leaves it.
                if word.metrics != self.metrics {
                    return Err(());
                }
                self.cells.split_off(word.cell)
            }
            None => Vec::new(),
        };
        let last = self.cells.last().ok_or(())?.pos;
        let word_metrics = self.word_metrics;
        let start = taken.first().map_or(pos, |cell| cell.pos);
        self.push_row(last, DisplayRowEndSource::Buffer);
        self.leading_skip = DisplayRowLeadingSkip::None;
        self.after_blank = at_words && !taken.is_empty() && self.after_blank;
        self.cells = taken;
        self.start_row(start, true)?;
        if !self.cells.is_empty() {
            self.include_glyph(DisplayRowVerticalMetrics::new(
                word_metrics.height(),
                word_metrics.ascent(),
            ));
            self.add_cells_to_head();
        }
        // How a word that is too long for this row breaks is not worked out here.
        if self.edge.is_some_and(|edge| self.x > edge.width) {
            return Err(());
        }
        Ok(())
    }

    fn push_row(&mut self, end: CharPos0, end_source: DisplayRowEndSource) {
        let height = self.metrics.height().max(0.0);
        let row = self.origin.row + self.rows.len() as i64;
        let y = self.y.round() as i64;
        let mut x = self.origin.x + self.head.advance;
        let mut col = self.origin.col + self.head.columns;
        if self.with_points {
            for cell in &self.cells {
                // A space of no width is no place to go to.
                if cell.advance <= 0.0 {
                    continue;
                }
                self.points.push(DisplayPointSnapshot {
                    buffer_pos: cell.pos.to_lisp(),
                    role: DisplayPointRole::Glyph,
                    x: x.round() as i64,
                    y,
                    width: cell.advance.round() as i64,
                    height: height.round() as i64,
                    row,
                    col,
                });
                x += cell.advance;
                col += cell.columns;
            }
        }
        if self.wraps() {
            self.add_cells_to_head();
        }
        self.rows.push(DisplayRowSnapshot {
            row,
            y,
            height: height.round() as i64,
            extra_line_spacing: 0,
            scrolled_start: None,
            start_x: self.origin.x.round() as i64,
            start_col: self.origin.col,
            end_x: (self.origin.x + self.x).round() as i64,
            end_col: self.origin.col + self.col,
            start_buffer_pos: Some(self.row_start.to_lisp()),
            end_buffer_pos: Some(end.to_lisp()),
            end_source,
            leading_skip: self.leading_skip,
            truncated_end_buffer_pos: None,
            fringe: Default::default(),
        });
        self.y += height;
    }

    /// The row the text ends in, which is empty after a final newline.
    fn push_last_row(&mut self, face: &PlainRunFace) -> Option<()> {
        self.end_line(self.reached, DisplayRowEndSource::Buffer, face)
            .ok()
    }
}

/// Which part of a buffer a query covers.
#[derive(Clone, Copy)]
enum LineExtent {
    /// `count` rows, or those up to the one covering `stop_after`.
    Rows {
        count: usize,
        stop_after: Option<EmacsBytePos>,
    },
    /// The text up to `end`, or its first rows down to a height in pixels.
    Text {
        end: EmacsBytePos,
        height: Option<f32>,
    },
}

struct PlainLines {
    end: EmacsBytePos,
    /// The walk ends in the row holding the end of the text.
    at_text_end: bool,
    has_tab: bool,
    /// The characters outside ASCII among those shown.
    others: Vec<char>,
    /// The parts of the lines that can reach the window.
    shown: Vec<EmacsByteRange>,
    /// The parts whose properties matter: all but the hidden text behind its
    /// first character.
    parts: Vec<EmacsByteRange>,
    hidden: Vec<EmacsByteRange>,
}

/// The text of a buffer that its `invisible` properties hide.
struct HiddenText<'a> {
    buffer: &'a Buffer,
    property: Value,
    spec: Value,
    window: u64,
}

impl<'a> HiddenText<'a> {
    /// How many characters are looked at in one step.
    const STEP: usize = 2048;
    const MANY_STEPS: usize = 1024;

    /// `None` when no text has such a property.
    fn new(buffer: &'a Buffer, vars: VariableView<'_>, window_id: WindowId) -> Option<Self> {
        let property = Value::from_sym_id(crate::fixed_symbols::INVISIBLE.id());
        if !buffer.text_props_has_property_anywhere(property)
            && !buffer.overlays().may_contain_property(property)
        {
            return None;
        }
        Some(Self {
            buffer,
            property,
            spec: vars
                .value_in_buffer(Some(buffer), LayoutVar::BufferInvisibilitySpec.sym_id())
                .unwrap_or(Value::T),
            window: window_id.0,
        })
    }

    fn at(&self, pos: EmacsBytePos) -> Invisibility {
        self.buffer
            .overlays()
            .highest_priority_overlay_property_value_at_emacs_byte_pos(
                pos,
                self.property,
                Some(self.window),
            )
            .or_else(|| {
                self.buffer
                    .text_props_get_property_at_emacs_byte_pos(pos, self.property)
            })
            .map_or(Invisibility::Visible, |value| {
                text_prop_means_invisible(value, self.spec)
            })
    }

    /// Where the text behind `pos` may be shown otherwise than the text at it.
    fn next_change(&self, pos: EmacsBytePos, limit: EmacsBytePos) -> EmacsBytePos {
        let step = self
            .buffer
            .emacs_byte_pos_to_char_pos_clamped(pos)
            .get()
            .saturating_add(Self::STEP);
        let limit = limit.min(
            self.buffer
                .char_pos_to_emacs_byte_pos_clamped(CharPos0::new(step)),
        );
        let text = self
            .buffer
            .text_props_next_single_change_after_emacs_byte_pos_bounded(pos, self.property, limit);
        let overlay = self
            .buffer
            .overlays()
            .next_property_boundary_after_until_emacs_byte_pos(pos, limit, &[self.property]);
        [text, overlay]
            .into_iter()
            .flatten()
            .fold(limit, |next, change| next.min(change))
    }

    /// Whether the text at `pos` is hidden, and up to where it is all shown or
    /// all hidden. `None` when dots stand for it, or it is too much to look at.
    fn run_at(&self, pos: EmacsBytePos, limit: EmacsBytePos) -> Option<(bool, EmacsBytePos)> {
        let status = self.at(pos);
        let mut end = self.next_change(pos, limit);
        if status == Invisibility::Visible {
            return Some((false, end));
        }
        if status == Invisibility::HiddenWithEllipsis {
            return None;
        }
        for _ in 0..Self::MANY_STEPS {
            // Dots stand for hidden text as a whole, as its start says.
            if end >= limit || self.at(end) == Invisibility::Visible {
                return Some((true, end));
            }
            end = self.next_change(end, limit);
        }
        None
    }
}

/// The characters outside ASCII in `ranges`. `None` when a row may not show one
/// of them like a letter, or when there are too many to look at each.
fn lone_chars(buffer: &Buffer, ranges: &[EmacsByteRange]) -> Option<Vec<char>> {
    const MANY: usize = 64;
    let mut found: Vec<char> = Vec::new();
    for &range in ranges {
        let mut other = CharBytes::default();
        buffer
            .try_for_each_emacs_byte_range_chunk(range, |chunk| {
                for &byte in chunk.iter().filter(|byte| !byte.is_ascii()) {
                    if let Some(ch) = other.push(byte)?
                        && !found.contains(&ch)
                    {
                        if found.len() == MANY || !is_lone_char(ch) {
                            return Err(());
                        }
                        found.push(ch);
                    }
                }
                Ok(())
            })
            .ok()?;
    }
    Some(found)
}

/// How far a line that is cut at the edge may go on behind it.
const CUT_LINE_BYTES: usize = 10_000;

fn line_end(buffer: &Buffer, from: EmacsBytePos, limit: EmacsBytePos) -> EmacsBytePos {
    let mut pos = from.get();
    let _ = buffer.try_for_each_emacs_byte_range_chunk(EmacsByteRange::new(from, limit), |chunk| {
        match memchr::memchr(b'\n', chunk) {
            Some(at) => {
                pos += at;
                Err(())
            }
            None => {
                pos += chunk.len();
                Ok(())
            }
        }
    });
    EmacsBytePos::new(pos)
}

/// Counts the rows that lines could have.
struct LineScan {
    multibyte: bool,
    /// No more characters than these are expected on a row.
    row_capacity: usize,
    overflow: Option<RowOverflow>,
    count: usize,
    stop_after: Option<EmacsBytePos>,
    pos: usize,
    row_chars: usize,
    rows: usize,
    /// How much of a cut line was behind the edge.
    cut_bytes: usize,
    has_tab: bool,
    has_others: bool,
    /// Where the text that can reach the window began, unless the edge cut it.
    shown_from: Option<usize>,
    shown: Vec<EmacsByteRange>,
}

enum ScanStop {
    NotPlain,
    Covered,
}

impl LineScan {
    fn chunk(&mut self, chunk: &[u8]) -> Result<(), ScanStop> {
        for &byte in chunk {
            let row_ends = match byte {
                b'\n' => {
                    self.shown_from.get_or_insert(self.pos);
                    true
                }
                _ if self.shown_from.is_none() => {
                    self.cut_bytes += 1;
                    if self.cut_bytes > CUT_LINE_BYTES {
                        return Err(ScanStop::NotPlain);
                    }
                    false
                }
                0x80..=0xBF if self.multibyte => false,
                0x20..=0x7E | b'\t' | 0xC2..=0xEF if self.multibyte || byte < 0x80 => {
                    self.has_tab |= byte == b'\t';
                    self.has_others |= byte >= 0x80;
                    let full = self.row_chars >= self.row_capacity;
                    self.row_chars += 1;
                    match self.overflow {
                        None if full => return Err(ScanStop::NotPlain),
                        Some(RowOverflow::Cut) if full => {
                            self.end_shown(self.pos);
                            self.cut_bytes = 0;
                            false
                        }
                        _ => full,
                    }
                }
                _ => return Err(ScanStop::NotPlain),
            };
            if row_ends {
                self.rows += 1;
                let covered = self.stop_after.is_some_and(|stop| self.pos >= stop.get());
                self.row_chars = 0;
                if self.rows == self.count || covered {
                    self.pos += match byte {
                        0xE0.. => 3,
                        0xC0.. => 2,
                        _ => 1,
                    };
                    return Err(ScanStop::Covered);
                }
            }
            self.pos += 1;
        }
        Ok(())
    }

    fn end_shown(&mut self, end: usize) {
        if let Some(from) = self.shown_from.take() {
            self.shown.push(EmacsByteRange::new(
                EmacsBytePos::new(from),
                EmacsBytePos::new(end),
            ));
        }
    }
}

/// Find where the rows of `extent` end, or a place behind them when lines wrap:
/// no more than `row_capacity` characters are expected on a row. `None` when a
/// byte is not plain, or a line is longer than one row and nothing tells what
/// happens to the rest of it.
fn plain_lines(
    buffer: &Buffer,
    start: EmacsBytePos,
    extent: LineExtent,
    frame_line_height: f32,
    row_capacity: usize,
    overflow: Option<RowOverflow>,
    invisible: Option<&HiddenText<'_>>,
) -> Option<PlainLines> {
    let (limit, count, stop_after) = match extent {
        LineExtent::Rows { count, stop_after } => (
            buffer.accessible_emacs_byte_region().end(),
            count,
            stop_after,
        ),
        // Leave room for lines of a smaller font.
        LineExtent::Text { end, height } => (
            end,
            height.map_or(usize::MAX, |height| {
                (height / frame_line_height * 2.0) as usize + 2
            }),
            None,
        ),
    };
    let mut scan = LineScan {
        multibyte: buffer.get_multibyte(),
        row_capacity,
        overflow,
        count,
        stop_after,
        pos: start.get(),
        row_chars: 0,
        rows: 0,
        cut_bytes: 0,
        has_tab: false,
        has_others: false,
        shown_from: Some(start.get()),
        shown: Vec::new(),
    };
    let mut parts = Vec::new();
    let mut hidden = Vec::new();
    let mut part_from = start;
    let mut pos = start;
    let at_text_end = loop {
        if pos >= limit {
            break true;
        }
        let (is_hidden, run_end) = match invisible {
            Some(text) => text.run_at(pos, limit)?,
            None => (false, limit),
        };
        if is_hidden {
            // What the last row shows behind such text is not worked out here.
            if run_end >= limit {
                return None;
            }
            // Fontification begins with the first hidden character.
            let first = buffer.emacs_byte_pos_to_char_pos_clamped(pos).get();
            let first_end = buffer.char_pos_to_emacs_byte_pos_clamped(CharPos0::new(first + 1));
            parts.push(EmacsByteRange::new(part_from, first_end));
            part_from = run_end;
            if scan.shown_from.is_some() {
                scan.end_shown(first_end.get());
                scan.shown_from = Some(run_end.get());
            }
            hidden.push(EmacsByteRange::new(pos, run_end));
            scan.pos = run_end.get();
            pos = run_end;
            continue;
        }
        let range = EmacsByteRange::new(pos, run_end);
        match buffer.try_for_each_emacs_byte_range_chunk(range, |chunk| scan.chunk(chunk)) {
            Ok(()) => pos = run_end,
            Err(ScanStop::NotPlain) => return None,
            Err(ScanStop::Covered) => break false,
        }
    };
    let end = if at_text_end {
        limit
    } else {
        EmacsBytePos::new(scan.pos)
    };
    scan.end_shown(end.get());
    // An overlay can touch the empty last line, which has no text of its own.
    if part_from < end || parts.is_empty() {
        parts.push(EmacsByteRange::new(part_from, end));
    }
    // The character behind the text could go together with its last one.
    let cuts_text = matches!(extent, LineExtent::Text { .. })
        && end < buffer.accessible_emacs_byte_region().end()
        && buffer
            .emacs_byte_at_pos(end)
            .is_none_or(|byte| !byte.is_ascii());
    if cuts_text {
        return None;
    }
    let others = if scan.has_others || !hidden.is_empty() {
        lone_chars(buffer, &scan.shown)?
    } else {
        Vec::new()
    };
    Some(PlainLines {
        end,
        at_text_end,
        has_tab: scan.has_tab,
        others,
        shown: scan.shown,
        parts,
        hidden,
    })
}

fn holds(range: &EmacsByteRange, pos: EmacsBytePos) -> bool {
    range.start() <= pos && pos < range.end()
}

fn char_range(buffer: &Buffer, range: EmacsByteRange) -> CharRange {
    CharRange::new(
        buffer.emacs_byte_pos_to_char_pos_clamped(range.start()),
        buffer.emacs_byte_pos_to_char_pos_clamped(range.end()),
    )
}

/// Whether `property` changes what `range` shows.
fn text_property_in_range(buffer: &Buffer, range: EmacsByteRange, property: Value) -> bool {
    if range.start() >= range.end() || !buffer.text_props_has_property_anywhere(property) {
        return false;
    }
    buffer
        .text_props_get_property_at_emacs_byte_pos(range.start(), property)
        .is_some_and(|value| !value.is_nil())
        || buffer
            .text_props_next_single_change_after_emacs_byte_pos_bounded(
                range.start(),
                property,
                range.end(),
            )
            .is_some_and(|change| change < range.end())
}

/// A string shown next to the text of a buffer: characters like those of plain
/// lines, in their own faces.
struct PlainString {
    chars: Vec<char>,
    /// The ends of the stretches with one face.
    runs: Vec<(usize, Option<Value>)>,
}

impl PlainString {
    /// `None` when `string` shows more than that.
    fn find(string: Value, face_keys: &[Value]) -> Option<Self> {
        const MANY: usize = 256;
        let text = string.as_lisp_string()?;
        let len = text.schars();
        if len > MANY {
            return None;
        }
        let mut chars = Vec::with_capacity(len);
        let mut other = CharBytes::default();
        for &byte in text.as_bytes() {
            match byte {
                0x20..=0x7E => chars.push(char::from(byte)),
                0x80.. if text.is_multibyte() => {
                    if let Some(ch) = other.push(byte).ok()? {
                        chars.push(Some(ch).filter(|&ch| is_lone_char(ch))?);
                    }
                }
                _ => return None,
            }
        }
        let Some(properties) =
            neovm_core::emacs_core::value::borrow_string_text_properties_table_for_value(string)
        else {
            return Some(Self {
                chars,
                runs: vec![(len, None)],
            });
        };
        let run_at = |pos, key| {
            let (value, _, end) =
                properties.get_property_run_at_char_pos(CharPos0::new(pos), key, len);
            (value.filter(|value| !value.is_nil()), end.get().min(len))
        };
        let hazard = HAZARD_TEXT_PROPERTIES
            .iter()
            .chain(FOLLOWED_TEXT_PROPERTIES)
            .chain([&&crate::fixed_symbols::CATEGORY])
            .map(|property| Value::from_sym_id(property.id()))
            .any(|key| {
                let mut pos = 0;
                while pos < len {
                    let (value, end) = run_at(pos, key);
                    if value.is_some() {
                        return true;
                    }
                    pos = end.max(pos + 1);
                }
                false
            });
        if hazard {
            return None;
        }
        let mut runs = Vec::new();
        let mut pos = 0;
        while pos < len {
            let mut run_end = len;
            let mut face = None;
            for &key in face_keys {
                let (value, end) = run_at(pos, key);
                face = face.or(value);
                run_end = run_end.min(end);
            }
            pos = run_end.max(pos + 1);
            runs.push((pos, face));
        }
        Some(Self { chars, runs })
    }

    fn others(&self) -> impl Iterator<Item = char> + '_ {
        self.chars.iter().copied().filter(|ch| !ch.is_ascii())
    }

    /// Call `add` with the width and the metrics of each character.
    fn measure(
        &self,
        faces: &mut RunFaces<'_>,
        mut add: impl FnMut(f32, DisplayRowVerticalMetrics),
    ) -> Option<()> {
        let mut from = 0;
        for &(end, face) in &self.runs {
            let fallback_advance = faces.frame_char_width;
            let face = faces.get(face, Vec::new())?;
            for &ch in &self.chars[from..end] {
                if ch.is_ascii() {
                    let advance = DisplayRowMeasurementMode::ConcreteFont
                        .resolve_ascii_byte_advance_px(
                            face.ascii_widths[ch as usize],
                            fallback_advance.max(face.char_width),
                            face.char_width,
                        );
                    add(advance, face.vertical);
                } else {
                    let glyph = face.lone_glyph(ch)?;
                    add(glyph.advance, glyph.vertical);
                }
            }
            from = end;
        }
        Some(())
    }
}

enum RowPrefix {
    Text(PlainString),
    Space(PlainSpace),
}

impl RowPrefix {
    fn head(&self, bare: RowHead, faces: &mut RunFaces<'_>) -> Option<RowHead> {
        let mut head = bare;
        match self {
            Self::Text(string) => string.measure(faces, |advance, vertical| {
                head.advance += advance;
                head.columns += 1;
                head.metrics
                    .include_glyph(vertical.height_px(), vertical.ascent_px());
            })?,
            Self::Space(PlainSpace::Width(advance) | PlainSpace::AlignTo(advance)) => {
                if *advance > 0.0 {
                    let blank = faces.frame_face.blank;
                    head.advance = *advance;
                    head.columns = (advance / faces.frame_char_width).ceil() as i64;
                    head.metrics
                        .include_glyph(blank.height_px(), blank.ascent_px().trunc());
                }
            }
        }
        Some(head)
    }
}

/// What the rows begin with, by the `line-prefix` and `wrap-prefix` of the text
/// they start with.
#[derive(Default)]
struct RowPrefixes {
    /// The ends of the stretches where both stay the same, and which prefixes
    /// these are.
    runs: Vec<(CharPos0, [Option<usize>; 2])>,
    shown: Vec<(Value, RowPrefix)>,
}

impl RowPrefixes {
    fn properties() -> [Value; 2] {
        [
            &crate::fixed_symbols::LINE_PREFIX,
            &crate::fixed_symbols::WRAP_PREFIX,
        ]
        .map(|property| Value::from_sym_id(property.id()))
    }

    fn has_text_at(buffer: &Buffer, pos: EmacsBytePos) -> bool {
        Self::properties().into_iter().any(|property| {
            buffer
                .text_props_get_property_at_emacs_byte_pos(pos, property)
                .is_some_and(|value| !value.is_nil())
        })
    }

    /// `None` when a prefix is more than plain text or blank space.
    fn find(
        buffer: &Buffer,
        parts: &[EmacsByteRange],
        face_keys: &[Value],
        column_width: f32,
    ) -> Option<Self> {
        const MANY: usize = 512;
        let mut found = Self::default();
        let properties = Self::properties();
        if !properties
            .iter()
            .any(|&property| buffer.text_props_has_property_anywhere(property))
        {
            return Some(found);
        }
        for part in parts {
            let mut pos = part.start();
            while pos < part.end() {
                if found.runs.len() == MANY {
                    return None;
                }
                let mut run_end = part.end();
                let mut prefixes = [None; 2];
                for (property, prefix) in properties.into_iter().zip(&mut prefixes) {
                    if let Some(change) = buffer
                        .text_props_next_single_change_after_emacs_byte_pos_bounded(
                            pos,
                            property,
                            part.end(),
                        )
                    {
                        run_end = run_end.min(change);
                    }
                    if let Some(value) =
                        buffer.text_props_get_property_at_emacs_byte_pos(pos, property)
                    {
                        *prefix = found.prefix(value, face_keys, column_width)?;
                    }
                }
                let end = buffer.emacs_byte_pos_to_char_pos_clamped(run_end);
                match found.runs.last_mut() {
                    Some((last, known)) if *known == prefixes => *last = end,
                    _ => found.runs.push((end, prefixes)),
                }
                pos = run_end;
            }
        }
        Some(found)
    }

    /// The place of what `value` shows, if it shows anything.
    fn prefix(
        &mut self,
        value: Value,
        face_keys: &[Value],
        column_width: f32,
    ) -> Option<Option<usize>> {
        if let Some(known) = self
            .shown
            .iter()
            .position(|(known, _)| known.bits() == value.bits())
        {
            return Some(Some(known));
        }
        let prefix = if let Some(string) = value.as_lisp_string() {
            if string.is_empty() {
                return Some(None);
            }
            RowPrefix::Text(PlainString::find(value, face_keys)?)
        } else if value.is_cons() {
            RowPrefix::Space(PlainSpace::from_display(value, column_width)?)
        } else {
            return Some(None);
        };
        self.shown.push((value, prefix));
        Some(Some(self.shown.len() - 1))
    }

    fn others(&self) -> impl Iterator<Item = char> + '_ {
        self.shown
            .iter()
            .filter_map(|(_, prefix)| match prefix {
                RowPrefix::Text(string) => Some(string.others()),
                RowPrefix::Space(_) => None,
            })
            .flatten()
    }

    fn has_space(&self) -> bool {
        self.shown
            .iter()
            .any(|(_, prefix)| matches!(prefix, RowPrefix::Space(_)))
    }

    fn heads(&self, bare: RowHead, faces: &mut RunFaces<'_>) -> Option<Vec<HeadRun>> {
        let heads: Vec<RowHead> = self
            .shown
            .iter()
            .map(|(_, prefix)| prefix.head(bare, faces))
            .collect::<Option<_>>()?;
        let head = |prefix: Option<usize>| prefix.map_or(bare, |index| heads[index]);
        Some(
            self.runs
                .iter()
                .map(|&(end, prefixes)| HeadRun {
                    end,
                    prefixes,
                    line: head(prefixes[0]),
                    wrap: head(prefixes[1]),
                })
                .collect(),
        )
    }
}

/// The keys that supply the `face` text property: `face` itself, then its
/// aliases. `None` when another property has an alias.
fn face_property_keys(buffer: &Buffer, vars: VariableView<'_>) -> Option<Vec<Value>> {
    let face = Value::from_sym_id(crate::fixed_symbols::FACE.id());
    let mut keys = vec![face];
    let mut alist = resolve_single_layout_var(buffer, vars, LayoutVar::CharPropertyAliasAlist)
        .unwrap_or(Value::NIL);
    for _ in 0..8 {
        if !alist.is_cons() {
            break;
        }
        let entry = alist.cons_car();
        if !entry.is_cons() || entry.cons_car().bits() != face.bits() || keys.len() > 1 {
            return None;
        }
        let mut aliases = entry.cons_cdr();
        for _ in 0..8 {
            if !aliases.is_cons() {
                break;
            }
            keys.push(aliases.cons_car());
            aliases = aliases.cons_cdr();
        }
        if !aliases.is_nil() {
            return None;
        }
        alist = alist.cons_cdr();
    }
    alist.is_nil().then_some(keys)
}

/// What supplies the `face` text property.
struct TextFaces {
    /// `face` itself, then its aliases.
    keys: Vec<Value>,
    /// The categories of the text and the faces they stand for.
    categories: Vec<(Value, Option<Value>)>,
}

impl TextFaces {
    /// `None` when a category of the text in `parts` stands for more than a face.
    fn find(
        evaluator: &Context,
        buffer: &Buffer,
        parts: &[EmacsByteRange],
        keys: Vec<Value>,
    ) -> Option<Self> {
        const MANY: usize = 512;
        let mut categories: Vec<(Value, Option<Value>)> = Vec::new();
        let category = Value::from_sym_id(crate::fixed_symbols::CATEGORY.id());
        let mut runs = 0;
        for range in parts {
            if !buffer.text_props_has_property_anywhere(category) {
                break;
            }
            let mut pos = range.start();
            while pos < range.end() {
                if let Some(value) = buffer
                    .text_props_get_property_at_emacs_byte_pos(pos, category)
                    .filter(|value| !value.is_nil())
                    && !categories
                        .iter()
                        .any(|(known, _)| known.bits() == value.bits())
                {
                    let plist = evaluator
                        .obarray()
                        .symbol_plist_id(value.as_bare_symbol_id()?);
                    let get = |key| {
                        neovm_core::emacs_core::plist::plist_get(plist, &key)
                            .filter(|value| !value.is_nil())
                    };
                    let hazard = HAZARD_TEXT_PROPERTIES
                        .iter()
                        .chain(FOLLOWED_TEXT_PROPERTIES)
                        .map(|property| Value::from_sym_id(property.id()))
                        .chain(keys[1..].iter().copied())
                        .any(|key| get(key).is_some());
                    if hazard {
                        return None;
                    }
                    categories.push((value, get(keys[0])));
                }
                runs += 1;
                if runs > MANY {
                    return None;
                }
                pos = buffer
                    .text_props_next_single_change_after_emacs_byte_pos_bounded(
                        pos,
                        category,
                        range.end(),
                    )
                    .map_or(range.end(), |change| change.min(range.end()));
            }
        }
        Some(Self { keys, categories })
    }

    fn any_in(&self, buffer: &Buffer, parts: &[EmacsByteRange]) -> bool {
        !buffer.text_props_is_empty()
            && (self.categories.iter().any(|(_, face)| face.is_some())
                || self.keys.iter().any(|&key| {
                    parts
                        .iter()
                        .any(|&range| text_property_in_range(buffer, range, key))
                }))
    }

    /// The face at `pos` and where it may change next.
    fn run_at(&self, buffer: &Buffer, pos: CharPos0) -> (Option<Value>, CharPos0) {
        let mut run_end = buffer.point_max_char_pos();
        let mut value_of = |key| {
            let (value, _, end) = buffer.get_property_run_at_char_pos(pos, key);
            if end > pos {
                run_end = run_end.min(end);
            }
            value
        };
        let mut face = value_of(self.keys[0]);
        let seen = |value: &Value| !value.is_nil();
        if !self.categories.is_empty() {
            let category = value_of(Value::from_sym_id(crate::fixed_symbols::CATEGORY.id()));
            face = face.or_else(|| {
                let category = category?;
                self.categories
                    .iter()
                    .find(|(known, _)| known.bits() == category.bits())?
                    .1
            });
        }
        for &alias in &self.keys[1..] {
            let value = value_of(alias).filter(seen);
            face = face.or(value);
        }
        (face.filter(seen), run_end)
    }
}

/// An overlay over the measured lines, reduced to its face.
struct FaceOverlay {
    overlay: Value,
    range: EmacsByteRange,
    face: Option<Value>,
}

/// Where a string of an overlay is shown when none of it takes room in the text.
enum BesideText {
    /// A bitmap in the fringe, as change and error marks have it.
    Fringe,
    /// Another string in the margin.
    Margin(Value),
}

impl BesideText {
    fn find(string: Value) -> Option<Self> {
        let chars = string.as_lisp_string()?.schars();
        let properties =
            neovm_core::emacs_core::value::borrow_string_text_properties_table_for_value(string)?;
        let display = Value::from_sym_id(crate::fixed_symbols::DISPLAY.id());
        let (spec, start, end) =
            properties.get_property_run_at_char_pos(CharPos0::new(0), display, chars);
        let spec = spec.filter(|_| chars > 0 && start.get() == 0 && end.get() >= chars)?;
        let single = spec.is_cons() && spec.cons_car().is_cons() && spec.cons_cdr().is_nil();
        let spec = if single { spec.cons_car() } else { spec };
        if parse_display_fringe_layout(&spec).is_some() {
            return Some(Self::Fringe);
        }
        let items = neovm_core::emacs_core::value::list_to_vec(&spec)?;
        let &[place, content] = items.as_slice() else {
            return None;
        };
        let place = neovm_core::emacs_core::value::list_to_vec(&place)?;
        let &[margin, side] = place.as_slice() else {
            return None;
        };
        let in_margin = margin.as_bare_symbol_name() == Some("margin")
            && matches!(
                side.as_bare_symbol_name(),
                Some("left-margin" | "right-margin")
            );
        (in_margin && content.is_string()).then_some(Self::Margin(content))
    }
}

/// The face that the category of an overlay gives it. `None` when the category
/// stands for more than a face.
fn category_face(evaluator: &Context, category: Value) -> Option<Option<Value>> {
    static WINDOW_PROPERTY: WellKnown = WellKnown::Window;
    let plist = evaluator
        .obarray()
        .symbol_plist_id(category.as_bare_symbol_id()?);
    let get =
        |key| neovm_core::emacs_core::plist::plist_get(plist, &key).filter(|value| !value.is_nil());
    let named = |property: &WellKnown| get(Value::from_sym_id(property.id()));
    let more = HAZARD_OVERLAY_PROPERTIES
        .iter()
        .copied()
        .chain([
            &crate::fixed_symbols::INVISIBLE,
            &crate::fixed_symbols::BEFORE_STRING,
            &crate::fixed_symbols::AFTER_STRING,
            &WINDOW_PROPERTY,
        ])
        .any(|property| named(property).is_some());
    (!more).then(|| named(&crate::fixed_symbols::FACE))
}

/// The overlays over some lines and their strings in the margins.
#[derive(Default)]
struct LineOverlays {
    faces: Vec<FaceOverlay>,
    margins: Vec<(Value, PlainString)>,
}

/// The overlays over `parts` of the lines. `None` when one of them does more
/// than set a face or hide text, or adds text next to them.
fn face_overlays(
    evaluator: &Context,
    buffer: &Buffer,
    parts: &[EmacsByteRange],
    text_end: EmacsBytePos,
    window_id: WindowId,
    face_keys: &[Value],
) -> Option<LineOverlays> {
    let overlays = buffer.overlays();
    if overlays.is_empty() {
        return Some(LineOverlays::default());
    }
    // A string at either end belongs to an overlay that only touches it.
    let touching = |part: &EmacsByteRange| {
        overlays.overlays_in_emacs_byte_range(EmacsByteRange::new(
            EmacsBytePos::new(part.start().get().saturating_sub(1)),
            EmacsBytePos::new(part.end().get() + 1).min(buffer.total_emacs_byte_end_pos()),
        ))
    };
    let mut candidates: Vec<Value> = parts.iter().flat_map(touching).collect();
    if parts.len() > 1 {
        let mut seen = std::collections::HashSet::new();
        candidates.retain(|overlay| seen.insert(overlay.bits()));
    }
    let mut found = Vec::new();
    let mut margins: Vec<(Value, PlainString)> = Vec::new();
    let mut has_category = false;
    for overlay in candidates {
        let get = |property: &WellKnown| {
            overlays
                .overlay_get_named(overlay, Value::from_sym_id(property.id()))
                .filter(|value| !value.is_nil())
        };
        if HAZARD_OVERLAY_PROPERTIES
            .iter()
            .any(|property| get(property).is_some())
        {
            return None;
        }
        let range = EmacsByteRange::new(
            overlays.overlay_start_emacs_byte_pos(overlay)?,
            overlays.overlay_end_emacs_byte_pos(overlay)?,
        );
        for string in [
            &crate::fixed_symbols::BEFORE_STRING,
            &crate::fixed_symbols::AFTER_STRING,
        ] {
            let Some(string) = get(string) else {
                continue;
            };
            // Motion treats strings at the end of the text in its own way.
            if range.end() >= text_end {
                return None;
            }
            match BesideText::find(string)? {
                BesideText::Fringe => {}
                BesideText::Margin(text) => {
                    if !margins.iter().any(|(known, _)| known.bits() == text.bits()) {
                        margins.push((text, PlainString::find(text, face_keys)?));
                    }
                }
            }
        }
        let category = match get(&crate::fixed_symbols::CATEGORY) {
            Some(category) => {
                has_category = true;
                category_face(evaluator, category)?
            }
            None => None,
        };
        if !overlays.overlay_applies_to_window(overlay, Some(window_id.0)) {
            continue;
        }
        found.push(FaceOverlay {
            overlay,
            range,
            face: get(&crate::fixed_symbols::FACE).or(category),
        });
    }
    if found.iter().filter(|entry| entry.face.is_some()).count() > 1 {
        // The order of these may come from their category.
        if has_category {
            return None;
        }
        let mut order: Vec<Value> = found.iter().map(|entry| entry.overlay).collect();
        overlays.sort_overlay_ids_by_priority_desc(&mut order);
        found.sort_by_key(|entry| {
            std::cmp::Reverse(
                order
                    .iter()
                    .position(|overlay| overlay.bits() == entry.overlay.bits()),
            )
        });
    }
    Some(LineOverlays {
        faces: found,
        margins,
    })
}

/// Synchronize live font-selection inputs and confirm that `parked` still
/// matches the frame's live GUI font state.
fn verify_warm_gui_fonts(
    engine: &mut LayoutEngine,
    evaluator: &mut Context,
    frame_id: FrameId,
) -> Option<ParkedGuiFrameFonts> {
    let parked = engine.cached_prepared_gui_fonts.take()?;
    let (window_system_matches, device_scale, frame_font_pixel_size_bits) = {
        let Some(frame) = evaluator.frame_manager().get(frame_id) else {
            engine.cached_prepared_gui_fonts = Some(parked);
            return None;
        };
        let ws = frame
            .effective_window_system()
            .and_then(|v| v.as_bare_symbol_name());
        let matches = ws == Some(parked.key.window_system.as_str());
        let scale =
            neomacs_display_protocol::geometry::DeviceScale::new(frame.device_scale_factor as f32)
                .unwrap_or(neomacs_display_protocol::geometry::DeviceScale::ONE);
        (matches, scale, frame.font_pixel_size.to_bits())
    };
    if !window_system_matches
        || parked.key.frame_id != frame_id
        || parked.key.font_sizing != engine.font_sizing
        || parked.key.font_pixel_size_bits != frame_font_pixel_size_bits
        || parked.key.face_epoch.get() != evaluator.face_change_count()
        || !parked.resolver.same_face_table(evaluator.face_table())
        || !parked
            .resolver
            .matches_font_encoding_charset_alist_vars(evaluator.variables())
    {
        // Stale parked entry: drop without reading any Lisp values inside it.
        return None;
    }

    let rescale_rules = neovm_core::emacs_core::fontset::capture_face_font_rescale_rules_arc(
        evaluator,
        Some(&parked.key.rescale_rules),
    );
    let rescale_matches = std::sync::Arc::ptr_eq(&parked.key.rescale_rules, &rescale_rules)
        || parked.key.rescale_rules.bit_eq(&rescale_rules);
    let use_primary_font = crate::neovm_bridge::visible_value(
        evaluator,
        crate::fixed_symbols::USE_DEFAULT_FONT_FOR_SYMBOLS.id(),
    )
    .is_none_or(|value| !value.is_nil());
    let char_script_table =
        crate::neovm_bridge::visible_value(evaluator, crate::fixed_symbols::CHAR_SCRIPT_TABLE.id());

    let (selection_changed, stamp_matches) = {
        let Some(service) = engine.fonts.frame_fonts().into_service() else {
            engine.cached_prepared_gui_fonts = Some(parked);
            return None;
        };
        service.set_device_scale(device_scale);
        let catalog_changed = service.synchronize_font_catalog().changed();
        service.set_face_font_rescale_rules(rescale_rules);
        let iso639_changed =
            neovm_core::emacs_core::fontset::refresh_current_iso639_language(evaluator);
        let symbol_changed = service
            .synchronize_symbol_font_policy(use_primary_font, char_script_table)
            .changed();
        let changed = catalog_changed || symbol_changed || iso639_changed;
        if changed {
            (true, false)
        } else {
            let stamp_ok = parked.key.font_resolution_stamp == service.font_resolution_stamp();
            if stamp_ok {
                service.set_realized_fontset_context(frame_id.0, parked.key.face_epoch.get());
            }
            (false, stamp_ok)
        }
    };

    if selection_changed {
        engine.invalidate_for_font_selection_change();
        return None;
    }
    if !rescale_matches || !stamp_matches {
        return None;
    }
    Some(parked)
}

impl LayoutEngine {
    /// Run `measure` with the frame's realized fonts. `None` when they are
    /// gone or stale, or when pending work must reach the canonical layout.
    pub(super) fn with_warm_gui_fonts<R>(
        &mut self,
        evaluator: &mut Context,
        frame_id: FrameId,
        measure: impl FnOnce(&mut Self, &Context, &ParkedGuiFrameFonts) -> Option<R>,
    ) -> Option<R> {
        // Keep runtime face sync semantics identical to the canonical query
        // entry point (`engine.rs:8436`).
        let faces_synced = evaluator.sync_runtime_faces_for_frame(frame_id);
        if faces_synced
            || evaluator.redisplay_hook_flow_pending()
            || evaluator.has_mode_line_display_flow()
        {
            return None;
        }
        let parked = verify_warm_gui_fonts(self, evaluator, frame_id)?;
        let measured = measure(self, evaluator, &parked);
        // Always re-park the validated GUI resolver (transient diagnostics and
        // window slots are cleared defensively).
        parked.resolver.reset_transient_window_state();
        self.cached_prepared_gui_fonts = Some(parked);
        measured
    }

    /// Answer a row query from the font metrics when every line it covers is
    /// plain.
    pub(super) fn try_plain_row_geometry(
        &mut self,
        evaluator: &mut Context,
        frame_id: FrameId,
        window_id: WindowId,
        scope: WindowLayoutQueryScope,
    ) -> Option<WindowLayoutQuery> {
        if !matches!(
            scope,
            WindowLayoutQueryScope::Rows { .. }
                | WindowLayoutQueryScope::RowsUntil { .. }
                | WindowLayoutQueryScope::RowGeometry { .. }
                | WindowLayoutQueryScope::RowGeometryUntil { .. }
                | WindowLayoutQueryScope::TextExtentGeometry { .. }
        ) {
            return None;
        }
        #[cfg(test)]
        if self.plain_rows_off {
            return None;
        }
        self.cached_prepared_gui_fonts.as_ref()?;
        let mut fontified = None;
        let lines = loop {
            match QueryLines::find(evaluator, frame_id, window_id, scope)? {
                FoundLines::Ready(lines) => break lines,
                FoundLines::Unfontified(_, range) if fontified >= Some(range.start()) => {
                    return None;
                }
                FoundLines::Unfontified(buffer, range) => {
                    fontify(evaluator, frame_id, window_id, buffer, range)?;
                    fontified = Some(range.start());
                }
            }
        };
        self.with_warm_gui_fonts(evaluator, frame_id, |engine, evaluator, parked| {
            engine.measure_plain_lines(evaluator, frame_id, window_id, &lines, parked)
        })
    }

    /// Where the rows of the window's text begin. `None` before a layout has
    /// measured the lines above them.
    fn first_text_row(
        &self,
        evaluator: &Context,
        frame_id: FrameId,
        window_id: WindowId,
        buffer: &Buffer,
    ) -> Option<RowOrigin> {
        let frame = evaluator.frame_manager().get(frame_id)?;
        let shown = WindowChromePresence::resolve(
            frame.find_window(window_id)?,
            buffer,
            frame,
            frame.minibuffer_window == Some(window_id),
        );
        let above = [WindowChromeLine::TabLine, WindowChromeLine::HeaderLine]
            .map(|line| shown.contains(line));
        if above == [false; 2] {
            return Some(RowOrigin::default());
        }
        let metrics = self
            .retained_window_chrome_metrics
            .get(&DisplayWindowId::new(window_id.0 as i64))?
            .metrics();
        let mut origin = RowOrigin::default();
        for (shown, height) in above
            .into_iter()
            .zip([metrics.tab_line_height, metrics.header_line_height])
        {
            if shown != (height > 0.0) {
                return None;
            }
            origin.row += i64::from(shown);
            origin.y += height;
        }
        Some(origin)
    }

    fn measure_plain_lines(
        &mut self,
        evaluator: &Context,
        frame_id: FrameId,
        window_id: WindowId,
        lines: &QueryLines,
        parked: &ParkedGuiFrameFonts,
    ) -> Option<WindowLayoutQuery> {
        let FrameCellGeometry::Graphic(graphic) = parked.default_geometry else {
            return None;
        };
        let window = evaluator
            .frame_manager()
            .get(frame_id)?
            .find_window(window_id)?;
        let buffer = evaluator.buffer_manager().get(lines.buffer)?;
        let mut origin = if lines.in_window {
            self.first_text_row(evaluator, frame_id, window_id, buffer)?
        } else {
            RowOrigin::default()
        };
        let service = self.fonts.frame_fonts().into_service()?;
        let vars = evaluator.variables();
        let margin = overline_margin(buffer, vars);
        let frame_char_width = graphic.metrics.char_width.max(1.0);
        let resolver = &parked.resolver;
        let frame_face = PlainRunFace::measure(
            service,
            FaceId::from(BasicFaceId::Default),
            resolver.default_face(),
            frame_char_width,
            margin,
            lines.has_tab,
            &lines.others,
        )?;
        let range = char_range(buffer, lines.range);
        let remapped = resolve_single_layout_var(buffer, vars, LayoutVar::FaceRemappingAlist)
            .is_some_and(|value| !value.is_nil())
            .then(|| {
                BorrowedLayoutBuffer::for_window_with_symbols(
                    buffer,
                    vars,
                    range.start(),
                    0,
                    crate::display_property::DisplayPropertyTarget::Graphical,
                    evaluator.symbol_mode(),
                )
            });
        let parameters = match window {
            Window::Leaf { parameters, .. } => parameters,
            Window::Internal { .. } => return None,
        };
        let _window_scope = (!parameters.is_empty()).then(|| {
            resolver.enter_window_scope(
                evaluator.frame_manager().window_parameters_pairs(window_id),
                Some(window_id.0),
            )
        });
        let base = match &remapped {
            Some(view) => {
                let base = resolver.resolve_buffer_default_face(view);
                // The rows start from the metrics of the window's default face.
                PlainRunFace::measure(
                    service,
                    FaceId::new(BasicFaceId::SENTINEL),
                    &base,
                    frame_char_width,
                    margin,
                    lines.has_tab,
                    &lines.others,
                )
                .filter(|face| face.same_metrics(&frame_face))?;
                base
            }
            None => resolver.default_face().clone(),
        };
        if let Some(LineNumberColumns { width, .. }) = lines.line_numbers {
            let digit = line_number_digit_width(
                service,
                resolver,
                remapped.as_ref(),
                &frame_face,
                frame_char_width,
                margin,
            )?;
            origin.col = i64::from(width);
            origin.x = width as f32 * digit;
        }
        let line_number_height = lines.line_numbers.map(|_| frame_face.vertical);
        let mut faces = RunFaces {
            service,
            resolver,
            remapped: remapped.as_ref(),
            base,
            frame_face,
            frame_char_width,
            overline_margin: margin,
            has_tab: lines.has_tab,
            others: &lines.others,
            known: Vec::new(),
        };
        let mut walk = PlainRowWalk::new(
            range.start(),
            origin,
            &graphic.metrics,
            lines,
            RowLimits {
                count: lines.count,
                stop_after: lines
                    .stop_after
                    .map(|stop| buffer.emacs_byte_pos_to_char_pos_clamped(stop)),
                y: lines.height,
            },
            line_number_height,
        );
        walk.set_heads(lines.prefixes.heads(walk.bare_head, &mut faces)?)?;
        // A string in the margin belongs to the height of its row.
        let height = faces.frame_face.vertical;
        for (_, string) in &lines.overlays.margins {
            let mut fits = true;
            string.measure(&mut faces, |_, vertical| fits &= vertical == height)?;
            if !fits {
                return None;
            }
        }
        let faced = lines.text_faces.any_in(buffer, &lines.parts);
        let mut spaces = lines.spaces.as_slice();
        let mut hidden = lines.hidden.iter().map(|&range| char_range(buffer, range));
        let mut next_hidden = hidden.next();
        let mut pos = range.start();
        while pos < range.end() && !walk.stopped {
            while next_hidden.is_some_and(|hidden| hidden.end() <= pos) {
                next_hidden = hidden.next();
            }
            if let Some(hidden) = next_hidden.filter(|hidden| hidden.start() <= pos) {
                walk.skip_hidden(hidden)?;
                pos = hidden.end();
                continue;
            }
            let byte = buffer.char_pos_to_emacs_byte_pos_clamped(pos);
            let (text_face, mut run_end) = if faced {
                lines.text_faces.run_at(buffer, pos)
            } else {
                (None, range.end())
            };
            run_end = run_end.min(next_hidden.map_or(range.end(), |hidden| hidden.start()));
            let mut overlay_faces = Vec::new();
            for entry in &lines.overlays.faces {
                for edge in [entry.range.start(), entry.range.end()] {
                    if edge > byte {
                        run_end = run_end.min(buffer.emacs_byte_pos_to_char_pos_clamped(edge));
                    }
                }
                if entry.range.start() <= byte && byte < entry.range.end() {
                    overlay_faces.extend(entry.face);
                }
            }
            while let Some(((at, _), rest)) = spaces.split_first()
                && *at < byte
            {
                spaces = rest;
            }
            let space = match spaces.first() {
                Some(&(at, space)) if at == byte => {
                    run_end = CharPos0::new(pos.get() + 1);
                    Some(space)
                }
                Some(&(at, _)) => {
                    run_end = run_end.min(buffer.emacs_byte_pos_to_char_pos_clamped(at));
                    None
                }
                None => None,
            };
            let run = CharRange::new(pos, run_end);
            let face = faces.get(text_face, overlay_faces)?;
            walk.add_run(buffer, run, space, face)?;
            pos = walk.next_run(buffer, run_end, lines);
        }
        let needs_even_faces = lines.prefixes.has_space() || !lines.overlays.margins.is_empty();
        if walk.cut.is_some() || needs_even_faces && !faces.are_even() {
            return None;
        }
        // A height that the text reaches with its last newline still shows the
        // empty row behind it.
        if lines.at_text_end
            && walk.reached == range.end()
            && (!walk.stopped || lines.height.is_some())
        {
            let has_overlay = |entry: &FaceOverlay| entry.range.end() >= lines.range.end();
            if walk.stopped && lines.overlays.faces.iter().any(has_overlay) {
                return None;
            }
            walk.push_last_row(&faces.frame_face)?;
        } else if !walk.stopped {
            return None;
        }
        #[cfg(test)]
        {
            self.plain_row_hits += 1;
        }
        let mut snapshot = WindowDisplaySnapshot::gui_row_geometry_only(window_id, walk.rows);
        if lines.with_points {
            snapshot.content_kind = SnapshotContentKind::FullPresentation;
            snapshot.points = walk.points;
            snapshot.line_number_cols = origin.col;
            snapshot.line_number_pixel_width = origin.x.round() as i64;
            snapshot.line_number_row_capacity = lines
                .line_numbers
                .map_or(0, |numbers| numbers.window_rows as i64);
            snapshot.buffer_modiff = Some(buffer.modified_tick());
            snapshot.body_rows = snapshot
                .points
                .chunk_by(|one, next| one.row == next.row)
                .map(|row| PresentedBodyRowSnapshot {
                    output_row: row[0].row,
                    body_row: row[0].row - origin.row,
                    body_y: row[0].y - origin.y.round() as i64,
                })
                .collect();
        }
        Some(WindowLayoutQuery::new(
            walk.reached.to_lisp(),
            Some(snapshot),
        ))
    }
}

/// The width of one digit of the line numbers. `None` when their faces would
/// change the height of a row.
fn line_number_digit_width(
    service: &mut FontMetricsService,
    resolver: &FaceResolver,
    remapped: Option<&BorrowedLayoutBuffer<'_>>,
    frame_face: &PlainRunFace,
    frame_char_width: f32,
    margin: crate::types::OverlineMargin,
) -> Option<f32> {
    let mut width = frame_char_width;
    for role in LineNumberTextPrefixFace::ALL {
        let face = match remapped {
            Some(view) => FrameFaces::new(resolver)
                .for_window(view)
                .resolve_named_face(role.face_name()),
            None => resolver.resolve_named_face(role.face_name()),
        };
        let measured = PlainRunFace::measure(
            service,
            FaceId::new(BasicFaceId::SENTINEL),
            &face,
            frame_char_width,
            margin,
            false,
            &[],
        )?;
        if measured.vertical != frame_face.vertical {
            return None;
        }
        width = width.max(measured.char_width);
    }
    Some(width)
}

#[derive(PartialEq, Eq)]
struct FaceKey {
    text: Option<usize>,
    overlays: Vec<usize>,
}

/// How the faces of a query draw their text.
struct RunFaces<'a> {
    service: &'a mut FontMetricsService,
    resolver: &'a FaceResolver,
    /// The buffer, when it remaps faces.
    remapped: Option<&'a BorrowedLayoutBuffer<'a>>,
    base: ResolvedFace,
    frame_face: PlainRunFace,
    frame_char_width: f32,
    overline_margin: crate::types::OverlineMargin,
    has_tab: bool,
    others: &'a [char],
    known: Vec<(FaceKey, PlainRunFace)>,
}

impl RunFaces<'_> {
    /// The metrics of the default face with `text_face` and then
    /// `overlay_faces` over it.
    fn get(
        &mut self,
        text_face: Option<Value>,
        overlay_faces: Vec<Value>,
    ) -> Option<&PlainRunFace> {
        if text_face.is_none() && overlay_faces.is_empty() {
            return Some(&self.frame_face);
        }
        let key = FaceKey {
            text: text_face.map(|value| value.bits()),
            overlays: overlay_faces.iter().map(|value| value.bits()).collect(),
        };
        if let Some(known) = self.known.iter().position(|(known, _)| *known == key) {
            return Some(&self.known[known].1);
        }
        let sources = OrderedFaceSources::from_text_and_overlays(text_face, overlay_faces);
        let resolved = match self.remapped {
            Some(view) => self
                .resolver
                .resolve_buffer_face_sources_over(view, &self.base, &sources),
            None => self
                .resolver
                .resolve_face_sources_over(&self.base, &sources),
        };
        if !self.resolver.take_invalid_face_references().is_empty() {
            return None;
        }
        let measured = PlainRunFace::measure(
            self.service,
            FaceId::new(BasicFaceId::SENTINEL),
            resolved.as_ref().unwrap_or(&self.base),
            self.frame_char_width,
            self.overline_margin,
            self.has_tab,
            self.others,
        )?;
        self.known.push((key, measured));
        self.known.last().map(|(_, face)| face)
    }

    /// Whether every face is as tall as the default face.
    fn are_even(&self) -> bool {
        self.known.iter().all(|(_, face)| {
            face.vertical == self.frame_face.vertical
                && face.char_width == self.frame_face.char_width
        })
    }
}

/// Fontify the lines a query covers, as its layout would. `None` when that left
/// something for the caller to handle.
fn fontify(
    evaluator: &mut Context,
    frame_id: FrameId,
    window_id: WindowId,
    buffer_id: BufferId,
    range: CharRange,
) -> Option<()> {
    let point = {
        let frame = evaluator.frame_manager().get(frame_id)?;
        let Window::Leaf { point, .. } = frame.find_window(window_id)? else {
            return None;
        };
        if frame.selected_window == window_id {
            evaluator
                .buffer_manager()
                .get(buffer_id)?
                .point_char_pos()
                .to_lisp()
        } else {
            *point
        }
    };
    LayoutEngine::ensure_fontified_rust(
        evaluator,
        buffer_id,
        range.start().get() as i64,
        range.end().get() as i64,
        RedisplayFontificationRequest::VisibleWalk,
        ProbeRow::None,
        crate::coords::lisp_char_pos_to_layout_i64(point) + 1,
    );
    (!evaluator.redisplay_hook_flow_pending()).then_some(())
}

enum FoundLines {
    Ready(QueryLines),
    /// Only the fontification of these characters is missing.
    Unfontified(BufferId, CharRange),
}

#[derive(Clone, Copy)]
pub(super) struct LineNumberColumns {
    pub(super) width: i32,
    /// How many rows the window is taken to have when their numbers are counted.
    window_rows: usize,
}

/// The plain lines of one query and what their rows depend on.
struct QueryLines {
    buffer: BufferId,
    range: EmacsByteRange,
    count: usize,
    stop_after: Option<EmacsBytePos>,
    edge: Option<RowEdge>,
    line_capacity: usize,
    /// The query asks for the place of each character.
    with_points: bool,
    /// The rows are rows of the window, and not of the text alone.
    in_window: bool,
    line_numbers: Option<LineNumberColumns>,
    at_text_end: bool,
    has_tab: bool,
    others: Vec<char>,
    max_width: f32,
    height: Option<f32>,
    tab_width: i32,
    text_faces: TextFaces,
    overlays: LineOverlays,
    spaces: Vec<(EmacsBytePos, PlainSpace)>,
    prefixes: RowPrefixes,
    parts: Vec<EmacsByteRange>,
    hidden: Vec<EmacsByteRange>,
}

impl QueryLines {
    /// The lines `scope` covers, when nothing but their characters and faces
    /// decides how they look.
    fn find(
        evaluator: &Context,
        frame_id: FrameId,
        window_id: WindowId,
        scope: WindowLayoutQueryScope,
    ) -> Option<FoundLines> {
        let frame = evaluator.frame_manager().get(frame_id)?;
        let window = frame.find_window(window_id)?;
        let (buffer_id, start) = match scope {
            WindowLayoutQueryScope::Rows { start, .. }
            | WindowLayoutQueryScope::RowsUntil { start, .. }
            | WindowLayoutQueryScope::RowGeometry { start, .. }
            | WindowLayoutQueryScope::RowGeometryUntil { start, .. } => {
                (window.buffer_id()?, start)
            }
            WindowLayoutQueryScope::TextExtentGeometry { buffer, start, .. } => (buffer, start),
            _ => return None,
        };
        let buffer = evaluator.buffer_manager().get(buffer_id)?;
        let accessible = buffer.accessible_emacs_byte_region();
        let byte_pos = |pos| accessible.clamp(buffer.lisp_pos_to_emacs_byte_pos(pos));
        let start = byte_pos(start);
        let at_line_start = start == accessible.start()
            || buffer.emacs_byte_at_pos(EmacsBytePos::new(start.get() - 1)) == Some(b'\n');
        let (extent, max_width) = match scope {
            WindowLayoutQueryScope::TextExtentGeometry {
                end, width, height, ..
            } => (
                LineExtent::Text {
                    end: byte_pos(end),
                    height: height.map(|height| height.get() as f32),
                },
                width.map_or(f32::INFINITY, |width| width.min(i32::MAX as usize) as f32),
            ),
            WindowLayoutQueryScope::Rows { count, .. }
            | WindowLayoutQueryScope::RowGeometry { count, .. } => (
                LineExtent::Rows {
                    count: count.get(),
                    stop_after: None,
                },
                window_line_width(evaluator, frame_id, window_id)?,
            ),
            WindowLayoutQueryScope::RowsUntil {
                count, stop_after, ..
            }
            | WindowLayoutQueryScope::RowGeometryUntil {
                count, stop_after, ..
            } => (
                LineExtent::Rows {
                    count: count.get(),
                    stop_after: Some(byte_pos(stop_after)),
                },
                window_line_width(evaluator, frame_id, window_id)?,
            ),
            _ => return None,
        };
        let height = match extent {
            LineExtent::Text { end, height } if start < end => height,
            LineExtent::Rows { .. } if at_line_start => None,
            _ => return None,
        };
        if max_width <= 0.0 {
            return None;
        }
        let edge = match extent {
            LineExtent::Rows { .. } => window_row_edge(evaluator, frame_id, window, buffer),
            LineExtent::Text { .. } => None,
        };
        let overflow = edge.map(|edge| edge.overflow);
        let columns = max_width / frame.char_width.max(1.0);
        let row_capacity = match overflow {
            Some(RowOverflow::Wrap { .. }) => (columns * 1.25) as usize + 8,
            Some(RowOverflow::Cut) => (columns * 3.0) as usize + 8,
            None => (columns * 2.0) as usize,
        };
        let vars = evaluator.variables();
        let invisible = HiddenText::new(buffer, vars, window_id);
        let mut lines = plain_lines(
            buffer,
            start,
            extent,
            frame.char_height.max(1.0),
            row_capacity,
            overflow,
            invisible.as_ref(),
        )?;
        // The tab stops of a line count from its start.
        if lines.has_tab && !at_line_start {
            return None;
        }
        let range = EmacsByteRange::new(start, lines.end);
        let column_width = frame.char_width.max(1.0);
        let face_keys = face_property_keys(buffer, vars)?;
        let prefixes = RowPrefixes::find(buffer, &lines.parts, &face_keys, column_width)?;
        // The text behind the lines could give the empty last row a prefix.
        if lines.at_text_end
            && lines.end < buffer.total_emacs_byte_end_pos()
            && RowPrefixes::has_text_at(buffer, lines.end)
        {
            return None;
        }
        let text_end = if lines.at_text_end {
            lines.end
        } else {
            accessible.end()
        };
        let overlays = face_overlays(
            evaluator,
            buffer,
            &lines.parts,
            text_end,
            window_id,
            &face_keys,
        )?;
        let margins = overlays.margins.iter().flat_map(|(_, text)| text.others());
        for ch in prefixes.others().chain(margins) {
            if !lines.others.contains(&ch) {
                lines.others.push(ch);
            }
        }
        if !buffer_shows_text_plainly(
            evaluator,
            frame_id,
            window,
            buffer,
            lines.has_tab,
            &lines.others,
        ) {
            return None;
        }
        let line_numbers = if frame.minibuffer_window == Some(window_id) {
            DisplayLineNumbersMode::Off
        } else {
            DisplayLineNumbersMode::from_lisp_value(
                vars.value_in_buffer(Some(buffer), LayoutVar::DisplayLineNumbers.sym_id()),
            )
        };
        let line_numbers = if line_numbers.enabled() {
            if !matches!(extent, LineExtent::Rows { .. }) {
                return None;
            }
            Some(
                line_number_columns(
                    evaluator,
                    frame_id,
                    window,
                    buffer,
                    line_numbers,
                    start,
                    max_width / frame.char_width.max(1.0) + CONTINUATION_COLUMNS as f32,
                )
                .filter(|columns| columns.width > 0)?,
            )
        } else {
            None
        };
        if !buffer.text_props_is_empty()
            && HAZARD_TEXT_PROPERTIES.iter().any(|property| {
                let property = Value::from_sym_id(property.id());
                lines
                    .parts
                    .iter()
                    .any(|&range| text_property_in_range(buffer, range, property))
            })
        {
            return None;
        }
        let text_faces = TextFaces::find(evaluator, buffer, &lines.parts, face_keys)?;
        let mut spaces = Vec::new();
        for &part in &lines.parts {
            plain_spaces(buffer, part, column_width, &mut spaces)?;
        }
        // A space shown for a character comes before the hiding of its text.
        if spaces
            .iter()
            .any(|(pos, _)| lines.hidden.iter().any(|hidden| holds(hidden, *pos)))
        {
            return None;
        }
        // A tab behind such a space has other stops.
        if lines.has_tab && !spaces.is_empty() {
            return None;
        }
        if vars
            .value_in_buffer(
                Some(buffer),
                crate::fixed_symbols::FONTIFICATION_FUNCTIONS.id(),
            )
            .is_some_and(|functions| !functions.is_nil())
            && let Some(missing) = lines
                .shown
                .iter()
                .map(|&shown| char_range(buffer, shown))
                .find(|&shown| {
                    !neovm_core::window::display::char_range_is_fully_fontified(
                        evaluator, buffer, shown,
                    )
                })
        {
            return matches!(extent, LineExtent::Rows { .. })
                .then_some(FoundLines::Unfontified(buffer_id, missing));
        }
        let (count, stop_after) = match extent {
            LineExtent::Rows { count, stop_after } => (count, stop_after),
            LineExtent::Text { .. } => (usize::MAX, None),
        };
        Some(FoundLines::Ready(Self {
            buffer: buffer_id,
            range,
            count,
            stop_after,
            edge,
            line_capacity: match overflow {
                Some(RowOverflow::Cut) => row_capacity,
                _ => usize::MAX,
            },
            with_points: matches!(
                scope,
                WindowLayoutQueryScope::Rows { .. } | WindowLayoutQueryScope::RowsUntil { .. }
            ),
            in_window: matches!(extent, LineExtent::Rows { .. }),
            line_numbers,
            at_text_end: lines.at_text_end,
            has_tab: lines.has_tab,
            others: lines.others,
            max_width,
            height,
            tab_width: resolve_single_layout_var(buffer, vars, LayoutVar::TabWidth)
                .and_then(|value| value.as_fixnum())
                .filter(|width| (1..=1000).contains(width))
                .unwrap_or(8) as i32,
            text_faces,
            overlays,
            spaces,
            prefixes,
            parts: lines.parts,
            hidden: lines.hidden,
        }))
    }
}

/// What the lines of `buffer` do at the edge of `window`. `None` when they mark
/// the edge with a glyph, or break at more than blanks.
fn window_row_edge(
    evaluator: &Context,
    frame_id: FrameId,
    window: &Window,
    buffer: &Buffer,
) -> Option<RowEdge> {
    let frames = evaluator.frame_manager();
    let frame = frames.get(frame_id)?;
    let vars = evaluator.variables();
    let Window::Leaf {
        bounds,
        hscroll,
        margins,
        ..
    } = window
    else {
        return None;
    };
    let set = |var: LayoutVar| {
        vars.value_in_buffer(Some(buffer), var.sym_id())
            .is_some_and(|value| !value.is_nil())
    };
    let overflow = match effective_wrap_mode(window, buffer, frame, vars, *hscroll) {
        LineWrapMode::Truncate => RowOverflow::Cut,
        LineWrapMode::Wrap => {
            let at_words = set(LayoutVar::WordWrap);
            if at_words && set(LayoutVar::WordWrapByCategory) {
                return None;
            }
            RowOverflow::Wrap { at_words }
        }
    };
    let window_id = window.id();
    let (left_fringe, right_fringe, ..) = frames.window_fringes(window_id)?;
    if left_fringe <= 0 || right_fringe <= 0 {
        return None;
    }
    let beside_text = left_fringe + right_fringe + frames.window_scroll_bar_area_width(window_id);
    Some(RowEdge {
        width: bounds.width
            - beside_text as f32
            - (margins.left() + margins.right()) as f32 * frame.char_width.max(1.0),
        overflow,
    })
}

/// What a continuation glyph or a cursor behind the text could need.
const CONTINUATION_COLUMNS: i64 = 2;

pub(super) fn line_number_columns(
    evaluator: &Context,
    frame_id: FrameId,
    window: &Window,
    buffer: &Buffer,
    mode: DisplayLineNumbersMode,
    start: EmacsBytePos,
    text_columns: f32,
) -> Option<LineNumberColumns> {
    // The other numbers count from point or from wrapped rows.
    if mode == DisplayLineNumbersMode::Visual {
        return None;
    }
    let frame = evaluator.frame_manager().get(frame_id)?;
    frame.layout_inputs().smallest_opened_font_height?;
    let window_rows = window
        .display()?
        .glyph_matrix_row_scale
        .snapshot()
        .allocated_rows()?;
    let vars = evaluator.variables();
    let value = |var| resolve_single_layout_var(buffer, vars, var);
    let set = |var| value(var).is_some_and(|value| !value.is_nil());
    let offset = value(LayoutVar::DisplayLineNumbersOffset).and_then(|value| value.as_fixnum());
    let count_begin = if set(LayoutVar::DisplayLineNumbersWiden)
        || (mode == DisplayLineNumbersMode::Absolute && offset.is_some_and(|offset| offset != 0))
    {
        EmacsBytePos::new(0)
    } else {
        buffer.accessible_emacs_byte_region().start()
    };
    let width = line_number_field_columns(
        mode,
        set(LayoutVar::DisplayLineNumbersCurrentAbsolute),
        value(LayoutVar::DisplayLineNumbersWidth)
            .and_then(|value| value.as_fixnum())
            .filter(|width| *width >= 0),
        window_rows,
        text_columns,
        || RustBufferAccess::new(buffer).count_lines(count_begin.get() as i64, start.get() as i64),
    );
    Some(LineNumberColumns { width, window_rows })
}

/// How wide a line can be in the window and still be one row for certain: the
/// text area without [`CONTINUATION_COLUMNS`]. `None` when the window shows its lines from a column
/// other than the first.
fn window_line_width(evaluator: &Context, frame_id: FrameId, window_id: WindowId) -> Option<f32> {
    let frames = evaluator.frame_manager();
    let frame = frames.get(frame_id)?;
    let Window::Leaf {
        bounds,
        hscroll: 0,
        margins,
        ..
    } = frame.find_window(window_id)?
    else {
        return None;
    };
    let (left_fringe, right_fringe, ..) = frames.window_fringes(window_id)?;
    let beside_text = left_fringe
        + right_fringe
        + frames.window_scroll_bar_area_width(window_id)
        + frame.effective_divider_width(FrameDivider::Right);
    let columns = (margins.left() + margins.right()) as i64 + CONTINUATION_COLUMNS;
    Some(bounds.width - beside_text as f32 - columns as f32 * frame.char_width.max(1.0))
}
