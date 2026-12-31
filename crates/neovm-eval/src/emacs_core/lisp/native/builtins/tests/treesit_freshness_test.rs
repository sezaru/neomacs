use super::*;

pub(super) fn eval_with_json_parser(text: &str) -> (super::super::eval::Context, Value) {
    let mut eval = super::super::eval::Context::new(crate::test_utils::unit_runtime());
    eval.edit
        .buffers
        .current_buffer_mut()
        .expect("current buffer")
        .insert(text);
    let language_sym = Value::symbol("json")
        .as_bare_symbol_id()
        .expect("json symbol");
    eval.treesit.cache_loaded_language(
        language_sym,
        runtime::LoadedLanguage::from_loaded_parts(
            Language::new(tree_sitter_json::LANGUAGE),
            None,
            None,
        ),
    );
    let parser = builtin_treesit_parser_create(
        &mut eval,
        &[Value::symbol("json"), Value::NIL, Value::T, Value::NIL],
    )
    .expect("json parser");
    (eval, parser)
}

#[test]
fn unchanged_root_lookups_do_not_reextract_buffer_source() {
    crate::test_utils::init_test_tracing();
    let (mut eval, parser) = eval_with_json_parser(r##"{"key": 1}"##);
    reset_treesit_reparse_count();

    builtin_treesit_parser_root_node(&mut eval, &[parser]).expect("initial parse");
    assert_eq!(treesit_reparse_count(), 1);

    for _ in 0..16 {
        builtin_treesit_parser_root_node(&mut eval, &[parser]).expect("cached root");
    }
    assert_eq!(
        treesit_reparse_count(),
        1,
        "a clean parser should take GNU's O(1) fast path"
    );

    neovm_edit::emacs_core::textprop::builtin_put_text_property_5(
        &mut eval,
        Value::fixnum(1),
        Value::fixnum(2),
        Value::symbol("face"),
        Value::symbol("bold"),
        Value::NIL,
    )
    .expect("add a text property");
    builtin_treesit_parser_root_node(&mut eval, &[parser])
        .expect("root after a property-only change");
    assert_eq!(
        treesit_reparse_count(),
        1,
        "text properties are not parser input"
    );
    let parser_id = runtime::parser_id(parser).expect("parser id");
    assert_eq!(
        parser_input_for_test(&eval, parser_id)
            .expect("parsed input")
            .as_bytes(),
        br##"{"key": 1}"##,
        "the parser input is the buffer text, never its properties"
    );
}

#[test]
fn tracked_character_edit_reparses_once_and_updates_source() {
    crate::test_utils::init_test_tracing();
    let (mut eval, parser) = eval_with_json_parser(r##"{"key": 1}"##);
    reset_treesit_reparse_count();
    builtin_treesit_parser_root_node(&mut eval, &[parser]).expect("initial parse");

    neovm_edit::emacs_core::buffer::builtin_goto_char_1(&mut eval, Value::fixnum(10))
        .expect("move before the closing brace");
    neovm_edit::emacs_core::buffer::builtin_insert(&mut eval, &[Value::string("0")])
        .expect("insert one digit");

    let parser_id = runtime::parser_id(parser).expect("parser id");
    assert!(matches!(
        eval.treesit
            .parser(parser_id)
            .expect("parser entry")
            .freshness(),
        ParserFreshness::ReparsePending(_)
    ));

    builtin_treesit_parser_root_node(&mut eval, &[parser]).expect("incremental reparse");
    let entry = eval.treesit.parser(parser_id).expect("parser entry");
    assert_eq!(
        parser_input_for_test(&eval, parser_id)
            .expect("parsed input")
            .as_bytes(),
        br##"{"key": 10}"##
    );
    assert!(matches!(entry.freshness(), ParserFreshness::Clean(_)));
    assert_eq!(
        treesit_reparse_count(),
        2,
        "one character edit should materialize one new parser input"
    );
}

#[test]
fn inhibited_modification_hooks_do_not_hide_character_edits_from_parser() {
    crate::test_utils::init_test_tracing();
    let (mut eval, parser) = eval_with_json_parser(r##"{"key": 1}"##);
    builtin_treesit_parser_root_node(&mut eval, &[parser]).expect("initial parse");
    eval.obarray
        .set_symbol_value("inhibit-modification-hooks", Value::T);

    neovm_edit::emacs_core::buffer::builtin_goto_char_1(&mut eval, Value::fixnum(10))
        .expect("move before the closing brace");
    neovm_edit::emacs_core::buffer::builtin_insert(&mut eval, &[Value::string("0")])
        .expect("insert with Lisp modification hooks inhibited");

    let parser_id = runtime::parser_id(parser).expect("parser id");
    assert!(matches!(
        eval.treesit
            .parser(parser_id)
            .expect("parser entry")
            .freshness(),
        ParserFreshness::ReparsePending(_)
    ));
    builtin_treesit_parser_root_node(&mut eval, &[parser]).expect("incremental reparse");
    assert_eq!(
        parser_input_for_test(&eval, parser_id)
            .expect("parsed input")
            .as_bytes(),
        br##"{"key": 10}"##
    );
}

#[test]
fn untracked_character_edit_forces_safe_full_reparse() {
    crate::test_utils::init_test_tracing();
    let (mut eval, parser) = eval_with_json_parser(r##"{"key": 1}"##);
    reset_treesit_reparse_count();
    builtin_treesit_parser_root_node(&mut eval, &[parser]).expect("initial parse");

    // Direct Buffer mutation deliberately bypasses the semantic edit pipeline.
    // The O(1) revision comparison must detect it without trusting a stale tree.
    eval.edit
        .buffers
        .current_buffer_mut()
        .expect("current buffer")
        .insert("0");

    let ranges = builtin_treesit_parser_changed_regions(&mut eval, &[parser])
        .expect("changed regions after an untracked edit");
    let ranges = neovm_value::value::list_to_vec(&ranges).expect("changed range list");
    assert_eq!(ranges.len(), 1);
    assert_eq!(ranges[0].cons_car(), Value::fixnum(1));
    assert_eq!(ranges[0].cons_cdr(), Value::fixnum(12));

    let parser_id = runtime::parser_id(parser).expect("parser id");
    let entry = eval.treesit.parser(parser_id).expect("parser entry");
    assert_eq!(
        parser_input_for_test(&eval, parser_id)
            .expect("parsed input")
            .as_bytes(),
        br##"{"key": 1}0"##
    );
    assert!(matches!(entry.freshness(), ParserFreshness::Clean(_)));
    assert_eq!(treesit_reparse_count(), 2);
}

/// A new restriction is a reason to reparse and to move the tree's window
/// (`treesit_sync_visible_region`, `src/treesit.c:1626-1740`), never a reason
/// to throw the tree away.
#[test]
fn a_new_restriction_moves_the_parser_window_and_forces_a_reparse() {
    crate::test_utils::init_test_tracing();
    let (mut eval, parser) = eval_with_json_parser(r##"x{"key": 1}y"##);
    builtin_treesit_parser_root_node(&mut eval, &[parser]).expect("initial parse");
    let parser_id = runtime::parser_id(parser).expect("parser id");
    assert_eq!(
        eval.treesit
            .parser(parser_id)
            .expect("parser entry")
            .tree()
            .expect("a parsed tree")
            .visible(),
        EmacsByteRange::from_usize(0, 12)
    );

    let buffer_id = eval
        .edit
        .buffers
        .current_buffer_id()
        .expect("current buffer");
    eval.edit
        .buffers
        .narrow_buffer_to_emacs_byte_range(buffer_id, EmacsByteRange::from_usize(1, 11))
        .expect("narrow to the JSON object");

    builtin_treesit_parser_root_node(&mut eval, &[parser]).expect("reparse of the narrowed input");
    let entry = eval.treesit.parser(parser_id).expect("parser entry");
    assert_eq!(
        parser_input_for_test(&eval, parser_id)
            .expect("parsed input")
            .as_bytes(),
        br##"{"key": 1}"##
    );
    assert_eq!(
        entry.tree().expect("a parsed tree").visible(),
        EmacsByteRange::from_usize(1, 11),
        "the tree's window follows the buffer restriction"
    );
}

#[test]
fn character_edit_in_narrowed_buffer_uses_visible_relative_coordinates() {
    crate::test_utils::init_test_tracing();
    let (mut eval, parser) = eval_with_json_parser(
        r##"hidden
x{"key": 1}y
hidden"##,
    );
    let buffer_id = eval
        .edit
        .buffers
        .current_buffer_id()
        .expect("current buffer");
    // Restrict parser input to the JSON object, whose first byte is not the
    // first byte of the backing buffer.
    eval.edit
        .buffers
        .narrow_buffer_to_emacs_byte_range(buffer_id, EmacsByteRange::from_usize(8, 18))
        .expect("narrow to the JSON object");
    builtin_treesit_parser_root_node(&mut eval, &[parser]).expect("initial narrowed parse");

    neovm_edit::emacs_core::buffer::builtin_goto_char_1(&mut eval, Value::fixnum(18))
        .expect("move before the closing brace");
    neovm_edit::emacs_core::buffer::builtin_insert(&mut eval, &[Value::string("0")])
        .expect("insert into narrowed parser input");

    let parser_id = runtime::parser_id(parser).expect("parser id");
    assert!(matches!(
        eval.treesit
            .parser(parser_id)
            .expect("parser entry")
            .freshness(),
        ParserFreshness::ReparsePending(_)
    ));
    let root = builtin_treesit_parser_root_node(&mut eval, &[parser])
        .expect("incrementally reparsed root");
    assert_eq!(
        builtin_treesit_node_string(&mut eval, &[root]).expect("root s-expression"),
        Value::string("(document (object (pair key: (string (string_content)) value: (number))))")
    );
    assert_eq!(
        parser_input_for_test(&eval, parser_id)
            .expect("parsed input")
            .as_bytes(),
        br##"{"key": 10}"##
    );
}

/// GNU never throws a parse tree away because the buffer was narrowed.
///
/// `comment-region-internal` wraps its edits in `comment-with-narrowing`
/// (`lisp/newcomment.el:1094-1112`, used at `:1169`), so every commenting
/// command edits a buffer narrowed to the commented region and then widens
/// again.  GNU records that edit against the parser's own
/// `visible_beg`/`visible_end` window (`src/treesit.c:1503-1560`) and
/// reconciles that window with the buffer's restriction by editing the tree
/// (`treesit_sync_visible_region`, `src/treesit.c:1626-1740`).  The tree
/// survives, so `treesit_get_affected_ranges` (`src/treesit.c:1857-1880`)
/// takes its whole-buffer branch only for a parser that has never parsed.
#[test]
fn an_edit_inside_a_temporary_narrowing_keeps_the_tree_and_its_changed_region_small() {
    crate::test_utils::init_test_tracing();
    let (mut eval, parser) = eval_with_json_parser(r##"{"a": 1, "b": 2, "c": 3}"##);
    builtin_treesit_parser_root_node(&mut eval, &[parser]).expect("initial whole-buffer parse");

    let buffer_id = eval
        .edit
        .buffers
        .current_buffer_id()
        .expect("current buffer");
    // Bytes 9..15 are `"b": 2`, the way `comment-with-narrowing` restricts the
    // buffer to exactly the region a commenting command is about to edit.
    eval.edit
        .buffers
        .narrow_buffer_to_emacs_byte_range(buffer_id, EmacsByteRange::from_usize(9, 15))
        .expect("narrow to the middle pair");
    neovm_edit::emacs_core::buffer::builtin_goto_char_1(&mut eval, Value::fixnum(16))
        .expect("move to the end of the narrowed region");
    neovm_edit::emacs_core::buffer::builtin_insert(&mut eval, &[Value::string("0")])
        .expect("insert inside the narrowing");
    eval.edit
        .buffers
        .current_buffer_mut()
        .expect("current buffer")
        .widen();

    let parser_id = runtime::parser_id(parser).expect("parser id");
    let ranges = builtin_treesit_parser_changed_regions(&mut eval, &[parser])
        .expect("changed regions after a narrowed edit");
    let ranges = neovm_value::value::list_to_vec(&ranges).expect("changed range list");

    let entry = eval.treesit.parser(parser_id).expect("parser entry");
    assert_eq!(
        parser_input_for_test(&eval, parser_id)
            .expect("parsed input")
            .as_bytes(),
        br##"{"a": 1, "b": 20, "c": 3}"##
    );
    assert_eq!(
        entry.tree().expect("a surviving tree").visible(),
        EmacsByteRange::from_usize(0, 25),
        "the tree survived the narrowing and its window followed the widening"
    );
    assert!(
        !ranges
            .iter()
            .any(|range| range.cons_car() == Value::fixnum(1)
                && range.cons_cdr() == Value::fixnum(26)),
        "the whole buffer is GNU's affected range only for a parser that never \
         parsed (src/treesit.c:1861-1878), but a narrowed edit reported it"
    );
}

/// A reparse starts from the previous tree and the edits made since, and must
/// arrive at the tree the text alone gives.
#[test]
fn a_reparse_after_edits_is_what_a_fresh_parse_gives() {
    crate::test_utils::init_test_tracing();
    let text = (0..60).fold(String::from("["), |text, i| {
        format!("{text}{{\"key {i}\": [{i}, 1, null], \"b\": {{}}}},\n")
    }) + "0]";
    let (mut eval, parser) = eval_with_json_parser(&text);
    let shape = |eval: &mut crate::emacs_core::eval::Context, parser: Value| {
        let root = builtin_treesit_parser_root_node(eval, &[parser]).expect("root");
        let string = builtin_treesit_node_string(eval, &[root]).expect("s-expression");
        string.as_runtime_string_owned().expect("string")
    };
    shape(&mut eval, parser);

    let mut state = 11u64;
    let mut next = |bound: usize| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as usize % bound
    };
    for round in 0..300 {
        let len = eval
            .edit
            .buffers
            .current_buffer()
            .expect("buffer")
            .total_emacs_byte_len()
            .get();
        let from = next(len - 8) as i64 + 1;
        neovm_edit::emacs_core::buffer::builtin_goto_char_1(&mut eval, Value::fixnum(from))
            .expect("goto");
        let kind = next(4);
        if kind == 0 {
            // The end of the region is usually left as it is.
            let args = [
                Value::fixnum(from),
                Value::fixnum((from + 40).min(len as i64 + 1)),
                Value::fixnum(i64::from(b",:\"[{"[next(5)])),
                Value::fixnum(i64::from(b' ')),
            ];
            neovm_edit::emacs_core::buffer::builtin_subst_char_in_region(&mut eval, &args)
                .expect("subst");
        } else if kind == 1 {
            let end = Value::fixnum(from + 1 + next(6) as i64);
            neovm_edit::emacs_core::editfns::builtin_delete_region_2(
                &mut eval,
                Value::fixnum(from),
                end,
            )
            .expect("delete");
        } else {
            let piece = ["7", "\n", ", 3", "]", "{", "\"", "END", "}", "["][next(9)];
            neovm_edit::emacs_core::buffer::builtin_insert(&mut eval, &[Value::string(piece)])
                .expect("insert");
        }
        let shown = shape(&mut eval, parser);
        let fresh = builtin_treesit_parser_create(
            &mut eval,
            &[Value::symbol("json"), Value::NIL, Value::T, Value::NIL],
        )
        .expect("fresh parser");
        assert_eq!(shown, shape(&mut eval, fresh), "round {round}");
        builtin_treesit_parser_delete(&mut eval, &[fresh]).expect("delete");
    }
}

/// A tree set aside by a narrowing follows the edits made meanwhile, inside
/// and outside of the window, and is what the parser goes back to.
#[test]
fn trees_survive_narrowings_through_edits() {
    crate::test_utils::init_test_tracing();
    let text = (0..60).fold(String::from("["), |text, i| {
        format!("{text}{{\"key {i}\": [{i}, 1, null]}},\n")
    }) + "0]";
    let (mut eval, parser) = eval_with_json_parser(&text);
    let buffer_id = eval.edit.buffers.current_buffer_id().expect("buffer");
    let parser_id = runtime::parser_id(parser).expect("parser id");
    let shape = |eval: &mut crate::emacs_core::eval::Context, parser: Value| {
        let root = builtin_treesit_parser_root_node(eval, &[parser]).expect("root");
        let string = builtin_treesit_node_string(eval, &[root]).expect("s-expression");
        string.as_runtime_string_owned().expect("string")
    };
    shape(&mut eval, parser);

    let mut state = 7u64;
    let mut next = |bound: usize| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as usize % bound
    };
    let mut taken_back = 0;
    for round in 0..60 {
        let len = eval
            .edit
            .buffers
            .current_buffer()
            .expect("buffer")
            .total_emacs_byte_len()
            .get();
        let start = next(len - 40);
        let window = EmacsByteRange::from_usize(
            start,
            start + 1 + next(if round % 2 == 0 { 30 } else { len - start - 1 }),
        );
        eval.edit
            .buffers
            .narrow_buffer_to_emacs_byte_range(buffer_id, window)
            .expect("narrow");
        if round % 5 != 0 {
            shape(&mut eval, parser);
        }
        if round % 3 != 0 {
            let at = window.start().get() + next(window.len().get());
            neovm_edit::emacs_core::buffer::builtin_goto_char_1(
                &mut eval,
                Value::fixnum(at as i64 + 1),
            )
            .expect("goto");
            neovm_edit::emacs_core::buffer::builtin_insert(
                &mut eval,
                &[Value::string(["7", " ", "\n", ", 3"][next(4)])],
            )
            .expect("insert");
            if round % 4 == 1 {
                shape(&mut eval, parser);
            }
        }
        eval.edit
            .buffers
            .current_buffer_mut()
            .expect("buffer")
            .widen();
        let kept = eval
            .treesit
            .parser(parser_id)
            .expect("parser")
            .has_widened_tree_for_test();
        let shown = shape(&mut eval, parser);
        taken_back += usize::from(kept);
        let fresh = builtin_treesit_parser_create(
            &mut eval,
            &[Value::symbol("json"), Value::NIL, Value::T, Value::NIL],
        )
        .expect("fresh parser");
        assert_eq!(shown, shape(&mut eval, fresh), "round {round}");
        builtin_treesit_parser_delete(&mut eval, &[fresh]).expect("delete");
        assert!(
            !eval
                .treesit
                .parser(parser_id)
                .expect("parser")
                .has_widened_tree_for_test()
        );
    }
    assert!(taken_back > 40, "{taken_back}");
}

#[test]
fn treesit_resolve_language_symbol_roots_heap_language_across_maybe_quit_gc() {
    use crate::emacs_core::eval::Context;
    use neovm_value::quit::{ASYNC_ATTENTION, AsyncSource, LeafOsSignalContext, LeafOsSignalPoll};

    fn poll_continue(_ctx: LeafOsSignalContext<'_>) -> LeafOsSignalPoll {
        LeafOsSignalPoll::Continue
    }
    fn drain_collect_gc(ctx: &mut Context) -> Result<(), Flow> {
        ASYNC_ATTENTION.take(AsyncSource::OsSignal);
        ctx.gc_collect_exact();
        for i in 0..128 {
            let _ = Value::string(format!("treesit-maybe-quit-churn-{i:04}"));
        }
        ctx.gc_collect_exact();
        Ok(())
    }

    crate::test_utils::init_test_tracing();
    let mut ctx = Context::new(crate::test_utils::unit_runtime());
    ctx.setup_thread_locals();

    crate::test_utils::with_unit_os_signal_hooks(poll_continue, drain_collect_gc, || {
        ASYNC_ATTENTION.raise(AsyncSource::OsSignal);
        let heap_lang = Value::string("fresh-bad-language");
        let resolved = resolve_language_symbol(&mut ctx, heap_lang).unwrap();
        assert_eq!(
            resolved.as_lisp_string().unwrap().as_bytes(),
            b"fresh-bad-language"
        );
    });
}

fn native_counts(eval: &super::super::eval::Context) -> (usize, usize) {
    eval.treesit.native_record_counts_for_test()
}

fn json_parser_in(eval: &mut super::super::eval::Context, name: &str) -> Value {
    eval.eval_str(&format!(
        "(progn (set-buffer (get-buffer-create {name:?})) (insert \"[1, 2]\"))"
    ))
    .expect("fill the buffer");
    let parser = builtin_treesit_parser_create(eval, &[Value::symbol("json")]).expect("parser");
    builtin_treesit_parser_root_node(eval, &[parser]).expect("parse");
    parser
}

/// Go home and kill the buffer NAME.
fn kill_named(eval: &mut super::super::eval::Context, name: &str) {
    let id = eval
        .eval_str(&format!(
            "(progn (set-buffer treesit-test-home) (get-buffer {name:?}))"
        ))
        .expect("find the buffer")
        .as_buffer_id()
        .expect("a buffer");
    assert!(eval.edit.buffers.kill_buffer(id));
    eval.forget_buffer_redisplay_revisions(&[id]);
    eval.drop_syntax_trees_of_buffers(&[id]);
}

#[test]
fn a_collection_drops_the_parsers_and_queries_lisp_no_longer_holds() {
    crate::test_utils::init_test_tracing();
    let (mut eval, _) = eval_with_json_parser("[]");
    let home = eval.eval_str("(buffer-name)").expect("name");
    eval.set_variable("treesit-test-home", home);
    let held = json_parser_in(&mut eval, "held");
    eval.set_variable("treesit-test-held", held);
    let node = builtin_treesit_parser_root_node(&mut eval, &[held]).expect("node");
    eval.set_variable("treesit-test-node", node);
    json_parser_in(&mut eval, "lost");
    let deleted = json_parser_in(&mut eval, "deleted");
    builtin_treesit_parser_delete(&mut eval, &[deleted]).expect("delete");
    json_parser_in(&mut eval, "live");
    let query = [Value::symbol("json"), Value::string("(array) @a"), Value::T];
    builtin_treesit_query_compile(&mut eval, &query).expect("query");
    let kept_query = builtin_treesit_query_compile(&mut eval, &query).expect("query");
    eval.set_variable("treesit-test-query", kept_query);
    kill_named(&mut eval, "lost");
    assert_eq!(native_counts(&eval), (5, 2));

    eval.gc_collect_exact();
    assert_eq!(
        native_counts(&eval),
        (3, 1),
        "the first buffer's, the held one and the live buffer's stay"
    );
    let held_id = runtime::parser_id(held).expect("parser id");
    assert!(eval.treesit.parser(held_id).is_some());
    assert!(
        !builtin_treesit_node_type(&mut eval, &[node])
            .expect("type")
            .is_nil()
    );

    kill_named(&mut eval, "held");
    let parser = eval.treesit.parser(held_id).expect("still registered");
    assert!(parser.tree().is_none(), "the tree goes with the buffer");
    {
        // The signal holds the node, so it must not outlive this block.
        let refusal =
            builtin_treesit_node_type(&mut eval, &[node]).expect_err("the buffer is dead");
        let neovm_value::error::FlowKind::Signal(signal) = refusal.into_kind() else {
            panic!("the refusal must be a signal");
        };
        assert_eq!(signal.symbol_name(), "treesit-node-buffer-killed");
    }
    eval.gc_collect_exact();
    assert_eq!(native_counts(&eval).0, 3, "Lisp still holds this parser");
    eval.set_variable("treesit-test-held", Value::NIL);
    eval.set_variable("treesit-test-node", Value::NIL);
    eval.set_variable("treesit-test-query", Value::NIL);
    eval.gc_collect_exact();
    assert_eq!(native_counts(&eval), (2, 0));
    let live = eval
        .eval_str("(progn (set-buffer \"live\") (treesit-parser-list))")
        .expect("list");
    assert!(runtime::is_parser(live.cons_car()));
}

#[test]
fn automatic_collections_drop_lost_parsers_and_keep_the_held_ones() {
    crate::test_utils::init_test_tracing();
    let (mut eval, _) = eval_with_json_parser("[]");
    eval.eval_str("(setq treesit-test-home (buffer-name))")
        .expect("name");
    // SAFETY: this test owns the Context on its own thread.
    unsafe { eval.tagged_heap_mut() }.set_gc_threshold(64);
    let held = json_parser_in(&mut eval, "held");
    eval.set_variable("treesit-test-held", held);
    kill_named(&mut eval, "held");
    for round in 0..40 {
        json_parser_in(&mut eval, "lost");
        kill_named(&mut eval, "lost");
        for _ in 0..8 {
            eval.eval_str("(make-list 64 0)").expect("alloc");
            eval.gc_safe_point();
        }
        let language = eval
            .eval_str("(treesit-parser-language treesit-test-held)")
            .expect("the held parser answers");
        assert_eq!(language, Value::symbol("json"), "round {round}");
    }
    assert!(
        native_counts(&eval).0 < 30,
        "{} of 42 parsers left",
        native_counts(&eval).0
    );
}

/// Evaluates FORMS one after the other with the parser in `ts-p`, and returns
/// how each value prints. `ts-seen` collects what the notifier `ts-note` got.
fn printed_values(text: &str, forms: &[&str]) -> Vec<String> {
    crate::test_utils::init_test_tracing();
    let (mut eval, parser) = eval_with_json_parser(text);
    eval.set_variable("ts-p", parser);
    eval.set_variable("ts-seen", Value::NIL);
    eval.eval_str(
        "(progn
           (fset 'ts-note '(lambda (ranges parser)
              (setq ts-seen (cons (cons ranges (treesit-node-p (treesit-parser-root-node parser))) ts-seen))))
           (fset 'ts-bad '(lambda (ranges parser) (car 1)))
           (fset 'ts-numbers '(lambda ()
              (let ((r nil))
                (treesit-search-subtree (treesit-parser-root-node ts-p)
                  '(lambda (n) (if (equal (treesit-node-type n) \"number\")
                                  (setq r (cons (cons (treesit-node-start n) (treesit-node-end n)) r)))
                              nil))
                (nreverse r)))))",
    )
    .expect("helpers");
    forms
        .iter()
        .map(|form| {
            let value = eval
                .eval_str(&format!("(format \"%S\" {form})"))
                .unwrap_or_else(|error| panic!("{form}: {error:?}"));
            value.as_utf8_str().expect("string").to_owned()
        })
        .collect()
}

#[test]
fn every_parse_tells_the_notifiers_what_changed() {
    let seen = "(prog1 ts-seen (setq ts-seen nil))";
    let printed = printed_values(
        "{\"key\": 1}",
        &[
            "(progn (treesit-parser-add-notifier ts-p 'ts-note)
                    (treesit-parser-add-notifier ts-p 'ts-bad)
                    (treesit-parser-notifiers ts-p))",
            "(progn (treesit-parser-root-node ts-p) (treesit-parser-root-node ts-p) nil)",
            seen,
            "(progn (goto-char 9) (insert \"[2, \") (goto-char 14) (insert \"]\")
                    (treesit-node-type (treesit-parser-root-node ts-p)))",
            seen,
            "(progn (goto-char 9) (insert \"[\") (treesit-parser-changed-regions ts-p))",
            seen,
            "(treesit-parser-changed-regions ts-p)",
            seen,
            "(progn (treesit-parser-remove-notifier ts-p 'ts-note) (goto-char 10) (insert \"2\")
                    (consp (treesit-parser-changed-regions ts-p)))",
            seen,
        ],
    );
    assert_eq!(
        printed,
        [
            "(ts-note ts-bad)",
            "nil",
            "((((1 . 11)) . t))",
            "\"document\"",
            "((((9 . 15)) . t))",
            "((9 . 16))",
            "((((9 . 16)) . t))",
            "nil",
            "nil",
            "t",
            "nil",
        ]
    );
}

