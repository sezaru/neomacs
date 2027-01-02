//! Window-marker integration.
//!
//! GNU Emacs stores window positions (`w->start`, `w->pointm`, `w->old_pointm`)
//! as `Lisp_Marker` objects registered on the owning buffer's intrusive marker
//! chain. When text is inserted or deleted, the chain automatically adjusts
//! every marker's position, so window positions stay correct without explicit
//! per-window patching.
//!
//! neomacs mirrors this: each `Window::Leaf` owns one atomic marker state for
//! the complete `(start, point, old-point)` set alongside cached Lisp
//! positions. The markers are the source of truth; the caches are refreshed by
//! `sync_window_positions_from_markers` after every text edit.

use super::window_state::{
    AttachedWindowPositionMarkers, Frame, FrameManager, Window, WindowPositionMarkerState,
    WindowTree,
};
use neovm_edit::buffer::{
    Buffer, BufferId, BufferManager, BufferManagerMut, CharPos0, EmacsBytePos, InsertionType,
    LispCharPos1, TextPositionAnchor,
};
use neovm_value::value::Value;

/// Window-start markers use `InsertionType::Before` so the marker stays
/// before text inserted at the window start position, matching GNU `w->start`.
const START_INSERTION_TYPE: InsertionType = InsertionType::Before;

/// The insertion type of a window's point and old-point markers while it
/// shows BUFFER_ID: a local `window-point-insertion-type` of the buffer makes
/// them follow text inserted at them (`src/window.c:4394-4395`). The default
/// value needs the obarray; whoever has it applies it with
/// [`set_window_point_insertion_type`].
fn point_insertion_type(bm: &BufferManager, buffer_id: BufferId) -> InsertionType {
    let follows = bm
        .get(buffer_id)
        .and_then(|buffer| buffer.buffer_local_value("window-point-insertion-type"))
        .is_some_and(|value| value.is_truthy());
    if follows {
        InsertionType::After
    } else {
        InsertionType::Before
    }
}

fn lisp_position_to_restricted_marker_position(
    bm: &BufferManager,
    buffer_id: BufferId,
    lisp_position: LispCharPos1,
) -> TextPositionAnchor {
    let Some(buffer) = bm.get(buffer_id) else {
        let fallback = lisp_position_to_usize(lisp_position).saturating_sub(1);
        return TextPositionAnchor::new(CharPos0::new(fallback), EmacsBytePos::new(fallback));
    };
    restricted_marker_position(buffer, lisp_position)
}

fn restricted_marker_position(buffer: &Buffer, lisp_position: LispCharPos1) -> TextPositionAnchor {
    let lisp_position = lisp_position_to_usize(lisp_position);
    let char_pos = CharPos0::new(lisp_position.saturating_sub(1).clamp(
        buffer.point_min_char_pos().get(),
        buffer.point_max_char_pos().get(),
    ));
    let byte_pos = buffer.char_pos_to_emacs_byte_pos_clamped(char_pos);
    TextPositionAnchor::new(char_pos, byte_pos)
}

fn anchor_lisp_position(anchor: TextPositionAnchor) -> LispCharPos1 {
    LispCharPos1::from_one_based_usize(usize::from(anchor.char_pos()).saturating_add(1))
}

fn lisp_position_to_usize(lisp_position: LispCharPos1) -> usize {
    usize::try_from(lisp_position.as_i64().max(1)).expect("Lisp character position fits usize")
}

