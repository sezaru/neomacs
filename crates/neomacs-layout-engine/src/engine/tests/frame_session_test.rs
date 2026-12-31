//! Random sessions with several windows, messages and a prompt. After every
//! change, what is on the screen must fit together: a frame that contradicts
//! itself is not drawn at all.

use super::super::{FrameLayoutAttempt, LayoutEngine};
use super::incr_editing_frame;
use neomacs_display_protocol::face::UnderlineStyle;
use neomacs_display_protocol::frame_glyphs::GlyphRowRole;
use neomacs_display_protocol::glyph_matrix::FrameDisplayState;
use neomacs_display_protocol::types::{FaceId, Rect};
use neomacs_display_protocol::{DisplayWindowId, SealedFramePresentation};
use neovm_core::emacs_core::{Context, Value};
use neovm_core::window::{DisplayFrameExt, DisplayFrameManagerExt};
use std::cell::RefCell;
use std::rc::Rc;

const WIDTH: u32 = 800;
const HEIGHT: u32 = 600;

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) % n.max(1) as u64) as usize
    }

    fn pick<'a, T: ?Sized>(&mut self, from: &[&'a T]) -> &'a T {
        from[self.below(from.len())]
    }
}

/// What the display has shown and whatever was wrong with it.
#[derive(Default)]
struct Screen {
    frame: Option<SealedFramePresentation>,
    doing: String,
    wrong: Vec<String>,
}

impl Screen {
    fn check(&mut self, after: &str) {
        let Some(frame) = &self.frame else { return };
        let mut wrong = contradictions(frame.state());
        if let Err(error) = SealedFramePresentation::seal(frame.state().clone()) {
            wrong.push(format!("{error:?}"));
        }
        for error in wrong {
            self.wrong
                .push(format!("{after} of {}: {error}", self.doing));
        }
    }
}

fn inside(inner: Rect, outer: Rect) -> bool {
    const EDGE: f32 = 0.01;
    inner.x + EDGE >= outer.x
        && inner.y + EDGE >= outer.y
        && inner.right() <= outer.right() + EDGE
        && inner.bottom() <= outer.bottom() + EDGE
}

