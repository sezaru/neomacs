use super::*;
use crate::frame_presentation::{PresentationComposer, PresentationInputs, ResolvedFrame};
use neomacs_display_protocol::{FrameDisplayState, FrameGlyph, PresentedResizeEdge};
use neovm_core::window::WindowPresentationSnapshot;

/// A drawn frame of two windows and what its presentation is made of.
fn split_frame() -> (
    FrameDisplayState,
    Vec<WindowPresentationSnapshot>,
    neovm_core::window::WindowId,
) {
    let (mut eval, frame, buffer, window) = incr_editing_frame("some text\nmore text\n", 800, 320);
    realize_test_gui_frame(&mut eval, frame);
    eval.frame_manager_mut()
        .split_window(
            frame,
            window,
            neovm_core::window::SplitDirection::Horizontal,
            buffer,
            None,
            neovm_core::window::SplitPlacement::AfterTarget,
        )
        .expect("two windows");
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    let FrameLayoutAttempt::Prepared(sealed) = engine.redisplay_frame_attempt(&mut eval, frame)
    else {
        panic!("a frame");
    };
    let presentation =
        neovm_core::window::geometry::PresentationId::new(sealed.presentation_id.get());
    let frame = eval.frame_manager_mut().get_mut(frame).expect("frame");
    frame
        .activate_display_presentation(presentation)
        .expect("the frame is on the screen");
    let snapshots = sealed
        .state()
        .window_infos
        .iter()
        .filter_map(|info| {
            frame
                .active_window_presentation(neovm_core::window::WindowId(
                    info.window_id.get() as u64
                ))
                .cloned()
        })
        .collect();
    (sealed.into_state(), snapshots, window)
}

fn characters(state: &neomacs_display_protocol::SealedFramePresentation) -> usize {
    state
        .materialize()
        .glyphs
        .iter()
        .filter(|glyph| matches!(glyph, FrameGlyph::Char { .. }))
        .count()
}

fn compose(
    state: FrameDisplayState,
    snapshots: &[WindowPresentationSnapshot],
) -> (neomacs_display_protocol::SealedFramePresentation, bool) {
    let (sealed, faults) = PresentationComposer::compose(
        ResolvedFrame::new(state).expect("a resolved frame"),
        PresentationInputs::new(snapshots, PresentedResizeEdge::Trailing),
    )
    .expect("the frame is drawn");
    (sealed, faults.is_empty())
}

#[test]
fn a_frame_with_wrong_window_regions_is_drawn() {
    let (state, snapshots, window) = split_frame();
    let (right, no_faults) = compose(state.clone(), &snapshots);
    assert!(no_faults);
    let drawn = characters(&right);
    assert!(drawn > 20, "{drawn}");
    let id = DisplayWindowId::new(window.0 as i64);
    let regions = |sealed: &neomacs_display_protocol::SealedFramePresentation| {
        let regions = sealed.state().presented_hit_index.regions();
        let own = regions
            .iter()
            .filter(|region| region.window() == Some(id))
            .count();
        (own, regions.len() - own)
    };
    let (own, others) = regions(&right);
    assert!(own > 1 && others > 1, "{own} {others}");

    for (name, spoil) in [
        (
            "beyond the window",
            (|mode_line| mode_line.y += 5000.0) as fn(&mut neomacs_display_protocol::Rect),
        ),
        ("no rectangle", |mode_line| mode_line.width = -1.0),
        ("over the text", |mode_line| mode_line.y -= 40.0),
    ] {
        let mut snapshots = snapshots.clone();
        let mode_line = snapshots
            .iter_mut()
            .find(|snapshot| snapshot.display_snapshot().window_id == window)
            .expect("the window")
            .display_snapshot_mut()
            .regions
            .mode_line
            .as_mut()
            .expect("a mode line");
        spoil(mode_line);
        let (sealed, no_faults) = compose(state.clone(), &snapshots);
        assert!(!no_faults, "{name}: the mistake is told");
        assert_eq!(characters(&sealed), drawn, "{name}");
        assert_eq!(regions(&sealed), (0, others), "{name}");
    }
}

#[test]
fn a_frame_with_a_pointer_map_that_fits_nothing_is_drawn() {
    let (state, snapshots, _) = split_frame();
    let drawn = characters(&compose(state.clone(), &snapshots).0);
    let (sealed, faults) = PresentationComposer::compose(
        ResolvedFrame::new(state).expect("a resolved frame"),
        PresentationInputs::new(&snapshots, PresentedResizeEdge::Trailing)
            .with_tab_bar_pointer(Some(Default::default())),
    )
    .expect("the frame is drawn");
    assert!(!faults.is_empty(), "there is no tab bar");
    assert_eq!(characters(&sealed), drawn);
    assert!(!sealed.state().presented_hit_index.is_empty());
}

#[test]
fn a_rejected_frame_is_laid_out_once_more_in_full() {
    let (mut eval, frame, _, _) = incr_editing_frame("some text\nmore text\n", 800, 320);
    realize_test_gui_frame(&mut eval, frame);
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    let drawn = |eval: &mut Context, engine: &mut LayoutEngine| match engine
        .redisplay_frame_attempt(eval, frame)
    {
        FrameLayoutAttempt::Prepared(sealed) => Some(characters(&sealed)),
        _ => None,
    };
    let right = drawn(&mut eval, &mut engine);
    assert!(right.is_some());
    engine.frames_to_reject = 1;
    assert_eq!(drawn(&mut eval, &mut engine), right);
    assert_eq!(engine.frames_to_reject, 0);
    engine.frames_to_reject = 2;
    assert_eq!(drawn(&mut eval, &mut engine), None);
    assert_eq!(engine.frames_to_reject, 0);
    assert_eq!(drawn(&mut eval, &mut engine), right);
}

#[test]
fn a_frame_lower_than_its_menu_bar_is_drawn() {
    for height in [12, 20, 40] {
        let (mut eval, frame, _, _) = incr_editing_frame("some text\nmore text\n", 800, height);
        realize_test_gui_frame(&mut eval, frame);
        eval.frame_manager_mut()
            .get_mut(frame)
            .expect("frame")
            .menu_bar_height = 60;
        let mut engine = crate::font::metrics::test_catalog::layout_engine();
        assert!(
            matches!(
                engine.redisplay_frame_attempt(&mut eval, frame),
                FrameLayoutAttempt::Prepared(_)
            ),
            "{height}"
        );
    }
}
