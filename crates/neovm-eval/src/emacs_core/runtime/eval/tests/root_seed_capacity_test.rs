use super::*;

#[test]
fn context_collection_keeps_no_copy_of_the_symbol_roots() {
    let mut ctx = Context::new(crate::test_utils::unit_runtime());
    let symbol_roots = {
        let mut roots = Vec::new();
        ctx.obarray.trace_roots(&mut roots);
        roots.len()
    };
    assert!(symbol_roots > 0);
    let mut visited = 0;
    ctx.obarray.trace_roots_with(&mut |_| visited += 1);
    assert_eq!(visited, symbol_roots);

    ctx.gc_collect_exact();
    // SAFETY: this isolated Context has one stopped owner, with no Lisp
    // activation or concurrent marker while the scratch loan is inspected.
    let mut loan = unsafe { ctx.tagged_heap.root_seed_scratch() };
    let roots = loan.roots();
    assert!(
        roots.is_empty(),
        "collection must return no unrooted Values"
    );
    assert!(roots.capacity() < symbol_roots);
}
