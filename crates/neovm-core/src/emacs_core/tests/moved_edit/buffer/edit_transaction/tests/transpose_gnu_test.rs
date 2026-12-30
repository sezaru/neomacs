#![expect(clippy::disallowed_methods, reason = "test scratch under tempdir")]

//! Transposition observations refreshed only from GNU Emacs 31.1, unless a
//! test names another release.

use crate::test_utils::runtime_startup_eval_one;

use std::path::PathBuf;

#[test]
fn transpose_leave_markers_rebuilds_byte_positions() {
    let test_spawn = crate::test_utils::CanonicalTestSpawn::new(
        "transpose_leave_markers_rebuilds_byte_positions",
    );
    assert_gnu(
        &test_spawn,
        "transpose-markers",
        r#"(list
(with-temp-buffer (insert "a中") (let ((m (copy-marker 2))) (transpose-regions 1 2 2 3 t) (list (buffer-string) (char-after 2) (position-bytes 2) (marker-position m))))
(with-temp-buffer (insert "中ab") (let ((m (copy-marker 2))) (transpose-regions 1 2 2 3 t) (delete-region 2 3) (list (buffer-string) (marker-position m)))))"#,
    );
}

#[test]
fn transpose_gap_does_not_split_characters() {
    let test_spawn =
        crate::test_utils::CanonicalTestSpawn::new("transpose_gap_does_not_split_characters");
    assert_gnu(
        &test_spawn,
        "transpose-gap",
        r#"(list
(with-temp-buffer (insert "b") (goto-char 1) (insert "é") (transpose-regions 1 2 2 3) (list (buffer-string) (char-after 2) (char-after 1)))
(with-temp-buffer (insert "中") (goto-char 1) (insert "ééé") (transpose-regions 1 2 3 5) (list (buffer-string) (position-bytes 4) (char-after 4) (progn (delete-region 4 5) (buffer-string)))))"#,
    );
}

#[test]
fn transpose_gap_position_uses_character_distance() {
    let test_spawn = crate::test_utils::CanonicalTestSpawn::new(
        "transpose_gap_position_uses_character_distance",
    );
    assert_gnu(
        &test_spawn,
        "transpose-gap-position",
        r#"(list
(with-temp-buffer (insert "ab") (goto-char 1) (insert "中") (transpose-regions 1 2 3 4) (list (buffer-string) (gap-position)))
(with-temp-buffer (insert "中") (goto-char 1) (insert "ab") (transpose-regions 1 2 3 4) (list (buffer-string) (gap-position)))
(with-temp-buffer (insert "b") (goto-char 1) (insert "a") (transpose-regions 1 2 2 3) (list (buffer-string) (gap-position))))"#,
    );
}

#[test]
fn transpose_leave_markers_preserves_point() {
    let test_spawn =
        crate::test_utils::CanonicalTestSpawn::new("transpose_leave_markers_preserves_point");
    assert_gnu(
        &test_spawn,
        "transpose-point",
        r#"(let ((results nil)) (dolist (pos '(1 2 3 4 5 6 7 8 9)) (with-temp-buffer (insert "abcdefgh") (goto-char pos) (transpose-regions 1 3 5 7 t) (push (point) results))) (nreverse results))"#,
    );
}

#[test]
fn transpose_marker_then_delete_stays_consistent() {
    let test_spawn =
        crate::test_utils::CanonicalTestSpawn::new("transpose_marker_then_delete_stays_consistent");
    assert_gnu(
        &test_spawn,
        "transpose-delete",
        r#"(with-temp-buffer (insert "😀x😀é\n aé") (let ((m (copy-marker 5 t))) (delete-region 6 3) (goto-char 3) (insert-char ?中 2) (transpose-regions 1 3 7 8 t) (delete-region 7 2) (list (buffer-string) (marker-position m))))"#,
    );
}

#[test]
fn transpose_keeps_overlay_character_positions() {
    let test_spawn =
        crate::test_utils::CanonicalTestSpawn::new("transpose_keeps_overlay_character_positions");
    assert_gnu(
        &test_spawn,
        "transpose-overlays",
        r#"(let ((places (lambda (os) (mapcar (lambda (o) (list (overlay-start o) (overlay-end o))) os)))
       (all (lambda (b) (let (os) (dolist (s '(1 2 3 4 5 6 7 8)) (dolist (e '(3 4 6 8)) (if (<= s e) (setq os (cons (make-overlay s e b) os))))) (nreverse os)))))
  (with-temp-buffer
    (insert "aéb日本cd")
    (let* ((base (current-buffer)) (other (make-indirect-buffer base " transpose-indirect"))
           (here (funcall all base)) (there (funcall all other)) (start (funcall places here)) (r nil))
      (unwind-protect
          (progn
            (dolist (args '((1 2 5 7) (1 3 3 5) (2 3 6 8 t) (3 4 4 6) (1 2 2 2) (1 4 5 6)))
              (apply #'transpose-regions args)
              (setq r (cons (list (buffer-string) (equal start (funcall places here)) (equal start (funcall places there))
                                  (mapcar (lambda (o) (with-current-buffer (overlay-buffer o) (length (buffer-substring (overlay-start o) (overlay-end o))))) here)) r)))
            (nreverse r))
        (kill-buffer other)))))"#,
    );
}

