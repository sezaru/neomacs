//! Evaluation entry points that once lived on VmSharedState: lexical-arg evaluation, eval-stack depth accounting, and the bytecode call seam.
//!
//! Moved out of `eval/mod.rs` unchanged; a child module of `eval` so it keeps
//! the same view of `Context` and the parent's private items (`use super::*`).

use super::*;
use neovm_value::display_vocab::text_prop_means_invisible;

impl Context {
    #[allow(dead_code)] // grandfathered when dead_code lint was enabled; delete or wire up
    #[doc(hidden)]
    pub(crate) fn begin_eval_with_lexical_arg(
        &mut self,
        lexical_arg: Option<Value>,
    ) -> Result<ActiveEvalLexicalArgState, Flow> {
        begin_eval_with_lexical_arg_in_state(&mut self.lexenv, &mut self.specpdl, lexical_arg)
    }

    #[allow(dead_code)] // grandfathered when dead_code lint was enabled; delete or wire up
    #[doc(hidden)]
    pub(crate) fn finish_eval_with_lexical_arg(&mut self, state: ActiveEvalLexicalArgState) {
        finish_eval_with_lexical_arg_in_state(&mut self.lexenv, &mut self.specpdl, state);
    }

    #[doc(hidden)]
    #[cfg_attr(any(test, feature = "test-support"), visibility::make(pub))]
    pub(crate) fn begin_macro_expansion_scope(
        &mut self,
    ) -> Result<ActiveMacroExpansionScopeState, Flow> {
        self.macro_expansion_scope_depth += 1;
        match self.begin_macro_expansion_scope_frame() {
            Ok(state) => Ok(state),
            Err(flow) => {
                self.macro_expansion_scope_depth =
                    self.macro_expansion_scope_depth.saturating_sub(1);
                Err(flow)
            }
        }
    }

    #[doc(hidden)]
    #[cfg_attr(any(test, feature = "test-support"), visibility::make(pub))]
    pub(crate) fn finish_macro_expansion_scope(
        &mut self,
        state: ActiveMacroExpansionScopeState,
        result: EvalResult,
    ) -> EvalResult {
        let result = self.finish_macro_expansion_scope_frame(state, result);
        self.macro_expansion_scope_depth = self.macro_expansion_scope_depth.saturating_sub(1);
        result
    }

    #[allow(dead_code)] // grandfathered when dead_code lint was enabled; delete or wire up
    #[doc(hidden)]
    pub fn kmacro_mut(&mut self) -> &mut KmacroManager {
        &mut self.kmacro
    }

    #[doc(hidden)]
    pub fn recursive_command_loop_depth(&self) -> usize {
        // GNU's `command_loop_level` starts at -1 before entering the
        // top-level recursive edit, so ordinary interactive execution happens
        // at level 0. Neomacs stores the raw active-loop count instead
        // (0 outside the loop, 1 at top level), so translate here to the
        // GNU-visible level used by mode-line and minibuffer semantics.
        self.command_loop.recursive_depth.saturating_sub(1)
    }

    /// GNU `command_loop_level`, typed for minibuffer entry.
    #[inline]
    pub fn command_loop_level(&self) -> super::data::minibuffer::CommandLoopLevel {
        super::data::minibuffer::CommandLoopLevel::new(self.recursive_command_loop_depth())
    }

    /// Lisp-visible recursive-edit depth, matching GNU's
    /// `command_loop_level + minibuf_level`.
    #[doc(hidden)]
    pub fn recursion_depth(&self) -> usize {
        self.recursive_command_loop_depth()
            .saturating_add(self.minibuffers.depth())
    }

    #[doc(hidden)]
    pub fn interactive_minibuffer_read_count(&self) -> u64 {
        *self.interactive_minibuffer_read_count
    }

    // --- Post-command point adjustment (GNU `keyboard.c`) -------------------

    /// Current buffer point as a 1-based Lisp char position.
    #[doc(hidden)]
    pub fn apfp_point(&self, id: neovm_edit::buffer::BufferId) -> i64 {
        self.edit
            .buffers
            .get(id)
            .map(|b| b.point_char_pos().to_lisp().as_i64())
            .unwrap_or(1)
    }

