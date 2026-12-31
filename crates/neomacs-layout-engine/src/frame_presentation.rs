//! One-way frame presentation pipeline.
//!
//! Layout may freely assemble a [`FrameDisplayState`] until it is wrapped as a
//! [`ResolvedFrame`].  Composition then consumes that value, derives every
//! spatial projection from the same window snapshots, validates the result,
//! and returns [`SealedFramePresentation`].  The sealed wrapper exposes no
//! mutable transport access, so renderer and TTY adapters observe one revision.

use neomacs_display_protocol::logged_kinds::LoggedKinds;
use neomacs_display_protocol::{
    DisplayFrameId, FrameDisplayState, PresentationId, PresentedHitError, PresentedResizeEdge,
    SealFramePresentationError, SealedFramePresentation,
};
use neovm_core::window::WindowPresentationSnapshot;

use crate::display_status_line::TabBarPresentedPointerPlan;
use crate::presentation::pointer::{PresentationPointerError, PresentationPointerPlan};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct FrameRevision(PresentationId);

impl FrameRevision {
    pub(crate) const fn presentation(self) -> PresentationId {
        self.0
    }
}

#[derive(Debug)]
pub(crate) struct ResolvedFrame {
    revision: FrameRevision,
    transport: FrameDisplayState,
}

impl ResolvedFrame {
    pub(crate) fn new(transport: FrameDisplayState) -> Result<Self, PresentationComposeError> {
        let expected = transport.presentation_id;
        if expected == PresentationId::default() {
            return Err(PresentationComposeError::MissingRevision);
        }
        let placement = transport.frame_placement;
        if placement.presentation() != expected {
            return Err(PresentationComposeError::StaleFramePlacement {
                frame: placement.frame(),
                expected,
                available: placement.presentation(),
            });
        }
        Ok(Self {
            revision: FrameRevision(expected),
            transport,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PresentationComposeError {
    MissingRevision,
    StaleFramePlacement {
        frame: DisplayFrameId,
        expected: PresentationId,
        available: PresentationId,
    },
    Seal(SealFramePresentationError),
}

impl From<SealFramePresentationError> for PresentationComposeError {
    fn from(error: SealFramePresentationError) -> Self {
        Self::Seal(error)
    }
}

/// Mistakes in the data that only the mouse uses. The frame is drawn without
/// the wrong part.
#[derive(Debug, Default)]
pub(crate) struct PresentationFaults {
    spatial: Vec<PresentedHitError>,
    pointer: Option<PresentationPointerError>,
}

impl PresentationFaults {
    pub(crate) fn is_empty(&self) -> bool {
        self.spatial.is_empty() && self.pointer.is_none()
    }

    /// Every kind is logged once: such a mistake comes with each frame until
    /// the window changes.
    pub(crate) fn log(&self) {
        static SPATIAL: LoggedKinds<PresentedHitError> = LoggedKinds::new();
        static POINTER: LoggedKinds<PresentationPointerError> = LoggedKinds::new();
        for error in self.spatial.iter().filter(|error| SPATIAL.is_first(error)) {
            tracing::error!(?error, "a frame is drawn without some of its mouse data");
        }
        if let Some(error) = self.pointer.filter(|error| POINTER.is_first(error)) {
            tracing::error!(?error, "a frame is drawn without its pointer map");
        }
    }
}

pub(crate) struct PresentationInputs<'a> {
    window_snapshots: &'a [WindowPresentationSnapshot],
    zero_width_vertical_border_edge: PresentedResizeEdge,
    tab_bar_pointer: Option<TabBarPresentedPointerPlan>,
}

impl<'a> PresentationInputs<'a> {
    pub(crate) const fn new(
        window_snapshots: &'a [WindowPresentationSnapshot],
        zero_width_vertical_border_edge: PresentedResizeEdge,
    ) -> Self {
        Self {
            window_snapshots,
            zero_width_vertical_border_edge,
            tab_bar_pointer: None,
        }
    }

    pub(crate) fn with_tab_bar_pointer(
        mut self,
        pointer: Option<TabBarPresentedPointerPlan>,
    ) -> Self {
        self.tab_bar_pointer = pointer;
        self
    }
}

pub(crate) struct PresentationComposer;

impl PresentationComposer {
    pub(crate) fn compose(
        resolved: ResolvedFrame,
        inputs: PresentationInputs<'_>,
    ) -> Result<(SealedFramePresentation, PresentationFaults), PresentationComposeError> {
        let ResolvedFrame {
            revision,
            mut transport,
        } = resolved;
        let mut faults = PresentationFaults::default();
        let (spatial, errors) =
            crate::presentation::spatial::PresentationSpatialPlan::compile_valid(
                &transport,
                inputs.window_snapshots,
                inputs.zero_width_vertical_border_edge,
            );
        faults.spatial.extend(errors);
        let pointer = PresentationPointerPlan::compile(&transport, inputs.tab_bar_pointer)
            .unwrap_or_else(|error| {
                faults.pointer = Some(error);
                PresentationPointerPlan::empty()
            });
        spatial.install_for_seal(&mut transport);
        pointer.seal(&mut transport);
        let (sealed, errors) = SealedFramePresentation::seal_for_drawing(transport)?;
        faults.spatial.extend(errors);
        debug_assert_eq!(revision.presentation(), sealed.presentation());
        Ok((sealed, faults))
    }
}

#[cfg(test)]
#[path = "frame_presentation/tests/frame_presentation_test.rs"]
mod tests;
