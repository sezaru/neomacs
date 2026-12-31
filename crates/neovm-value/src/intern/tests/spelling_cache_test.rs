use super::*;

fn cached(cache: &SpellingCache, name: &str) -> Option<SymId> {
    cache.get(&NativeCacheQuery::from(name)).map(|(_, id)| id)
}

fn spelling(n: usize) -> &'static str {
    Box::leak(format!("spelling-{n}").into_boxed_str())
}

#[test]
fn a_spelling_is_found_until_two_later_ones_need_its_place() {
    let mut cache = SpellingCache::new();
    let set = |name: &str| SpellingCache::set_of(NativeCacheQuery::from(name).hash);
    let same_set: Vec<&'static str> = (0..)
        .map(spelling)
        .filter(|name| set(name) == set("spelling-0"))
        .take(3)
        .collect();

    cache.insert(same_set[0], SymId(10));
    cache.insert(same_set[1], SymId(11));
    assert_eq!(cached(&cache, same_set[0]), Some(SymId(10)));
    assert_eq!(cached(&cache, same_set[1]), Some(SymId(11)));

    cache.insert(same_set[1], SymId(21));
    assert_eq!(cached(&cache, same_set[0]), Some(SymId(10)));
    assert_eq!(cached(&cache, same_set[1]), Some(SymId(21)));

    cache.insert(same_set[2], SymId(12));
    assert_eq!(cached(&cache, same_set[0]), None);
    assert_eq!(cached(&cache, same_set[1]), Some(SymId(21)));
    assert_eq!(cached(&cache, same_set[2]), Some(SymId(12)));
}

#[test]
fn the_cache_does_not_grow_and_never_answers_for_another_spelling() {
    let mut cache = SpellingCache::new();
    for n in 0..3 * SETS * WAYS {
        cache.insert(spelling(n), SymId(n as u32));
    }

    assert_eq!(cache.sets.len(), SETS);
    for n in 0..3 * SETS * WAYS {
        let found = cached(&cache, spelling(n));
        assert!(found.is_none() || found == Some(SymId(n as u32)));
    }
    cache.clear();
    assert_eq!(cached(&cache, spelling(3 * SETS * WAYS - 1)), None);
}
