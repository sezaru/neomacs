//! After a collection new objects fill the fullest pages, so that pages with
//! few live objects can empty.

use super::*;
use crate::heap_types::LispString;

fn string(heap: &mut TaggedHeap, id: usize) -> TaggedValue {
    heap.alloc_string(LispString::from_utf8(&format!("s{id}")))
}

fn string_page(heap: &TaggedHeap, value: TaggedValue) -> usize {
    let address = value.as_string_ptr().unwrap() as usize;
    heap.string_arena
        .pages
        .iter()
        .position(|page| {
            (page.base_addr()..page.base_addr() + OBJECT_PAGE_BYTES).contains(&address)
        })
        .expect("the string is on a page")
}

#[test]
fn strings_go_to_the_fullest_page_first() {
    let slots = ObjectPage::<StringObj>::SLOTS;
    let mut heap = TaggedHeap::new();
    let strings: Vec<TaggedValue> = (0..3 * slots).map(|id| string(&mut heap, id)).collect();
    // Of the three pages the first keeps half, the second nearly all and the
    // third one string.
    let kept: Vec<TaggedValue> = strings
        .iter()
        .enumerate()
        .filter(|(id, _)| match id / slots {
            0 => id % 2 == 0,
            1 => id % slots >= 10,
            _ => id % slots == 0,
        })
        .map(|(_, value)| *value)
        .collect();
    let [half, full, sparse] = [0, slots + 10, 2 * slots].map(|id| string_page(&heap, strings[id]));
    heap.collect_rooted(kept.iter().copied());
    assert_eq!(heap.string_arena.pages.len(), 3);

    let next: Vec<usize> = (0..11)
        .map(|id| {
            let value = string(&mut heap, id);
            string_page(&heap, value)
        })
        .collect();
    assert_eq!(next[..10], [full; 10]);
    assert_eq!(next[10], half);

    // The sparse page got nothing: without its last string it is given back.
    let kept: Vec<TaggedValue> = kept
        .into_iter()
        .filter(|value| string_page(&heap, *value) != sparse)
        .collect();
    heap.collect_rooted(kept.iter().copied());
    assert_eq!(heap.string_arena.pages.len(), 2);
}
