use crate::emacs_core::eval::Context;

/// The keys that `eq` can decide and those that need `eql` or `equal`, on
/// proper, dotted and circular lists.
#[test]
fn lookups_agree_with_gnu_for_every_kind_of_key() {
    let mut ctx = Context::new(crate::test_utils::unit_runtime());
    let result = ctx
        .eval_str(
            r#"(let* ((big (ash 1 80)) (sp (position-symbol 'b 7))
                 (alist (list '(a . 1) (cons big 2) (cons 1.5 3) 'junk (cons sp 4)
                              '("s" . 5) '(b . 6)))
                 (keys (mapcar #'car-safe alist))
                 (circular (list 1 2 3))
                 (circular-alist (list '(a) '(b)))
                 (look (lambda (key)
                         (list (cdr (assoc key alist))
                               (length (memql key keys))
                               (length (member key keys)))))
                 (failure (lambda (function key list)
                            (condition-case failure (funcall function key list)
                              (circular-list 'circular)
                              (error failure)))))
            (setcdr (cdr (cdr circular)) circular)
            (setcdr (cdr circular-alist) circular-alist)
            (list (mapcar look (list 'b (ash 1 80) 1.5 (concat "s") nil 7))
                  (let ((symbols-with-pos-enabled t)) (mapcar look (list 'b sp)))
                  (funcall look sp)
                  (funcall failure #'assoc 'z '((a . 1) . b))
                  (funcall failure #'assoc 'a 5)
                  (funcall failure #'memql 'z '(a b . c))
                  (funcall failure #'memql 1.5 '(a b . c))
                  (funcall failure #'member 'z '(a b . c))
                  (funcall failure #'member 9 7)
                  (funcall failure #'memql 'z circular)
                  (funcall failure #'member 'z circular)
                  (funcall failure #'assoc 'z circular-alist)))"#,
        )
        .expect("list lookups");
    assert_eq!(
        crate::emacs_core::print::print_value(&result),
        "(((6 1 1) (2 6 6) (3 5 5) (5 0 2) (nil 4 4) (nil 0 0)) \
         ((4 3 3) (4 3 3)) (4 3 3) \
         (wrong-type-argument listp ((a . 1) . b)) (wrong-type-argument listp 5) \
         (wrong-type-argument listp (a b . c)) (wrong-type-argument listp (a b . c)) \
         (wrong-type-argument listp (a b . c)) (wrong-type-argument listp 7) \
         circular circular circular)"
    );
}
