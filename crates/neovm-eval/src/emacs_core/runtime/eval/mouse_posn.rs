//! The parts of a mouse position that describe the thing under the pointer:
//! where inside it the pointer is, the image it shows and that image's hot
//! spots.

use super::Context;
use super::data::posn_object_extent::{retained_posn_extent, window_part_of_region};
use super::data::window_state::{
    DisplayPointSnapshot, Frame, FrameLogicalSpace, PixelRect, PosnOrigins, PresentationId,
    WindowChromeLine, WindowDisplaySnapshot, WindowPart, WindowPresentationSnapshot, WindowRegions,
    char_property_window_lookup,
};
use super::display_query_hooks::window_regions_at;
use super::keyboard::{MousePosnDescriptor, MousePosnMetrics};
use neomacs_display_protocol::PresentedHit;
use neomacs_display_protocol::glyph_matrix::GlyphArea;
use neomacs_display_protocol::posn_object_extent::PosnPointRole;
use neovm_edit::buffer::LispCharPos1;
use neovm_edit::emacs_core::display_metrics::WindowId;
use neovm_value::display_vocab::FrameId;
use neovm_value::value::{Value, list_to_vec};

/// A mouse event in a window, as the frame on the screen resolved it.
pub(super) struct PresentedWindowClick<'a> {
    pub(super) frame: &'a Frame,
    pub(super) window: WindowId,
    pub(super) presentation: &'a WindowPresentationSnapshot,
    pub(super) regions: WindowRegions,
    pub(super) hit: PresentedHit,
    pub(super) x: f32,
    pub(super) y: f32,
}

fn pixels(width: f32) -> i64 {
    width.round() as i64
}

fn width_of(rect: Option<PixelRect<FrameLogicalSpace>>) -> i64 {
    rect.map_or(0, |rect| pixels(rect.width().get()))
}

impl<'a> PresentedWindowClick<'a> {
    pub(super) fn new(
        frame: &'a Frame,
        window: WindowId,
        presentation: u64,
        hit: PresentedHit,
        (x, y): (f32, f32),
    ) -> Option<Self> {
        let publication = frame.active_presentation_geometry()?;
        let regions = window_regions_at(&publication, PresentationId::new(presentation), window)?;
        Some(Self {
            frame,
            window,
            // Only the `LiveWindow` variant has positions in the window's own
            // buffer. An inactive mini-window shows an echo buffer.
            presentation: frame.active_window_presentation(window)?,
            regions,
            hit,
            x,
            y,
        })
    }

    fn part(&self) -> Option<WindowPart> {
        match window_part_of_region(self.hit.region().kind())? {
            // The handle of an edge without a divider is the border.
            WindowPart::RightDivider if self.regions.right_divider().is_none() => {
                Some(WindowPart::VerticalBorder)
            }
            part => Some(part),
        }
    }

    /// The click in whole pixels, as Emacs receives it, relative to the window.
    fn in_window(&self) -> (i64, i64) {
        let corner = self.regions.outer().origin();
        (
            pixels(self.x.floor() - corner.x().get()),
            pixels(self.y.floor() - corner.y().get()),
        )
    }

    fn column_width(&self) -> i64 {
        pixels(self.frame.char_width.max(1.0))
    }

