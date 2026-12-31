use super::*;

#[test]
fn faces_keep_their_own_answers() {
    let mut cache = FaceCharacterCache::default();
    cache.insert(("a".to_string(), 'x'), 1);
    cache.insert(("a".to_string(), 'y'), 2);
    cache.insert(("b".to_string(), 'x'), 3);
    assert_eq!(cache.get(&("a".to_string(), 'x')), Some(&1));
    assert_eq!(cache.get(&("b".to_string(), 'x')), Some(&3));
    assert_eq!(cache.get(&("b".to_string(), 'y')), None);
    assert_eq!(cache.get(&("c".to_string(), 'x')), None);
    assert_eq!(cache.len(), 3);

    cache.insert(("a".to_string(), 'x'), 4);
    *cache.get_mut(&("a".to_string(), 'y')).unwrap() += 10;
    assert_eq!(cache.get(&("a".to_string(), 'x')), Some(&4));
    assert_eq!(cache.get(&("a".to_string(), 'y')), Some(&12));
    assert_eq!(cache.len(), 3);

    cache.retain_faces(|face| face == "b");
    assert_eq!(cache.len(), 1);
    assert!(cache.contains_key(&("b".to_string(), 'x')));
    cache.clear();
    assert!(cache.is_empty());
}