/// Parts of STATE that do not fit the rest of it.
fn contradictions(state: &FrameDisplayState) -> Vec<String> {
    let mut wrong = Vec::new();
    let frame = Rect::new(0.0, 0.0, state.frame_pixel_width, state.frame_pixel_height);
    let window = |id: DisplayWindowId| {
        let mut infos = state.window_infos.iter();
        infos.find(|info| info.window_id == id)
    };
    for (index, info) in state.window_infos.iter().enumerate() {
        if !inside(info.bounds, frame) {
            wrong.push(format!("window {:?} is outside {frame:?}", info.bounds));
        }
        for other in &state.window_infos[..index] {
            let (a, b) = (info.bounds, other.bounds);
            if a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom() {
                wrong.push(format!("windows {a:?} and {b:?} overlap"));
            }
        }
        let mut entries = state.window_matrices.iter();
        if info.bounds.height > 0.0 && !entries.any(|entry| entry.window_id == info.window_id) {
            wrong.push(format!(
                "window {:?} at {:?} has no rows",
                info.window_id, info.bounds
            ));
        }
    }
    for entry in &state.window_matrices {
        let id = entry.window_id;
        let Some(info) = window(id) else {
            wrong.push(format!("rows of an unknown window {id:?}"));
            continue;
        };
        if info.bounds != entry.pixel_bounds {
            wrong.push(format!(
                "window {id:?} at {:?}, its rows at {:?}",
                info.bounds, entry.pixel_bounds
            ));
        }
        let mut bottom = f32::MIN;
        for (index, row) in entry.matrix.rows.iter().enumerate() {
            if !row.enabled || row.role != GlyphRowRole::Text {
                continue;
            }
            if row.height_px > 0.0 {
                if row.pixel_y + 0.01 < bottom {
                    wrong.push(format!(
                        "row {index} of {id:?} begins at {}, above {bottom}",
                        row.pixel_y
                    ));
                }
                bottom = row.pixel_y + row.height_px;
            }
            for glyph in row.glyphs.iter().flatten() {
                if !state.faces.contains_key(&glyph.face_id) {
                    wrong.push(format!(
                        "row {index} of {id:?} has an unknown face {:?}",
                        glyph.face_id
                    ));
                    break;
                }
            }
        }
    }
    for fill in &state.face_fills {
        match window(fill.window_id) {
            None => wrong.push(format!("a fill of an unknown window: {fill:?}")),
            Some(info) if fill.clip_rect.is_none() && !inside(fill.bounds, info.bounds) => wrong
                .push(format!(
                    "a fill leaves its window {:?}: {fill:?}",
                    info.bounds
                )),
            _ => {}
        }
        if !state.faces.contains_key(&fill.face_id) {
            wrong.push(format!("a fill has an unknown face: {fill:?}"));
        }
    }
    let cursors = state
        .cursors
        .iter()
        .map(|cursor| {
            let bounds = Rect::new(cursor.x, cursor.y, cursor.width, cursor.height);
            (cursor.window_id, bounds)
        })
        .chain(state.phys_cursor.iter().map(|cursor| {
            let bounds = Rect::new(cursor.x, cursor.y, cursor.width, cursor.height);
            (cursor.window_id, bounds)
        }));
    for (id, bounds) in cursors {
        let area = window(id).map(|info| info.bounds);
        // The row of the cursor may be cut off, and the cursor with it.
        if !area.is_some_and(|area| {
            bounds.x >= area.x - 0.01
                && bounds.x < area.right()
                && bounds.bottom() > area.y
                && bounds.y < area.bottom()
        }) {
            wrong.push(format!("a cursor at {bounds:?} is outside {id:?} {area:?}"));
        }
    }
    if let Some(cursor) = &state.phys_cursor {
        let mut entries = state.window_matrices.iter();
        let row = entries
            .find(|entry| entry.window_id == cursor.window_id)
            .and_then(|entry| {
                let row = entry.matrix.rows.get(cursor.row)?;
                Some((entry.pixel_bounds.y + row.pixel_y, row))
            });
        if !row.is_some_and(|(y, row)| {
            row.enabled
                && row.role == GlyphRowRole::Text
                && cursor.y + 0.01 >= y
                && cursor.y < y + row.height_px + 1.0
        }) {
            wrong.push(format!(
                "the cursor {cursor:?} is not in its row at {:?}",
                row.map(|(y, row)| (y, row.height_px, row.enabled))
            ));
        }
    }
    for bar in &state.scroll_bars {
        let bounds = Rect::new(bar.x, bar.y, bar.width, bar.height);
        if !window(bar.window_id).is_some_and(|info| inside(bounds, info.bounds)) {
            wrong.push(format!("a scroll bar outside its window: {bar:?}"));
        }
        if bar.thumb_start < -0.01
            || bar.thumb_start + bar.thumb_size > bar.height.max(bar.width) + 0.01
        {
            wrong.push(format!("a scroll bar thumb outside its bar: {bar:?}"));
        }
    }
    for border in &state.borders {
        let bounds = Rect::new(border.x, border.y, border.width, border.height);
        if window(border.window_id).is_none() || !inside(bounds, frame) {
            wrong.push(format!("a border outside the frame: {border:?}"));
        }
    }
    for item in state.backgrounds.iter().chain(&state.fringe_backgrounds) {
        if !inside(item.bounds, frame) {
            wrong.push(format!("a background outside the frame: {item:?}"));
        }
    }
    wrong
}