/// Read a window marker's position straight off the `MarkerObj` the window
/// already roots.
///
/// This is GNU's `XMARKER (w->start)->charpos` (`src/window.c` reads the
/// marker struct directly everywhere it needs a window position). Looking the
/// same marker up by id instead means walking the buffer's intrusive marker
/// chain, which is O(markers in the buffer) -- and this runs three times per
/// leaf window after EVERY buffer edit, so against a buffer holding thousands
/// of markers it is quadratic in (edits x markers). Magit is exactly that
/// buffer: it keeps a marker pair per section, and building a status buffer is
/// thousands of insertions.
///
/// `buffer` is `None` for an unchained marker (`unchain_marker` clears it),
/// so checking it here reproduces the old lookup's "present in THIS buffer's
/// chain" answer without the walk.
fn marker_lisp_position(marker: Value, buffer_id: BufferId) -> Option<LispCharPos1> {
    let data = marker.as_marker_data()?;
    if data.buffer_id() != Some(buffer_id) {
        return None;
    }
    Some(LispCharPos1::from_one_based_usize(
        data.charpos.get().saturating_add(1),
    ))
}

/// Where a saved window's MARKER last pointed in BUFFER_ID: its position
/// while it is still in that buffer, else its `marker-last-position` once the
/// buffer was killed.  A window's markers only ever point into its own
/// buffer, so a detached marker's last position is in BUFFER_ID.
fn marker_saved_lisp_position(marker: Value, buffer_id: BufferId) -> Option<LispCharPos1> {
    let data = marker.as_marker_data()?;
    match data.buffer_id() {
        Some(id) if id == buffer_id => {}
        None if data.last_position_valid() => {}
        _ => return None,
    }
    Some(LispCharPos1::from_one_based_usize(
        data.charpos.get().saturating_add(1),
    ))
}

/// Allocate one internal marker and retain its Lisp handle as the precise-GC
/// root owned by the live window. The marker chain itself is weak.
fn create_rooted_marker_at_anchor(
    bm: &mut BufferManagerMut<'_>,
    buffer_id: BufferId,
    position: TextPositionAnchor,
    insertion_type: InsertionType,
) -> (neovm_edit::buffer::MarkerRef, Value) {
    let marker_ptr = bm.create_marker_at_anchor(buffer_id, position, insertion_type);
    // SAFETY: `create_marker_at_anchor` returned the live MarkerObj it just
    // allocated. Nothing collects before this conversion. The Value is the
    // window's precise GC root. The marker chain is weak and is not a root.
    let gc_root = unsafe {
        Value::from_veclike_ptr(marker_ptr as *const neovm_value::tagged::header::VecLikeHeader)
    };
    // SAFETY: `marker_ptr` is that same live node. Nothing collects before
    // `MarkerRef::new` returns. `gc_root` above is the window's precise root;
    // the marker chain is weak and is not.
    (
        unsafe { neovm_edit::buffer::MarkerRef::new(marker_ptr) },
        gc_root,
    )
}

/// Attach the complete GNU position-marker set to one leaf window.
///
/// The buffer is read from the window itself so marker ownership cannot be
/// initialized against a different buffer. Reattaching replaces and unchains
/// the old set as one lifecycle transition.
pub fn attach_window_position_markers(bm: &mut BufferManagerMut<'_>, window: &mut Window) {
    let Window::Leaf {
        buffer_id,
        window_start,
        position_markers,
        point,
        old_point,
        ..
    } = window
    else {
        return;
    };

    let start = lisp_position_to_restricted_marker_position(bm, *buffer_id, *window_start);
    let start_marker = create_rooted_marker_at_anchor(bm, *buffer_id, start, START_INSERTION_TYPE);
    let point_anchor = lisp_position_to_restricted_marker_position(bm, *buffer_id, *point);
    let point_type = point_insertion_type(bm, *buffer_id);
    let point_marker = create_rooted_marker_at_anchor(bm, *buffer_id, point_anchor, point_type);
    let old_point_anchor = lisp_position_to_restricted_marker_position(bm, *buffer_id, *old_point);
    let old_point_marker =
        create_rooted_marker_at_anchor(bm, *buffer_id, old_point_anchor, point_type);
    // GNU's window start and point ARE these markers, placed with
    // `set_marker_restricted` (`src/window.c:7929-7931` on restore), so a
    // position outside the narrowing lands on its edge.  The cached
    // positions must read what the markers now hold, or `window-start` and
    // `window-point` report a place the window does not show.
    if bm.get(*buffer_id).is_some() {
        *window_start = anchor_lisp_position(start);
        *point = anchor_lisp_position(point_anchor);
        *old_point = anchor_lisp_position(old_point_anchor);
    }

    let old = std::mem::replace(
        position_markers,
        WindowPositionMarkerState::Attached(AttachedWindowPositionMarkers::new(
            start_marker,
            point_marker,
            old_point_marker,
        )),
    );
    remove_attached_markers(bm, old.attached());
}

