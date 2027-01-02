#![expect(clippy::disallowed_methods, reason = "test scratch under tempdir")]

//! GNU-parity regression tests for file-error data shapes, `copy-file`
//! same-file/missing-source handling, the REPLACE affix-elision return value,
//! and `make-temp-name` file-name decoding.
//!
//! These call the fileio builtins directly with a bare [`Context`] (no full
//! loadup bootstrap), inspecting the resulting `Flow::Signal` DATA so the
//! complete shape — symbol, action, strerror, names — is checked, matching
//! GNU Emacs `--batch` output exactly (re-verified against the system Emacs).

use neovm_system::emacs_core::fileio::*;
use neovm_value::error::Flow;
use neovm_value::error::FlowKind;
use neovm_value::value::Value;

/// A unique scoped scratch directory; callers retain it through assertions.
fn scratch_dir() -> neomacs_test_env::TestScratchDir {
    neomacs_test_env::TestScratchDir::bounded("fileio-fix8").expect("create fileio scratch")
}

fn signal_strings(flow: Flow) -> (String, Vec<String>) {
    match flow.into_kind() {
        FlowKind::Signal(sig) => {
            let symbol = sig.symbol_name().to_string();
            let data = sig
                .data
                .iter()
                .map(|v| {
                    v.as_utf8_str()
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| format!("{v:?}"))
                })
                .collect();
            (symbol, data)
        }
        other => panic!("expected Flow::Signal, got {other:?}"),
    }
}

/// Bug 2: a missing input file is reported by `insert-file-contents` as
/// `(file-missing "Opening input file" "No such file or directory" PATH)` with
/// the *bare* strerror (no Rust "(os error N)" suffix).
#[test]
fn insert_file_contents_missing_file_error_shape_matches_gnu() {
    let fileio_scratch = scratch_dir();
    crate::test_utils::init_test_tracing();
    let missing = fileio_scratch.path().join("no_such_fix8");
    let _ = std::fs::remove_file(&missing);
    let missing_str = missing.to_string_lossy().to_string();

    let mut eval = crate::emacs_core::eval_hook_installers::new_context();
    let flow = builtin_insert_file_contents(&mut eval, &[Value::string(&missing_str)])
        .expect_err("missing file must signal");
    let (symbol, data) = signal_strings(flow);
    assert_eq!(symbol, "file-missing");
    assert_eq!(
        data,
        vec![
            "Opening input file".to_string(),
            "No such file or directory".to_string(),
            lisp_file_name(&missing),
        ]
    );
}

/// Bug 12: `copy-file` from a NONEXISTENT source fails at the input open with
/// `(file-missing "Opening input file" STRERROR SRC)` — 3 elements, the
/// destination is never reported (GNU `report_file_error ("Opening input
/// file", file)`).  On Windows the whole copy is one CopyFile call, so GNU
/// reports `(file-missing "Copying file" STRERROR SRC DST)`.
#[test]
fn copy_file_missing_source_error_shape_matches_gnu() {
    let fileio_scratch = scratch_dir();
    crate::test_utils::init_test_tracing();
    let dir = fileio_scratch.path();
    let missing = dir.join("no_such_copy_fix8");
    let dest = dir.join("dest_copy_fix8");
    let _ = std::fs::remove_file(&missing);
    let _ = std::fs::remove_file(&dest);
    let missing_str = missing.to_string_lossy().to_string();

    let mut eval = crate::emacs_core::eval_hook_installers::new_context();
    let flow = builtin_copy_file(
        &mut eval,
        &[
            Value::string(&missing_str),
            Value::string(dest.to_string_lossy()),
        ],
    )
    .expect_err("missing source must signal");
    let (symbol, data) = signal_strings(flow);
    assert_eq!(symbol, "file-missing");
    #[cfg(unix)]
    let expected = vec![
        "Opening input file".to_string(),
        "No such file or directory".to_string(),
        missing_str,
    ];
    #[cfg(windows)]
    let expected = vec![
        "Copying file".to_string(),
        "No such file or directory".to_string(),
        lisp_file_name(&missing),
        lisp_file_name(&dest),
    ];
    assert_eq!(data, expected);
}

