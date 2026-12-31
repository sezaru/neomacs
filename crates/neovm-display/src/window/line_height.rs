//! The height of a line with its `line-spacing`.

use super::{Frame, FrameParam};
use neovm_value::value::Value;

/// The part of a line of `line_height` pixels that `line-spacing` VALUE adds
/// (GNU `gui_set_line_spacing` and `init_iterator`): pixels, a fraction of the
/// line, or one of them above and below it.
pub fn line_spacing_px(value: Value, line_height: i64) -> i64 {
    let pixels = |value: Value| {
        value
            .as_fixnum()
            .filter(|pixels| (0..=i64::from(i32::MAX)).contains(pixels))
    };
    let fraction = |value: Value| {
        value
            .as_float()
            .filter(|fraction| fraction.is_finite() && *fraction >= 0.0)
    };
    let of_line = |fraction: f64| (fraction * line_height as f64) as i64;
    if value.is_cons() {
        let (above, below) = (value.cons_car(), value.cons_cdr());
        return pixels(above)
            .zip(pixels(below))
            .map(|(above, below)| above.saturating_add(below))
            .or_else(|| {
                fraction(above)
                    .zip(fraction(below))
                    .map(|(above, below)| of_line(above + below))
            })
            .unwrap_or(0);
    }
    pixels(value)
        .or_else(|| fraction(value).map(of_line))
        .unwrap_or(0)
}

/// The spacing of the rows of a buffer with `line-spacing` VALUE, in pixels.
pub fn extra_line_spacing_px(value: Option<Value>, frame: &Frame) -> i64 {
    value
        .filter(|value| !value.is_nil())
        .or_else(|| frame.known_parameter(FrameParam::LineSpacing))
        .map_or(0, |value| {
            line_spacing_px(value, super::frame_line_height(frame))
        })
}

/// The line that scroll margins and pages are counted in for a buffer with
/// `line-spacing` VALUE (GNU `default_line_pixel_height`). A fraction is
/// rounded here, and cut off in the rows themselves.
pub fn default_line_pixel_height(value: Option<Value>, frame: &Frame) -> i64 {
    let line_height = super::frame_line_height(frame);
    let spacing = match value.filter(|value| !value.is_nil()) {
        None => extra_line_spacing_px(None, frame),
        Some(value) if value.is_cons() => 0,
        Some(value) => match value.as_float().filter(|fraction| fraction.is_finite()) {
            Some(fraction) => ((fraction * line_height as f64 + 0.5) as i64).max(0),
            None => line_spacing_px(value, line_height),
        },
    };
    line_height.saturating_add(spacing)
}

#[cfg(test)]
#[path = "line_height/tests/line_height_test.rs"]
mod tests;
