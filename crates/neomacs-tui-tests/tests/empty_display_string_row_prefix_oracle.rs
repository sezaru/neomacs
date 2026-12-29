#![expect(clippy::disallowed_methods, reason = "test scratch under tempdir")]
#![cfg(unix)]
//! Rows that overlay strings leave behind when the character under the overlay
//! displays as the empty string: whose `line-prefix` indents them, and which
//! row a window starts with after a scroll.

use neomacs_tui_tests::{
    RawTerminalSnapshot, TuiLaunch, TuiSession, TuiTempDirectory, TuiTerminalConfig,
    assert_raw_terminal_snapshots_eq,
};
use std::{path::PathBuf, time::Duration};

const ROW_PREFIX: &str = r##";;; -*- lexical-binding: t; -*-
(progn
  (menu-bar-mode -1)
  (switch-to-buffer "*row-prefix*")
  (dolist (case '(("#" t nil "" "LABEL\n\n") ("#" t nil nil "LABEL\n\n") ("#" t nil "" "LABEL\n")
                  ("#" t nil "" "LABEL") ("#" t nil ">>" "LABEL\n\n") ("#" nil t ">>" "LABEL\n\n")
                  ("#" nil t ">>" nil) ("#" t nil ">>" nil) ("#" nil nil ">>" "LABEL\n\n")
                  ("\n" t nil nil "LABEL\n\n") ("\n" t nil nil "\nLABEL\n\n") ("\n" t nil nil "\nLABEL")))
    (pcase-let ((`(,covered ,overlay ,text ,prefix ,string) case) (start (point)))
      (insert covered (propertize "one\ntwo\n" 'line-prefix "...." 'wrap-prefix "...."))
      (put-text-property start (1+ start) 'line-prefix prefix)
      (when text (put-text-property start (1+ start) 'display ""))
      (let ((o (make-overlay start (1+ start))))
        (when overlay (overlay-put o 'display ""))
        (when string (overlay-put o 'before-string string)))))
  (goto-char (point-max))
  (redisplay t)
  (message "ORACLE-READY"))
"##;

const SCROLL: &str = r#";;; -*- lexical-binding: t; -*-
(progn
  (menu-bar-mode -1)
  (switch-to-buffer "*scroll*")
  (dotimes (i 60) (insert (format "before %d\n" i)))
  (let ((start (point)))
    (insert "\n")
    (let ((o (make-overlay start (point))))
      (overlay-put o 'display "")
      (overlay-put o 'before-string "\n LABEL \n\n")))
  (dotimes (i 28) (insert (format "after %d\n" i)))
  (insert "last")
  (redisplay t)
  (goto-char (point-min))
  (search-forward "after 1")
  (recenter 3)
  (redisplay t)
  (message "ORACLE-READY"))
"#;

fn screen_rows(binary: PathBuf, init_source: &str) -> (RawTerminalSnapshot, Vec<String>) {
    let directory = TuiTempDirectory::new("empty-display-rows-");
    let init = directory.path().join("init.el");
    std::fs::write(&init, init_source).expect("write init.el");
    let launch = TuiLaunch::new(binary.as_os_str())
        .arg("-nw")
        .arg("-Q")
        .arg("--load")
        .arg(&init)
        .env("HOME", directory.path());
    let mut session = TuiSession::spawn_launch_on_terminal(
        launch,
        "ORACLE-READY",
        TuiTerminalConfig::new("xterm-256color", 60, 60),
    );
    session.read_until_screen(Duration::from_secs(15), |_lines, screen| {
        screen.contents().contains("ORACLE-READY")
    });
    let snapshot = RawTerminalSnapshot::capture_rows(session.screen(), 0..55);
    let rows = (0..55).map(|row| session.row_text(row)).collect();
    session.send_key("C-x");
    session.send_key("C-c");
    let _ = session.run_to_completion(Duration::from_secs(5));
    (snapshot, rows)
}

#[test]
fn row_after_overlay_string_over_empty_display_is_indented_like_gnu() {
    let (gnu, rows) = screen_rows(neomacs_tui_tests::oracle::gnu_oracle_program(), ROW_PREFIX);
    let (neo, _) = screen_rows(neomacs_tui_tests::neomacs_binary(), ROW_PREFIX);

    assert_eq!(rows[2].trim_end(), "....one");
    assert_raw_terminal_snapshots_eq("row prefix after overlay strings", &gnu, &neo);
}

#[test]
fn window_scrolled_to_an_overlay_string_starts_with_its_first_row() {
    let (gnu, rows) = screen_rows(neomacs_tui_tests::oracle::gnu_oracle_program(), SCROLL);
    let (neo, _) = screen_rows(neomacs_tui_tests::neomacs_binary(), SCROLL);

    assert_eq!(rows[0].trim_end(), "");
    assert_eq!(rows[1].trim_end(), " LABEL");
    assert_raw_terminal_snapshots_eq("scroll to overlay string", &gnu, &neo);
}
