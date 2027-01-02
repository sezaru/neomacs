//! What a mouse position says about the thing under the pointer. The expected
//! values come from clicks in GNU Emacs 31.

use super::emacs_core_runtime_eval_keyboard_tests_keyboard_test_rs::settled_point;
use crate::emacs_core::Context;
use crate::emacs_core::eval::data::command_loop::PresentedMouseObservation;
use crate::emacs_core::eval::data::image_map::ImageSpecRoot;
use crate::emacs_core::print_value;
use crate::keyboard::{InputEvent, Modifiers};
use crate::window::{
    DisplayFrameManagerExt, DisplayPointRole, DisplayPointSnapshot, DisplayRowSnapshot, FrameId,
    LineBreaks, PresentedBodyRowSnapshot, PresentedWindowRegions, ShownRows, WindowDisplaySnapshot,
};
use neomacs_display_protocol::displayed_object::DisplayedObjectRef;
use neomacs_display_protocol::frame_glyphs::GlyphRowRole;
use neomacs_display_protocol::frame_time::observe_platform_now;
use neomacs_display_protocol::glyph_matrix::{
    Glyph, GlyphArea, GlyphRow, GlyphType, MatrixRow, TextGeometryUnits,
};
use neomacs_display_protocol::types::FaceId;
use neomacs_display_protocol::{
    DisplayWindowId, FrameRect, PresentationId, PresentedHitIndex, PresentedHitQuery,
    PresentedHitRegion, PresentedRegionKind, PresentedTextPosition, Rect, RowImage, ShownImage,
};
use neovm_edit::buffer::LispCharPos1;
use neovm_value::system_vocab::input::TtyInputDecoding;
use neovm_value::value::{Value, list_to_vec};

const BODY: (f32, f32) = (20.0, 10.0);

/// A window whose text `(position, x, y, width, height)` is on the screen.
struct Shown {
    eval: Context,
    frame: FrameId,
    hits: PresentedHitIndex,
}

impl Shown {
    fn new(setup: &str, glyphs: &[(i64, i64, i64, i64, i64)]) -> Self {
        let mut eval = crate::test_utils::runtime_startup_context();
        let buffer = eval.buffer_manager_mut().create_buffer("shown");
        eval.buffer_manager_mut().set_current(buffer);
        eval.eval_str(setup).unwrap();
        let frame = eval
            .frame_manager_mut()
            .create_frame("shown", 300, 240, buffer);
        let window = eval.frame_manager().get(frame).unwrap().selected_window;
        let body = Rect::new(BODY.0, BODY.1, 260.0, 200.0);
        let rows: Vec<_> = glyphs
            .iter()
            .map(|&(position, x, _, width, height)| {
                let display = eval
                    .eval_str(&format!("(get-text-property {position} 'display)"))
                    .unwrap();
                let size = (width as f32, height as f32);
                MatrixRow::new(glyph_row(position, x as f32, size, display))
            })
            .collect();
        let snapshot = WindowDisplaySnapshot {
            point_rows: None,
            window_id: window,
            regions: PresentedWindowRegions {
                outer: Rect::new(10.0, 10.0, 280.0, 220.0),
                text_body: body,
                ..Default::default()
            },
            regions_materialized: true,
            text_area_left_offset: 10,
            shown_rows: Some(ShownRows::new(
                &rows,
                10.0,
                20.0,
                TextGeometryUnits::Pixels,
                LineBreaks::AtEdge,
            )),
            rows: glyphs
                .iter()
                .enumerate()
                .map(
                    |(row, &(position, x, y, width, height))| DisplayRowSnapshot {
                        row: row as i64,
                        y,
                        height,
                        start_x: x,
                        end_x: x + width,
                        start_buffer_pos: Some(LispCharPos1::new(position)),
                        end_buffer_pos: Some(LispCharPos1::new(position + 1)),
                        ..Default::default()
                    },
                )
                .collect(),
            points: glyphs
                .iter()
                .enumerate()
                .map(
                    |(row, &(position, x, y, width, height))| DisplayPointSnapshot {
                        role: DisplayPointRole::Glyph,
                        buffer_pos: LispCharPos1::new(position),
                        x,
                        y,
                        width,
                        height,
                        row: row as i64,
                        col: 4,
                    },
                )
                .collect(),
            body_rows: glyphs
                .iter()
                .enumerate()
                .map(|(row, glyph)| PresentedBodyRowSnapshot {
                    output_row: row as i64,
                    body_row: row as i64,
                    body_y: glyph.2,
                })
                .collect(),
            ..Default::default()
        };
        let state = eval.frame_manager_mut().get_mut(frame).unwrap();
        state.set_window_system(Some(Value::symbol("neo")));
        neovm_display::test_support::authority::prepare_and_activate_display_presentation_for_test(
            state,
            crate::window::geometry::PresentationId::new(1),
            vec![snapshot],
        )
        .unwrap();
        let id = DisplayWindowId::new(window.0 as i64);
        let hits = PresentedHitIndex::from_parts(
            PresentationId::new(1),
            vec![PresentedHitRegion::new(
                Some(id),
                PresentedRegionKind::TextBody,
                FrameRect::new(body.x, body.y, body.width, body.height).unwrap(),
                0,
            )],
            glyphs
                .iter()
                .enumerate()
                .map(|(row, &(position, x, y, width, height))| {
                    PresentedTextPosition::new(
                        id,
                        FrameRect::new(
                            BODY.0 + x as f32,
                            BODY.1 + y as f32,
                            width as f32,
                            height as f32,
                        )
                        .unwrap(),
                        position,
                        row as i64,
                        4,
                    )
                })
                .collect(),
        )
        .unwrap();
        Self { eval, frame, hits }
    }

