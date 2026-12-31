//! Lists that are built or reversed as a whole, as a capture sees them.

use super::*;
use crate::tagged::gc::FreshList;
use crate::tagged::mutate::with_cdr_stores;
use crate::value::{Value, list_to_vec};

fn reversed(list: Value) -> Value {
    let mut previous = Value::NIL;
    let mut current = list;
    // SAFETY: the walk reads and stores cdrs.
    unsafe {
        with_cdr_stores(|stores| {
            while current.is_cons() {
                let next = current.cons_cdr();
                stores.set_cdr(current, next, previous);
                previous = current;
                current = next;
            }
        });
    }
    previous
}

fn numbers(range: std::ops::Range<i64>) -> Value {
    Value::list(range.map(Value::fixnum).collect())
}

#[test]
fn building_a_list_is_no_write() {
    crate::test_utils::init_test_tracing();
    let source = numbers(0..3);
    let (_, reads) = capture(|| source.cons_car());
    let before = LispCollectionRevision::current();
    // SAFETY: no Lisp runs here.
    let mut list = unsafe { FreshList::new() };
    for n in 0..100 {
        list.push(Value::fixnum(n));
    }
    let list = list.finish(source);
    assert_eq!(LispCollectionRevision::current(), before);
    assert!(reads.unwrap().unchanged());
    assert_eq!(
        list_to_vec(&list).unwrap(),
        (0..100).chain(0..3).map(Value::fixnum).collect::<Vec<_>>()
    );
    // SAFETY: as above.
    assert_eq!(unsafe { FreshList::new() }.finish(source), source);
}

#[test]
fn a_walk_over_cdrs_changes_what_it_stored_in() {
    crate::test_utils::init_test_tracing();
    let list = numbers(0..50);
    let tenth = (0..10).fold(list, |cell, _| cell.cons_cdr());
    let other = numbers(0..5);
    let (_, of_cell) = capture(|| tenth.cons_cdr());
    let (_, of_other) = capture(|| other.cons_cdr());
    let result = reversed(list);
    assert!(!of_cell.unwrap().unchanged());
    assert!(of_other.unwrap().unchanged());
    assert_eq!(
        list_to_vec(&result).unwrap(),
        (0..50).rev().map(Value::fixnum).collect::<Vec<_>>()
    );
}

#[test]
fn a_capture_around_a_walk_sees_every_store() {
    crate::test_utils::init_test_tracing();
    let list = numbers(0..5);
    let (_, reads) = capture(|| {
        list.cons_cdr();
        reversed(list)
    });
    assert!(reads.is_none(), "the first read precedes the stores");
}