/// GNU's `w32_copy_file` gives a missing target directory EPERM, not ENOENT.
#[cfg(windows)]
#[test]
fn copy_file_into_missing_directory_is_not_permitted() {
    let fileio_scratch = scratch_dir();
    crate::test_utils::init_test_tracing();
    let source = fileio_scratch.path().join("source");
    std::fs::write(&source, "text").expect("write the source");
    let dest = fileio_scratch.path().join("nodir").join("x");

    let mut eval = crate::emacs_core::eval_hook_installers::new_context();
    let flow = builtin_copy_file(
        &mut eval,
        &[
            Value::string(source.to_string_lossy()),
            Value::string(dest.to_string_lossy()),
        ],
    )
    .expect_err("a missing target directory must signal");
    let (symbol, data) = signal_strings(flow);
    assert_eq!(symbol, "file-error");
    assert_eq!(
        data,
        vec![
            "Copying file".to_string(),
            "Operation not permitted".to_string(),
            lisp_file_name(&source),
            lisp_file_name(&dest),
        ]
    );
}

/// PATH as `expand-file-name` spells it: on Windows, with forward slashes and
/// a lower-case drive letter.
fn lisp_file_name(path: &std::path::Path) -> String {
    let name = path.to_string_lossy();
    if cfg!(unix) {
        return name.into_owned();
    }
    let mut name = name.replace('\\', "/");
    if let Some(drive) = name.get_mut(..1) {
        drive.make_ascii_lowercase();
    }
    name
}

/// Bug 13: a `write-region` open failure uses the action "Opening output file"
/// (GNU `report_file_errno ("Opening output file", ...)`), never "Writing to".
#[test]
fn write_region_open_failure_action_matches_gnu() {
    let fileio_scratch = scratch_dir();
    crate::test_utils::init_test_tracing();
    let nope = fileio_scratch.path().join("NOPE_fix8/deep/f");
    let _ = std::fs::remove_dir_all(fileio_scratch.path().join("NOPE_fix8"));
    let nope_str = nope.to_string_lossy().to_string();

    let mut eval = crate::emacs_core::eval_hook_installers::new_context();
    let flow = builtin_write_region(
        &mut eval,
        &[Value::string("z"), Value::NIL, Value::string(&nope_str)],
    )
    .expect_err("write into missing dir must signal");
    let (symbol, data) = signal_strings(flow);
    assert_eq!(symbol, "file-missing");
    assert_eq!(
        data,
        vec![
            "Opening output file".to_string(),
            "No such file or directory".to_string(),
            lisp_file_name(&nope),
        ]
    );
}

/// Bug 11: a second `make-directory-internal` of an existing path signals
/// EEXIST, whose DATA *omits* the action string:
/// `(file-already-exists "File exists" PATH)`.
#[test]
fn make_directory_eexist_omits_action_matches_gnu() {
    let fileio_scratch = scratch_dir();
    crate::test_utils::init_test_tracing();
    let ex = fileio_scratch.path().join("ex_fix8");
    let _ = std::fs::remove_dir_all(&ex);
    let ex_str = ex.to_string_lossy().to_string();

    let mut eval = crate::emacs_core::eval_hook_installers::new_context();
    builtin_make_directory_internal(&mut eval, &[Value::string(&ex_str)])
        .expect("first make-directory should succeed");
    let flow = builtin_make_directory_internal(&mut eval, &[Value::string(&ex_str)])
        .expect_err("second make-directory must signal EEXIST");
    let (symbol, data) = signal_strings(flow);
    assert_eq!(symbol, "file-already-exists");
    assert_eq!(
        data,
        // GNU reports the expanded name, on Windows `c:/...`.
        vec!["File exists".to_string(), expand_file_name(&ex_str, None)],
        "EEXIST data omits the action string and uses the bare strerror"
    );
    let _ = std::fs::remove_dir_all(fileio_scratch.path().join("ex_fix8"));
}

