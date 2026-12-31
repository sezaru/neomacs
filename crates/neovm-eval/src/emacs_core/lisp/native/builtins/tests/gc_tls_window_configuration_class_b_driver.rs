use super::*;

pub(crate) fn run_gc_tls_ownership_window_snapshot_reset_discards_a_dropped_heap_fixture(
    make_context: fn() -> crate::emacs_core::eval::Context,
) {
    {
        let mut first = make_context();
        first.eval_str("(current-window-configuration)").unwrap();
        assert!(WINDOW_CONFIGURATION_SNAPSHOTS.with(|slot| !slot.borrow().is_empty()));
    }
    let mut next = make_context();
    assert!(WINDOW_CONFIGURATION_SNAPSHOTS.with(|slot| slot.borrow().is_empty()));
    next.gc_collect_exact();
}

pub(crate) fn run_window_snapshots_go_with_their_configurations_fixture(
    make_context: fn() -> crate::emacs_core::eval::Context,
) {
    let mut ctx = make_context();
    ctx.eval_str(
        "(progn (setq kept (current-window-configuration))
                (let ((i 0))
                  (while (< i 3000)
                    (current-window-configuration)
                    (setq i (1+ i)))))",
    )
    .unwrap();
    ctx.gc_collect_exact();
    ctx.eval_str("(current-window-configuration)").unwrap();
    WINDOW_CONFIGURATION_SNAPSHOTS.with(|slot| {
        let mut registry = slot.borrow_mut();
        registry.prune();
        assert!((1..=2).contains(&registry.snapshots.len()));
    });
    assert!(
        ctx.eval_str("(set-window-configuration kept)")
            .unwrap()
            .is_truthy()
    );
}
