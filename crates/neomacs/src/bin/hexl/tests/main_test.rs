use super::*;

const SAMPLE: &[u8] = b"A readme.\nWith \xc3\xa9 \x00\x7f\x9f\xa0\r and more";

fn run(arguments: &[&str], input: &[u8]) -> Vec<u8> {
    let (options, files) = parse_arguments(arguments.iter().map(OsString::from)).expect("switches");
    assert!(files.is_empty());
    let mut output = Vec::new();
    convert(input, &mut output, options).expect("convert");
    output
}

#[test]
fn the_listing_is_the_one_of_gnu_hexl() {
    let cases: [(&[&str], &[u8]); 5] = [
        (
            &["-hex"],
            b"00000000: 4120 7265 6164 6d65 2e0a 5769 7468 20c3  A readme..With .\n\
              00000010: a920 007f 9fa0 0d20 616e 6420 6d6f 7265  . ..... and more\n",
        ),
        (
            &["-hex", "-iso"],
            b"00000000: 4120 7265 6164 6d65 2e0a 5769 7468 20c3  A readme..With \xc3\n\
              00000010: a920 007f 9fa0 0d20 616e 6420 6d6f 7265  \xa9 ...\xa0. and more\n",
        ),
        (
            &["-group-by-8-bits"],
            b"00000000: 41 20 72 65 61 64 6d 65 2e 0a 57 69 74 68 20 c3  A readme..With .\n\
              00000010: a9 20 00 7f 9f a0 0d 20 61 6e 64 20 6d 6f 72 65  . ..... and more\n",
        ),
        (
            &["-group-by-32-bits"],
            b"00000000: 41207265 61646d65 2e0a5769 746820c3  A readme..With .\n\
              00000010: a920007f 9fa00d20 616e6420 6d6f7265  . ..... and more\n",
        ),
        (
            &["-group-by-64-bits"],
            b"00000000: 4120726561646d65 2e0a5769746820c3  A readme..With .\n\
              00000010: a920007f9fa00d20 616e64206d6f7265  . ..... and more\n",
        ),
    ];
    for (arguments, listing) in cases {
        assert_eq!(
            String::from_utf8_lossy(&run(arguments, SAMPLE)),
            String::from_utf8_lossy(listing),
            "{arguments:?}"
        );
    }
}

#[test]
fn a_short_last_row_keeps_its_text_in_the_same_column() {
    assert_eq!(run(&[], b""), b"");
    assert_eq!(
        String::from_utf8_lossy(&run(&[], b"0123456789abcdef.")),
        "00000000: 3031 3233 3435 3637 3839 6162 6364 6566  0123456789abcdef\n\
         00000010: 2e                                       .\n"
    );
}

#[test]
fn a_listing_becomes_the_same_bytes_again() {
    let bytes: Vec<u8> = (0..=255u8).chain(SAMPLE.iter().copied()).collect();
    for group in [
        "-group-by-8-bits",
        "-group-by-16-bits",
        "-group-by-32-bits",
        "-group-by-64-bits",
    ] {
        for length in (0..40).chain([bytes.len()]) {
            let listing = run(&["-hex", "-iso", group], &bytes[..length]);
            assert_eq!(
                run(&["-de", "-hex", "-iso", group], &listing),
                &bytes[..length],
                "{group} {length}"
            );
        }
    }
}

#[test]
fn switches_end_at_the_first_file() {
    let parse = |arguments: &[&str]| parse_arguments(arguments.iter().map(OsString::from));
    assert_eq!(
        parse(&["-un", "-", "-iso"]),
        Ok((
            Options {
                to_binary: true,
                ..Options::default()
            },
            vec!["-".into(), "-iso".into()]
        ))
    );
    assert_eq!(
        parse(&["--", "-iso"]),
        Ok((Options::default(), vec!["-iso".into()]))
    );
    assert_eq!(parse(&["-hex", "-foo"]), Err("-foo".into()));
}
