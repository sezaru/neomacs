use std::os::fd::AsRawFd;
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Output, Stdio};

use super::*;

const STEP: &str = "NEOVM_TEST_STANDARD_STREAMS";

fn redirect(descriptor: libc::c_int, target: &impl AsRawFd) {
    // SAFETY: both descriptors are open.
    assert!(unsafe { libc::dup2(target.as_raw_fd(), descriptor) } >= 0);
}

/// Run TEST again in a program of its own, which does BODY and exits with
/// status 0.
fn run_in_child(test: &str, body: impl FnOnce()) -> Output {
    if std::env::var_os(STEP).is_some() {
        body();
        std::process::exit(0);
    }
    let (_, module) = module_path!().split_once("::").expect("a module");
    Command::new(std::env::current_exe().expect("this program"))
        .args(["--exact", "--nocapture", &format!("{module}::{test}")])
        .env(STEP, "1")
        .stdin(Stdio::null())
        .output()
        .expect("run the test again")
}

fn full_disk() -> std::fs::File {
    std::fs::File::options()
        .write(true)
        .open("/dev/full")
        .expect("/dev/full")
}

fn closed_pipe() -> std::io::PipeWriter {
    let (reader, writer) = std::io::pipe().expect("a pipe");
    drop(reader);
    writer
}

/// Emacs: `emacs --batch --eval '(princ 1)' > /dev/full`.
#[test]
fn output_to_a_full_disk_is_reported_at_the_end() {
    let output = run_in_child("output_to_a_full_disk_is_reported_at_the_end", || {
        redirect(libc::STDOUT_FILENO, &full_disk());
        write_standard_output(b"1");
    });
    assert_eq!(output.status.code(), Some(1));
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.ends_with(": Write error to standard output: No space left on device\n"),
        "{error}"
    );
}

/// Emacs: `emacs --batch --eval '(message "a")' 2> /dev/full`.
#[test]
fn messages_to_a_full_disk_make_the_exit_status_1() {
    let output = run_in_child("messages_to_a_full_disk_make_the_exit_status_1", || {
        redirect(libc::STDERR_FILENO, &full_disk());
        write_standard_error(b"a\n", ClosedPipe::EndsTheProgram);
        write_standard_error(b"b\n", ClosedPipe::EndsTheProgram);
    });
    assert_eq!(output.status.code(), Some(1));
}

/// Emacs: `emacs --batch --eval '(while t (princ 1))' | head -1` ends.
#[test]
fn a_batch_session_ends_when_nobody_reads_its_output() {
    let output = run_in_child("a_batch_session_ends_when_nobody_reads_its_output", || {
        redirect(libc::STDOUT_FILENO, &closed_pipe());
        loop {
            write_standard_output(b"1");
        }
    });
    assert_eq!(output.status.signal(), Some(libc::SIGPIPE));
}

#[test]
fn a_closed_pipe_for_messages_ends_only_a_batch_session() {
    let test = "a_closed_pipe_for_messages_ends_only_a_batch_session";
    let output = run_in_child(test, || {
        redirect(libc::STDERR_FILENO, &closed_pipe());
        write_standard_error(b"a\n", ClosedPipe::LosesTheText);
        redirect(
            libc::STDOUT_FILENO,
            &std::fs::File::create("/dev/null").expect("/dev/null"),
        );
        write_standard_output(b"1");
        write_standard_error(b"b\n", ClosedPipe::EndsTheProgram);
    });
    assert_eq!(output.status.signal(), Some(libc::SIGPIPE));
}

#[test]
fn all_output_arrives_in_order() {
    let output = run_in_child("all_output_arrives_in_order", || {
        for number in 0..5000 {
            write_standard_output(number.to_string().as_bytes());
            write_standard_output(b"\n");
        }
    });
    let expected: String = (0..5000).map(|number| format!("{number}\n")).collect();
    assert!(output.status.success());
    assert!(output.stdout.ends_with(expected.as_bytes()));
}
