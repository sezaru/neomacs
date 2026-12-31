//! C-side TTY function-key discovery for `input-decode-map`.
//!
//! GNU Emacs seeds each terminal kboard's `input-decode-map` from
//! termcap/terminfo in `src/term.c:term_get_fkeys` before Lisp startup runs.
//! Lisp terminal files later add xterm/rxvt/etc. defaults through keymap
//! inheritance, but packages loaded from the init file can already inspect and
//! wrap the terminfo-derived ESC prefix map.  Doom/Evil relies on exactly that
//! ordering when it installs its ESC `menu-item :filter`.

//! The terminfo database handle itself lives in
//! [`super::terminal_capabilities`], shared with the output-attribute half.

use super::terminal_capabilities::{
    StringCapability, TerminalCapabilityDatabase, open_terminal_capability_database,
};
use neovm_core::emacs_core::Context;

const FKEY_TABLE: &[(&str, &str)] = &[
    ("kh", "home"),
    ("kl", "left"),
    ("ku", "up"),
    ("kr", "right"),
    ("kd", "down"),
    ("%8", "prior"),
    ("%5", "next"),
    ("@7", "end"),
    ("@1", "begin"),
    ("*6", "select"),
    ("%9", "print"),
    ("@4", "execute"),
    ("&8", "undo"),
    ("%0", "redo"),
    ("%7", "menu"),
    ("@0", "find"),
    ("@2", "cancel"),
    ("%1", "help"),
    ("&4", "reset"),
    ("kE", "clearline"),
    ("kA", "insertline"),
    ("kL", "deleteline"),
    ("kI", "insertchar"),
    ("kD", "deletechar"),
    ("kB", "backtab"),
    ("@8", "kp-enter"),
    ("K4", "kp-1"),
    ("K5", "kp-3"),
    ("K2", "kp-5"),
    ("K1", "kp-7"),
    ("K3", "kp-9"),
    ("k1", "f1"),
    ("k2", "f2"),
    ("k3", "f3"),
    ("k4", "f4"),
    ("k5", "f5"),
    ("k6", "f6"),
    ("k7", "f7"),
    ("k8", "f8"),
    ("k9", "f9"),
    ("&0", "S-cancel"),
    ("&9", "S-begin"),
    ("*0", "S-find"),
    ("*1", "S-execute"),
    ("*4", "S-delete"),
    ("*7", "S-end"),
    ("*8", "S-clearline"),
    ("#1", "S-help"),
    ("#2", "S-home"),
    ("#3", "S-insert"),
    ("#4", "S-left"),
    ("%d", "S-menu"),
    ("%c", "S-next"),
    ("%e", "S-prior"),
    ("%f", "S-print"),
    ("%g", "S-redo"),
    ("%i", "S-right"),
    ("!3", "S-undo"),
];

/// Names to snapshot before native terminal selection can change. Reuse the
/// same key table and numbered-key generator as input-decode-map population.
pub(crate) fn terminal_key_capabilities() -> Vec<String> {
    FKEY_TABLE
        .iter()
        .map(|(cap, _)| (*cap).to_owned())
        .chain(
            ["k;", "k0", "kN", "kP", "kH"]
                .into_iter()
                .map(str::to_owned),
        )
        .chain((11..64).filter_map(numbered_function_key_capability))
        .collect()
}

/// The function keys of terminal type `term`, in the order GNU's
/// `term_get_fkeys` defines them: a later key may replace an earlier one.
pub(crate) fn terminal_function_keys(term: &str) -> Vec<(Vec<u8>, String)> {
    if term.is_empty() || term == "dumb" {
        return Vec::new();
    }
    let Some(mut db) = open_terminal_capability_database(term) else {
        tracing::debug!("term_get_fkeys: no termcap/terminfo database for TERM={term:?}");
        return Vec::new();
    };
    function_keys(db.as_mut())
}

pub(crate) fn seed_input_decode_map_from_terminal(eval: &mut Context) {
    let keys = terminal_function_keys(&std::env::var("TERM").unwrap_or_default());
    eval.define_terminal_function_keys(eval.current_kboard(), &keys);
}

fn function_keys(db: &mut dyn TerminalCapabilityDatabase) -> Vec<(Vec<u8>, String)> {
    let mut sequence = |cap: &str| db.get_string(StringCapability::Termcap(cap));
    let mut keys = Vec::new();
    for (cap, name) in FKEY_TABLE {
        if let Some(sequence) = sequence(cap) {
            keys.push((sequence, (*name).to_owned()));
        }
    }

    match (sequence("k;"), sequence("k0")) {
        (Some(k_semi), k0) => {
            keys.extend(k0.map(|sequence| (sequence, "f0".to_owned())));
            keys.push((k_semi, "f10".to_owned()));
        }
        (None, k0) => keys.extend(k0.map(|sequence| (sequence, "f10".to_owned()))),
    }

    for number in 11..64 {
        if let Some(sequence) =
            numbered_function_key_capability(number).and_then(|cap| sequence(&cap))
        {
            keys.push((sequence, format!("f{number}")));
        }
    }

    for (missing, fallback, name) in [
        ("%5", "kN", "next"),
        ("%8", "kP", "prior"),
        ("kD", "kI", "insert"),
        ("@7", "kH", "end"),
    ] {
        if sequence(missing).is_none()
            && let Some(sequence) = sequence(fallback)
        {
            keys.push((sequence, name.to_owned()));
        }
    }
    keys
}

fn numbered_function_key_capability(number: u8) -> Option<String> {
    let suffix = match number {
        11..=19 => char::from(b'1' + number - 11),
        20..=45 => char::from(b'A' + number - 20),
        46..=63 => char::from(b'a' + number - 46),
        _ => return None,
    };
    Some(format!("F{suffix}"))
}

#[cfg(test)]
#[path = "termcap_input/tests/termcap_input_test.rs"]
mod tests;
