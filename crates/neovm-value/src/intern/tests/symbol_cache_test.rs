use super::*;

#[test]
fn a_symbol_takes_the_place_of_one_with_the_same_low_bits() {
    let mut cache = SymbolCache::new();
    let (first, second) = (SymId(7), SymId(7 + ENTRIES as u32));
    assert!(cache.get(first).is_none());

    cache.entry(first).keyword = Some(true);
    cache.entry(first).set_name_id(12);
    assert_eq!(cache.get(first).unwrap().keyword, Some(true));
    assert_eq!(cache.get(first).unwrap().name_id(), Some(12));
    assert!(cache.get(second).is_none());

    cache.entry(second).utf8 = Some(false);
    let entry = cache.get(second).unwrap();
    assert_eq!((entry.utf8, entry.keyword), (Some(false), None));
    assert_eq!(entry.name_id(), None);
    assert!(cache.get(first).is_none());

    cache.clear();
    assert!(cache.get(second).is_none());
    cache.entry(second);
    assert_eq!(cache.get(second).unwrap().utf8, None);
}
