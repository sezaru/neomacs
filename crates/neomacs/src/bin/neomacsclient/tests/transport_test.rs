use super::test_support::{Step, read_script};
use super::*;

fn options(args: &[&str]) -> Options {
    parse_options("client", args.iter().copied().map(OsString::from)).unwrap()
}

/// GNU resolves the transport once, before writing any token
/// (`lib-src/emacsclient.c:656-661`): `-c` without an available display is a
/// tty request, so a display-less terminal gets a frame instead of the
/// server's "Please specify display" error.
#[test]
fn a_frame_request_without_a_display_is_a_tty_request() {
    let plain = options(&["FILE"]);
    assert_eq!(plain.frame_transport(true), FrameTransport::None);
    assert_eq!(plain.frame_transport(false), FrameTransport::None);

    let create = options(&["-c", "FILE"]);
    assert_eq!(create.frame_transport(true), FrameTransport::Graphical);
    assert_eq!(create.frame_transport(false), FrameTransport::Tty);

    let tty = options(&["-t", "FILE"]);
    assert_eq!(tty.frame_transport(true), FrameTransport::Tty);
    assert_eq!(tty.frame_transport(false), FrameTransport::Tty);

    let eval = options(&["-e", "(+ 1 2)"]);
    assert_eq!(eval.frame_transport(true), FrameTransport::None);
}

/// GNU hands the server this client's tty identity whenever
/// `create_frame || !eval` (`emacsclient.c:2104-2113`): a daemon with no other
/// frame may have to occupy this tty even for a plain file request.  An
/// eval-only request must not.
#[test]
fn the_tty_identity_is_offered_for_frames_and_file_requests() {
    assert!(options(&["FILE"]).offers_tty_identity());
    assert!(options(&["-c", "FILE"]).offers_tty_identity());
    assert!(options(&["-t", "FILE"]).offers_tty_identity());
    assert!(!options(&["-e", "(+ 1 2)"]).offers_tty_identity());
}

/// A graphical request keeps `-window-system`; the display-less `-c` must not
/// send it, because GNU resolves that request to a tty first
/// (`emacsclient.c:2131-2132` sends it only for `create_frame && !tty`).
#[test]
fn only_a_graphical_transport_asks_for_the_window_system() {
    assert_eq!(
        options(&["-c", "FILE"]).frame_transport(true),
        FrameTransport::Graphical
    );
    assert_ne!(
        options(&["-c", "FILE"]).frame_transport(false),
        FrameTransport::Graphical
    );
}

/// GNU answers `-window-system-unsupported` with `nowait = false; tty = true`
/// and re-sends the request on the connection the server kept open
/// (`emacsclient.c:2275-2295`).
#[test]
fn the_server_can_ask_for_a_retry_on_the_terminal() {
    let (outcome, _out, _err) = read_script(
        [Step::Data(b"-window-system-unsupported \n")],
        &["-c", "FILE"],
    );
    assert_eq!(outcome.unwrap(), ReplyOutcome::WindowSystemUnsupported);
}

fn tty_identity() -> TtyIdentity {
    TtyIdentity {
        device: OsString::from("/dev/pts/9"),
        terminal_type: OsString::from("xterm-256color"),
    }
}

#[test]
fn a_retry_plan_drops_nowait_and_asks_for_no_window_system() {
    let options = options(&["-n", "-c", "FILE"]);
    let attempt = resolve_attempt(&options, true, Some(FrameTransport::Tty));
    assert_eq!(attempt.transport, FrameTransport::Tty);
    assert!(!attempt.nowait, "GNU clears nowait on the retry");

    let plan = build_request(&options, &attempt, Some(":0"), Ok(tty_identity())).unwrap();
    let request = String::from_utf8_lossy(&plan.request);
    assert!(request.contains("-tty "), "{request}");
    assert!(!request.contains("-nowait"), "{request}");
    assert!(!request.contains("-window-system"), "{request}");
    assert!(plan.tty.is_some());
}

/// GNU `find_tty` aborts when a tty frame was requested and this process has
/// no terminal; for every other request the identity is simply omitted.
#[test]
fn a_missing_terminal_is_fatal_only_for_a_tty_request() {
    let tty_request = options(&["-t", "FILE"]);
    let attempt = resolve_attempt(&tty_request, false, None);
    assert_eq!(attempt.transport, FrameTransport::Tty);
    let error = build_request(
        &tty_request,
        &attempt,
        None,
        Err(ClientError::Message("no terminal".to_string())),
    )
    .expect_err("a tty request without a terminal must fail");
    assert!(
        matches!(&error, ClientError::Message(message) if message.contains("no terminal")),
        "{error:?}"
    );

    let file_request = options(&["FILE"]);
    let attempt = resolve_attempt(&file_request, true, None);
    let plan = build_request(
        &file_request,
        &attempt,
        Some(":0"),
        Err(ClientError::Message("no terminal".to_string())),
    )
    .expect("a file request goes without a tty identity");
    assert!(plan.tty.is_none());
    let request = String::from_utf8_lossy(&plan.request);
    assert!(!request.contains("-tty "), "{request}");
}

fn waiting_notice(args: &[&str]) -> String {
    let options = options(args);
    let attempt = resolve_attempt(&options, true, None);
    let mut out = Vec::new();
    let mut skip_line_feed = true;
    announce_waiting(&options, &attempt, &mut out, &mut skip_line_feed);
    assert_eq!(skip_line_feed, out.is_empty(), "{args:?}");
    String::from_utf8(out).unwrap()
}

#[test]
fn a_client_that_stays_says_it_waits() {
    if !stdout_allows_final_line_feed() {
        return;
    }
    assert_eq!(waiting_notice(&["FILE"]), "Waiting for Emacs...");
    assert_eq!(waiting_notice(&["-c"]), "Waiting for Emacs...");
    for args in [
        &["-n", "FILE"][..],
        &["-q", "FILE"],
        &["-t"],
        &["-e", "(+ 1 2)"],
    ] {
        assert_eq!(waiting_notice(args), "", "{args:?}");
    }
}

#[test]
fn an_error_of_the_server_is_shown_once_and_fails_the_client() {
    let (outcome, _out, err) =
        read_script([Step::Data(b"-error Wrong&_type\n")], &["-e", "(car 5)"]);
    assert_eq!(outcome.unwrap(), ReplyOutcome::Failed);
    assert_eq!(err, "*ERROR*: Wrong type");
}