/// Everything STATE draws, without the numbers that every layout gives anew.
fn drawn(state: &FrameDisplayState) -> Vec<String> {
    // Windows that did not change leave out the fill in the frame's own color.
    let state = &{
        let mut state = state.clone();
        state
            .face_fills
            .retain(|fill| fill.face_id != FaceId::new(0));
        for face in state.faces.values_mut() {
            face.lisp_name = None;
            // Only lines at the letters are placed by these.
            if face.underline_style == UnderlineStyle::None {
                (face.font_ascent, face.font_descent) = (0, 0);
            }
        }
        state
    };
    let face = |id| {
        let mut face = state.faces.get(&id).cloned();
        if let Some(face) = &mut face {
            face.id = FaceId::new(0);
            face.default_resolved_font_id = None;
        }
        format!("{face:?}")
    };
    let mut result = super::face_overlay_replay_test::paint(state);
    result.extend(state.window_infos.iter().map(|info| {
        format!(
            " window {:?} {} {} {:?} {:?} {:?}",
            info.window_id,
            info.window_start,
            info.window_end,
            info.bounds,
            info.geometry,
            info.line_number_field
        )
    }));
    result.extend(state.face_fills.iter().map(|fill| {
        format!(
            "fill {:?} {:?} {:?} {:?} {}",
            fill.window_id,
            fill.row_role,
            fill.clip_rect,
            fill.bounds,
            face(fill.face_id)
        )
    }));
    result.extend(state.cursors.iter().map(|cursor| {
        format!(
            "cursor {:?} {} {} {} {} {:?} {:?}",
            cursor.window_id,
            cursor.x,
            cursor.y,
            cursor.width,
            cursor.height,
            cursor.style,
            cursor.color
        )
    }));
    result.extend(state.phys_cursor.iter().map(|cursor| {
        format!(
            "active cursor {:?} {} {} {} {} {} {:?} {:?}",
            cursor.window_id,
            cursor.charpos,
            cursor.x,
            cursor.y,
            cursor.width,
            cursor.height,
            cursor.style,
            cursor.color
        )
    }));
    result.extend(state.scroll_bars.iter().map(|bar| format!("{bar:?}")));
    result.extend(state.borders.iter().map(|border| format!("{border:?}")));
    result.extend(state.backgrounds.iter().map(|item| format!("{item:?}")));
    result.extend(
        state
            .fringe_backgrounds
            .iter()
            .map(|item| format!("fringe {item:?}")),
    );
    result.sort();
    result
}

/// What only one of two sorted lists has.
fn differences(actual: &[String], expected: &[String]) -> Vec<String> {
    let only = |these: &[String], those: &[String], who: &str| {
        let mut left = those.to_vec();
        let mut rest = Vec::new();
        for item in these {
            match left.binary_search(item) {
                Ok(index) => {
                    left.remove(index);
                }
                Err(_) => rest.push(format!("{who} {item}")),
            }
        }
        rest
    };
    let mut result = only(actual, expected, "shown:   ");
    result.truncate(4);
    let missing = only(expected, actual, "expected:");
    result.extend(missing.into_iter().take(4));
    result
}

fn new_engine() -> LayoutEngine {
    let mut engine = crate::font::metrics::test_catalog::layout_engine();
    crate::font::metrics::test_catalog::enable_metrics(&mut engine);
    engine
}

struct Session {
    eval: Context,
    engine: Rc<RefCell<LayoutEngine>>,
    screen: Rc<RefCell<Screen>>,
    rng: Rng,
}