    /// Raw `SET_PT` equivalent: move point without running point-motion or
    /// intangibility hooks (GNU's `adjust_point_for_property` uses `SET_PT`).
    #[doc(hidden)]
    pub fn apfp_set_point(&mut self, id: neovm_edit::buffer::BufferId, lisp_pos: i64) {
        let byte = match self.edit.buffers.get(id) {
            Some(b) => b.lisp_pos_to_accessible_emacs_byte_pos(
                neovm_edit::buffer::position::LispCharPos1::new(lisp_pos.max(1)),
            ),
            None => return,
        };
        let _ = self.edit.buffers.goto_buffer_emacs_byte_pos(id, byte);
    }

    #[doc(hidden)]
    pub fn apfp_char_property(&mut self, pos: i64, prop: Value) -> Result<Value, Flow> {
        crate::emacs_core::eval::lifecycle::get_char_property(
            self,
            &[Value::fixnum(pos), prop, Value::NIL],
        )
    }

    #[doc(hidden)]
    pub fn apfp_pos_property(&mut self, pos: i64, prop: Value) -> Result<Value, Flow> {
        super::super::builtins::misc_eval::builtin_get_pos_property(
            self,
            &[Value::fixnum(pos), prop, Value::NIL],
        )
    }

    #[doc(hidden)]
    pub fn apfp_next_change(&mut self, pos: i64, prop: Value, zv: i64) -> Result<i64, Flow> {
        let v = super::super::builtins::misc_eval::builtin_next_single_char_property_change(
            self,
            &[Value::fixnum(pos), prop, Value::NIL, Value::NIL],
        )?;
        Ok(v.as_fixnum().unwrap_or(zv))
    }

    #[doc(hidden)]
    pub fn apfp_prev_change(&mut self, pos: i64, prop: Value, begv: i64) -> Result<i64, Flow> {
        let v = super::super::builtins::misc_eval::builtin_previous_single_char_property_change(
            self,
            &[Value::fixnum(pos), prop, Value::NIL, Value::NIL],
        )?;
        Ok(v.as_fixnum().unwrap_or(begv))
    }

    /// The value of PROP at POS, the way display sees it, and the overlay it
    /// comes from (nil for a text property).
    fn apfp_char_property_and_overlay(
        &mut self,
        pos: i64,
        prop: Value,
    ) -> Result<(Value, Value), Flow> {
        let found = super::data::textprop_entries::builtin_get_char_property_and_overlay(
            self,
            &[Value::fixnum(pos), prop, Value::NIL],
        )?;
        Ok(if found.is_cons() {
            (found.cons_car(), found.cons_cdr())
        } else {
            (Value::NIL, Value::NIL)
        })
    }

    /// The part of an invisible run that begins or ends at POS: `None` if POS
    /// is visible, else whether something is displayed in place of the text.
    fn apfp_hidden_with_ellipsis(&mut self, pos: i64, spec: Value) -> Result<Option<bool>, Flow> {
        let inv = Value::symbol(neovm_value::intern::WellKnown::Invisible);
        let (value, overlay) = self.apfp_char_property_and_overlay(pos, inv)?;
        let invisibility = text_prop_means_invisible(value, spec);
        if !invisibility.hides_source() {
            return Ok(None);
        }
        let strings = [
            neovm_value::intern::WellKnown::AfterString,
            neovm_value::intern::WellKnown::BeforeString,
        ];
        let ellipsis = invisibility.shows_ellipsis()
            || !overlay.is_nil()
                && self.edit.buffers.current_buffer().is_some_and(|buffer| {
                    strings.into_iter().any(|name| {
                        buffer
                            .overlays()
                            .overlay_get_named(overlay, Value::symbol(name))
                            .is_some_and(|value| !value.is_nil())
                    })
                });
        Ok(Some(ellipsis))
    }