/// Whether text inserted at the window's point goes before it, so that the
/// window follows the text (`src/window.c:4394-4395`).
pub fn set_window_point_insertion_type(window: &mut Window, follows_text: bool) {
    let Window::Leaf {
        position_markers, ..
    } = window
    else {
        return;
    };
    if let Some(markers) = position_markers.attached() {
        for marker in [markers.point().root(), markers.old_point().root()] {
            let _ = marker.with_marker_data_mut(|data| data.set_insertion_type(follows_text));
        }
    }
}

pub(crate) fn unchain_window_markers(bm: &mut BufferManagerMut<'_>, window: &mut Window) {
    let Window::Leaf {
        position_markers, ..
    } = window
    else {
        return;
    };

    let markers = position_markers.detach();
    remove_attached_markers(bm, markers);
}

fn remove_attached_markers(
    bm: &mut BufferManagerMut<'_>,
    markers: Option<AttachedWindowPositionMarkers>,
) {
    if let Some(markers) = markers {
        bm.remove_marker(markers.start().raw());
        bm.remove_marker(markers.point().raw());
        bm.remove_marker(markers.old_point().raw());
    }
}

fn move_marker(
    bm: &mut BufferManagerMut<'_>,
    buffer_id: BufferId,
    marker: Option<neovm_edit::buffer::MarkerRef>,
    lisp_position: LispCharPos1,
) {
    let Some(marker) = marker else { return };
    let position = lisp_position_to_restricted_marker_position(bm, buffer_id, lisp_position);
    let _ = bm.move_marker_ref_to_anchor(buffer_id, marker, position);
}

pub fn set_window_start_with_marker(
    bm: &mut BufferManagerMut<'_>,
    window: &mut Window,
    lisp_position: LispCharPos1,
) {
    let Window::Leaf {
        buffer_id,
        window_start,
        start_placed,
        position_markers,
        ..
    } = window
    else {
        return;
    };
    *window_start = lisp_position.max(LispCharPos1::ONE);
    *start_placed = true;
    move_marker(
        bm,
        *buffer_id,
        position_markers
            .attached()
            .map(|markers| markers.start().raw()),
        lisp_position,
    );
}

/// Unchain the window's start marker (GNU `set_marker_restricted(w->start, nil, w->contents)`).
pub fn clear_window_start_with_marker(bm: &mut BufferManagerMut<'_>, window: &mut Window) {
    let Window::Leaf {
        position_markers, ..
    } = window
    else {
        return;
    };
    if let Some(markers) = position_markers.attached() {
        let raw = markers.start().raw();
        bm.remove_marker(raw);
        let _ = markers.start().root().with_marker_data_mut(|data| {
            data.detach();
            data.set_last_position_valid(false);
        });
    }
}

fn is_window_start_cleared(window: &Window) -> bool {
    let Window::Leaf {
        position_markers, ..
    } = window
    else {
        return false;
    };
    position_markers.attached().is_some_and(|markers| {
        markers
            .start()
            .root()
            .as_marker_data()
            .is_some_and(|data| data.buffer_id().is_none() && !data.last_position_valid())
    })
}

