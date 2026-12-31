//! One root-enumeration definition for serial policy and stopped keeper scans.
use super::*;

/// Serial termination can omit barrier-covered cells; a parallel stop cannot.
pub(super) enum SymbolRootSet {
    /// Serial STW / start seed: unconditional permanent symbol cells plus BLV
    /// and forwarder pools. Collectable uninterned cells are armed separately
    /// as ephemerons so unreachable self-referencing gensyms are reclaimed.
    Complete,
    /// Parallel stopped keeper census: all present cells (including
    /// collectable cells) plus BLV and forwarder pools.
    CompleteIncludeCollectable,
    Pools,
}

impl Obarray {
    #[inline(always)]
    pub(super) fn append_symbol_roots(&self, selection: SymbolRootSet, roots: &mut Vec<Value>) {
        self.visit_symbol_roots(selection, &mut |root| roots.push(root));
    }

    #[inline(always)]
    pub(super) fn visit_symbol_roots(
        &self,
        selection: SymbolRootSet,
        visit: &mut (impl FnMut(Value) + ?Sized),
    ) {
        if !matches!(selection, SymbolRootSet::Pools) {
            let include_collectable =
                matches!(selection, SymbolRootSet::CompleteIncludeCollectable);
            for sym in self.symbols.iter().filter(|s| {
                if include_collectable {
                    s.is_present()
                } else {
                    s.is_unconditional_root()
                }
            }) {
                // Acquire loads: a concurrent mutator may publish into the
                // same word (`CellWrite`).
                match sym.value_cell_acquire() {
                    ValueCell::Plain(v) => {
                        if v != Value::UNBOUND {
                            visit(v);
                        }
                    }
                    // Alias: GNU `mark_object` marks the target symbol
                    // (alloc.c, SYMBOL_VARALIAS), which keeps an uninterned
                    // target from being reclaimed under its alias.
                    ValueCell::Alias(target) => visit(Value::from_sym_id(target)),
                    // Forwarded: 'static forwarder metadata (owned values are
                    //            traced from `value_fwds` below).
                    // Localized: BLV contents traced via self.blvs below.
                    ValueCell::Forwarded(_) | ValueCell::Localized(_) => {}
                }
                visit(sym.function.load_atomic());
                visit(sym.plist.load_atomic());
            }
        }
        // BLV contents for LOCALIZED symbols. Unchanged.
        for &blv_ptr in &self.blvs {
            // SAFETY: the pool's records live as long as `self`.
            let blv = unsafe { &*blv_ptr.as_ptr() };
            visit(blv.defcell.load_atomic());
            visit(blv.valcell.load_atomic());
            visit(blv.where_buf.load_atomic());
        }
        // Value-owning forwarder slots. GNU's `DEFVAR_INT` slot is an
        // `intmax_t` and needs no marking, but Neomacs stores the Lisp integer
        // (a heap object once it leaves fixnum range); GNU's `DEFVAR_LISP` and
        // `DEFVAR_KBOARD` slots live in `struct emacs_globals` / `struct
        // KBOARD`, which `staticpro` and `mark_kboards` root, and here they
        // live in the descriptor -- so in all three cases the descriptor is
        // the root. Traced from this list rather than from the symbol walk
        // because a symbol that was later localized no longer points at its
        // descriptor while the BLV still forwards through it. Like the BLV
        // pool, this loop always runs -- the SATB barrier in each `set`
        // covers the mark window, and the start seed / STW collection need
        // the full list.
        for fwd in &self.value_fwds {
            if let Some(value) = fwd.owned_value() {
                visit(value);
            }
            if let Some(keyboard) = fwd.as_kboard_obj_fwd() {
                keyboard.trace_parked_roots(visit);
            }
        }
    }
}