    /// The display element that is hit or nearest, and the click in the text
    /// area's own coordinates.
    fn text_point(
        &self,
        snapshot: &WindowDisplaySnapshot,
        part: Option<WindowPart>,
    ) -> Option<(DisplayPointSnapshot, (i64, i64))> {
        let body = self.regions.text_body().origin();
        let outer = self.regions.outer().origin();
        let text_x = pixels(self.x.floor() - body.x().get());
        let (_, window_y) = self.in_window();
        let chrome_height = snapshot.header_line_height + snapshot.tab_line_height;
        let nearest = part
            .and_then(|part| part.nearest_text_coordinate(text_x, window_y, chrome_height))
            .and_then(|at| {
                Some((
                    snapshot.point_at_coords(at)?,
                    (at.text_area_x(), at.text_area_y()),
                ))
            });
        let hit = self
            .hit
            .text_position()
            .filter(|_| part == Some(WindowPart::Text));
        let Some(hit) = hit else {
            return nearest;
        };
        let bounds = hit.bounds();
        let point = DisplayPointSnapshot {
            buffer_pos: LispCharPos1::new(hit.buffer_position()),
            role: hit.point_role(),
            x: pixels(bounds.x() - body.x().get()),
            y: pixels(bounds.y() - outer.y().get()),
            width: pixels(bounds.width()),
            height: pixels(bounds.height()),
            row: snapshot.output_row_for_body_row(hit.row()),
            col: hit.column(),
        };
        match nearest {
            // Both name the same element, but only the snapshot knows how wide
            // it is when it stands at the end of a line.
            Some((nearest, click))
                if nearest.buffer_pos == point.buffer_pos && nearest.row == point.row =>
            {
                Some((nearest, click))
            }
            Some((_, click)) => Some((point, click)),
            None => Some((point, (text_x, window_y - chrome_height))),
        }
    }

    /// The pixels `(X Y WIDTH HEIGHT)` in which a motion is not worth an event: a
    /// display element, or a column of a place in the text area that shows none.
    pub(super) fn motion_cell(&self) -> Option<(i64, i64, i64, i64)> {
        if self.part() != Some(WindowPart::Text) {
            return None;
        }
        let (x, y) = (self.x.floor(), self.y.floor());
        let column = self.column_width();
        let hit = self.hit.text_position().map(|hit| hit.bounds());
        let Some(row) = hit.filter(|bounds| {
            (bounds.y()..bounds.y() + bounds.height()).contains(&y)
                && (bounds.x()..bounds.x() + bounds.width()).contains(&x)
        }) else {
            let body = self.regions.text_body().origin();
            let line = pixels(self.frame.char_height.max(1.0));
            let from = |at: f32, start: f32, size: i64| pixels(at - start).rem_euclid(size);
            return Some((
                pixels(x) - from(x, body.x().get(), column),
                pixels(y) - from(y, body.y().get(), line),
                column,
                line,
            ));
        };
        let snapshot = self.presentation.display_snapshot();
        let (point, (at, _)) = self.text_point(snapshot, Some(WindowPart::Text))?;
        let inside = at - point.x;
        let (from, width) = if (0..point.width.max(1)).contains(&inside) {
            (inside, point.width.max(1))
        } else {
            // The end of a line takes the rest of it, but only a column at a
            // time.
            (inside.rem_euclid(column), column)
        };
        Some((
            pixels(x) - from,
            row.y().floor() as i64,
            width,
            row.height().ceil().max(1.0) as i64,
        ))
    }

    /// The distance from the edges and the size that a part reports which
    /// shows no text of its own.
    fn part_place(&self, part: WindowPart) -> Option<(i64, i64, Option<i64>)> {
        let (x, y) = self.in_window();
        let regions = &self.regions;
        Some(match part {
            WindowPart::LeftFringe | WindowPart::RightFringe => {
                let outside = regions
                    .left_fringe()
                    .zip(regions.left_margin())
                    .is_some_and(|(fringe, margin)| {
                        fringe.origin().x().get() < margin.origin().x().get()
                    });
                let widths = (
                    width_of(regions.left_margin()),
                    width_of(Some(regions.text_body())),
                    width_of(regions.right_margin()),
                );
                let text_top = regions.text_body().origin().y().get();
                (
                    fringe_dx(part, x, widths, outside),
                    pixels(self.y.floor() - text_top),
                    None,
                )
            }
            WindowPart::VerticalBorder => (0, y, Some(1)),
            WindowPart::RightDivider => (x, y, Some(width_of(regions.right_divider()))),
            WindowPart::BottomDivider => (
                x,
                y,
                regions
                    .bottom_divider()
                    .map(|rect| pixels(rect.height().get())),
            ),
            WindowPart::VerticalScrollBar | WindowPart::HorizontalScrollBar => {
                let bounds = self.hit.region().bounds();
                let across = if part == WindowPart::VerticalScrollBar {
                    bounds.width()
                } else {
                    bounds.height()
                };
                (x, y, Some(pixels(across)))
            }
            _ => return None,
        })
    }
}

