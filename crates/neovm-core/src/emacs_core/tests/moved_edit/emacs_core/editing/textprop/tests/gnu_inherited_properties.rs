//! What `insert-and-inherit` and self-insertion take from the neighbouring text.

#[test]
fn typing_into_text_with_properties_extends_one_undo_entry() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(with-temp-buffer
  (buffer-enable-undo)
  (insert (propertize "abc def" 'face 'bold 'fontified t))
  (undo-boundary)
  (goto-char 4)
  (dotimes (i 5)
    (setq last-command-event (+ ?p i))
    (self-insert-command 1))
  (list (buffer-string) buffer-undo-list))"#,
    );
    assert_eq!(
        result,
        r#"OK (#("abcpqrst def" 0 12 (face bold fontified t)) ((4 . 9) 8 nil (1 . 8) (t . 0)))"#
    );
}

#[test]
fn inherited_properties_follow_gnu_stickiness() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(mapcar (lambda (c)
      (with-temp-buffer
        (let ((text-property-default-nonsticky (append (nth 3 c) text-property-default-nonsticky)))
          (insert (apply #'propertize "ab" (nth 0 c)) (apply #'propertize "cd" (nth 1 c)))
          (when (nth 4 c) (narrow-to-region 3 5))
          (goto-char (nth 2 c))
          (insert-and-inherit "X")
          (widen)
          (text-properties-at (nth 2 c)))))
    '(((face bold) nil 3 nil t)
      ((face bold) nil 3 nil nil)
      (nil (face bold front-sticky t) 3 nil t)
      (nil (face bold front-sticky yes) 3 nil nil)
      ((face bold rear-nonsticky yes) nil 2 nil nil)
      ((face bold rear-nonsticky yes front-sticky yes) nil 2 nil nil)
      ((face bold front-sticky yes) nil 3 nil nil)
      ((face bold front-sticky yes foo 1) nil 2 ((foo . t)) nil)
      ((face bold front-sticky (foo) foo 1) nil 2 ((foo . t)) nil)
      ((face bold foo 1) nil 2 ((foo . t)) nil)
      ((face bold rear-nonsticky (face) foo 1) (foo 2 bar 3 front-sticky (foo bar)) 3 nil nil)))"#,
    );
    assert_eq!(
        result,
        r#"OK ((face bold) (face bold) (front-sticky (face) face bold) (front-sticky (face) face bold) nil (front-sticky (face) rear-nonsticky (face) face bold) (front-sticky (face) face bold) (face bold front-sticky yes foo 1) (face bold front-sticky (foo) foo 1) (face bold) (front-sticky (bar) foo 1 bar 3))"#
    );
}
