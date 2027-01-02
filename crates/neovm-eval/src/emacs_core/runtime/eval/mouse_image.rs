//! The image under a click: where inside it the pointer is, and the hot spots
//! of its `:map`.

use super::Context;
use super::data::shown_rows::WindowPosn;
use super::data::window_state::{WindowPart, char_property_window_lookup};
use neovm_edit::emacs_core::display_metrics::WindowId;
use neovm_value::value::{Value, list_to_vec};

fn replace_parts<const N: usize>(position: Value, changes: [(usize, Value); N]) -> Value {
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

    pub(super) fn hot_spot_property(&self, name: &str) -> Option<Value> {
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
    /// The image that a click resolved to POSN hit. STRING is the
    /// `(STRING . INDEX)` of that click.
    pub fn image_of_posn(
        &self,
        window: WindowId,
        part: WindowPart,
        posn: &WindowPosn<'_>,
        string: Option<Value>,
    ) -> Option<ClickedImage> {
        let owner = match string {
            Some(string) => ImageOwner::String {
                string: string.cons_car(),
                index: string.cons_cdr().as_fixnum()?,
            },
            None if part == WindowPart::Text => ImageOwner::Buffer {
                window,
                position: posn.point.as_i64(),
            },
            None => return None,
        };
        self.clicked_image(
            owner,
            GlyphPlace {
                dx: posn.dx,
                dy: posn.dy,
                width: posn.width,
                height: posn.height,
            },
        )
    }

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