impl Context {
    pub(super) fn presented_window_position(&self, click: PresentedWindowClick<'_>) -> Value {
        let part = click.part();
        let (x, y) = match part {
            // The corners stay in the publication's units; the difference is
            // rounded once.
            Some(part) => part
                .posn_coordinate(
                    (click.x.floor(), click.y.floor()),
                    PosnOrigins::from_regions(&click.regions),
                )
                .xy(),
            None => click.in_window(),
        };
        let mut position = MousePosnDescriptor {
            window_or_frame: Value::make_window(click.window.0),
            area: part.and_then(WindowPart::area_symbol),
            x,
            y,
            metrics: MousePosnMetrics::default(),
        };
        let snapshot = click.presentation.display_snapshot();
        if let Some(line) = part.and_then(WindowPart::chrome_line) {
            let string =
                Self::presented_string_position_value(self, click.frame, click.window, click.hit);
            let place = self.chrome_place(&click, line, snapshot, &mut position.metrics);
            let image = string.and_then(|string| self.image_of_string(string, place));
            return mouse_posn_with_object(position, string, image);
        }
        let text = self.text_under(&click, part);
        position.metrics = match &text {
            Some(text) => MousePosnMetrics {
                point: Some(text.position),
                col: Some(text.col),
                row: Some(text.row),
                width: Some(text.place.width),
                height: Some(text.place.height),
                anchor_x: Some(text.place.dx),
                anchor_y: Some(text.place.dy),
            },
            None => MousePosnMetrics {
                point: click
                    .frame
                    .find_window(click.window)
                    .and_then(Self::window_point),
                ..Default::default()
            },
        };
        if let Some((dx, dy, width)) = part.and_then(|part| click.part_place(part)) {
            position.metrics.col = Some(0);
            position.metrics.anchor_x = Some(dx);
            position.metrics.anchor_y = Some(dy);
            position.metrics.width = width.or(position.metrics.width);
            position.metrics.row.get_or_insert(0);
            position.metrics.height.get_or_insert(0);
        }
        let (string, image) = text.map_or((None, None), |text| (text.string, text.image));
        mouse_posn_with_object(position, string, image)
    }

    /// What the text area shows under the pointer, or next to it.
    fn text_under(
        &self,
        click: &PresentedWindowClick<'_>,
        part: Option<WindowPart>,
    ) -> Option<TextUnder> {
        let WindowPresentationSnapshot::LiveWindow(_) = click.presentation else {
            return None;
        };
        let snapshot = click.presentation.display_snapshot();
        let (point, at) = click.text_point(snapshot, part)?;
        let tty = click.frame.effective_window_system().is_none();
        let column_width = click.column_width();
        let clicked = snapshot.clicked_text(&point, at, column_width, tty && column_width == 1);
        let on_text = part == Some(WindowPart::Text);
        let (width, height) = if on_text && tty && click.frame.posn_object_extent_mode().enabled() {
            retained_posn_extent(Some(snapshot), point.row, point.col, GlyphArea::Text).dimensions()
        } else {
            (point.width.max(1), point.height.max(1))
        };
        let mut text = TextUnder {
            position: point.buffer_pos.as_i64(),
            col: clicked.col,
            row: clicked.row,
            place: GlyphPlace {
                dx: clicked.dx,
                dy: clicked.dy,
                width,
                height,
            },
            string: None,
            image: None,
        };
        if !on_text {
            return Some(text);
        }
        text.string = snapshot
            .display_strings
            .lookup(point.row, point.x, point.col, point.buffer_pos)
            .and_then(|(root, index)| {
                let object = self.materialize(root).ok()?.value();
                Some(Value::cons(object, Value::fixnum(i64::from(index))))
            });
        text.image = match text.string {
            Some(string) => self.image_of_string(string, text.place),
            None => self.clicked_image(
                ImageOwner::Buffer {
                    window: click.window,
                    position: text.position,
                },
                text.place,
            ),
        };
        Some(text)
    }

