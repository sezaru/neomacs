//! The least size of every window of a frame, for a resize that runs no Lisp.
//!
//! GNU `resize_frame_windows` (`src/window.c`) asks `window--resize-root-window`
//! to keep every window at its `window-min-size`. When the frame is too small
//! for that, it asks once more for what the decorations and one line of two
//! columns need.

use super::display_ext::DisplayFrameExt;
use super::{FrameDivider, Rect, SplitDirection, Window, WindowId};
use neovm_eval::emacs_core::eval::data::window_state::{
    Frame, frame_default_left_fringe_width, frame_default_right_fringe_width,
    horizontal_scroll_bar_area_height, vertical_scroll_bar_area_width,
};
use neovm_value::value::Value;

/// `window-min-width` and `window-safe-min-width`, in columns.
const COLUMNS: Cells = Cells { usual: 10, safe: 2 };
/// `window-min-height` and `window-safe-min-height`, in lines.
const LINES: Cells = Cells { usual: 4, safe: 1 };

struct Cells {
    usual: i64,
    safe: i64,
}

/// The IGNORE argument of `window-min-size`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ignore {
    Nothing,
    /// The size of fixed-size windows and `window-min-width`/`-height`.
    Preferences,
}

#[derive(Clone, Copy)]
struct Minimum {
    window: WindowId,
    width: i64,
    height: i64,
}

/// Empty when no window has a least size.
#[derive(Default)]
pub(crate) struct WindowMinimums(Vec<Minimum>);

impl WindowMinimums {
    /// The sizes to keep when the windows of FRAME get the area TARGET.
    pub(super) fn for_resize(frame: &Frame, target: Rect) -> Self {
        let root = frame.tree().root_id();
        let mut usual = Self::default();
        let least = usual.collect(frame, root, Ignore::Nothing);
        let wide_enough = least.width <= target.width.round() as i64;
        let high_enough = least.height <= target.height.round() as i64;
        if wide_enough && high_enough {
            return usual;
        }
        let mut safe = Self::default();
        safe.collect(frame, root, Ignore::Preferences);
        for (usual, safe) in usual.0.iter_mut().zip(safe.0) {
            if !wide_enough {
                usual.width = safe.width;
            }
            if !high_enough {
                usual.height = safe.height;
            }
        }
        usual
    }

    pub(super) fn of(&self, window: WindowId, direction: SplitDirection) -> i64 {
        self.0
            .iter()
            .find(|minimum| minimum.window == window)
            .map_or(0, |minimum| match direction {
                SplitDirection::Horizontal => minimum.width,
                SplitDirection::Vertical => minimum.height,
            })
    }

    fn collect(&mut self, frame: &Frame, id: WindowId, ignore: Ignore) -> Minimum {
        let mut minimum = Minimum {
            window: id,
            width: 0,
            height: 0,
        };
        match frame.tree().find(id) {
            Some(window @ Window::Leaf { .. }) => {
                (minimum.width, minimum.height) = leaf_minimum(frame, window, ignore);
            }
            Some(Window::Internal {
                direction,
                children,
                ..
            }) => {
                for &child in children {
                    let child = self.collect(frame, child, ignore);
                    match direction {
                        SplitDirection::Horizontal => {
                            minimum.width += child.width;
                            minimum.height = minimum.height.max(child.height);
                        }
                        SplitDirection::Vertical => {
                            minimum.width = minimum.width.max(child.width);
                            minimum.height += child.height;
                        }
                    }
                }
            }
            None => {}
        }
        self.0.push(minimum);
        minimum
    }
}

fn leaf_minimum(frame: &Frame, window: &Window, ignore: Ignore) -> (i64, i64) {
    let bounds = *window.bounds();
    let column = (frame.char_width.round() as i64).max(1);
    let line = (frame.char_height.round() as i64).max(1);
    let least = |decorations: i64, cells: Cells, cell: i64| {
        let needed = cells.safe * cell + decorations;
        let whole = needed.div_euclid(cell) + i64::from(needed.rem_euclid(cell) > 0);
        match ignore {
            Ignore::Nothing => whole.max(cells.usual) * cell,
            Ignore::Preferences => whole * cell,
        }
    };
    let fixed = |cells: usize| ignore == Ignore::Nothing && cells > 0;
    let width = if fixed(window.fixed_width_cols()) {
        bounds.width.round() as i64
    } else {
        least(decoration_width(frame, window, column), COLUMNS, column)
    };
    let height = if fixed(window.fixed_height_lines()) {
        bounds.height.round() as i64
    } else {
        least(decoration_height(frame, window, line), LINES, line)
    };
    (width, height)
}

fn decoration_width(frame: &Frame, window: &Window, column: i64) -> i64 {
    let Window::Leaf {
        margins, display, ..
    } = window
    else {
        return 0;
    };
    let fringe = |own: i32, default: i32| i64::from(if own >= 0 { own } else { default }).max(0);
    let fringes = if frame.effective_window_system().is_some() {
        fringe(
            display.left_fringe_width,
            frame_default_left_fringe_width(frame),
        ) + fringe(
            display.right_fringe_width,
            frame_default_right_fringe_width(frame),
        )
    } else {
        0
    };
    let area = *frame.root_window().bounds();
    let bounds = *window.bounds();
    let divider = if bounds.x + bounds.width >= area.x + area.width - 1.0 {
        0
    } else {
        frame.effective_divider_width(FrameDivider::Right).max(0)
    };
    let (left, right) = parameter_margins(window);
    let left = left.unwrap_or(margins.left() as i64);
    let right = right.unwrap_or(margins.right() as i64);
    (left + right) * column
        + fringes
        + vertical_scroll_bar_area_width(frame, display).max(0)
        + divider
}

/// The `min-margins` parameter, which replaces the margins of a window that
/// centers its text with them.
fn parameter_margins(window: &Window) -> (Option<i64>, Option<i64>) {
    let margins = window
        .parameters()
        .iter()
        .find(|(name, _)| name.as_bare_symbol_name() == Some("min-margins"))
        .map(|(_, margins)| *margins)
        .filter(|margins| margins.is_cons());
    let number = |value: Value| value.as_int().filter(|columns| *columns >= 0);
    margins.map_or((None, None), |margins| {
        (number(margins.cons_car()), number(margins.cons_cdr()))
    })
}

fn decoration_height(frame: &Frame, window: &Window, line: i64) -> i64 {
    let Window::Leaf { display, .. } = window else {
        return 0;
    };
    let area = *frame.root_window().bounds();
    let bounds = *window.bounds();
    let divider = if bounds.y + bounds.height >= area.y + area.height - 1.0 {
        0
    } else {
        frame.effective_divider_width(FrameDivider::Bottom).max(0)
    };
    let lines = frame.redisplay_snapshot(window.id()).map_or(line, |shown| {
        shown.mode_line_height + shown.header_line_height + shown.tab_line_height
    });
    lines + horizontal_scroll_bar_area_height(frame, display, false).max(0) + divider
}
