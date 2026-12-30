//! Undo restoration asked of the loaded runtime image.
//!
//! `runtime_startup_eval_one` is minted in core. The Myers-diff and
//! minimal-runtime rows stay in eval. Assertions are unchanged.

use crate::test_utils::runtime_startup_eval_one;

fn replace_region_contents_undo_source(orig: &str, new: &str, form: &str) -> String {
    format!(
        r#"(with-temp-buffer
              (insert {orig})
              (setq buffer-undo-list nil)
              (let ((temp (with-current-buffer (generate-new-buffer " *r*")
                            (insert {new}) (current-buffer))))
                (replace-region-contents (point-min) (point-max)
                                         (lambda (&rest _) temp)))
              {form})"#
    )
}

#[test]
fn replace_region_contents_undo_restores_the_original_text() {
    // DIVERGENCES.md 47 (data-loss class): undoing a `replace-region-contents`
    // whose Myers diff produces two adjacent insertion runs used to give back
    // "grmet" -- neither the original nor the replacement.  GNU restores
    // "greet" exactly.  The other rows are the single-hunk shapes that already
    // worked and must stay working.
    for (orig, new) in [
        (r#""greet""#, r#""welcome""#),
        (r#""abc""#, r#""xyz""#),
        (r#""abcde""#, r#""aZcYe""#),
        (r#""abcde""#, r#""aZZcYYe""#),
        (r#""abc""#, r#""aXbYc""#),
    ] {
        // Replaying the records is lisp/simple.el's `primitive-undo', which
        // has no Rust implementation (GNU has no C one either), so this row
        // is asked of the loaded runtime rather than of a bare evaluator.
        let restored = runtime_startup_eval_one(&replace_region_contents_undo_source(
            orig,
            new,
            "(progn (primitive-undo 1 buffer-undo-list) (buffer-string))",
        ));
        assert_eq!(restored, format!("OK {orig}"), "undoing {orig} -> {new}");
    }
}

#[test]
fn replace_region_contents_in_unibyte_text_compares_bytes() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(let (r)
  (dolist (c '(("hello world\303\237 \nab cd" 12 20 "ab\ncd")
               ("hello world\303\237 \nab cd" 12 18 "ab\303\ncd")
               ("x\303\251\303\250y" 2 6 "\303\250\303\251")
               ("x\303\251y" 1 5 "\303y\251")))
    (with-temp-buffer
      (set-buffer-multibyte nil)
      (insert (car c))
      (apply #'replace-region-contents (cdr c))
      (push (buffer-string) r)))
  (nreverse r))"#,
    );
    assert_eq!(
        result,
        r#"OK ("hello worldab
cdd" "hello worldab\303
cd cd" "x\303\250\303\251y" "\303y\251")"#
    );
}