    /// The help of the image or the string under the pointer: `(HELP OBJECT
    /// POSITION)`. Overlays and the text itself come elsewhere.
    pub(super) fn help_of_shown_object(
        &self,
        click: &PresentedWindowClick<'_>,
        of_string: bool,
    ) -> Option<(Value, Value, i64)> {
        let text = self.text_under(click, click.part())?;
        if !of_string {
            let help = text.image?.hot_spot_property("help-echo")?;
            let buffer = click.frame.find_window(click.window)?.buffer_id()?;
            return Some(match text.string {
                Some(string) => (help, string.cons_car(), string.cons_cdr().as_fixnum()?),
                None => (help, Value::make_buffer(buffer), text.position),
            });
        }
        let string = text.string?;
        let help = neovm_edit::emacs_core::textprop::builtin_get_text_property_in_state(
            self.variables(),
            &self.edit.buffers,
            &[
                string.cons_cdr(),
                Value::symbol("help-echo"),
                string.cons_car(),
            ],
        )
        .ok()
        .filter(|help| !help.is_nil())?;
        Some((help, string.cons_car(), string.cons_cdr().as_fixnum()?))
    }

    /// The column, row and glyph under a click on a mode, header or tab line.
    fn chrome_place(
        &self,
        click: &PresentedWindowClick<'_>,
        line: WindowChromeLine,
        snapshot: &WindowDisplaySnapshot,
        metrics: &mut MousePosnMetrics,
    ) -> GlyphPlace {
        let (x, y) = click.in_window();
        let line = snapshot.chrome_line_hit(
            line,
            x,
            y,
            pixels(click.regions.outer().height().get()),
            pixels(click.frame.char_height.max(1.0)),
            click.column_width(),
        );
        let mut place = GlyphPlace {
            dx: line.dx,
            dy: line.dy,
            width: line.width,
            height: line.height,
        };
        if let Some(glyph) = click.hit.string_position() {
            place.dx = pixels(click.x.floor() - glyph.bounds().x());
            place.width = pixels(glyph.bounds().width());
        }
        metrics.col = Some(line.col);
        metrics.row = Some(line.row);
        metrics.anchor_x = Some(place.dx);
        metrics.anchor_y = Some(place.dy);
        metrics.width = Some(place.width);
        metrics.height = Some(place.height);
        place
    }

    fn image_of_string(&self, string: Value, place: GlyphPlace) -> Option<ClickedImage> {
        let index = string.cons_cdr().as_fixnum()?;
        self.clicked_image(
            ImageOwner::String {
                string: string.cons_car(),
                index,
            },
            place,
        )
    }
}

struct TextUnder {
    position: i64,
    col: i64,
    row: i64,
    place: GlyphPlace,
    /// `(STRING . INDEX)` of a display or overlay string.
    string: Option<Value>,
    image: Option<ClickedImage>,
}

/// A position on the tab bar, the tool bar or the menu bar of a frame.
pub(super) fn frame_bar_position(
    frame: FrameId,
    area: Option<&'static str>,
    (x, y): (f32, f32),
    string: Option<Value>,
) -> Value {
    let position = MousePosnDescriptor {
        window_or_frame: Value::make_frame(frame.0),
        area,
        x: pixels(x),
        y: pixels(y),
        metrics: MousePosnMetrics::default(),
    };
    mouse_posn_with_object(position, string, None)
}

