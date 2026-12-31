//! A search that skips to the rare byte near the start of every match must
//! find what a search finds that tries every character.

use super::*;

type Captured = Option<(usize, Vec<i64>, Vec<i64>)>;

fn captured(found: Option<(usize, MatchRegisters)>) -> Captured {
    found.map(|(position, registers)| (position, registers.start.to_vec(), registers.end.to_vec()))
}

/// The fragments and formulas that Org looks for behind each edited line.
const ORG_LATEX: &str = concat!(
    "^[ \t]*\\(\\\\begin{\\([a-zA-Z0-9\\*]+\\)\\(?:.\\|\n\\)+?\\\\end{\\2}[ \t]*\n?\\)",
    "\\|\\([^$]\\|^\\)\\(\\$[^ \t\n,;.$]\\$\\)\\(\\s.\\|\\s-\\|\\s(\\|\\s)\\|\\s\"\\|'\\|$\\)",
    "\\|\\([^$]\\|^\\)\\(\\(\\$\\([^ \t\n,;.$][^$\n]*?\\(\n[^$\n]*?\\)\\{0,2\\}",
    "[^ \t\n,.$]\\)\\$\\)\\)\\(\\s.\\|\\s-\\|\\s(\\|\\s)\\|\\s\"\\|'\\|$\\)",
    "\\|\\\\(\\(?:.\\|\n\\)*?\\\\)\\|\\\\\\[\\(?:.\\|\n\\)*?\\\\\\]",
    "\\|\\$\\$\\(?:.\\|\n\\)*?\\$\\$",
    "\\|\\\\\\(there4\\|sup[123]\\|[a-zA-Z]+\\)\\($\\|{}\\|[^[:alpha:]]\\)",
    "\\|\\(\\S-\\)\\([_^]\\)\\({\\([^{}]*?\\|\\(?:[^{}]*?{[^{}]*?}\\)+[^{}]*?\\)}\\)",
);

/// Patterns with such a byte.
const NEAR: &[&str] = &[
    ORG_LATEX,
    r"\(\S-\)\([_^]\)\({[^{}]*?}\)",
    r"[^$]\$[ab]",
    r"\(?:^\|[^\\]\)\(\\\\\)*{",
    r"[a-z]+\(_\|\$\)a",
    r"[ \n]*{",
    r"\(?:a\|b\|\w\w\)é?\$",
    r"[a-f]\{1,3\}_",
    r"\(?:\sw\|\s_\)+(",
    r"\(a_\|[^ ]*{\)b",
    r"\<[a-f]*[({]",
    r"\(?:a\|\)\(?:b\|\)é*\$\|.b_",
    r"[é-ü]*{a\|\(?:aé\)+}",
    r".*\$a",
];

/// Patterns without one: a match may end first, or anything may come before.
const NOT_NEAR: &[&str] = &[
    r"[ab]*_?",
    r"[ab]+\(_\|b\)",
    r"\(a\|b\)\1_",
    r"_a",
    r"\w+",
    r"",
];

fn derived(pattern: &CompiledPattern) -> bool {
    pattern.near_byte(PREFILTER_MIN_BUILD_SPAN).is_some()
}

fn random_numbers() -> impl FnMut(usize) -> usize {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    move |below| {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        (state.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % below
    }
}

#[test]
fn patterns_with_a_rare_byte_near_their_start_are_recognized() {
    crate::test_utils::init_test_tracing();
    for case_fold in [false, true] {
        for expression in NEAR {
            let pattern = regex_compile(expression, false, case_fold).expect("valid");
            assert!(derived(&pattern), "{expression}");
        }
        for expression in NOT_NEAR {
            let pattern = regex_compile(expression, false, case_fold).expect("valid");
            assert!(!derived(&pattern), "{expression}");
        }
    }
}

#[test]
fn a_search_next_to_the_rare_bytes_finds_what_a_search_of_all_text_finds() {
    crate::test_utils::init_test_tracing();
    let syntax = DefaultSyntaxLookup;
    let pieces = [
        "a",
        "b",
        "A",
        " ",
        "\n",
        "é",
        "日",
        "_",
        "^",
        "{",
        "}",
        "$",
        "\\",
        "(",
        ")",
        "ab",
        "x ",
        "\\begin{a}",
        "\\end{a}",
        "aaaa",
        "bab ",
    ];
    let mut random = random_numbers();
    let mut found = 0;
    for (index, expression) in NEAR.iter().enumerate() {
        for round in 0..160 {
            let mut pattern =
                regex_compile(expression, false, round % 2 == 1).expect("valid expression");
            build_search_optimizations(&pattern);
            // Few rare bytes in some texts, only them in others.
            let kinds = if round % 4 < 2 { pieces.len() } else { 7 };
            let mut text = String::new();
            for _ in 0..random(60) {
                text.push_str(pieces[random(kinds)]);
                if random(9) == 0 {
                    text.push_str(pieces[random(pieces.len())]);
                }
            }
            if round % 8 == 7 {
                text = text.replace(['é', '日'], "");
                pattern.target_multibyte = false;
            }
            let boundaries: Vec<_> = (0..=text.len())
                .filter(|&at| text.is_char_boundary(at))
                .collect();
            let start = boundaries[random(boundaries.len()) / 2];
            let end = boundaries[boundaries.len() - 1 - random(boundaries.len()) / 3].max(start);
            let split = boundaries[random(boundaries.len())];
            let range = (end - start) as isize;
            let bytes = text.as_bytes();
            let point = boundaries[random(boundaries.len())];
            let expected = with_fastmap_disabled(|| {
                captured(re_search(&pattern, bytes, start, range, &syntax, point))
            });
            let whole = captured(re_search(&pattern, bytes, start, range, &syntax, point));
            let (left, right) = bytes.split_at(split);
            let halves = captured(re_search_segments(
                &pattern, left, right, start, range, &syntax, point,
            ));
            let which = || format!("{index} {expression:?} in {text:?} {start}..{end}");
            assert_eq!(whole, expected, "{}", which());
            assert_eq!(halves, expected, "{} split at {split}", which());
            found += usize::from(expected.is_some());
        }
    }
    assert!(found > 400, "{found} matches");
}

#[test]
fn text_without_the_rare_bytes_enters_no_matcher() {
    crate::test_utils::init_test_tracing();
    let syntax = DefaultSyntaxLookup;
    let text = "Some words, and (more) of thém.\n".repeat(200);
    let one = format!("{text} a _ b {text}");
    for case_fold in [false, true] {
        let pattern = regex_compile(ORG_LATEX, false, case_fold).expect("valid expression");
        let entries = |text: &str, split: usize| {
            let (left, right) = text.as_bytes().split_at(split);
            let before = matcher_entry_count();
            let range = text.len() as isize;
            assert!(re_search_segments(&pattern, left, right, 0, range, &syntax, 0).is_none());
            matcher_entry_count() - before
        };
        assert_eq!(entries(&text, 0), 0);
        assert_eq!(entries(&text, 320), 0);
        // Blanks may come before `\begin`, so both are tried with the `a`.
        assert_eq!(entries(&one, 320), 4);
    }
}