#[test]
fn the_first_parse_of_an_empty_buffer_changed_all_of_it() {
    assert_eq!(
        printed_values("", &["(treesit-parser-changed-regions ts-p)"]),
        ["((1 . 1))"]
    );
}

#[test]
fn included_ranges_follow_edits_and_the_restriction() {
    let set =
        "(treesit-parser-set-included-ranges ts-p (list (cons 3 6) (cons 7 10) (cons 11 14)))";
    let ranges = "(treesit-parser-included-ranges ts-p)";
    let printed = printed_values(
        "\u{e9}[1] [2] [3] \u{e9} [4]",
        &[
            "(treesit-parser-set-included-ranges ts-p (list (cons 2 5) (cons 6 9) (cons 16 19)))",
            "(ts-numbers)",
            "(progn (goto-char 1) (insert \"\u{e9}\") (ts-numbers))",
            ranges,
            set,
            "(ts-numbers)",
            "(progn (narrow-to-region 4 9) nil)",
            ranges,
            "(ts-numbers)",
            "(progn (widen) (ts-numbers))",
            ranges,
            set,
            "(progn (ts-numbers) (narrow-to-region 7 9) (ts-numbers))",
            ranges,
            "(progn (widen) (narrow-to-region 15 17) (ts-numbers))",
            ranges,
            "(progn (widen) (ts-numbers))",
            set,
            "(progn (ts-numbers) (delete-region 8 20) nil)",
            ranges,
            "(ts-numbers)",
        ],
    );
    assert_eq!(
        printed,
        [
            "nil",
            "((3 . 4) (7 . 8) (17 . 18))",
            "((4 . 5) (8 . 9) (18 . 19))",
            "((2 . 5) (6 . 9) (16 . 19))",
            "nil",
            "((4 . 5) (8 . 9) (12 . 13))",
            "nil",
            "((4 . 6) (7 . 9))",
            "((4 . 5) (8 . 9))",
            "((4 . 5) (8 . 9))",
            "((4 . 6) (7 . 9))",
            "nil",
            "((8 . 9))",
            "((7 . 9))",
            "nil",
            "((15 . 15))",
            "nil",
            "nil",
            "nil",
            "((3 . 6) (7 . 8))",
            "((4 . 5))",
        ]
    );
}