/// The position with the string and the image under the pointer.
fn mouse_posn_with_object(
    position: MousePosnDescriptor,
    string: Option<Value>,
    image: Option<ClickedImage>,
) -> Value {
    let value = Context::mouse_posn_descriptor_value(position);
    let value = match string {
        Some(string) => replace_parts(value, [(4, string)]),
        None => value,
    };
    match image {
        Some(image) => image.object_of(value),
        None => value,
    }
}

pub(super) fn replace_parts<const N: usize>(
    position: Value,
    changes: [(usize, Value); N],
) -> Value {
    let Some(mut parts) = list_to_vec(&position) else {
        return position;
    };
    for (index, value) in changes {
        if let Some(part) = parts.get_mut(index) {
            *part = value;
        }
    }
    Value::list(parts)
}

/// The row and column a click reports, and its distance from the display
/// element it hit (GNU `buffer_posn_from_coords`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClickedText {
    pub col: i64,
    pub row: i64,
    pub dx: i64,
    pub dy: i64,
}

impl WindowDisplaySnapshot {
    /// Describe a click at `(x, y)` of the text area that hit `point`.
    pub fn clicked_text(
        &self,
        point: &DisplayPointSnapshot,
        (x, y): (i64, i64),
        column_width: i64,
        tty_cell_grid: bool,
    ) -> ClickedText {
        let (row, body_y) = self.text_body_position(point.row, point.y);
        let dy = y.saturating_sub(body_y);
        // The walk stops at x = 0 before it has produced the line number.
        // Below the last line it goes on to the end of the text.
        if x == 0 && point.x > 0 && dy < point.height.max(1) {
            return ClickedText {
                col: 0,
                row,
                dx: 0,
                dy,
            };
        }
        // A terminal draws a wide element as one glyph per column.
        let inside_cells = tty_cell_grid
            && matches!(
                point.role,
                PosnPointRole::Glyph | PosnPointRole::OverlayString
            )
            && x >= point.x
            && x < point.x.saturating_add(point.width.max(1));
        let dx = x.saturating_sub(point.x);
        // Between two elements is a glyph without a position, such as a dot of
        // an ellipsis. The line number in front of a row is not walked over.
        if dx < 0
            && (0..point.height.max(1)).contains(&dy)
            && self
                .iter_row_points(point.row)
                .any(|before| before.role.is_hit_testable() && before.x < x)
        {
            let column_width = column_width.max(1);
            return ClickedText {
                col: point.col.saturating_add(dx.div_euclid(column_width)).max(0),
                row,
                dx: dx.rem_euclid(column_width),
                dy,
            };
        }
        ClickedText {
            col: point.column_for_click(x, column_width),
            row,
            dx: if inside_cells { 0 } else { dx },
            dy,
        }
    }
}

/// The place whose `display` property may show an image.
#[derive(Clone, Copy, Debug)]
pub enum ImageOwner {
    Buffer { window: WindowId, position: i64 },
    String { string: Value, index: i64 },
}

/// An image glyph and the place inside the image.
#[derive(Clone, Copy, Debug)]
pub struct ClickedImage {
    pub spec: Value,
    pub dx: i64,
    pub dy: i64,
    pub width: i64,
    pub height: i64,
    /// The hot spot `(AREA ID PLIST)` of the image's `:map` at that place.
    hot_spot: Option<Value>,
}

impl ClickedImage {
    /// `position` with this image as its object. A hot spot of the image names
    /// the area.
    pub fn object_of(&self, position: Value) -> Value {
        let position = replace_parts(
            position,
            [
                (7, self.spec),
                (
                    8,
                    Value::cons(Value::fixnum(self.dx), Value::fixnum(self.dy)),
                ),
                (
                    9,
                    Value::cons(Value::fixnum(self.width), Value::fixnum(self.height)),
                ),
            ],
        );
        match self.hot_spot {
            Some(hot_spot) => replace_parts(position, [(1, hot_spot.cons_cdr().cons_car())]),
            None => position,
        }
    }