/// Recorded from GNU Emacs 31.2.
#[test]
fn transposed_text_keeps_its_properties() {
    let test_spawn =
        crate::test_utils::CanonicalTestSpawn::new("transposed_text_keeps_its_properties");
    assert_gnu(
        &test_spawn,
        "transpose-properties",
        r#"(let ((results nil))
(dolist (spec '((1 3 3 5) (1 3 7 9) (1 2 5 9) (2 6 7 8) (3 5 9 12) (4 5 10 12)) (nreverse results))
(with-temp-buffer
(buffer-enable-undo)
(insert (propertize "ab" 'p 1) "é" (propertize "中d" 'p 2 'q 3) "ef" (propertize "gh" 'q 4) "ijk")
(put-text-property 7 8 'r 5)
(undo-boundary)
(apply #'transpose-regions spec)
(let ((moved (buffer-string)) (props nil) (pos (point-min)))
(while pos
(push (cons pos (copy-sequence (text-properties-at pos))) props)
(setq pos (next-property-change pos)))
(undo-boundary)
(primitive-undo 2 buffer-undo-list)
(push (list moved (nreverse props) (buffer-string)) results)))))"#,
    );
}

#[test]
fn transpose_with_markers_and_overlays_keeps_positions_right() {
    // The byte positions are compared with the text of the buffer itself: GNU
    // 31.2 answers from a stale position cache in some of these cases. The
    // overlays stay in place in all of them there.
    let form = r#"(let ((moved 0) (wrong 0) (cases 0))
  (dolist (text '("日本 é\n" "aé日de" "éa日b\n" "日ab é"))
    (dolist (markers '((5 1 4) (3) (2 5) nil))
      (dolist (known '(nil 2 3 5))
        (dolist (place '((1 1) (6 6) (1 3) (3 6) (2 5) (3 3) (1 6) (2 4)))
          (dolist (args '((1 3 3 6) (1 2 3 6) (2 3 4 6) (1 2 5 6) (1 2 2 4)
                          (1 3 3 6 t) (1 2 3 6 t) (2 3 4 6 t) (1 2 5 6 t) (1 2 2 4 t)))
            (with-temp-buffer
              (insert text)
              (let ((kept (mapcar #'copy-marker markers)) (ov (apply #'make-overlay place)))
                (goto-char 1)
                (if known (char-after known))
                (apply #'transpose-regions args)
                (setq cases (1+ cases))
                (or (equal place (list (overlay-start ov) (overlay-end ov)))
                    (setq moved (1+ moved)))
                (let ((now (buffer-string)) (bad nil))
                  (dolist (pos '(3 5 2 4 1))
                    (or (and (eq (char-after pos) (aref now (1- pos)))
                             (= (position-bytes pos)
                                (1+ (string-bytes (substring now 0 (1- pos)))))
                             (= (byte-to-position (position-bytes pos)) pos))
                        (setq bad t)))
                  (if bad (setq wrong (1+ wrong))))
                (length kept))))))))
  (list cases moved wrong))"#;
    assert_eq!(runtime_startup_eval_one(form), "OK (5120 0 0)");
}

fn assert_gnu(test_spawn: &crate::test_utils::CanonicalTestSpawn, name: &str, form: &str) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // The fixture recordings moved with the edit layer into neovm-edit; the
    // test kept its historical name and form.
    let fixture = root
        .join("../neovm-edit/src/buffer/edit_transaction/tests")
        .join(format!("{name}.expect"));
    if std::env::var("UPDATE_EXPECT").as_deref() == Ok("1") {
        let script = test_spawn
            .tmpdir()
            .join(format!("transpose-{name}-{}.el", std::process::id()));
        std::fs::write(
            &script,
            format!(
                "(let ((print-length nil) (print-level nil)) (princ \"OK \") (prin1 {form}))\n"
            ),
        )
        .unwrap();
        // Campaign refreshes supply their PID/memory sandbox; ordinary fixture
        // refreshes remain portable to checkouts without campaign tooling.
        let mut command = test_spawn.gnu_probe_command();
        let output = command
            .args(["-Q", "--batch", "-l"])
            .arg(script)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        std::fs::write(&fixture, output.stdout).unwrap();
    }
    let expected = std::fs::read_to_string(fixture).unwrap();
    assert_eq!(runtime_startup_eval_one(form), expected.trim_end());
}