    /// GNU `adjust_point_for_property` (`src/keyboard.c:1719`): after a command
    /// that moved point from LAST_PT, point does not stay inside characters
    /// displayed as one, in text that a `display` property replaces, or in
    /// invisible text. MODIFIED says that the command changed the buffer.
    #[doc(hidden)]
    pub fn adjust_point_for_property(&mut self, last_pt: i64, modified: bool) -> Result<(), Flow> {
        let Some(id) = self.edit.buffers.current_buffer_id() else {
            return Ok(());
        };
        let inv = Value::symbol(neovm_value::intern::WellKnown::Invisible);
        let spec = self
            .eval_symbol_by_id(neovm_value::intern::WellKnown::BufferInvisibilitySpec.id())
            .unwrap_or(Value::NIL);
        let display_sym = Value::symbol(neovm_value::intern::WellKnown::Display);
        // GNU's `FRAME_WINDOW_P (selected_frame)`: image/xwidget `display`
        // specs replace text (and so make it intangible) only on a GUI frame.
        let frame_window_p = self
            .frames
            .selected_frame()
            .map(|frame| frame.effective_window_system().is_some())
            .unwrap_or(false);
        let replaces = |value: Value| {
            !value.is_nil()
                && crate::emacs_core::eval::data::display_spec::display_prop_replacing_p(
                    value,
                    frame_window_p,
                )
        };

        // Point on entry, or -1 once a run was left on the side point came from.
        let mut orig_pt = self.apfp_point(id);
        let mut check_composition = !modified;
        let mut check_display = true;
        let mut check_invisible = true;

        for _ in 0..50 {
            if !(check_composition || check_display || check_invisible) {
                break;
            }
            let Some((begv, zv)) = self.edit.buffers.get(id).map(|buffer| {
                (
                    buffer.point_min_lisp_char_pos().as_i64(),
                    buffer.point_max_lisp_char_pos().as_i64(),
                )
            }) else {
                return Ok(());
            };
            let inside = |pt: i64| pt > begv && pt < zv;

            if check_composition {
                let pt = self.apfp_point(id);
                let target =
                    neovm_text::emacs_core::composite::composition_adjust_point(self, last_pt, pt);
                if target != pt {
                    self.apfp_set_point(id, target);
                    check_display = true;
                    check_invisible = true;
                }
                check_composition = false;
            }

            if check_display {
                let pt = self.apfp_point(id);
                if inside(pt)
                    && let Some(target) =
                        self.apfp_out_of_display(pt, last_pt, (begv, zv), replaces)?
                {
                    self.apfp_set_point(id, target);
                    check_composition = true;
                    check_invisible = true;
                }
                check_display = false;
            }

            let pt = self.apfp_point(id);
            if check_invisible && inside(pt) {
                let mut ellipsis = false;
                let (mut beg, mut end) = (pt, pt);
                while end < zv
                    && let Some(shows) = self.apfp_hidden_with_ellipsis(end, spec)?
                {
                    ellipsis |= shows;
                    end = self.apfp_next_change(end, inv, zv)?;
                }
                while beg > begv
                    && let Some(shows) = self.apfp_hidden_with_ellipsis(beg - 1, spec)?
                {
                    ellipsis |= shows;
                    beg = self.apfp_prev_change(beg, inv, begv)?;
                }

                let mut target = pt;
                if beg < pt && end > pt {
                    let forward = pt >= last_pt;
                    target = if orig_pt == pt && (last_pt < beg || last_pt > end) {
                        // Nothing moved yet, and point comes from outside: go
                        // less far than the command did, so that both ends are
                        // still open below.
                        orig_pt = -1;
                        if forward { beg } else { end }
                    } else if forward {
                        end
                    } else {
                        beg
                    };
                    check_composition = true;
                    check_display = true;
                }

                // Text that a `display` property on it replaces is shown, and
                // the cursor with it.
                let shown = {
                    let value = self.apfp_char_property(beg, display_sym)?;
                    replaces(value)
                };
                if shown {
                    target = pt;
                } else if !modified && !ellipsis && beg < end {
                    let other = if last_pt == beg && target == end && end < zv {
                        end + 1
                    } else if last_pt == end && target == beg && beg > begv {
                        beg - 1
                    } else if target == (if target < last_pt { beg } else { end }) {
                        // As far as point can go without turning back.
                        target
                    } else {
                        let other = if target == beg { end } else { beg };
                        let hidden = |value| text_prop_means_invisible(value, spec).hides_source();
                        if hidden(self.apfp_pos_property(target, inv)?)
                            && !hidden(self.apfp_pos_property(other, inv)?)
                        {
                            other
                        } else {
                            target
                        }
                    };
                    if other != target {
                        target = other;
                        check_composition = true;
                        check_display = true;
                    }
                }
                if target != pt {
                    self.apfp_set_point(id, target);
                }
            }
            check_invisible = false;
        }
        Ok(())
    }

