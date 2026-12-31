//! What a window remembers of a buffer that is buried, quit or killed.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(defun name (x) (cond ((bufferp x) (or (buffer-name x) 'killed)) ((windowp x) 'window) ((consp x) (list (name (car x)))) (t x)))
(defun qr (p) (let ((q (window-parameter nil p))) (and q (list (car q) (name (nth 1 q)) (name (nth 3 q))))))
(defun st (what) (push (format "%S" (list what (buffer-name (window-buffer)) (mapcar (lambda (e) (name (car e))) (window-prev-buffers)) (mapcar #'name (window-next-buffers)) (qr 'quit-restore) (qr 'quit-restore-prev))) lines))
(let ((a (get-buffer-create "A")) (b (get-buffer-create "B")) (c (get-buffer-create "C")))
 (st 'start)
 (switch-to-buffer a) (st 'a)
 (pop-to-buffer-same-window b) (st 'b)
 (switch-to-buffer a) (st 'a)
 (bury-buffer) (st 'bury)
 (quit-window) (st 'quit)
 (switch-to-buffer c) (st 'c)
 (switch-to-buffer b) (st 'b)
 (kill-buffer c) (st 'kill-c)
 (set-window-parameter nil 'quit-restore (list 'other (list a 1 1 20) nil b))
 (set-window-parameter nil 'quit-restore-prev (list 'other (list b 1 1 20) nil a))
 (window-discard-buffer-from-window a (selected-window)) (st 'discard-a)
 (window-discard-buffer-from-window a (selected-window) t) (st 'discard-all-a)
 (set-window-parameter nil 'quit-restore (list 'other (list a 1 1 20) nil b))
 (set-window-parameter nil 'quit-restore-prev (list 'other (list (get-buffer "*scratch*") 1 1 20) nil (get-buffer "*scratch*")))
 (window-discard-buffer-from-window b (selected-window) t) (st 'discard-all-b))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    r#"(start "*scratch*" nil nil nil nil)"#,
    r#"(a "A" ("*scratch*") nil (other ("*scratch*") "A") nil)"#,
    r#"(b "B" ("A" "*scratch*") nil (other ("*scratch*") "A") (other ("A") "B"))"#,
    r#"(a "A" ("B" "*scratch*") nil (other ("*scratch*") "A") (other ("B") "A"))"#,
    r#"(bury "B" ("*scratch*") nil nil nil)"#,
    r#"(quit "*scratch*" nil nil nil nil)"#,
    r#"(c "C" ("*scratch*") nil (other ("*scratch*") "C") nil)"#,
    r#"(b "B" ("C" "*scratch*") nil (other ("*scratch*") "C") (other ("C") "B"))"#,
    r#"(kill-c "B" ("*scratch*") nil nil nil)"#,
    r#"(discard-a "B" ("*scratch*") nil (other ("A") "B") (other ("B") "A"))"#,
    r#"(discard-all-a "B" ("*scratch*") nil nil nil)"#,
    r#"(discard-all-b "B" ("*scratch*") nil (other ("*scratch*") "*scratch*") nil)"#,
];

#[test]
fn a_buried_buffer_leaves_the_quit_restore_parameters() {
    crate::test_utils::init_test_tracing();
    let expected: Vec<_> = EXPECTED
        .iter()
        .map(|line| format!("\"{}\"", line.replace('\\', "\\\\").replace('"', "\\\"")))
        .collect();
    assert_eq!(
        runtime_startup_eval_one(PROGRAM),
        format!("OK ({})", expected.join(" "))
    );
}