pub fn set_window_point_with_marker(
    bm: &mut BufferManagerMut<'_>,
    window: &mut Window,
    lisp_position: LispCharPos1,
) {
    let Window::Leaf {
        buffer_id,
        point,
        position_markers,
        ..
    } = window
    else {
        return;
    };
    *point = lisp_position.max(LispCharPos1::ONE);
    move_marker(
        bm,
        *buffer_id,
        position_markers
            .attached()
            .map(|markers| markers.point().raw()),
        lisp_position,
    );
}

pub fn set_window_old_point_with_marker(
    bm: &mut BufferManagerMut<'_>,
    window: &mut Window,
    lisp_position: LispCharPos1,
) {
    let Window::Leaf {
        buffer_id,
        old_point,
        position_markers,
        ..
    } = window
    else {
        return;
    };
    *old_point = lisp_position.max(LispCharPos1::ONE);
    move_marker(
        bm,
        *buffer_id,
        position_markers
            .attached()
            .map(|markers| markers.old_point().raw()),
        lisp_position,
    );
}

/// Refresh cached Lisp positions on every leaf window from its markers.
///
/// Call this after text edits (insert/delete) so that the window caches
/// reflect the auto-adjusted marker positions. Only windows whose buffer
/// matches `edited_buffer_id` need updating.
pub fn sync_window_positions_from_markers(frame: &mut Frame, edited_buffer_id: BufferId) {
    sync_leaves(frame, &|buffer_id| buffer_id == edited_buffer_id);
}

fn sync_leaves(frame: &mut Frame, was_edited: &impl Fn(BufferId) -> bool) {
    frame
        .tree_mut()
        .for_each_leaf_mut(|leaf| sync_leaf(leaf, was_edited));
    if let Some(ref mut mini) = frame.minibuffer_leaf {
        sync_leaf(mini, was_edited);
    }
}

fn sync_leaf(window: &mut Window, was_edited: &impl Fn(BufferId) -> bool) {
    let Window::Leaf {
        buffer_id,
        window_start,
        position_markers,
        point,
        old_point,
        ..
    } = window
    else {
        return;
    };

    if !was_edited(*buffer_id) {
        return;
    }
    let Some(markers) = position_markers.attached() else {
        return;
    };

    if let Some(position) = marker_lisp_position(markers.start().root(), *buffer_id) {
        *window_start = position;
    }
    if let Some(position) = marker_lisp_position(markers.point().root(), *buffer_id) {
        *point = position;
    }
    if let Some(position) = marker_lisp_position(markers.old_point().root(), *buffer_id) {
        *old_point = position;
    }
}

/// Clone a live or saved window tree while giving every live-buffer leaf an
/// independent marker set.
///
/// `Window::clone` deliberately cannot do this by itself because allocating
/// markers requires the owning `BufferManager`.  Callers that retain a tree
/// beyond the lifetime of a live-tree borrow (notably window configurations)
/// must cross this boundary instead of retaining copied marker handles.
pub fn clone_window_tree_with_independent_position_markers(
    bm: &mut BufferManagerMut<'_>,
    source: &WindowTree,
) -> WindowTree {
    let mut cloned = source.clone();
    cloned.for_each_leaf_mut(|leaf| give_cloned_leaf_independent_markers(leaf, bm));
    cloned
}

/// The single-leaf counterpart of
/// [`clone_window_tree_with_independent_position_markers`], for the minibuffer
/// window, which GNU keeps in the frame's tree but neomacs still holds beside
/// it as a lone leaf.
pub fn clone_window_leaf_with_independent_position_markers(
    bm: &mut BufferManagerMut<'_>,
    source: &Window,
) -> Window {
    let mut cloned = source.clone();
    give_cloned_leaf_independent_markers(&mut cloned, bm);
    cloned
}