/// Bug 10: `copy-file` with src == dest signals
/// `(file-error "Input and output files are the same" TEXT SRC DEST)` — GNU
/// compares dev+inode and reports with errno 0 (src/fileio.c:2396-2403), and
/// `report_file_errno` fills TEXT with the C library's `strerror (0)`, so the
/// text is the platform's ("Success" on glibc, "Undefined error: 0" on Darwin),
/// not a fixed string.
#[test]
#[cfg(unix)]
fn copy_file_same_src_dest_signals_matches_gnu() {
    let fileio_scratch = scratch_dir();
    crate::test_utils::init_test_tracing();
    let same = fileio_scratch.path().join("same_fix8");
    std::fs::write(&same, b"hello\n").expect("write same");
    let same_str = same.to_string_lossy().to_string();

    let mut eval = crate::emacs_core::eval_hook_installers::new_context();
    let flow = builtin_copy_file(
        &mut eval,
        &[Value::string(&same_str), Value::string(&same_str), Value::T],
    )
    .expect_err("same src/dest must signal");
    let (symbol, data) = signal_strings(flow);
    assert_eq!(symbol, "file-error");
    assert_eq!(
        data,
        vec![
            "Input and output files are the same".to_string(),
            String::from_utf8(crate::emacs_core::errno::emacs_strerror(0).into_bytes())
                .expect("English text"),
            same_str.clone(),
            same_str,
        ]
    );
}

/// Bug 14: `insert-file-contents` with REPLACE=t reports only the *net*
/// inserted chars after eliding unchanged head/tail affixes.  Re-reading
/// byte-identical content yields `(FILE 0)`; a partial change reports the
/// number of differing chars (here "world" -> 5).
#[test]
fn insert_file_contents_replace_reports_net_inserted_matches_gnu() {
    let fileio_scratch = scratch_dir();
    crate::test_utils::init_test_tracing();
    let rep = fileio_scratch.path().join("rep_fix8.txt");
    std::fs::write(&rep, b"hello world!").expect("write rep");
    let rep_str = rep.to_string_lossy().to_string();

    // Identical re-read: net inserted should be 0.
    let mut eval = crate::emacs_core::eval_hook_installers::new_context();
    builtin_insert_file_contents(&mut eval, &[Value::string(&rep_str)])
        .expect("initial insert should succeed");
    let result = builtin_insert_file_contents(
        &mut eval,
        &[
            Value::string(&rep_str),
            Value::NIL,
            Value::NIL,
            Value::NIL,
            Value::T,
        ],
    )
    .expect("replace re-read should succeed");
    let parts = neovm_value::value::list_to_vec(&result).expect("list");
    assert_eq!(parts.len(), 2);
    assert_eq!(
        parts[1].as_int(),
        Some(0),
        "identical content under REPLACE reports 0 net inserted, not the full count"
    );

    // Partial change: buffer "hello WORLD!" replaced by file "hello world!" ->
    // only "world" differs, so net inserted is 5.
    drop(eval);
    let mut eval = crate::emacs_core::eval_hook_installers::new_context();
    eval.edit
        .buffers
        .current_buffer_mut()
        .expect("current buffer")
        .insert("hello WORLD!");
    let result = builtin_insert_file_contents(
        &mut eval,
        &[
            Value::string(&rep_str),
            Value::NIL,
            Value::NIL,
            Value::NIL,
            Value::T,
        ],
    )
    .expect("partial replace should succeed");
    let parts = neovm_value::value::list_to_vec(&result).expect("list");
    assert_eq!(
        parts[1].as_int(),
        Some(5),
        "partial change reports 5 net inserted"
    );
    let buf = eval.edit.buffers.current_buffer().expect("current buffer");
    assert_eq!(buf.buffer_string(), "hello world!");
}

#[test]
fn insert_file_contents_replace_advances_after_insertion_markers_like_gnu() {
    let fileio_scratch = scratch_dir();
    crate::test_utils::init_test_tracing();
    let path = fileio_scratch.path().join("replace_marker_fix8.txt");
    std::fs::write(&path, "alpha 发布\nzeta release\nβeta publish\n")
        .expect("write replacement fixture");
    let path_str = path.to_string_lossy().to_string();

    let mut eval = crate::emacs_core::eval_hook_installers::new_context();
    eval.eval_str(
        r#"(progn
              (insert "zeta release\nβeta publish\nalpha 发布\n")
              (goto-char (point-min))
              (search-forward "publish")
              (setq insert-file-contents-marker-probe
                    (copy-marker (point) t)))"#,
    )
    .expect("prepare insertion-type marker");

    builtin_insert_file_contents(
        &mut eval,
        &[
            Value::string(&path_str),
            Value::NIL,
            Value::NIL,
            Value::NIL,
            Value::T,
        ],
    )
    .expect("replace accessible buffer from file");

    assert_eq!(
        neovm_eval::emacs_core::print::format_eval_result(&eval.eval_str(
            r#"(list (buffer-string)
                     (point)
                     (marker-position insert-file-contents-marker-probe)
                     (marker-insertion-type insert-file-contents-marker-probe))"#,
        )),
        "OK (\"alpha 发布\nzeta release\nβeta publish\n\" 26 35 t)"
    );
}

