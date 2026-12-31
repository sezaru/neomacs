use super::*;
use std::collections::HashMap;

#[test]
fn a_code_table_answers_like_a_hash_map() {
    let mut table = CodeTable::default();
    let mut expected = HashMap::new();
    let mut seed = 12_345_u32;
    let mut random = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        seed >> 4
    };
    for round in 0..40_000 {
        let key = match round % 4 {
            0 => 0x8130_8130 + random() % 100_000,
            1 => random() % 0x40_0000,
            _ => 0x2121 + random() % 0x5E5E,
        };
        let value = if round % 97 == 0 {
            u32::MAX
        } else {
            random() % 0x3F_FFFF
        };
        table.insert(i64::from(key), i64::from(value));
        expected.insert(key, value);
    }
    table.shrink_to_fit();
    for (&key, &value) in &expected {
        assert_eq!(
            table.get(i64::from(key)),
            Some(i64::from(value)),
            "{key:#x}"
        );
    }
    for key in 0..0x9000_u32 {
        assert_eq!(
            table.get(i64::from(key)),
            expected.get(&key).copied().map(i64::from)
        );
    }
    let entries: HashMap<u32, u32> = table.iter().collect();
    assert_eq!(table.iter().count(), expected.len());
    assert_eq!(entries, expected);
    assert_eq!(table.get(-1), None);
    assert_eq!(table.get(i64::MAX), None);
}

#[test]
fn a_two_byte_charset_takes_two_fifths_of_its_hash_tables() {
    let (mut codes, mut chars) = (CodeTable::default(), CodeTable::default());
    let mut hash = rustc_hash::FxHashMap::<i64, i64>::default();
    let mut ch = 0x4E00_i64;
    for row in 0x30..0x74_i64 {
        for cell in 0x21..0x7F_i64 {
            let code = row << 8 | cell;
            codes.insert(code, ch);
            chars.insert(ch, code);
            hash.insert(code, ch);
            ch += 1 + (code * 7) % 4;
        }
    }
    codes.shrink_to_fit();
    chars.shrink_to_fit();
    let hash_bytes = (hash.capacity() * 8 / 7) * 17;
    let (codes, chars) = (codes.heap_bytes(), chars.heap_bytes());
    assert!(
        (codes + chars) * 5 < 4 * hash_bytes,
        "{codes} + {chars}, two hash tables of {hash_bytes}"
    );
}