#[test]
fn parsers_and_queries_print_like_opaque_objects() {
    assert_eq!(
        printed_values(
            "[]",
            &[
                "(list ts-p)",
                "(treesit-query-compile 'json \"(array) @a\")"
            ]
        ),
        ["(#<treesit-parser for json>)", "#<treesit-compiled-query>"]
    );
}

#[test]
fn killing_the_local_variables_empties_the_parser_list() {
    let count = "(length (treesit-parser-list nil nil t))";
    assert_eq!(
        printed_values(
            "{\"a\": [1, 2]}",
            &[
                "(progn (treesit-parser-create 'json nil t 'tagged)
                        (setq ts-n (treesit-parser-root-node ts-p)) nil)",
                count,
                "(progn (kill-all-local-variables) nil)",
                count,
                "(treesit-node-type ts-n)",
                "(list (treesit-node-check ts-n 'outdated) (treesit-node-check ts-n 'live))",
                "(treesit-node-type (treesit-parser-root-node ts-p))",
                "(eq ts-p (treesit-parser-create 'json))",
                count,
                "(progn (kill-all-local-variables t) nil)",
                count,
            ]
        ),
        [
            "nil",
            "2",
            "nil",
            "0",
            "\"document\"",
            "(nil t)",
            "\"document\"",
            "nil",
            "1",
            "nil",
            "0",
        ]
    );
}