impl Session {
    fn new(seed: u64) -> Self {
        let mut eval = neovm_core::emacs_core::load_boot::create_runtime_startup_evaluator_cached()
            .expect("startup");
        eval.set_variable("noninteractive", Value::NIL);
        eval.set_variable("inhibit-redisplay", Value::NIL);
        let buffer = eval.buffer_manager().current_buffer().expect("buffer").id();
        let frame = eval
            .frame_manager_mut()
            .create_frame("sessions", WIDTH, HEIGHT, buffer);
        {
            let frame = eval.frame_manager_mut().get_mut(frame).expect("frame");
            frame.initial = false;
            frame.visibility = neovm_core::window::FrameVisibility::Visible;
        }
        assert!(eval.frame_manager_mut().select_frame(frame));
        super::realize_test_gui_frame(&mut eval, frame);
        let engine = Rc::new(RefCell::new(new_engine()));
        let screen = Rc::new(RefCell::new(Screen::default()));
        let (preparing, shown) = (Rc::clone(&engine), Rc::clone(&screen));
        eval.redisplay_prepare_fn = Some(Box::new(move |eval, request| {
            let mut engine = preparing.borrow_mut();
            let result = engine.prepare_minibuffer_geometry(eval, request);
            if let Some(update) = engine.take_mini_window_update() {
                let mut screen = shown.borrow_mut();
                if let Some(frame) = &mut screen.frame
                    && frame.update_mini_window(&update, true)
                {
                    screen.check("the message");
                }
            }
            result
        }));
        let (laying_out, shown) = (Rc::clone(&engine), Rc::clone(&screen));
        eval.redisplay_fn = Some(neovm_core::emacs_core::eval::redisplay_painting(
            move |eval| {
                let attempt = laying_out.borrow_mut().redisplay_frame_attempt(eval, frame);
                let mut screen = shown.borrow_mut();
                let FrameLayoutAttempt::Prepared(state) = attempt else {
                    let doing = screen.doing.clone();
                    screen.wrong.push(format!("{doing}: no frame"));
                    return;
                };
                let presentation =
                    neovm_core::window::geometry::PresentationId::new(state.presentation_id.get());
                screen.frame = Some(state);
                screen.check("the redisplay");
                let windows = {
                    let frame = eval.frame_manager_mut().get_mut(frame).expect("live frame");
                    frame
                        .activate_display_presentation(presentation)
                        .expect("accept produced presentation");
                    frame.all_leaf_ids()
                };
                for window in &windows {
                    if let Some(buffer) = eval
                        .frame_manager()
                        .get(frame)
                        .and_then(|frame| frame.find_window(*window))
                        .and_then(neovm_core::window::Window::buffer_id)
                    {
                        eval.buffer_manager()
                            .get(buffer)
                            .expect("displayed buffer")
                            .reset_unchanged_region();
                    }
                }
                eval.note_gnu_frame_display_accepted(frame, windows);
            },
        ));
        let mut session = Self {
            eval,
            engine,
            screen,
            rng: Rng(seed),
        };
        session.run(
            "(progn
               (setq resize-mini-windows 'grow-only
                     make-text (lambda (n)
                       (dotimes (i n)
                         (insert (format \"%d %s\\n\" i (make-string (% (* i 37) 170) ?x))))
                       (goto-char (point-min))))
               (funcall make-text 80)
               (with-current-buffer (get-buffer-create \"short\") (insert \"one\\ntwo\"))
               (with-current-buffer (get-buffer-create \"empty\") (erase-buffer))
               (with-current-buffer (get-buffer-create \"list\")
                 (setq truncate-lines t) (funcall make-text 50))
               (redisplay))",
        );
        session
    }

    /// How the frame differs from the one that an engine draws which has not
    /// seen the session. It goes on from there.
    fn differences_from_a_new_layout(&mut self) -> Vec<String> {
        self.run("(redisplay)");
        let shown = self.screen.borrow_mut().frame.take();
        let inside = self
            .eval
            .eval_str(
                "(delq nil (mapcar #'(lambda (window)
                    (save-current-buffer
                      (set-buffer (window-buffer window))
                      (let ((start (window-start window)))
                        (and (> start (point-min)) (/= (char-after (1- start)) 10)))))
                  (window-list)))",
            )
            .expect("starts of the windows");
        *self.engine.borrow_mut() = new_engine();
        self.run("(progn (redraw-frame) (redisplay))");
        let screen = self.screen.borrow();
        let starts = |frame: &SealedFramePresentation| -> Vec<_> {
            let windows = frame.state().window_infos.iter();
            windows.map(|info| info.window_start).collect()
        };
        match (&shown, &screen.frame) {
            // Emacs looks for the nearest row again when every window is laid
            // out and a window starts inside of a line.
            (Some(shown), Some(expected))
                if !inside.is_nil() && starts(shown) != starts(expected) =>
            {
                Vec::new()
            }
            (Some(shown), Some(expected)) => {
                differences(&drawn(shown.state()), &drawn(expected.state()))
            }
            _ => vec!["no frame".into()],
        }
    }

    fn run(&mut self, form: &str) {
        self.screen.borrow_mut().doing = form.to_owned();
        let guarded = format!("(condition-case nil {form} (error nil))");
        self.eval
            .eval_str(&guarded)
            .unwrap_or_else(|error| panic!("{form}: {error:?}"));
    }

    fn text(&mut self) -> String {
        let at = self.rng.below(2000);
        let go = format!("(goto-char (min (point-max) (+ (window-start) {at})))");
        match self.rng.below(9) {
            0 => format!("(progn {go} (insert \"new\\nlines\\n\"))"),
            1 => format!("(progn {go} (delete-region (point) (min (point-max) (+ 90 (point)))))"),
            2 => format!("(progn {go} (insert \"some words \"))"),
            3 => "(progn (erase-buffer) (insert \"left\"))".into(),
            4 => "(progn (goto-char (point-max)) (funcall make-text 60))".into(),
            5 => format!("(progn {go} (narrow-to-region (line-beginning-position -3) (point)))"),
            6 => "(widen)".into(),
            7 => format!(
                "(progn {go} (put-text-property (point) (min (point-max) (+ 40 (point))) 'face \
                   '(:height {})))",
                self.rng.pick(&["1.7", "0.6"])
            ),
            _ => format!(
                "(progn {go} (overlay-put (make-overlay (point) (point)) 'after-string \"a\\nb\\nc\"))"
            ),
        }
    }

    fn windows(&mut self) -> String {
        let n = self.rng.below(12) as i64 - 5;
        match self.rng.below(16) {
            0 => "(split-window-right)".into(),
            1 | 2 => "(split-window-below)".into(),
            3 => "(select-window (split-window nil -6 'above))".into(),
            4 => "(select-window (split-window nil 25 'right))".into(),
            5 | 6 => "(delete-window)".into(),
            7 => "(delete-other-windows)".into(),
            8 => format!("(window-resize nil {n})"),
            9 => format!("(window-resize nil {} nil nil t)", n * 7),
            10 => format!("(window-resize nil {} t nil t)", n * 9),
            11 => "(balance-windows)".into(),
            12 => "(fit-window-to-buffer)".into(),
            13 => format!(
                "(set-window-buffer nil {})",
                self.rng
                    .pick(&["\"short\"", "\"empty\"", "\"list\"", "(other-buffer)"])
            ),
            _ => "(other-window 1)".into(),
        }
    }

    fn looks(&mut self) -> String {
        self.rng
            .pick(&[
                "(setq display-line-numbers t)",
                "(setq display-line-numbers 'relative)",
                "(setq display-line-numbers nil)",
                "(setq header-line-format \"header\")",
                "(setq header-line-format '(:propertize \"tall\" face (:height 1.8)))",
                "(setq header-line-format nil)",
                "(setq tab-line-format \"tab\")",
                "(setq tab-line-format nil)",
                "(setq mode-line-format nil)",
                "(setq mode-line-format \"mode\")",
                "(setq mode-line-format '(:propertize \"tall\" face (:height 1.5)))",
                "(set-window-parameter nil 'mode-line-format 'none)",
                "(set-window-parameter nil 'mode-line-format nil)",
                "(set-window-fringes nil 0 0)",
                "(set-window-fringes nil 9 5)",
                "(set-window-fringes nil 9 5 t)",
                "(set-window-margins nil 4 2)",
                "(set-window-margins nil 0 0)",
                "(set-window-scroll-bars nil 14 'right 12 'bottom)",
                "(set-window-scroll-bars nil 14 'left)",
                "(set-window-scroll-bars nil 0 nil 0 nil)",
                "(setq face-remapping-alist '((default :height 1.4)))",
                "(setq face-remapping-alist '((default :height 0.7)))",
                "(setq face-remapping-alist nil)",
                "(setq truncate-lines (not truncate-lines))",
                "(setq word-wrap (not word-wrap))",
                "(setq line-spacing 4)",
                "(setq line-spacing nil)",
                "(setq cursor-type 'bar)",
                "(setq cursor-type t)",
                "(setq cursor-in-non-selected-windows (not cursor-in-non-selected-windows))",
                "(modify-frame-parameters nil '((right-divider-width . 5) (bottom-divider-width . 3)))",
                "(modify-frame-parameters nil '((right-divider-width . 0) (bottom-divider-width . 0)))",
                "(modify-frame-parameters nil '((tool-bar-lines . 0) (menu-bar-lines . 0)))",
                "(modify-frame-parameters nil '((tab-bar-lines . 1)))",
                "(modify-frame-parameters nil '((tab-bar-lines . 0)))",
                "(modify-frame-parameters nil '((internal-border-width . 7)))",
                "(modify-frame-parameters nil '((internal-border-width . 0)))",
            ])
            .to_owned()
    }

    fn motion(&mut self) -> String {
        let n = self.rng.below(30);
        match self.rng.below(9) {
            0 => "(scroll-up)".into(),
            1 => "(scroll-down)".into(),
            2 => format!("(scroll-up {n})"),
            3 => format!("(set-window-hscroll nil {n})"),
            4 => format!("(set-window-vscroll nil {n} t)"),
            5 => "(goto-char (point-max))".into(),
            6 => "(goto-char (point-min))".into(),
            7 => format!("(recenter {n})"),
            _ => format!("(forward-line {})", n as i64 - 15),
        }
    }

    fn message(&mut self) -> String {
        let lines = [1, 1, 1, 2, 3, 7, 20][self.rng.below(7)];
        match self.rng.below(12) {
            0 | 1 => "(message nil)".into(),
            2 => format!("(message \"%s\" (make-string {} ?m))", 50 * lines),
            3 => "(message \"%s\" (propertize \"tall\" 'face '(:height 2.2)))".into(),
            4 => "(message \"\")".into(),
            5 => format!(
                "(setq resize-mini-windows {})",
                self.rng.pick(&["t", "'grow-only", "nil"])
            ),
            6 => format!(
                "(setq max-mini-window-height {})",
                self.rng.pick(&["0.25", "3", "15"])
            ),
            7 => "(set-window-fringes (minibuffer-window) 3 3)".into(),
            8 => "(window-resize (minibuffer-window) 2)".into(),
            _ => format!(
                "(message \"%s\" (mapconcat #'number-to-string (number-sequence 1 {lines}) \"\\n\"))"
            ),
        }
    }

    fn change(&mut self) -> String {
        match self.rng.below(16) {
            0..=3 => self.windows(),
            4..=6 => self.message(),
            7..=9 => self.looks(),
            10..=12 => self.motion(),
            _ => self.text(),
        }
    }

    /// Several changes, with a redisplay behind most of them.
    fn changes(&mut self, most: usize) -> String {
        let mut form = String::from("(progn");
        for _ in 0..1 + self.rng.below(most) {
            let change = self.change();
            form.push_str(&format!(" (condition-case nil {change} (error nil))"));
            if self.rng.below(3) > 0 {
                form.push_str(" (redisplay)");
            }
        }
        form.push(')');
        form
    }

    /// A prompt that shows a list of candidates below the input.
    fn prompt(&mut self) -> String {
        let mut keys = String::new();
        let mut steps = String::new();
        for _ in 0..1 + self.rng.below(6) {
            keys.push_str("?x ");
            let lines = [0, 1, 3, 9, 14, 40][self.rng.below(6)];
            let candidates = format!(
                "(overlay-put shown 'after-string (concat \" \"
                   (mapconcat (lambda (i) (format \"\\ncandidate %d\" i)) (number-sequence 1 {lines}) \"\")))"
            );
            let step = match self.rng.below(6) {
                0 => self.message(),
                1 => format!(
                    "(with-selected-window (minibuffer-selected-window) {})",
                    self.change()
                ),
                2 => {
                    format!("(progn {candidates} (window-resize nil (- {lines} (window-height))))")
                }
                3 => format!("(progn {candidates} (window-text-pixel-size nil nil nil))"),
                _ => candidates,
            };
            steps.push_str(&format!(
                "(lambda () (condition-case nil {step} (error nil)) (redisplay)) "
            ));
        }
        format!(
            "(let ((steps (list {steps})) (shown nil)
                   (unread-command-events (append (list {keys}) '(13))))
               (minibuffer-with-setup-hook
                   (lambda ()
                     (setq shown (make-overlay (point-max) (point-max) nil t t))
                     (add-hook 'post-command-hook
                               (lambda () (when steps (funcall (pop steps)))) nil t))
                 (read-from-minibuffer \"Prompt: \")))"
        )
    }
}

fn sessions(seeds: std::ops::RangeInclusive<u64>, steps: usize, compare: bool) {
    let mut wrong = Vec::new();
    for seed in seeds {
        let mut session = Session::new(seed);
        for step in 0..steps {
            let form = if session.rng.below(6) == 0 {
                session.prompt()
            } else {
                session.changes(4)
            };
            session.run(&form);
            let mut found = std::mem::take(&mut session.screen.borrow_mut().wrong);
            if compare && found.is_empty() {
                found = session.differences_from_a_new_layout();
                if !found.is_empty() {
                    found.insert(0, form);
                }
            }
            if !found.is_empty() {
                wrong.extend(
                    found
                        .into_iter()
                        .take(9)
                        .map(|error| format!("seed {seed} step {step}: {error}")),
                );
                break;
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn what_is_on_the_screen_fits_together() {
    let (seeds, steps) = asked_for(1..=6, 40);
    sessions(seeds, steps, false);
}

#[test]
fn what_is_on_the_screen_is_what_a_new_layout_shows() {
    let (seeds, steps) = asked_for(1..=4, 30);
    sessions(seeds, steps, true);
}

fn asked_for(
    seeds: std::ops::RangeInclusive<u64>,
    steps: usize,
) -> (std::ops::RangeInclusive<u64>, usize) {
    let number = |name| std::env::var(name).ok()?.parse::<u64>().ok();
    let from = number("SESSION_FROM").unwrap_or(*seeds.start());
    (
        from..=number("SESSION_TO").unwrap_or(from + seeds.end() - seeds.start()),
        number("SESSION_STEPS").map_or(steps, |steps| steps as usize),
    )
}

/// Windows of an indirect buffer, of its base and of another indirect buffer
/// stay on their text whichever of the buffers is edited (values from Emacs).
#[test]
fn windows_of_all_buffers_with_the_same_text_follow_an_edit() {
    let (mut ev, frame, buffer, window) = incr_editing_frame("", 700, 900);
    for _ in 0..2 {
        ev.frame_manager_mut()
            .split_window(
                frame,
                window,
                neovm_core::window::SplitDirection::Vertical,
                buffer,
                None,
                neovm_core::window::SplitPlacement::AfterTarget,
            )
            .expect("three windows");
    }
    ev.eval_str(
        "(progn
           (setq base (current-buffer)
                 ind-1 (make-indirect-buffer base \"ind-1\")
                 ind-2 (make-indirect-buffer base \"ind-2\")
                 window-0 (selected-window)
                 window-1 (next-window window-0)
                 window-2 (next-window window-1))
           (set-window-buffer window-0 ind-1)
           (set-window-buffer window-0 base)
           (set-window-buffer window-1 ind-1)
           (set-window-buffer window-2 ind-2))",
    )
    .expect("windows of all buffers");
    let text = "some text\n".repeat(50);
    for by in ["base", "ind-1", "ind-2"] {
        let mut after = |edit: &str| {
            ev.eval_str(&format!("(save-current-buffer (set-buffer {by}) {edit})"))
                .expect(edit);
            [0, 1, 2].map(|window| {
                let mut number =
                    |form: String| ev.eval_str(&form).expect(&form).as_fixnum().expect(&form);
                (
                    number(format!("(window-start window-{window})")),
                    number(format!("(window-point window-{window})")),
                )
            })
        };
        after(&format!("(progn (erase-buffer) (insert {text:?}))"));
        for window in 0..3 {
            after(&format!(
                "(progn (set-window-start window-{window} 201)
                        (set-window-point window-{window} 251))"
            ));
        }
        assert_eq!(after("nil"), [(201, 251); 3], "{by}");
        assert_eq!(
            after("(save-excursion (goto-char 101) (insert \"0123456789\"))"),
            [(211, 261); 3],
            "{by}"
        );
        assert_eq!(after("(delete-region 1 51)"), [(161, 211); 3], "{by}");
        assert_eq!(after("(delete-region 100 211)"), [(100, 100); 3], "{by}");
    }
}
