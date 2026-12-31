use crate::{
    DisplayFrameId, FrameDisplayState, ParentFrameRect, PresentationId, PresentedFramePlacement,
    PresentedHitIndex, SealedFramePresentation,
};

fn coherent_state(revision: u64) -> FrameDisplayState {
    let mut state = FrameDisplayState::new(80, 24, 8.0, 16.0);
    state.presentation_id = PresentationId::new(revision);
    state.frame_placement = PresentedFramePlacement::new(
        DisplayFrameId::new(7),
        state.presentation_id,
        None,
        ParentFrameRect::new(0.0, 0.0, 640.0, 384.0).unwrap(),
        0,
    );
    state.presented_hit_index =
        PresentedHitIndex::from_parts(state.presentation_id, vec![], vec![]).unwrap();
    state
}

#[test]
fn sealed_presentation_exposes_read_only_coherent_transport() {
    let sealed = SealedFramePresentation::seal(coherent_state(41)).unwrap();

    assert_eq!(sealed.presentation(), PresentationId::new(41));
    assert_eq!(sealed.state().presentation_id, PresentationId::new(41));
}

#[test]
fn sealed_presentation_rejects_a_stale_frame_placement() {
    let mut state = coherent_state(41);
    state.frame_placement = PresentedFramePlacement::new(
        DisplayFrameId::new(7),
        PresentationId::new(40),
        None,
        ParentFrameRect::new(0.0, 0.0, 640.0, 384.0).unwrap(),
        0,
    );

    assert!(SealedFramePresentation::seal(state).is_err());
}

// =======================================================================
// Presentation origin
// =======================================================================

#[test]
fn a_freshly_built_presentation_is_ordinary_and_animates() {
    // Nothing has to opt in to normal transition policy; only an interactive
    // resize opts out of it.
    let state = FrameDisplayState::new(80, 24, 8.0, 16.0);
    assert_eq!(
        state.origin,
        crate::presentation_origin::PresentationOrigin::Ordinary
    );
    assert!(!state.origin.suppresses_layout_motion());
}

#[test]
fn a_sealed_presentation_carries_the_origin_it_was_built_with() {
    use crate::presentation_origin::{InteractionSessionId, PresentationOrigin};

    let session = InteractionSessionId::FIRST;
    let mut state = coherent_state(1);
    state.origin = PresentationOrigin::InteractiveResize { session };
    let sealed = SealedFramePresentation::seal(state).expect("coherent state seals");
    assert!(sealed.state().origin.suppresses_layout_motion());
    assert!(sealed.state().origin.belongs_to(session));
}

// =======================================================================
// Window identity
// =======================================================================

/// A presented window with an ordinary, non-placeholder identity.
fn presented_window(id: i64) -> crate::frame_glyphs::WindowInfo {
    crate::frame_glyphs::WindowInfo {
        window_id: crate::types::DisplayWindowId::new(id),
        buffer_id: 7,
        window_start: 1,
        window_end: 100,
        buffer_size: 1000,
        buffer_modiff: crate::presentation_origin::BufferModiff::new(1),
        bounds: crate::types::Rect::new(0.0, 0.0, 800.0, 600.0),
        geometry: crate::PresentedWindowGeometry::default(),
        line_number_field: None,
        mode_line_height: 20.0,
        header_line_height: 0.0,
        tab_line_height: 0.0,
        selected: true,
        is_minibuffer: false,
        char_height: 16.0,
        buffer_name: String::from("scratch"),
        buffer_file_name: String::new(),
        modified: false,
    }
}

#[test]
fn sealing_rejects_a_presented_window_carrying_the_zero_placeholder() {
    // Zero means "no window" elsewhere in the display engine (chrome slots, the
    // glyph-builder cursor, media surfaces with no host). A *presented window*
    // may not use it: continuity keys on identity, so two unrelated entries
    // both claiming zero would pair as one window that moved.
    let mut state = coherent_state(1);
    state.window_infos.push(presented_window(4));
    state.window_infos.push(presented_window(0));

    assert_eq!(
        SealedFramePresentation::seal(state).err(),
        Some(super::SealFramePresentationError::PlaceholderWindowIdentity { index: 1 }),
        "the offending entry is named by index"
    );
}

#[test]
fn sealing_accepts_ordinary_window_identities() {
    let mut state = coherent_state(1);
    state.window_infos.push(presented_window(4));
    state.window_infos.push(presented_window(9));
    assert!(SealedFramePresentation::seal(state).is_ok());
}

// =======================================================================
// Mistakes in the data for the mouse
// =======================================================================

fn window_at(id: i64, x: f32) -> crate::frame_glyphs::WindowInfo {
    let bounds = crate::types::Rect::new(x, 0.0, 80.0, 16.0);
    crate::frame_glyphs::WindowInfo {
        bounds,
        geometry: crate::PresentedWindowGeometry::Complete {
            cell_origin: crate::PresentedCellOrigin::default(),
            regions: crate::PresentedWindowRegions {
                outer: bounds,
                text_body: bounds,
                ..crate::PresentedWindowRegions::default()
            },
        },
        ..presented_window(id)
    }
}