#[test]
fn the_parser_list_of_an_indirect_buffer_belongs_to_its_base() {
    let counts = "(list (length (treesit-parser-list ts-i nil t))
                        (length (treesit-parser-list ts-b nil t)))";
    assert_eq!(
        printed_values(
            "[1]",
            &[
                "(progn (setq ts-b (current-buffer))
                        (setq ts-i (make-indirect-buffer ts-b \"ts-indirect\"))
                        (set-buffer ts-i) (treesit-parser-create 'json) nil)",
                counts,
                "(progn (kill-all-local-variables) nil)",
                counts,
                "(progn (set-buffer ts-b) (kill-all-local-variables) nil)",
                counts,
            ]
        ),
        ["nil", "(1 1)", "nil", "(1 1)", "nil", "(0 0)"]
    );
}

#[test]
fn a_collection_frees_the_parsers_of_the_mode_before() {
    crate::test_utils::init_test_tracing();
    let (mut eval, held) = eval_with_json_parser("[1]");
    eval.set_variable("treesit-test-held", held);
    eval.eval_str(
        "(progn (treesit-parser-create 'json nil t 'lost) (kill-all-local-variables)
                (treesit-parser-create 'json))",
    )
    .expect("parsers");
    assert_eq!(native_counts(&eval).0, 3);
    eval.gc_collect_exact();
    assert_eq!(
        native_counts(&eval).0,
        2,
        "the held one and the one in the list"
    );
    eval.set_variable("treesit-test-held", Value::NIL);
    eval.gc_collect_exact();
    assert_eq!(native_counts(&eval).0, 1);
}

#[test]
fn a_quoted_lambda_is_a_predicate() {
    let find = |predicate: &str| {
        format!(
            "(let ((n (treesit-search-subtree (treesit-parser-root-node ts-p) '{predicate} nil t)))
               (and n (buffer-substring (treesit-node-start n) (treesit-node-end n))))"
        )
    };
    let forms = [
        find("(lambda (n) (equal (treesit-node-type n) \"number\"))"),
        find("(and \"number\" (lambda (n) t))"),
        find("(not (lambda (n) (equal (treesit-node-type n) \"document\")))"),
        find("(\"number\" lambda (n) t)"),
        find("(lambda (n) nil)"),
    ];
    assert_eq!(
        printed_values("[1, 2]", &forms.each_ref().map(String::as_str)),
        ["\"1\"", "\"1\"", "\"[1, 2]\"", "\"1\"", "nil"]
    );
}

#[test]
fn positions_can_be_markers() {
    let printed = printed_values(
        "[1, [2, 3], 4]",
        &[
            "(progn (setq ts-a (treesit-node-child (treesit-parser-root-node ts-p) 0)) nil)",
            "(treesit-node-start (treesit-node-first-child-for-pos ts-a (copy-marker 6)))",
            "(treesit-node-end
               (treesit-node-descendant-for-range ts-a (copy-marker 6) (copy-marker 9)))",
            "(mapcar '(lambda (c) (treesit-node-start (cdr c)))
               (treesit-query-capture ts-a \"(number) @n\" (copy-marker 6) (copy-marker 9)))",
            "(condition-case e (treesit-node-first-child-for-pos ts-a \"x\") (error e))",
            "(condition-case e (treesit-node-first-child-for-pos ts-a (make-marker)) (error e))",
        ],
    );
    assert_eq!(
        printed,
        [
            "nil",
            "5",
            "11",
            "(6)",
            "(wrong-type-argument integer-or-marker-p \"x\")",
            "(error \"Marker does not point anywhere\")",
        ]
    );
}

#[test]
fn positions_are_relative_to_the_part_that_was_parsed() {
    let printed = printed_values(
        "[11, \"\u{e9}\", 33, 44, [55, 66]]",
        &[
            "(progn (fset 'ts-one '(lambda (n)
                      (and n (list (treesit-node-type n) (treesit-node-start n)
                                   (treesit-node-end n)))))
                    (fset 'ts-caps '(lambda (n q &optional beg end)
                      (mapcar '(lambda (c) (treesit-node-start (cdr c)))
                              (treesit-query-capture n q beg end))))
                    (setq ts-a (treesit-node-child (treesit-parser-root-node ts-p) 0)) nil)",
            "(ts-caps ts-a \"(number) @n\" 15 3)",
            "(progn (narrow-to-region 6 18)
                    (list (ts-one (treesit-node-first-child-for-pos ts-a 11))
                          (ts-one (treesit-node-first-child-for-pos ts-a 11 t))
                          (ts-one (treesit-node-descendant-for-range ts-a 11 12))
                          (ts-one (treesit-node-descendant-for-range ts-a 6 9 t))))",
            "(list (ts-caps ts-a \"(number) @n\" 11 13) (ts-caps ts-a \"(number) @n\" 6 9)
                   (ts-caps ts-a \"(_) @n\" 6 6))",
            "(list (ts-caps ts-a '(((number) @n (:match \"3\" @n))))
                   (ts-caps ts-a '(((number) @n (:match \"5\" @n))))
                   (ts-caps ts-a '(((number) @n (:equal @n \"33\"))) 11 13))",
            "(condition-case e (ts-caps ts-a '(((number) @n (:equal @n \"33\"))))
               (error (cons (car e) (nthcdr 2 e))))",
            "(progn (setq ts-r (treesit-parser-root-node ts-p)) (widen)
                    (list (ts-one ts-r)
                          (ts-one (treesit-node-first-child-for-pos ts-r 2))
                          (ts-one (treesit-node-first-child-for-pos ts-r 11))
                          (ts-one (treesit-node-descendant-for-range ts-r 2 3))
                          (ts-one (treesit-node-descendant-for-range ts-r 2 12))
                          (ts-one (treesit-node-descendant-for-range ts-r 11 12))))",
            "(list (ts-caps ts-r \"(number) @n\" 1 3) (ts-caps ts-r \"(number) @n\" 1 12)
                   (ts-caps ts-r \"(number) @n\" 11 12))",
        ],
    );
    assert_eq!(
        printed,
        [
            "nil",
            "(2 11 15 20 24)",
            "((\"number\" 11 13) (\"number\" 11 13) (\"number\" 11 13) (\"string\" 6 9))",
            "((11) nil (1))",
            "((11) (20) (11))",
            "(args-out-of-range 2 4)",
            "((\"document\" 6 18) (\"string\" 6 9) (\"number\" 11 13) (\"document\" 6 18) nil (\"number\" 11 13))",
            "(nil (11 15) (11))",
        ]
    );
}

