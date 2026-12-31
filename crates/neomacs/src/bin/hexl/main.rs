//! `hexl`: turns bytes into the hex listing `hexl-mode` edits, and back.
//!
//! `hexl.el` looks for the program in `exec-directory`, sends it the buffer
//! and replaces the buffer with the answer.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, ErrorKind, Read, Write};
use std::process::ExitCode;

const ROW: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Options {
    to_binary: bool,
    iso: bool,
    /// Bytes between two spaces of the listing.
    group: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            to_binary: false,
            iso: false,
            group: 2,
        }
    }
}

fn parse_arguments(
    arguments: impl IntoIterator<Item = OsString>,
) -> Result<(Options, Vec<OsString>), OsString> {
    let mut options = Options::default();
    let mut arguments = arguments.into_iter().peekable();
    while let Some(argument) = arguments.next_if(|argument| is_switch(argument)) {
        match argument.to_str() {
            Some("--") => break,
            Some("-un" | "-de") => options.to_binary = true,
            Some("-hex") => {}
            Some("-iso") => options.iso = true,
            Some("-group-by-8-bits") => options.group = 1,
            Some("-group-by-16-bits") => options.group = 2,
            Some("-group-by-32-bits") => options.group = 4,
            Some("-group-by-64-bits") => options.group = 8,
            _ => return Err(argument),
        }
    }
    Ok((options, arguments.collect()))
}

fn is_switch(argument: &OsStr) -> bool {
    let bytes = argument.as_encoded_bytes();
    bytes.len() > 1 && bytes[0] == b'-'
}

fn write_listing(
    input: &mut impl Read,
    output: &mut impl Write,
    options: Options,
) -> io::Result<()> {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut address = 0u32;
    let mut bytes = [0; ROW];
    let mut line = Vec::with_capacity(80);
    loop {
        let count = read_row(input, &mut bytes)?;
        if count == 0 {
            return Ok(());
        }
        line.clear();
        write!(line, "{address:08x}: ")?;
        for index in 0..ROW {
            match bytes[..count].get(index) {
                Some(&byte) => line.extend([
                    DIGITS[usize::from(byte >> 4)],
                    DIGITS[usize::from(byte & 15)],
                ]),
                None => line.extend(b"  "),
            }
            if (index + 1).is_multiple_of(options.group) {
                line.push(b' ');
            }
        }
        line.push(b' ');
        line.extend(bytes[..count].iter().map(|&byte| {
            let shown = matches!(byte, 0x20..=0x7e) || (options.iso && byte >= 0xa0);
            if shown { byte } else { b'.' }
        }));
        line.push(b'\n');
        output.write_all(&line)?;
        if count < ROW {
            return Ok(());
        }
        address = address.wrapping_add(ROW as u32);
    }
}

fn read_row(input: &mut impl Read, bytes: &mut [u8; ROW]) -> io::Result<usize> {
    let mut count = 0;
    while count < ROW {
        match input.read(&mut bytes[count..]) {
            Ok(0) => break,
            Ok(read) => count += read,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(count)
}

fn write_binary(
    input: &mut impl BufRead,
    output: &mut impl Write,
    options: Options,
) -> io::Result<()> {
    const ADDRESS: usize = "00000000: ".len();
    let mut line = Vec::new();
    loop {
        line.clear();
        // The text part of a line can hold a carriage return, never a newline.
        if input.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        let mut hex = line.get(ADDRESS..).unwrap_or_default().iter().copied();
        for index in 0..ROW {
            let (Some(high), Some(low)) = (hex.next().and_then(hex_value), hex.next()) else {
                break;
            };
            output.write_all(&[high << 4 | hex_value(low).unwrap_or(0)])?;
            if (index + 1).is_multiple_of(options.group) {
                hex.next();
            }
        }
    }
}

fn hex_value(digit: u8) -> Option<u8> {
    char::from(digit).to_digit(16).map(|value| value as u8)
}

fn convert(input: impl Read, output: &mut impl Write, options: Options) -> io::Result<()> {
    let mut input = BufReader::with_capacity(1 << 16, input);
    if options.to_binary {
        write_binary(&mut input, output, options)
    } else {
        write_listing(&mut input, output, options)
    }
}

fn main() -> ExitCode {
    let mut arguments = std::env::args_os();
    let program = arguments.next().unwrap_or_else(|| "hexl".into());
    let program = program.to_string_lossy();
    let (options, files) = match parse_arguments(arguments) {
        Ok(parsed) => parsed,
        Err(switch) => {
            eprintln!(
                "{program}: invalid switch: \"{}\".",
                switch.to_string_lossy()
            );
            eprintln!("usage: {program} [-de] [-iso]");
            return ExitCode::FAILURE;
        }
    };
    let mut output = BufWriter::with_capacity(1 << 16, io::stdout().lock());
    let mut status = ExitCode::SUCCESS;
    let files = if files.is_empty() {
        vec![OsString::from("-")]
    } else {
        files
    };
    for file in files {
        let result = if file == "-" {
            convert(io::stdin().lock(), &mut output, options)
        } else {
            File::open(&file).and_then(|input| convert(input, &mut output, options))
        };
        if let Err(error) = result {
            eprintln!("{}: {error}", file.to_string_lossy());
            status = ExitCode::FAILURE;
        }
    }
    if let Err(error) = output.flush() {
        eprintln!("{program}: {error}");
        status = ExitCode::FAILURE;
    }
    status
}

#[cfg(test)]
#[path = "tests/main_test.rs"]
mod tests;