    fn hot_spot_property(&self, name: &str) -> Option<Value> {
        let plist = *list_to_vec(&self.hot_spot?)?.get(2)?;
        plist_value(&list_to_vec(&plist)?, name)
    }
}

/// The place inside a glyph and the size of the glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlyphPlace {
    pub dx: i64,
    pub dy: i64,
    pub width: i64,
    pub height: i64,
}

impl Context {
    /// The image that `owner` shows in the text area or on a mode, header or
    /// tab line.
    pub fn clicked_image(&self, owner: ImageOwner, place: GlyphPlace) -> Option<ClickedImage> {
        let (position, object) = match owner {
            ImageOwner::Buffer { window, position } => (position, Value::make_window(window.0)),
            ImageOwner::String { string, index } => (index, string),
        };
        let display =
            neovm_edit::emacs_core::textprop::builtin_get_char_property_with_window_lookup(
                self.variables(),
                &self.edit.buffers,
                char_property_window_lookup(Some(self.frame_manager())),
                &[Value::fixnum(position), Value::symbol("display"), object],
            )
            .ok()?;
        let image = shown_image(display, 0)?;
        let (hmargin, vmargin) = image_margins(image.spec);
        let (slice_x, slice_y) = image.slice.unwrap_or((0, 0));
        let dx = place.dx.saturating_add(slice_x);
        let dy = place.dy.saturating_add(slice_y);
        let hot_spot = image_property(image.spec, ":map")
            .map(|map| find_hot_spot(map, dx, dy))
            .filter(|spot| spot.is_cons() && spot.cons_cdr().is_cons());
        Some(ClickedImage {
            spec: image.spec,
            dx,
            dy,
            width: (place.width - 2 * hmargin).max(0),
            height: (place.height - 2 * vmargin).max(0),
            hot_spot,
        })
    }
}

struct ShownImage {
    spec: Value,
    slice: Option<(i64, i64)>,
}

/// The image of a `display` property outside the margins.
fn shown_image(display: Value, depth: usize) -> Option<ShownImage> {
    if depth > 8 {
        return None;
    }
    if let Some(specs) = display.as_vector_data() {
        return first_image(&specs.iter().collect::<Vec<_>>(), depth);
    }
    if !display.is_cons() {
        return None;
    }
    match display.cons_car().as_bare_symbol_name() {
        Some("image") => Some(ShownImage {
            spec: display,
            slice: None,
        }),
        Some("when") => {
            let rest = display.cons_cdr();
            rest.is_cons()
                .then(|| shown_image(rest.cons_cdr(), depth + 1))
                .flatten()
        }
        Some(_) => None,
        // `((margin AREA) SPEC)` stands in a margin.
        None if display.cons_car().is_cons()
            && display.cons_car().cons_car().as_bare_symbol_name() == Some("margin") =>
        {
            None
        }
        None => first_image(&list_to_vec(&display)?, depth),
    }
}

fn first_image(specs: &[Value], depth: usize) -> Option<ShownImage> {
    let mut found = specs
        .iter()
        .find_map(|spec| shown_image(*spec, depth + 1))?;
    found.slice = specs.iter().find_map(|spec| {
        let slice = list_to_vec(spec)?;
        if slice.first()?.as_bare_symbol_name() != Some("slice") {
            return None;
        }
        Some((slice.get(1)?.as_fixnum()?, slice.get(2)?.as_fixnum()?))
    });
    Some(found)
}

fn plist_value(plist: &[Value], name: &str) -> Option<Value> {
    plist
        .chunks_exact(2)
        .find(|pair| pair[0].as_bare_symbol_name() == Some(name))
        .map(|pair| pair[1])
        .filter(|value| !value.is_nil())
}

fn image_property(spec: Value, name: &str) -> Option<Value> {
    plist_value(list_to_vec(&spec)?.get(1..)?, name)
}