#[test]
fn a_child_by_position_is_found_beside_an_error() {
    let printed = printed_values(
        ",}x\"",
        &[
            "(progn (setq ts-a (treesit-node-child (treesit-parser-root-node ts-p) 0))
                    (list (treesit-node-type ts-a) (treesit-node-start ts-a)
                          (treesit-node-end ts-a)))",
            "(mapcar '(lambda (args)
                       (setq ts-n (apply 'treesit-node-first-child-for-pos ts-a args))
                       (and ts-n (list (treesit-node-type ts-n) (treesit-node-start ts-n)
                                       (treesit-node-end ts-n))))
                     '((1) (1 t) (2) (2 t) (3) (3 t) (4) (4 t) (5)))",
        ],
    );
    assert_eq!(
        printed,
        [
            "(\"ERROR\" 1 5)",
            "((\",\" 1 2) (\"ERROR\" 3 4) (\"}\" 2 3) (\"ERROR\" 3 4) (\"ERROR\" 3 4) (\"ERROR\" 3 4) (\"\\\"\" 4 5) nil nil)",
        ]
    );
}

#[test]
fn lines_and_columns_are_counted_from_the_cache() {
    let cache = "(treesit--linecol-cache)";
    let printed = printed_values(
        "\u{e9}\nab\n  xyz",
        &[
            cache,
            "(treesit--linecol-cache-set 1 0 1)",
            cache,
            "(mapcar 'treesit--linecol-at '(1 2 3 4 5 6 9 11))",
            "(progn (narrow-to-region 3 9)
                    (mapcar 'treesit--linecol-at (list 3 (copy-marker 5) 9)))",
            "(condition-case e (treesit--linecol-at 1) (error e))",
            "(condition-case e (treesit--linecol-at 3.0) (error e))",
            "(progn (widen) (treesit--linecol-cache-set 3 5 12)
                    (mapcar 'treesit--linecol-at '(11 9 6 2 1)))",
            "(progn (goto-char 1) (insert \"zz\n\") (treesit--linecol-cache))",
            "(treesit-tracking-line-column-p)",
        ],
    );
    assert_eq!(
        printed,
        [
            "(:line 0 :col 0 :bytepos 0)",
            "nil",
            "(:line 1 :col 0 :bytepos 1)",
            "((1 . 0) (1 . 2) (2 . 0) (2 . 1) (2 . 2) (3 . 0) (3 . 3) (3 . 5))",
            "((2 . 0) (2 . 2) (3 . 3))",
            "(args-out-of-range 1)",
            "(wrong-type-argument integer-or-marker-p 3.0)",
            "((3 . 5) (3 . 3) (3 . 0) (1 . 2) (1 . 0))",
            "(:line 3 :col 5 :bytepos 12)",
            "nil",
        ]
    );
}

