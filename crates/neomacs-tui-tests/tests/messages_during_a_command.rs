#![cfg(unix)]
//! A message is on the screen while the command that sent it still runs, and
//! the text that command has changed is not.

use crate::support;
use std::time::Duration;
use support::*;

const SETUP: &str = "--eval=(progn\
(defun parity-busy(s)(let((end(+(float-time)s)))(while(<(float-time)end))))\
(global-set-key(kbd\"<f5>\")(lambda()(interactive)(insert\"HALF\")(message\"BEGIN\")(parity-busy'6)(message\"END\")))\
(global-set-key(kbd\"<f6>\")(lambda()(interactive)(message\"FIRST\")(message\"SECOND\")(parity-busy'6)))\
(global-set-key(kbd\"<f7>\")(lambda()(interactive)(message\"GONE\")(sit-for'0)(message'nil)(parity-busy'6)))\
(global-set-key(kbd\"<f8>\")(lambda()(interactive)(with-temp-message\"TEMPORARY\"(parity-busy'6))))\
(global-set-key(kbd\"<f9>\")(lambda()(interactive)\
(dolist(b(buffer-list))(with-current-buffer(or(or)b)(kill-local-variable'truncate-lines)))\
(setq-default'truncate-lines't)(message(make-string'300?x)))))";

fn shows(text: &'static str) -> impl Fn(&[String]) -> bool {
    move |grid: &[String]| grid.iter().any(|row| row.contains(text))
}

/// KEY starts a command that stays busy long after TEXT is due.
fn assert_shown_while_busy(key: &str, text: &'static str, name: &str) {
    let (mut gnu, mut neo) = boot_pair(SETUP);
    send_both_raw(&mut gnu, &mut neo, key.as_bytes());
    for (session, editor) in [(&mut gnu, "GNU"), (&mut neo, "NEO")] {
        session.read_until(Duration::from_secs(3), shows(text));
        let grid = session.text_grid();
        assert!(shows(text)(&grid), "{editor}: {name}\n{}", grid.join("\n"));
    }
    assert_pair_exact_display(name, &gnu, &neo);
}

const F5: &str = "\x1b[15~";
const F6: &str = "\x1b[17~";
const F7: &str = "\x1b[18~";
const F8: &str = "\x1b[19~";
const F9: &str = "\x1b[20~";

#[test]
fn a_message_is_shown_while_its_command_runs_and_the_edit_is_not() {
    assert_shown_while_busy(F5, "BEGIN", "message_during_a_busy_command");
}

#[test]
fn the_last_of_two_messages_is_shown_while_the_command_runs() {
    assert_shown_while_busy(F6, "SECOND", "last_message_during_a_busy_command");
}

#[test]
fn a_temporary_message_is_shown_while_its_body_runs() {
    assert_shown_while_busy(F8, "TEMPORARY", "temporary_message_during_its_body");
}

#[test]
fn a_cleared_message_is_gone_while_the_command_runs() {
    let (mut gnu, mut neo) = boot_pair(SETUP);
    send_both_raw(&mut gnu, &mut neo, F7.as_bytes());
    for session in [&mut gnu, &mut neo] {
        session.read_until(Duration::from_secs(3), shows("GONE"));
        session.read_until(Duration::from_secs(2), |grid| !shows("GONE")(grid));
    }
    assert_pair_exact_display("cleared_message_during_a_busy_command", &gnu, &neo);
    assert!(!shows("GONE")(&neo.text_grid()));
}

#[test]
fn a_long_message_wraps_when_the_default_is_to_truncate_lines() {
    let (mut gnu, mut neo) = boot_pair(SETUP);
    send_both_raw(&mut gnu, &mut neo, F9.as_bytes());
    for session in [&mut gnu, &mut neo] {
        session.read_until(Duration::from_secs(3), shows("xxxx"));
    }
    assert_pair_exact_display("long_message_with_truncate_lines", &gnu, &neo);
}
