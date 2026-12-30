//! Merging a face that `face-remapping-alist' maps to faces inheriting from it
//! (src/xfaces.c, `push_named_merge_point').

/// A face that is refused because it is already being merged must not make
/// the merge forget the faces around it.
#[test]
fn remapped_faces_that_inherit_from_each_other_merge_like_gnu() {
    let form = r#"(progn
      (defface remap-a '((t :inherit remap-b :foreground "red")) "")
      (defface remap-b '((t :background "blue" :weight bold)) "")
      (defface remap-c '((t :inherit (remap-b remap-a) :underline t)) "")
      (with-temp-buffer
        (mapcar
         (lambda (alist)
           (setq-local face-remapping-alist alist)
           (mapcar (lambda (face)
                     (let ((attrs (face-attributes-as-vector face)))
                       (list (aref attrs 9) (aref attrs 10) (aref attrs 5) (aref attrs 7))))
                   '(remap-a remap-b remap-c)))
         '(((remap-b remap-a remap-b))
           ;; A minor mode that was turned on twice.
           ((remap-b remap-a remap-a remap-b))
           ((remap-b remap-a remap-b) (remap-a remap-b remap-a))
           ((remap-b remap-c remap-b) (remap-c remap-a remap-c) (remap-a remap-b remap-a))))))"#;
    assert_eq!(
        crate::test_utils::runtime_startup_eval_one(form),
        concat!(
            r#"OK ((("red" unspecified unspecified unspecified) ("red" "blue" bold unspecified) ("red" "blue" bold t))"#,
            r#" (("red" unspecified unspecified unspecified) ("red" "blue" bold unspecified) ("red" "blue" bold t))"#,
            r#" (("red" "blue" bold unspecified) ("red" "blue" bold unspecified) ("red" "blue" bold t))"#,
            r#" (("red" "blue" bold t) ("red" "blue" bold t) ("red" "blue" bold t)))"#,
        )
    );
}