#[test]
fn a_column_counts_from_its_own_line_when_searched_backwards() {
    assert_eq!(
        printed_values(
            "ab\ncd\nef",
            &[
                "(progn (treesit--linecol-cache-set 3 2 9) (mapcar 'treesit--linecol-at '(8 6 5 4)))"
            ]
        ),
        ["((3 . 1) (2 . 2) (2 . 1) (2 . 0))"]
    );
}

#[test]
fn a_tracking_buffer_knows_the_end_of_the_last_edit() {
    let cache = "(treesit--linecol-cache)";
    let printed = printed_values(
        "[1,\n2,\n 3]",
        &[
            "(progn (setq treesit-languages-require-line-column-tracking '(json))
                    (setq ts-q (treesit-parser-create 'json nil t))
                    (mapcar 'treesit-parser-tracking-line-column-p (list ts-p ts-q)))",
            "(treesit-tracking-line-column-p)",
            cache,
            "(progn (goto-char 9) (insert \"4,\n5\") (treesit--linecol-cache))",
            "(progn (treesit-parser-root-node ts-q) (goto-char 2) (insert \"0,\")
                    (treesit--linecol-cache))",
            "(progn (delete-region 3 8) (treesit--linecol-cache))",
            "(progn (goto-char (point-max)) (insert \"\n\n \u{e9}\") (treesit--linecol-cache))",
            "(progn (goto-char 3) (insert \"\") (treesit--linecol-cache))",
        ],
    );
    assert_eq!(
        printed,
        [
            "(nil t)",
            "t",
            "(:line 1 :col 0 :bytepos 1)",
            "(:line 4 :col 1 :bytepos 13)",
            "(:line 1 :col 3 :bytepos 4)",
            "(:line 1 :col 2 :bytepos 3)",
            "(:line 5 :col 3 :bytepos 17)",
            "(:line 5 :col 3 :bytepos 17)",
        ]
    );
}

#[test]
fn two_values_for_one_node_are_equal() {
    let printed = printed_values(
        "[1, {\"a\": 3}, 4]",
        &[
            "(progn (setq ts-r (treesit-parser-root-node ts-p))
                    (setq ts-a (treesit-node-child ts-r 0))
                    (setq ts-b (treesit-node-child ts-r 0)) nil)",
            "(list (equal ts-a ts-b) (eq ts-a ts-b) (eql ts-a ts-b) (equal ts-r ts-a))",
            "(consp (member ts-b (list ts-r ts-a)))",
            "(consp (assoc ts-b (list (cons ts-a 1))))",
            "(progn (goto-char 1) (insert \" \") (treesit-parser-root-node ts-p)
                    (equal ts-a ts-b))",
        ],
    );
    assert_eq!(printed, ["nil", "(t nil nil nil)", "t", "t", "t"]);
}