/// The margin of an image on one side: `:margin` and `:relief` together.
fn image_margins(spec: Value) -> (i64, i64) {
    let (h, v) = match image_property(spec, ":margin") {
        Some(margin) if margin.is_cons() => (
            margin.cons_car().as_fixnum().unwrap_or(0),
            margin.cons_cdr().as_fixnum().unwrap_or(0),
        ),
        Some(margin) => {
            let margin = margin.as_fixnum().unwrap_or(0);
            (margin, margin)
        }
        None => (0, 0),
    };
    let relief = image_property(spec, ":relief")
        .and_then(|relief| relief.as_fixnum())
        .map_or(0, i64::abs);
    (h.max(0) + relief, v.max(0) + relief)
}

/// The first element `(AREA ID PLIST)` of an image map that holds `(x, y)`,
/// or nil (GNU `find_hot_spot`).
pub fn find_hot_spot(map: Value, x: i64, y: i64) -> Value {
    let mut tail = map;
    while tail.is_cons() {
        let element = tail.cons_car();
        if element.is_cons() && hot_spot_holds(element.cons_car(), x, y) {
            return element;
        }
        tail = tail.cons_cdr();
    }
    Value::NIL
}

fn point_of(value: Value) -> Option<(i64, i64)> {
    if !value.is_cons() {
        return None;
    }
    Some((value.cons_car().as_fixnum()?, value.cons_cdr().as_fixnum()?))
}

fn hot_spot_holds(area: Value, x: i64, y: i64) -> bool {
    if !area.is_cons() {
        return false;
    }
    let shape = area.cons_cdr();
    match area.cons_car().as_bare_symbol_name() {
        Some("rect") if shape.is_cons() => {
            match (point_of(shape.cons_car()), point_of(shape.cons_cdr())) {
                (Some((left, top)), Some((right, bottom))) => {
                    (left..=right).contains(&x) && (top..=bottom).contains(&y)
                }
                _ => false,
            }
        }
        Some("circle") if shape.is_cons() => {
            match (point_of(shape.cons_car()), shape.cons_cdr().as_number_f64()) {
                (Some((center_x, center_y)), Some(radius)) => {
                    let (dx, dy) = ((center_x - x) as f64, (center_y - y) as f64);
                    dx * dx + dy * dy <= radius * radius
                }
                _ => false,
            }
        }
        Some("poly") => shape
            .as_vector_data()
            .and_then(|corners| corners.iter().map(|v| v.as_fixnum()).collect())
            .is_some_and(|corners: Vec<i64>| polygon_holds(&corners, x, y)),
        _ => false,
    }
}

/// Count the edges above `(x, y)`: an odd number means inside.
fn polygon_holds(corners: &[i64], x: i64, y: i64) -> bool {
    let n = corners.len();
    if n < 6 || n % 2 != 0 {
        return false;
    }
    let (mut x0, mut y0) = (corners[n - 2], corners[n - 1]);
    let mut inside = false;
    for corner in corners.chunks_exact(2) {
        let (x1, y1) = (x0, y0);
        (x0, y0) = (corner[0], corner[1]);
        if (x0 >= x) == (x1 >= x) || (y > y0 && y > y1) {
            continue;
        }
        if y < y0 + ((y1 - y0) * (x - x0)) / (x1 - x0) {
            inside = !inside;
        }
    }
    inside
}

/// How far the pointer is from the left edge of a fringe, by GNU's sum, which
/// leaves out the left fringe for the right one.
pub fn fringe_dx(
    part: WindowPart,
    window_x: i64,
    (left_margin, text, right_margin): (i64, i64, i64),
    outside_margins: bool,
) -> i64 {
    match (part, outside_margins) {
        (WindowPart::LeftFringe, true) => window_x,
        (WindowPart::LeftFringe, false) => window_x - left_margin,
        (_, true) => window_x - left_margin - text - right_margin,
        (_, false) => window_x - left_margin - text,
    }
}