/// Bug 9: `make-temp-name` decodes the constructed path through the file-name
/// coding system, so a non-ASCII PREFIX (here UTF-8 "é", 2 bytes) comes back as
/// a *multibyte* string where the 2 raw bytes collapse to 1 char — matching
/// GNU's `val = DECODE_FILE (val)`.
#[test]
fn make_temp_name_decodes_file_name_matches_gnu() {
    let fileio_scratch = scratch_dir();
    crate::test_utils::init_test_tracing();
    let dir = fileio_scratch.path();
    // PREFIX = "<dir>/t-é-" as raw file-name bytes (é = 0xC3 0xA9), unibyte.
    let mut prefix_bytes = dir.to_string_lossy().as_bytes().to_vec();
    prefix_bytes.extend_from_slice(b"/t-\xc3\xa9-");
    let prefix = neovm_value::heap_types::LispString::from_unibyte(prefix_bytes);
    let prefix_char_len = prefix.schars();

    let mut eval = crate::emacs_core::eval_hook_installers::new_context();
    // The full runtime derives this from the locale during loadup; a bare
    // context starts with nil, so set the GNU default explicitly.
    eval.set_variable(
        "default-file-name-coding-system",
        Value::symbol("utf-8-unix"),
    );

    let result = builtin_make_temp_name(&mut eval, &[Value::heap_string(prefix)])
        .expect("make-temp-name should succeed");
    let result_str = result.as_lisp_string().expect("string result");
    assert!(
        result_str.is_multibyte(),
        "non-ASCII prefix must round-trip through DECODE_FILE to a multibyte string"
    );
    // 6 'X' chars are appended; the 2-byte "é" decodes to 1 char, so the char
    // length grows by 6 - (2 - 1) = 5 relative to the unibyte prefix.
    let delta = result_str.schars() as i64 - prefix_char_len as i64;
    assert_eq!(
        delta, 5,
        "delta should be 5 (6 X's minus the 1-byte é collapse)"
    );
}