#[test]
fn nodes_print_with_their_type_and_place() {
    let printed = printed_values(
        "[1, {\"a\": 3}, 4]",
        &[
            "(progn (setq ts-r (treesit-parser-root-node ts-p))
                    (setq ts-a (treesit-node-child ts-r 0))
                    (list ts-r ts-a (treesit-node-child ts-a 0) (treesit-node-child ts-a 1)))",
            "(format \"%s\" (treesit-node-child ts-a 0))",
            "(progn (goto-char 1) (insert \" \") (list ts-r ts-a))",
            "(treesit-parser-root-node ts-p)",
            "ts-a",
        ],
    );
    assert_eq!(
        printed,
        [
            "(#<treesit-node document in 1-17> #<treesit-node array in 1-17> \
             #<treesit-node \"[\" in 1-2> #<treesit-node number in 2-3>)",
            "\"#<treesit-node \\\"[\\\" in 1-2>\"",
            "(#<treesit-node document in 1-17> #<treesit-node array in 1-17>)",
            "#<treesit-node document in 2-18>",
            "#<treesit-node-outdated>",
        ]
    );
}

/// Defines `ts-err`, which calls a function and returns its value or error.
const TS_ERR: &str = "(progn (setq ts-r (treesit-parser-root-node ts-p))
    (fset 'ts-err '(lambda (f &rest args) (condition-case e (apply f args) (error e)))) nil)";