    /// Put the pointer at a place of the text area.
    fn point_at(&mut self, (x, y): (i64, i64)) -> (f32, f32) {
        let (x, y) = (BODY.0 + x as f32, BODY.1 + y as f32);
        let hit = self
            .hits
            .resolve(PresentedHitQuery::new(settled_point(
                PresentationId::new(1),
                x,
                y,
            )))
            .unwrap();
        self.eval
            .command_loop_mut()
            .keyboard
            .kboard
            .presented_mouse_observation = Some(PresentedMouseObservation {
            presentation: 1,
            hit,
            x,
            y,
            frame_id: self.frame.0,
        });
        (x, y)
    }

    /// `POS-OR-AREA (X . Y) OBJECT POS IMAGE-TYPE (DX . DY) (WIDTH . HEIGHT)`.
    fn click(&mut self, at: (i64, i64)) -> String {
        let (x, y) = self.point_at(at);
        let position =
            Context::make_mouse_position(x, y, self.frame.0, observe_platform_now(), &self.eval);
        let mut parts = list_to_vec(&position).unwrap();
        if parts[7].is_cons() {
            parts[7] = parts[7].cons_car();
        }
        [1, 2, 4, 5, 7, 8, 9]
            .map(|part| print_value(&parts[part]))
            .join(" ")
    }

    /// The help text and the object that has it.
    fn help(&mut self, at: (i64, i64)) -> Option<(String, bool, String)> {
        let (x, y) = self.point_at(at);
        let event = self
            .eval
            .resolve_text_area_help_echo_event(self.frame, x as i64, y as i64)?;
        let parts = list_to_vec(&event).unwrap();
        Some((
            print_value(&parts[2]),
            parts[4].is_string(),
            print_value(&parts[5]),
        ))
    }
}

/// A row whose glyph at X shows the image that DISPLAY is, if any. The images of these tests are 40 pixels wide and high without their margins.
fn glyph_row(position: i64, x: f32, (width, height): (f32, f32), display: Value) -> GlyphRow {
    let mut row = GlyphRow::new(GlyphRowRole::Text);
    row.ascent_px = height;
    let mut glyph = Glyph::char('x', FaceId::new(0), position as usize - 1).with_pixel_width(width);
    glyph.pixel_ascent = height;
    if display.is_cons() {
        let spec = ImageSpecRoot::of_displayed_image(display).unwrap();
        let row_image = row
            .intern_image(RowImage {
                shown: Some(ShownImage {
                    spec: DisplayedObjectRef::new(spec),
                    width: 40.0,
                    height: 40.0,
                }),
                ..Default::default()
            })
            .unwrap();
        glyph.glyph_type = GlyphType::Image {
            image_id: 1,
            width_cols: 4,
            source_rect: Default::default(),
            row_image,
            opaque_background: Default::default(),
            presentation: Default::default(),
        };
    }
    row.glyphs[GlyphArea::Text.index()] = (x > 0.0)
        .then(|| Glyph::char('x', FaceId::new(0), position as usize - 2).with_pixel_width(x))
        .into_iter()
        .chain([glyph])
        .collect();
    row
}

const IMAGES: &str = r#"(progn
  (insert "abc IMG def\nxyz I")
  (put-text-property 5 8 'display '(image :type xpm :data "" :scale 5))
  (put-text-property 17 18 'display
    '(image :type xpm :data "" :scale 5 :margin 4
      :map (((rect . ((0 . 0) . (20 . 20))) hotA (help-echo "A"))
            ((circle . ((30 . 30) . 8)) hotB (help-echo "B"))))))"#;

#[test]
fn a_click_on_an_image_reports_the_image_and_the_place_in_it() {
    let mut shown = Shown::new(IMAGES, &[(5, 40, 0, 40, 40), (17, 40, 40, 48, 48)]);
    assert_eq!(
        shown.click((47, 10)),
        "5 (47 . 10) nil 5 image (7 . 10) (40 . 40)"
    );
    assert_eq!(
        shown.click((72, 35)),
        "5 (72 . 35) nil 5 image (32 . 35) (40 . 40)"
    );
    // A hot spot names the area; the margin is not part of the size.
    assert_eq!(
        shown.click((52, 55)),
        "hotA (52 . 55) nil 17 image (12 . 15) (40 . 40)"
    );
    assert_eq!(
        shown.click((77, 80)),
        "17 (77 . 80) nil 17 image (37 . 40) (40 . 40)"
    );
}