fn give_cloned_leaf_independent_markers(leaf: &mut Window, bm: &mut BufferManagerMut<'_>) {
    let start_cleared = is_window_start_cleared(leaf);
    refresh_cloned_leaf_from_shared_markers(leaf);
    let follows_text = point_marker_follows_text(leaf);
    detach_cloned_leaf_marker_handles(leaf);
    attach_cloned_leaf_independent_markers(leaf, bm);
    if let Some(follows_text) = follows_text {
        set_window_point_insertion_type(leaf, follows_text);
    }
    if start_cleared {
        clear_window_start_with_marker(bm, leaf);
    }
}

fn point_marker_follows_text(window: &Window) -> Option<bool> {
    let Window::Leaf {
        position_markers, ..
    } = window
    else {
        return None;
    };
    let marker = position_markers.attached()?.point().root();
    Some(marker.as_marker_data()?.insertion_type())
}

fn refresh_cloned_leaf_from_shared_markers(window: &mut Window) {
    let Window::Leaf {
        buffer_id,
        window_start,
        position_markers,
        point,
        old_point,
        ..
    } = window
    else {
        return;
    };
    let Some(markers) = position_markers.attached() else {
        return;
    };
    // A saved buffer may have been killed since: GNU's restore then reports
    // `marker-last-position` of the saved markers (`src/window.c:7959-7960,
    // 7984-7985`), which followed the buffer's edits until it died.
    if let Some(position) = marker_saved_lisp_position(markers.start().root(), *buffer_id) {
        *window_start = position;
    }
    if let Some(position) = marker_saved_lisp_position(markers.point().root(), *buffer_id) {
        *point = position;
    }
    if let Some(position) = marker_saved_lisp_position(markers.old_point().root(), *buffer_id) {
        *old_point = position;
    }
}

fn detach_cloned_leaf_marker_handles(window: &mut Window) {
    let Window::Leaf {
        position_markers, ..
    } = window
    else {
        return;
    };
    // These handles are shared with SOURCE.  Dropping this copied ownership
    // state must not unchain SOURCE's markers.
    *position_markers = WindowPositionMarkerState::Detached;
}

fn attach_cloned_leaf_independent_markers(window: &mut Window, bm: &mut BufferManagerMut<'_>) {
    let Window::Leaf { buffer_id, .. } = window else {
        return;
    };
    // A configuration may outlive its saved buffer.  Such leaves stay detached
    // until restoration chooses a live replacement buffer.
    if bm.get(*buffer_id).is_some() {
        attach_window_position_markers(bm, window);
    }
}

/// Attach markers to every leaf owned by a newly constructed frame.
///
/// Frame factories call this once after choosing root/minibuffer buffers and
/// before publishing the frame. That construction seam mirrors GNU
/// `make_window`, where a live window never escapes without all three marker
/// objects.
pub fn attach_frame_window_position_markers(bm: &mut BufferManagerMut<'_>, frame: &mut Frame) {
    frame.tree_mut().for_each_leaf_mut(|leaf| {
        attach_window_position_markers(bm, leaf);
    });
    if let Some(minibuffer) = frame.minibuffer_leaf.as_mut() {
        attach_window_position_markers(bm, minibuffer);
    }
}

/// Sync every window that shows the text of the edited buffer, which its base
/// buffer and the indirect buffers of that have in common.
pub fn sync_all_frames_for_text(
    frames: &mut FrameManager,
    buffers: &BufferManager,
    edited_buffer_id: BufferId,
) {
    let shared_root = buffers
        .any_indirect_buffers()
        .then(|| buffers.shared_text_root_id(edited_buffer_id))
        .flatten();
    for frame in frames.frames_mut() {
        sync_leaves(frame, &|buffer_id| {
            buffer_id == edited_buffer_id
                || (shared_root.is_some() && buffers.shared_text_root_id(buffer_id) == shared_root)
        });
    }
}

/// Walk all frames and sync windows for the given buffer.
pub fn sync_all_frames_for_buffer(frames: &mut FrameManager, edited_buffer_id: BufferId) {
    for frame in frames.frames_mut() {
        sync_window_positions_from_markers(frame, edited_buffer_id);
    }
}