    /// Where point at PT goes to leave text that a `display` property replaces:
    /// to the end that it moves towards. `None` if it is not inside such text.
    fn apfp_out_of_display(
        &mut self,
        pt: i64,
        last_pt: i64,
        (begv, zv): (i64, i64),
        replaces: impl Fn(Value) -> bool,
    ) -> Result<Option<i64>, Flow> {
        let display_sym = Value::symbol(neovm_value::intern::WellKnown::Display);
        let (value, overlay) = self.apfp_char_property_and_overlay(pt, display_sym)?;
        if !replaces(value) {
            return Ok(None);
        }
        let (beg, end) = if overlay.is_nil() {
            // Each edge is checked before the scan goes on, so that no scan
            // starts at the edge of a run and jumps over its neighbour.
            let same = |other: Value| neovm_value::value::eq_value(&other, &value);
            let (mut beg, mut end) = (pt, pt);
            while end < zv && same(self.apfp_char_property(end, display_sym)?) {
                end = self.apfp_next_change(end, display_sym, zv)?;
            }
            while beg > begv && same(self.apfp_char_property(beg - 1, display_sym)?) {
                beg = self.apfp_prev_change(beg, display_sym, begv)?;
            }
            (beg, end)
        } else {
            let Some(range) = self.edit.buffers.current_buffer().and_then(|buffer| {
                let position = |byte| {
                    buffer
                        .emacs_byte_pos_to_lisp_char_pos(byte)
                        .as_i64()
                        .clamp(begv, zv)
                };
                Some((
                    position(buffer.overlays().overlay_start_emacs_byte_pos(overlay)?),
                    position(buffer.overlays().overlay_end_emacs_byte_pos(overlay)?),
                ))
            }) else {
                return Ok(None);
            };
            range
        };
        let empty_string = value
            .as_lisp_string()
            .is_some_and(|text| text.as_bytes().is_empty());
        if beg == pt && !empty_string {
            return Ok(None);
        }
        Ok(Some(if pt >= last_pt {
            end
        } else if empty_string {
            (beg - 1).max(begv)
        } else {
            beg
        }))
    }

    #[doc(hidden)]
    pub fn note_interactive_minibuffer_read(&mut self) {
        *self.interactive_minibuffer_read_count =
            self.interactive_minibuffer_read_count.saturating_add(1);
    }

    /// Remember selected-window point and synchronize its buffer/runtime state.
    /// With no selected frame, leave the caller's current buffer unchanged.
    pub(crate) fn sync_current_buffer_to_selected_window(&mut self) {
        let Some(frame_id) = self.frames.selected_frame().map(|frame| frame.id) else {
            return;
        };
        let mut buffers = neovm_edit::buffer::BufferManagerMut::new(&mut self.edit.buffers);
        super::display_query_hooks::remember_selected_window_point(
            &mut self.frames,
            &mut buffers,
            frame_id,
        );
        let selected = self
            .frames
            .get(frame_id)
            .and_then(|frame| frame.find_window(frame.selected_window))
            .and_then(|window| match window {
                super::data::window_state::Window::Leaf {
                    buffer_id, point, ..
                } => Some((*buffer_id, *point)),
                super::data::window_state::Window::Internal { .. } => None,
            });
        if let Some((buffer_id, point)) = selected {
            // GNU `command_loop_1` only realigns `current_buffer` with
            // `selected_window` via `set_buffer_internal`; it does not call
            // `record_buffer`.
            let _ = self.select_current_buffer(buffer_id, super::BufferRecording::Unrecorded);
            if let Some(buffer) = self.edit.buffers.get(buffer_id) {
                let byte_pos = buffer.lisp_pos_to_emacs_byte_pos(point);
                let _ = self
                    .edit
                    .buffers
                    .goto_buffer_emacs_byte_pos(buffer_id, byte_pos);
            }
        }
        let _ = self.sync_current_buffer_runtime_state();
    }
}
