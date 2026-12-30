//! A backward search for text that ends at point looks only at the starts
//! from which a match can reach point.

use super::*;

fn compiled(pattern: &str) -> CompiledPattern {
    regex_compile(pattern, false, false).expect("pattern compiles")
}

#[test]
fn reach_is_the_longest_way_to_point() {
    for (pattern, reach) in [
        (r"\=", Some(0)),
        (r"\(?:->\)\=", Some(2)),
        (r"\(?:[[:space:]]\(?:<<\|>>\|[<>]\)\)\=", Some(3)),
        (r"\(a.\)?b\=", Some(3)),
        (r"^\s-\w\=x+", Some(2)),
        (r"a\=\|bcd\=", Some(3)),
        (r"a\|b\=", None),
        (r"a\=\|b", None),
        (r"\(?:a\=\)?", None),
        (r"a+\=", None),
        (r"\(?:ab\)*\=", None),
        (r".\{2\}\=", None),
        (r"\(a\)\1\=", None),
        ("ab", None),
    ] {
        assert_eq!(compiled(pattern).dot_reach, reach, "{pattern:?}");
    }
}

#[test]
fn text_that_ends_at_point_is_not_searched_for_in_the_whole_text_before() {
    let syntax = DefaultSyntaxLookup;
    let pattern = compiled(r"\(?:[[:space:]]\(?:<<\|>>\|[<>]\)\|->\)\=");
    let text = " < - > ".repeat(10_000) + "x";
    let bytes = text.as_bytes();
    let point = bytes.len();
    let range = -(point as isize);
    let (left, right) = bytes.split_at(point / 2);
    let before = matcher_entry_count();
    let (whole, split) = dfa::with_dfa_mode(dfa::DfaMode::Off, || {
        (
            re_search(&pattern, bytes, point, range, &syntax, point),
            re_search_segments(&pattern, left, right, point, range, &syntax, point),
        )
    });
    assert!(whole.is_none() && split.is_none());
    let entries = matcher_entry_count() - before;
    assert!(entries < 40, "{entries} starts were tried");
}

/// The answers are those of Emacs 31.2, as byte offsets.
#[test]
fn searches_for_text_that_ends_at_point_find_what_emacs_finds() {
    let syntax = DefaultSyntaxLookup;
    for (text, pattern, found) in [
        ("fn a(x) ->", r"\(?:->\)\=", Some((8, 10))),
        ("fn a(x) -> b", r"\(?:->\)\=", None),
        (
            "é <<",
            r"\(?:[[:space:]]\(?:<<\|>>\|[<>]\)\)\=",
            Some((2, 5)),
        ),
        ("ab", r"a\|b\=", Some((1, 2))),
        ("aéb", r"\(a.\)?b\=", Some((3, 4))),
        ("aéb", r".\{2\}\=", Some((1, 4))),
        ("xaaa", r"\(?:a+\)\=", Some((3, 4))),
        ("abc", r"\=", Some((3, 3))),
        ("abc", r"c\=\|b", Some((2, 3))),
        ("ab\nab", r"^ab\=", Some((3, 5))),
        ("日本語", r"本.\=", Some((3, 9))),
    ] {
        let point = text.len();
        let got = re_search(
            &compiled(pattern),
            text.as_bytes(),
            point,
            -(point as isize),
            &syntax,
            point,
        );
        let got = got.map(|(at, regs)| (at, regs.end[0] as usize));
        assert_eq!(got, found, "{pattern:?} in {text:?}");
    }
}

/// Random patterns with `\=` in some branches: the limited search equals the
/// one that tries every start, from every point and with every limit.
#[test]
fn searches_with_point_in_the_pattern_agree_with_the_exhaustive_search() {
    let syntax = DefaultSyntaxLookup;
    let mut seed = 0x0d07_5eed_u64;
    let mut next = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let atoms = [
        "a",
        "é",
        "語b",
        " ",
        "^",
        "$",
        "[^a]",
        "[é語]",
        ".",
        "\\w",
        "\\_<",
        "\\(a\\|語\\)",
        "é?",
        "a*",
        "\\=",
        "",
    ];
    let mut limited = 0;
    for _ in 0..300 {
        let mut pattern = String::from("\\(?:");
        for arm in 0..1 + next(3) {
            if arm > 0 {
                pattern.push_str("\\|");
            }
            for _ in 0..1 + next(3) {
                pattern.push_str(atoms[next(atoms.len())]);
            }
        }
        pattern.push_str("\\)");
        if next(4) != 0 {
            pattern.push_str("\\=");
        }
        pattern.push_str(atoms[next(atoms.len())]);
        let fold = next(2) == 0;
        let Ok(compiled) = regex_compile(&pattern, next(4) == 0, fold) else {
            continue;
        };
        limited += usize::from(compiled.dot_reach.is_some());
        let text: String = (0..next(15))
            .map(|_| ["a", "b", "A", "é", "É", "語", " ", "\n"][next(8)])
            .collect();
        let starts: Vec<usize> = (0..=text.len())
            .filter(|&at| text.is_char_boundary(at))
            .collect();
        for &start in &starts {
            for &limit in starts.iter().filter(|&&limit| limit <= start) {
                for point in [start, starts[next(starts.len())]] {
                    let range = limit as isize - start as isize;
                    let norm = |found: Option<(usize, MatchRegisters)>| {
                        found.map(|(at, regs)| (at, regs.start.to_vec(), regs.end.to_vec()))
                    };
                    let bytes = text.as_bytes();
                    let want = norm(with_fastmap_disabled(|| {
                        re_search(&compiled, bytes, start, range, &syntax, point)
                    }));
                    let (left, right) = bytes.split_at(starts[starts.len() / 2]);
                    let split =
                        re_search_segments(&compiled, left, right, start, range, &syntax, point);
                    let whole = re_search(&compiled, bytes, start, range, &syntax, point);
                    let context = format!(
                        "{pattern:?} in {text:?} from {start} to {limit} with point {point}"
                    );
                    assert_eq!(norm(whole), want, "{context}");
                    assert_eq!(norm(split), want, "split, {context}");
                }
            }
        }
    }
    assert!(limited > 80, "{limited} patterns with a limit");
}