#[test]
fn insert_file_contents_replace_scales_point_with_multibyte_tail_like_gnu() {
    crate::test_utils::init_test_tracing();
    let src = r#"(let ((f (make-temp-file "x")))
  (unwind-protect
      (mapcar
       (lambda (c)
         (let ((coding-system-for-write 'utf-8-unix))
           (write-region (nth 1 c) nil f nil 0))
         (with-temp-buffer
           (insert (nth 0 c))
           (narrow-to-region (nth 3 c) (point-max))
           (goto-char (nth 2 c))
           (let ((coding-system-for-read 'utf-8-unix))
             (insert-file-contents f nil nil nil t))
           (point)))
       '(("aaXYZWaéééé" "aapqaéééé" 6 1)
         ("ééXYZWaaaaé" "éépqaaaaé" 6 1)
         ("a日bcdefg日日日日\n" "a日bXYZXYZXYZg日日日日\n" 7 1)
         ("aaXYZWaéééé" "aapqaéééé" 9 1)
         ("日日aaXYZWaéééé" "aapqaéééé" 8 3)
         ("aéb" "aéb" 3 1)))
    (delete-file f)))"#;
    assert_eq!(
        crate::test_utils::runtime_startup_eval_all(src),
        vec!["OK (4 4 10 7 6 3)"]
    );
}

#[test]
fn write_region_of_nothing_writes_no_byte_order_mark_like_gnu() {
    crate::test_utils::init_test_tracing();
    let src = r#"(let ((f (make-temp-file "x")))
  (unwind-protect
      (mapcar
       (lambda (coding)
         (mapcar
          (lambda (text)
            (let ((coding-system-for-write coding))
              (write-region text nil f nil 0)
              (file-attribute-size (file-attributes f))))
          '("" "a")))
       '(utf-8-with-signature utf-16 utf-16le-with-signature utf-8))
    (delete-file f)))"#;
    assert_eq!(
        crate::test_utils::runtime_startup_eval_all(src),
        vec!["OK ((0 4) (0 4) (0 4) (0 1))"]
    );
}

#[cfg(unix)]
#[test]
fn file_attribute_functions_signal_when_a_directory_cannot_be_searched_like_gnu() {
    crate::test_utils::init_test_tracing();
    // Root can search every directory.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let src = r#"(let* ((d (file-name-as-directory (make-temp-file "x" t)))
       (closed (concat d "closed/"))
       (inner (concat closed "a")))
  (make-directory closed)
  (set-file-modes closed 0)
  (unwind-protect
      (mapcar (lambda (form)
                (condition-case e (eval form t)
                  (error (mapcar (lambda (x) (if (stringp x) (string-replace d "D/" x) x)) e))))
              (list (list 'file-modes inner)
                    (list 'file-newer-than-file-p inner d)
                    (list 'file-newer-than-file-p d inner)
                    (list 'file-newer-than-file-p (concat d "none") inner)
                    (list 'file-newer-than-file-p d (concat d "none"))
                    (list 'file-modes (concat d "none"))
                    (list 'file-system-info (concat d "none"))
                    (list 'file-system-info inner)
                    (list 'file-writable-p (concat d "new/"))
                    (list 'file-writable-p (concat d "new"))
                    (list 'directory-files (concat d "none/"))
                    (list 'directory-files-and-attributes (concat d "none/"))
                    (list 'file-name-all-completions "a" (concat d "none/"))
                    (list 'stringp (list 'make-temp-name (concat d "none/a")))
                    (list 'make-temp-name (concat closed "a"))
                    (list 'make-temp-file (concat d "none/a"))))
    (set-file-modes closed #o700)
    (delete-directory d t)))"#;
    assert_eq!(
        crate::test_utils::runtime_startup_eval_all(src),
        vec![concat!(
            "OK ((permission-denied \"Getting attributes\" \"Permission denied\" \"D/closed/a\")",
            " (permission-denied \"Getting attributes\" \"Permission denied\" \"D/closed/a\")",
            " (permission-denied \"Getting attributes\" \"Permission denied\" \"D/closed/a\")",
            " nil t nil nil",
            " (permission-denied \"Getting attributes\" \"Permission denied\" \"D/closed/a\")",
            " nil t",
            " (file-missing \"Opening directory\" \"No such file or directory\" \"D/none\")",
            " (file-missing \"Opening directory\" \"No such file or directory\" \"D/none\")",
            " (file-missing \"Opening directory\" \"No such file or directory\" \"D/none/\")",
            " t",
            " (permission-denied \"Creating file name with prefix\" \"Permission denied\" \"D/closed/a\")",
            " (file-missing \"Creating file with prefix\" \"No such file or directory\" \"D/none/a\"))"
        )]
    );
}

#[cfg(unix)]
#[test]
fn subprocess_directory_uses_the_home_of_process_environment_like_gnu() {
    crate::test_utils::init_test_tracing();
    let src = r#"(let* ((d (file-truename (make-temp-file "x" t)))
       (process-environment (cons (concat "HOME=" d) process-environment))
       (default-directory "~/"))
  (unwind-protect
      (list
       (with-temp-buffer
         (call-process "pwd" nil t)
         (string= (buffer-string) (concat d "\n")))
       (with-temp-buffer
         (let ((p (start-process "x" (current-buffer) "pwd")))
           (set-process-sentinel p #'ignore)
           (while (accept-process-output p 1)))
         (string= (buffer-string) (concat d "\n"))))
    (delete-directory d t)))"#;
    assert_eq!(
        crate::test_utils::runtime_startup_eval_all(src),
        vec!["OK (t t)"]
    );
}

#[test]
fn file_name_concat_converts_raw_bytes_next_to_multibyte_text_like_gnu() {
    let src = r#"(mapcar
 (lambda (components)
   (let ((name (apply #'file-name-concat components)))
     (list (multibyte-string-p name) (string-to-list name))))
 (list (list "\u00f3" "a\377") (list "a\377" nil "\u00f3") (list "a\377/" "b" "\u00f3/")
       (list (string-to-multibyte "a") "b") (list (string-to-multibyte "a") "\377")
       (list "a\377" "b") (list "\u00f3" "b") (list (string-to-multibyte "\377") "\376")))"#;
    assert_eq!(
        crate::test_utils::runtime_startup_eval_one(src),
        concat!(
            "OK ((t (243 47 97 4194303)) (t (97 4194303 47 243)) (t (97 4194303 47 98 47 243 47))",
            " (nil (97 47 98)) (nil (97 47 255)) (nil (97 255 47 98)) (t (243 47 98))",
            " (t (4194303 47 4194302)))"
        )
    );
}

#[test]
fn insert_file_contents_signals_for_circular_after_insert_file_functions_like_gnu() {
    let src = r#"(let ((name (make-temp-file "circular" nil nil "text"))
      (after-insert-file-functions (list #'identity)))
  (setcdr after-insert-file-functions after-insert-file-functions)
  (unwind-protect
      (with-temp-buffer
        (condition-case err (insert-file-contents name) (error (car err))))
    (delete-file name)))"#;
    assert_eq!(
        crate::test_utils::runtime_startup_eval_one(src),
        "OK circular-list"
    );
}

#[cfg(unix)]
#[test]
fn expand_file_name_drops_the_trailing_slash_of_home_like_gnu() {
    let src = r#"(let ((default-directory "/usr/lib/"))
  (mapcar
   (lambda (home)
     (let ((process-environment (cons (concat "HOME=" home) process-environment)))
       (mapcar #'expand-file-name '("~" "~/" "~/a" "~/a/" "/:~"))))
   '("/tmp/x/" "/tmp/x" "/tmp/x//" "/" "/tmp/../y/" "//a/")))"#;
    assert_eq!(
        crate::test_utils::runtime_startup_eval_one(src),
        concat!(
            "OK ((\"/tmp/x\" \"/tmp/x/\" \"/tmp/x/a\" \"/tmp/x/a/\" \"/tmp/x\") (\"/tmp/x\" \"/tmp/x/\"",
            " \"/tmp/x/a\" \"/tmp/x/a/\" \"/tmp/x\") (\"/tmp/x\" \"/tmp/x/\" \"/tmp/x/a\" \"/tmp/x/a/\"",
            " \"/tmp/x\") (\"/\" \"//\" \"//a\" \"//a/\" \"/\") (\"/y\" \"/y/\" \"/y/a\" \"/y/a/\" \"/y\")",
            " (\"//a\" \"//a/\" \"//a/a\" \"//a/a/\" \"//a\"))"
        )
    );
}

#[cfg(unix)]
#[test]
fn verify_visited_file_modtime_hands_its_argument_to_the_handler_like_gnu() {
    let src = r#"(let* ((f (make-temp-file "x"))
       (seen nil)
       (file-name-handler-alist
        (cons (cons (concat "\\`" (regexp-quote f) "\\'")
                    (lambda (operation &rest args)
                      (when (eq operation 'verify-visited-file-modtime)
                        (push args seen))
                      (let ((inhibit-file-name-handlers '(t))
                            (file-name-handler-alist nil))
                        (apply operation args))))
              file-name-handler-alist)))
  (unwind-protect
      (with-temp-buffer
        (insert-file-contents f t)
        (rename-buffer "io-visiting")
        (verify-visited-file-modtime)
        (verify-visited-file-modtime (current-buffer))
        (prog1 (prin1-to-string (nreverse seen))
          (set-buffer-modified-p nil)))
    (delete-file f)))"#;
    assert_eq!(
        crate::test_utils::runtime_startup_eval_one(src),
        "OK \"((nil) (#<buffer io-visiting>))\""
    );
}

#[cfg(unix)]
#[test]
fn locate_file_internal_unquotes_names_and_asks_handlers_like_gnu() {
    let src = r#"(let* ((d (file-name-as-directory (file-truename (make-temp-file "x" t))))
       (quoted (concat "/:" d))
       (file-name-handler-alist
        (cons (cons "\\`/far:"
                    (lambda (operation &rest args)
                      (let* ((file-name-handler-alist nil)
                             (near (lambda (a)
                                     (if (and (stringp a) (string-prefix-p "/far:" a))
                                         (substring a 5)
                                       a)))
                             (r (apply operation (mapcar near args))))
                        (if (eq operation 'expand-file-name) (concat "/far:" r) r))))
              file-name-handler-alist))
       (strip (lambda (r) (and r (string-replace d "D/" r)))))
  (unwind-protect
      (progn
        (write-region "" nil (concat d "a.el") nil 0)
        (list
         (mapcar
          (lambda (predicate)
            (let ((default-directory quoted))
              (list
               (funcall strip (locate-file-internal "a" nil '("" ".el") predicate))
               (funcall strip (locate-file-internal "a" '(nil) '("" ".el") predicate))
               (funcall strip (locate-file-internal "a" (list d) '("" ".el") predicate))
               (funcall strip (locate-file-internal "a" (list quoted) '("" ".el") predicate))
               (funcall strip (locate-file-internal (concat quoted "a") nil '(".el") predicate))
               (funcall strip (locate-file-internal "a" (list (concat "/far:" d)) '(".el")
                                                    predicate)))))
          '(nil t 4 1 file-readable-p))
         (funcall strip (locate-file-internal (concat d "../" (file-name-nondirectory
                                                               (directory-file-name d))
                                                      "/a.el")
                                              (list d)))
         (string= (locate-file-internal (concat d "./a.el") nil) (concat d "./a.el"))))
    (delete-directory d t)))"#;
    assert_eq!(
        crate::test_utils::runtime_startup_eval_one(src),
        concat!(
            "OK (((\"D/a.el\" \"D/a.el\" \"D/a.el\" \"D/a.el\" \"D/a.el\" \"/far:D/a.el\") (\"D/a.el\"",
            " \"D/a.el\" \"D/a.el\" \"D/a.el\" \"D/a.el\" \"/far:D/a.el\") (\"D/a.el\" \"D/a.el\"",
            " \"D/a.el\" \"D/a.el\" \"D/a.el\" nil) (nil nil nil nil nil nil) (\"D/a.el\" \"D/a.el\"",
            " \"D/a.el\" \"D/a.el\" \"D/a.el\" \"/far:D/a.el\")) \"D/a.el\" t)"
        )
    );
}

/// Values of GNU Emacs 31.2.
#[test]
fn insert_file_contents_refuses_to_visit_or_replace_with_a_device() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(with-temp-buffer
          (insert "abc")
          (let ((try (lambda (&rest args)
                       (condition-case err
                           (progn (apply #'insert-file-contents "/dev/null" args)
                                  (buffer-string))
                         (error (cadr err))))))
            (list (funcall try)
                  (funcall try nil nil nil t)
                  (funcall try nil 1)
                  (funcall try nil 0 0 t)
                  (funcall try nil nil 5)
                  (funcall try nil nil nil 'if-regular)
                  (funcall try t)
                  buffer-file-name
                  (funcall try t nil nil 'if-regular))))"#,
    );
    assert_eq!(
        result,
        "OK (\"abc\" \"not a regular file\" \
         \"can use a start position only in a regular file\" \"not a regular file\" \
         \"abc\" \"\" \"not a regular file\" nil \"not a regular file\")"
    );
}

/// Values of GNU Emacs 31.2.
#[test]
fn write_region_starts_a_new_file_at_the_given_offset() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(let ((file (make-temp-name (expand-file-name "excl" temporary-file-directory))))
          (unwind-protect
              (list
               (progn
                 (write-region "ZZ" nil file 1 'quiet nil 'excl)
                 (with-temp-buffer
                   (insert-file-contents-literally file)
                   (append (buffer-string) nil)))
               (condition-case err
                   (write-region "YY" nil file 1 'quiet nil 'excl)
                 (error (car err))))
            (delete-file file)))"#,
    );
    assert_eq!(result, "OK ((0 90 90) file-already-exists)");
}

/// Values of GNU Emacs 31.2.
#[test]
fn delete_file_internal_says_that_it_removes_the_name() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(let ((dir (make-temp-file "dir" t)))
          (unwind-protect
              (condition-case err (delete-file-internal dir)
                (error (list (nth 0 err) (nth 1 err) (equal (nth 3 err) dir))))
            (delete-directory dir)))"#,
    );
    assert_eq!(result, "OK (file-error \"Removing old name\" t)");
}

/// Values of GNU Emacs 31.2.
#[cfg(unix)]
#[test]
fn reading_and_writing_a_fifo_waits_for_the_other_end() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(let* ((dir (make-temp-file "fifo" t))
               (fifo (expand-file-name "f" dir))
               (out (expand-file-name "out" dir)))
          (unwind-protect
              (progn
                (call-process "mkfifo" nil nil nil fifo)
                (list
                 (with-temp-buffer
                   (call-process "sh" nil 0 nil "-c"
                                 (format "sleep 0.2; exec > %s; printf ab; sleep 0.2; printf cd"
                                         fifo))
                   (insert "x")
                   (list (cdr (insert-file-contents fifo)) (buffer-string)))
                 (progn
                   (call-process "sh" nil 0 nil "-c"
                                 (format "sleep 0.2; (sleep 0.2; cat) < %s > %s; mv %s %s2"
                                         fifo out out out))
                   (write-region (make-string 200000 ?a) nil fifo nil 'quiet)
                   (while (not (file-exists-p (concat out "2")))
                     (sleep-for 0.02))
                   (file-attribute-size (file-attributes (concat out "2"))))))
            (delete-directory dir t)))"#,
    );
    assert_eq!(result, "OK (((4) \"xabcd\") 200000)");
}

#[cfg(unix)]
#[test]
fn a_quit_ends_the_wait_for_the_other_end_of_a_fifo() {
    crate::test_utils::init_test_tracing();
    let dir = scratch_dir();
    let fifo = dir.path().join("fifo");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .is_ok_and(|status| status.success())
    );
    let mut ev = crate::emacs_core::eval_hook_installers::new_context();
    for form in [
        "(condition-case nil (insert-file-contents FIFO) (quit 'quit))",
        "(condition-case nil (write-region \"a\" nil FIFO nil 'quiet) (quit 'quit))",
    ] {
        let quit = ev.quit_requested.clone();
        let typist = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            quit.request();
        });
        let form = form.replace("FIFO", &format!("{:?}", fifo.display().to_string()));
        let value = ev.eval_str(&form).expect("the quit is handled");
        typist.join().expect("the quit was requested");
        assert_eq!(value, Value::symbol("quit"));
    }
}

#[test]
fn a_file_name_that_needs_no_encoding_takes_no_lisp_string() {
    crate::test_utils::init_test_tracing();
    let mut ev = crate::test_utils::runtime_startup_context();
    let plain = neovm_value::heap_types::LispString::from_utf8("/x/plain");
    let accented = neovm_value::heap_types::LispString::from_utf8("/x/caf\u{e9}");
    let with_nul = neovm_value::heap_types::LispString::from_unibyte(b"/x/a\0b".to_vec());
    let consed = |ev: &mut crate::emacs_core::eval::Context| {
        ev.eval_str("strings-consed").unwrap().as_fixnum().unwrap()
    };
    // What regular Emacs calls the file for each coding system.
    for (coding, accented_bytes) in [
        ("nil", b"/x/caf\xC3\xA9".as_slice()),
        ("'utf-8-unix", b"/x/caf\xC3\xA9"),
        ("'utf-8-dos", b"/x/caf\xC3\xA9"),
        ("'iso-latin-1-unix", b"/x/caf\xE9"),
    ] {
        ev.eval_str(&format!(
            "(setq file-name-coding-system {coding} default-file-name-coding-system nil)"
        ))
        .unwrap();
        let path = |ev: &mut crate::emacs_core::eval::Context,
                    name: &neovm_value::heap_types::LispString| {
            let encoded = encode_file_name_lisp(ev, name).unwrap();
            assert_eq!(
                encode_file_path(ev, name)
                    .unwrap()
                    .as_os_str()
                    .as_encoded_bytes(),
                encoded.as_bytes()
            );
            encoded.as_bytes().to_vec()
        };
        assert_eq!(path(&mut ev, &accented), accented_bytes, "{coding}");
        let before = consed(&mut ev);
        for _ in 0..50 {
            assert_eq!(path(&mut ev, &plain), b"/x/plain", "{coding}");
        }
        assert!(consed(&mut ev) - before < 10, "{coding}");
        assert!(encode_file_path(&mut ev, &with_nul).is_err(), "{coding}");
    }
    ev.eval_str("(setq file-name-coding-system 'utf-16le-unix)")
        .unwrap();
    assert!(encode_file_path(&mut ev, &plain).is_err());
}