fn body_region(id: i64, x: f32) -> crate::PresentedHitRegion {
    crate::PresentedHitRegion::new(
        Some(crate::types::DisplayWindowId::new(id)),
        crate::PresentedRegionKind::TextBody,
        crate::FrameRect::new(x, 0.0, 80.0, 16.0).unwrap(),
        0,
    )
}

fn pointer_region(
    owner: Option<crate::PresentedHitRegion>,
    x: f32,
) -> crate::PresentedPointerRegion {
    let bounds = crate::FrameRect::new(x, 0.0, 8.0, 16.0).unwrap();
    let interaction = Some(crate::InteractionId::new(5));
    match owner {
        Some(region) => {
            crate::PresentedPointerRegion::new_owned(region.id(), bounds, interaction, None)
        }
        None => crate::PresentedPointerRegion::new(bounds, interaction, None),
    }
}

#[test]
fn a_window_with_wrong_regions_is_drawn_and_only_it_takes_no_mouse() {
    let mut state = coherent_state(41);
    state.window_infos = vec![window_at(4, 0.0), window_at(9, 80.0)];
    state.presented_hit_index = PresentedHitIndex::from_parts(
        state.presentation_id,
        vec![body_region(4, 16.0), body_region(9, 80.0)],
        vec![],
    )
    .unwrap();
    state.presented_pointer_source = crate::PresentedPointerSourceMap::new(
        vec![
            pointer_region(Some(body_region(4, 16.0)), 24.0),
            pointer_region(Some(body_region(9, 80.0)), 88.0),
        ],
        vec![],
    );
    let windows = state.window_infos.clone();
    assert!(SealedFramePresentation::seal(state.clone()).is_err());

    let (sealed, errors) = SealedFramePresentation::seal_for_drawing(state).unwrap();

    assert_eq!(
        errors,
        [
            crate::PresentedHitError::WindowGeometryMismatch {
                window: crate::types::DisplayWindowId::new(4),
                region: crate::PresentedRegionKind::TextBody,
            },
            crate::PresentedHitError::UnknownPointerSemanticOwner(body_region(4, 16.0).id()),
        ]
    );
    assert_eq!(sealed.state().window_infos, windows);
    let frame = sealed.materialize();
    assert_eq!(
        frame.presented_hit_index().regions(),
        [body_region(9, 80.0)]
    );
    assert_eq!(frame.presented_pointer().regions().len(), 1);
}

#[test]
fn a_pointer_region_without_a_place_is_left_out() {
    let mut state = coherent_state(41);
    state.window_infos = vec![window_at(4, 0.0)];
    state.presented_hit_index =
        PresentedHitIndex::from_parts(state.presentation_id, vec![body_region(4, 0.0)], vec![])
            .unwrap();
    let kept = pointer_region(Some(body_region(4, 0.0)), 8.0);
    state.presented_pointer_source = crate::PresentedPointerSourceMap::new(
        vec![
            pointer_region(None, 0.0),
            kept.clone(),
            pointer_region(Some(body_region(4, 0.0)), 90.0),
        ],
        vec![],
    );

    let (sealed, errors) = SealedFramePresentation::seal_for_drawing(state).unwrap();

    assert_eq!(
        errors,
        [crate::PresentedHitError::MissingPointerSemanticOwner]
    );
    assert_eq!(sealed.state().presented_pointer_source.regions(), [kept]);
    assert_eq!(sealed.materialize().presented_pointer().regions().len(), 1);
}

#[test]
fn a_hit_index_of_another_presentation_is_replaced_by_an_empty_one() {
    let mut state = coherent_state(41);
    state.window_infos = vec![window_at(4, 0.0)];
    state.presented_hit_index =
        PresentedHitIndex::from_parts(PresentationId::new(40), vec![body_region(4, 0.0)], vec![])
            .unwrap();

    let (sealed, errors) = SealedFramePresentation::seal_for_drawing(state).unwrap();

    assert_eq!(
        errors,
        [crate::PresentedHitError::StalePresentation {
            expected: PresentationId::new(41),
            requested: PresentationId::new(40),
        }]
    );
    assert!(sealed.state().presented_hit_index.is_empty());
    assert_eq!(
        sealed.materialize().presented_hit_index().presentation(),
        PresentationId::new(41)
    );
}

#[test]
fn a_right_frame_is_sealed_for_drawing_as_it_is() {
    let mut state = coherent_state(41);
    state.window_infos = vec![window_at(4, 0.0), window_at(9, 80.0)];
    state.presented_hit_index = PresentedHitIndex::from_parts(
        state.presentation_id,
        vec![body_region(4, 0.0), body_region(9, 80.0)],
        vec![],
    )
    .unwrap();
    let index = state.presented_hit_index.clone();

    let (sealed, errors) = SealedFramePresentation::seal_for_drawing(state).unwrap();

    assert_eq!(errors, []);
    assert_eq!(sealed.state().presented_hit_index, index);
}
