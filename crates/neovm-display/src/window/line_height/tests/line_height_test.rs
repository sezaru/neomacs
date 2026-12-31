use super::*;
use crate::window::{BufferId, DisplayFrameManagerExt, FrameManager};

#[test]
fn a_line_has_the_spacing_of_its_buffer_or_of_the_frame() {
    crate::test_utils::init_test_tracing();
    let mut frames = FrameManager::new();
    let id = frames.create_frame("spaced", 800, 600, BufferId(1));
    let frame = frames.get_mut(id).unwrap();
    frame.char_height = 16.0;
    let heights = |frame: &Frame, value: Value| {
        (
            16 + extra_line_spacing_px(Some(value), frame),
            default_line_pixel_height(Some(value), frame),
        )
    };
    let fraction = Value::make_float;
    for (value, expected) in [
        (Value::NIL, (16, 16)),
        (Value::fixnum(0), (16, 16)),
        (Value::fixnum(5), (21, 21)),
        (Value::fixnum(-5), (16, 16)),
        (fraction(0.5), (24, 24)),
        (fraction(0.29), (20, 21)),
        (fraction(-0.5), (16, 16)),
        (Value::cons(Value::fixnum(1), Value::fixnum(2)), (19, 16)),
        (Value::cons(fraction(0.25), fraction(0.5)), (28, 16)),
        (Value::symbol("x"), (16, 16)),
    ] {
        assert_eq!(heights(frame, value), expected, "{value:?}");
    }
    frame.set_parameter(Value::symbol("line-spacing"), fraction(0.29));
    assert_eq!(heights(frame, Value::NIL), (20, 20));
    assert_eq!(heights(frame, Value::fixnum(0)), (16, 16));
    assert_eq!(heights(frame, Value::fixnum(5)), (21, 21));
}