#[test]
fn a_hot_spot_of_an_image_has_its_own_help() {
    let mut shown = Shown::new(IMAGES, &[(5, 40, 0, 40, 40), (17, 40, 40, 48, 48)]);
    assert_eq!(
        shown.help((52, 55)),
        Some(("\"A\"".to_string(), false, "17".to_string()))
    );
    assert_eq!(
        shown.help((70, 70)),
        Some(("\"B\"".to_string(), false, "17".to_string()))
    );
    assert_eq!(shown.help((77, 82)), None);
    assert_eq!(shown.help((47, 10)), None);
}

#[test]
fn items_of_the_bars_of_a_frame_have_help() {
    use crate::emacs_core::eval::data::command_loop::PresentedBarHelp;
    let mut shown = Shown::new("", &[(1, 0, 0, 8, 16)]);
    for (bar, pixels, help) in [
        (PresentedRegionKind::TabBar, 0.0..60.0, "first tab"),
        (PresentedRegionKind::TabBar, 80.0..120.0, "second tab"),
        (PresentedRegionKind::ToolBar, 0.0..60.0, "a button"),
    ] {
        shown.eval.register_presented_bar_help(
            1,
            PresentedBarHelp {
                bar,
                pixels,
                help: Value::string(help),
            },
        );
    }
    let mut help_at = |bar: PresentedRegionKind, x: f32| {
        let band = FrameRect::new(10.0, 0.0, 180.0, 10.0).unwrap();
        shown.hits = PresentedHitIndex::from_parts(
            PresentationId::new(1),
            vec![PresentedHitRegion::new(None, bar, band, 0)],
            Vec::new(),
        )
        .unwrap();
        let (x, y) = shown.point_at(((x - BODY.0) as i64, (5.0 - BODY.1) as i64));
        shown
            .eval
            .resolve_text_area_help_echo_event(shown.frame, x as i64, y as i64)
            .map(|event| print_value(&Value::list(list_to_vec(&event).unwrap()[2..].to_vec())))
    };
    let help = |text: &str| Some(format!("(\"{text}\" nil nil -1)"));
    assert_eq!(
        help_at(PresentedRegionKind::TabBar, 15.0),
        help("first tab")
    );
    assert_eq!(help_at(PresentedRegionKind::TabBar, 75.0), None);
    assert_eq!(
        help_at(PresentedRegionKind::TabBar, 95.0),
        help("second tab")
    );
    assert_eq!(
        help_at(PresentedRegionKind::ToolBar, 15.0),
        help("a button")
    );
}

/// A line "ab" and an empty line, with columns of 10 pixels. The end of a line
/// takes the pointer until the edge of the window.
#[test]
fn a_motion_beside_the_text_is_reported_for_each_column() {
    let mut shown = Shown::new(
        r#"(insert "ab\n\n")"#,
        &[(1, 0, 0, 10, 20), (4, 0, 20, 10, 20)],
    );
    let window = {
        let state = shown.eval.frame_manager_mut().get_mut(shown.frame).unwrap();
        state.char_width = 10.0;
        state.char_height = 20.0;
        DisplayWindowId::new(state.selected_window.0 as i64)
    };
    let place = |position, x: f32, y: f32, width: f32, row| {
        let bounds = FrameRect::new(BODY.0 + x, BODY.1 + y, width, 20.0).unwrap();
        PresentedTextPosition::new(window, bounds, position, row, 4)
    };
    let line_end =
        place(4, 0.0, 20.0, 260.0, 1).with_point_role(DisplayPointRole::InsertionBoundary);
    shown.hits = PresentedHitIndex::from_parts(
        PresentationId::new(1),
        vec![PresentedHitRegion::new(
            Some(window),
            PresentedRegionKind::TextBody,
            FrameRect::new(BODY.0, BODY.1, 260.0, 200.0).unwrap(),
            0,
        )],
        vec![place(1, 0.0, 0.0, 10.0, 0), line_end],
    )
    .unwrap();
    shown.eval.eval_str("(setq track-mouse t)").unwrap();
    let mut reported = |y: i64| {
        (0..40)
            .step_by(3)
            .filter(|x| {
                let (x, y) = shown.point_at((*x, y));
                let motion = InputEvent::MouseMove {
                    x,
                    y,
                    modifiers: Modifiers::none(),
                    target_frame_id: shown.frame.0,
                    time: observe_platform_now(),
                };
                shown
                    .eval
                    .handle_read_char_input_event(motion, TtyInputDecoding::KeyboardCodingSystem)
                    .unwrap()
                    .is_some()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(reported(25), [0, 12, 21, 30]);
    // Below the last line.
    assert_eq!(reported(105), [0, 12, 21, 30]);
}