#[test]
fn an_invalid_predicate_is_reported_with_its_message_in_a_list() {
    let printed = printed_values(
        "[1, 2]",
        &[
            TS_ERR,
            "(cdr (ts-err 'treesit-search-subtree ts-r '(foo)))",
            "(cdr (ts-err 'treesit-search-forward ts-r '(not)))",
            "(cdr (ts-err 'treesit-node-match-p ts-r '(not \"a\" \"b\")))",
        ],
    );
    assert_eq!(
        printed,
        [
            "nil",
            "((\"Invalid predicate, see `treesit-thing-settings' for valid forms of predicate\" (foo)))",
            "((\"Invalid `not' predicate\" (not)))",
            "((\"`not' can only have one argument\" (not \"a\" \"b\")))",
        ]
    );
}

#[test]
fn arguments_of_the_wrong_kind_are_told_apart() {
    let printed = printed_values(
        "[1, 2]",
        &[
            TS_ERR,
            "(ts-err 'treesit-search-subtree ts-r \"x\" \"back\" \"all\")",
            "(ts-err 'treesit-search-subtree ts-r \"x\" \"back\")",
            "(ts-err 'treesit-search-forward ts-r \"x\" nil 5)",
            "(ts-err 'treesit-parser-set-embed-level ts-p \"1\")",
            "(ts-err 'treesit-parser-set-embed-level ts-p -1)",
            "(ts-err 'treesit-parser-set-embed-level ts-p 3)",
            "(ts-err 'treesit-parser-list nil \"json\")",
            "(ts-err 'treesit-parser-list nil nil \"json\")",
            "(ts-err 'treesit-node-eq ts-r \"x\")",
            "(ts-err 'treesit-query-expand '(1 . 5))",
            "(ts-err 'treesit-pattern-expand '((a) . 7))",
            "(ts-err 'treesit-query-expand [\"a\" (b)])",
            "(ts-err 'treesit-query-expand \"(b\")",
            "(ts-err 'treesit-query-expand 5)",
            "(ts-err 'treesit-node-check ts-r 'nothing)",
        ],
    );
    assert_eq!(
        printed,
        [
            "nil",
            "(wrong-type-argument symbolp \"all\")",
            "(wrong-type-argument symbolp \"back\")",
            "(wrong-type-argument symbolp 5)",
            "(wrong-type-argument numberp \"1\")",
            "(args-out-of-range -1)",
            "3",
            "nil",
            "nil",
            "(wrong-type-argument treesit-node-p \"x\")",
            "(wrong-type-argument listp 5)",
            "(wrong-type-argument listp 7)",
            "\"\\\"a\\\" (b)\"",
            "\"40 98\"",
            "(wrong-type-argument sequencep 5)",
            "(error \"Expecting `named', `missing', `extra', `outdated', `has-error', or `live', but got\" nothing)",
        ]
    );
}

#[test]
fn outdated_nodes_can_be_compared_but_not_read() {
    let printed = printed_values(
        "[1, 2]",
        &[
            TS_ERR,
            "(progn (setq ts-a (treesit-node-child ts-r 0) ts-b (treesit-node-child ts-r 0))
                    (goto-char 2) (insert \"3\") (treesit-parser-root-node ts-p)
                    (list (treesit-node-eq ts-a ts-b) (treesit-node-eq ts-a ts-r)))",
            "(ts-err 'treesit-node-eq ts-a \"x\")",
            "(car (ts-err 'treesit-node-check ts-a 'nothing))",
            "(car (ts-err 'treesit-node-check ts-a 'named))",
            "(ts-err 'treesit-node-check ts-a 'outdated)",
            "(progn (treesit-parser-delete ts-p)
                    (ts-err 'treesit-parser-tracking-line-column-p ts-p))",
        ],
    );
    assert_eq!(
        printed,
        [
            "nil",
            "(t nil)",
            "(wrong-type-argument treesit-node-p \"x\")",
            "treesit-node-outdated",
            "treesit-node-outdated",
            "t",
            "nil",
        ]
    );
}

#[test]
fn grammars_are_tried_from_the_plain_name_to_the_oldest_version() {
    let printed = printed_values(
        "",
        &[
            "(progn (setq treesit-extra-load-path '(\"/ts-none\") dynamic-library-suffixes '(\".so\" \".x\"))
                    (let ((files nil) (rest (nthcdr 2 (treesit-language-available-p 'none t))))
                      (while rest
                        (if (string-match \"\\\\`/ts-none/libtree-sitter-none\\\\([^:]*\\\\):\" (car rest))
                            (setq files (cons (substring (car rest) (match-beginning 1) (match-end 1)) files)))
                        (setq rest (cdr rest)))
                      (nreverse files)))",
        ],
    );
    assert_eq!(
        printed,
        [
            "(\".x\" \".x.15.0\" \".x.14.0\" \".x.13.0\" \".x.0\" \".x.0.0\" \
              \".so\" \".so.15.0\" \".so.14.0\" \".so.13.0\" \".so.0\" \".so.0.0\")"
        ]
    );
}
