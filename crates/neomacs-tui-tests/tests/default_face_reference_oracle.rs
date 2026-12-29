#![expect(clippy::disallowed_methods, reason = "test scratch under tempdir")]
#![cfg(unix)]
//! A reference to the `default` face resets every attribute merged before it.

use neomacs_tui_tests::{
    RawTerminalSnapshot, TuiLaunch, TuiSession, TuiTempDirectory, TuiTerminalConfig,
    assert_raw_terminal_snapshots_eq,
};
use std::{path::PathBuf, time::Duration};

const INIT: &str = r#";;; -*- lexical-binding: t; -*-
(progn
  (menu-bar-mode -1)
  (defface under '((t :foreground "red" :weight bold :underline t)) "")
  (defface over '((t :inherit default :slant italic)) "")
  (dolist (remap '(nil (:foreground "green")))
    (switch-to-buffer (if remap "*remapped*" "*plain*"))
    (dolist (face '(nil default over (:inherit default) (:weight bold default)
                    (underline default) (default underline) (over under) (under over)))
      (dolist (how '(face string before-string text))
        (let ((start (point)))
          (insert (propertize "text" 'face 'under))
          (pcase how
            ('text (put-text-property start (point) 'face (if face (list face 'under) 'under)))
            ('face (overlay-put (make-overlay start (point)) 'face face))
            ('string (overlay-put (make-overlay start (point)) 'display (propertize "disp" 'face face)))
            (_ (overlay-put (make-overlay start (point)) how (propertize "disp" 'face face))))
          (insert " ")))
      (insert "\n"))
    (when remap (face-remap-add-relative 'default remap)))
  (delete-other-windows)
  (set-window-buffer (split-window-right) "*plain*")
  (redisplay t)
  (message "ORACLE-READY"))
"#;

fn screen_rows(binary: PathBuf) -> RawTerminalSnapshot {
    let directory = TuiTempDirectory::new("default-face-reference-");
    let init = directory.path().join("init.el");
    std::fs::write(&init, INIT).expect("write init.el");
    let launch = TuiLaunch::new(binary.as_os_str())
        .arg("-nw")
        .arg("-Q")
        .arg("--load")
        .arg(&init)
        .env("HOME", directory.path());
    let mut session = TuiSession::spawn_launch_on_terminal(
        launch,
        "ORACLE-READY",
        TuiTerminalConfig::new("xterm-256color", 30, 100),
    );
    session.read_until_screen(Duration::from_secs(15), |_lines, screen| {
        screen.contents().contains("ORACLE-READY")
    });
    let snapshot = RawTerminalSnapshot::capture_rows(session.screen(), 0..12);
    session.send_key("C-x");
    session.send_key("C-c");
    let _ = session.run_to_completion(Duration::from_secs(5));
    snapshot
}

#[test]
fn reference_to_default_resets_the_faces_beneath_it_like_gnu() {
    let gnu = screen_rows(neomacs_tui_tests::oracle::gnu_oracle_program());
    let neo = screen_rows(neomacs_tui_tests::neomacs_binary());

    assert_raw_terminal_snapshots_eq("references to `default`", &gnu, &neo);
}
