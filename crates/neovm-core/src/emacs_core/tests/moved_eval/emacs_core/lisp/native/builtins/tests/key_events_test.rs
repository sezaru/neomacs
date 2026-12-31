//! Which events `define-key', `lookup-key' and `key-description' accept.
//! The values are those of Emacs 31.2.

use crate::test_utils::runtime_startup_eval_one;

const PROGRAM: &str = r##"
(eval '(progn
(defvar lines nil)
(defmacro key--line (form)
  `(push (format "%S => %S" ',form (condition-case err ,form (error (list 'error err)))) lines))
(let ((m (make-sparse-keymap)))
  (key--line (progn (define-key m (vector (make-symbol "zz-aa")) 'x) m))
  (key--line (eq (caadr m) (intern-soft "zz-aa")))
  (key--line (lookup-key m [zz-aa]))
  (key--line (lookup-key m (vector (make-symbol "zz-aa"))))
  (key--line (progn (define-key m (vector (make-symbol "zz-aa")) nil) m))
  (key--line (progn (define-key m (vector (make-symbol "S-C-zz-aa")) 'y) m))
  (key--line (eq (caadr m) (intern-soft "C-S-zz-aa")))
  (key--line (progn (define-key m (vector (make-symbol "menu-bar") (make-symbol "file"))
                      '("File" . foo))
                    m))
  (key--line (lookup-key m [menu-bar file]))
  (key--line (progn (define-key m (vector (make-symbol "t")) 'default) (lookup-key m [zz-zz] t)))
  (key--line (progn (define-key m [remap] nil)
                    (define-key m (vector (make-symbol "remap") (make-symbol "backward-char")) 'z)
                    (lookup-key m [remap backward-char])))
  (key--line (progn (lookup-key m (vector (make-symbol "zz-bb"))) (intern-soft "zz-bb")))
  (key--line (progn (lookup-key m [M-C-zz-cc]) (intern-soft "C-M-zz-cc")))
  (key--line (event-convert-list (list 'control 'meta (make-symbol "zz-dd"))))
  (key--line (intern-soft "C-M-zz-dd")))
(let ((m (make-sparse-keymap)) (item (list 'menu-item "x" 'foo)) (labelled (cons "x" 'foo))
      (plain (list 'a "x")))
  (define-key m [i] item)
  (define-key m [l] labelled)
  (define-key m [p] plain)
  (key--line (list (eq item (cdr (assq 'i (cdr m)))) (eq (cdr item) (cddr (assq 'i (cdr m))))
                   (eq labelled (cdr (assq 'l (cdr m)))) (eq plain (cdr (assq 'p (cdr m)))))))
(dolist (key '([1.5] ["xx" ?a] [(1 . 2) ?a] [(?a . foo)] [(?a . "x")] [[1]] [("x" 1)] [(1.5 1)]
               [((1) 2)] [RET] [C-RET] [DEL] [SPC] [M-C-SPC] [ESC] [LFD] [TAB] [S-s-TAB] [xRET]
               [x-RET] [(mouse-1 1)] [(foo bar)] [(mouse-1 (1 2)) (foo 2.0)] [(keymap)]
               [(keymap (x))] [C-keymap] 5 (1 2) x [help-echo] [(help-echo a b)] [(nil a)]
               [(control)] [(control t)] [(control ?A)] [(control ??)] [(control ?\[)] [(shift ?z)]
               [(up ?z)] [(meta control 200)] [(control nil)] [-134217631] [-1] [?a -134217631]))
  (let ((m (make-sparse-keymap)))
    (push (format "%S: %S %S %S %S" key
                  (condition-case err (progn (define-key m key 'x) m) (error err))
                  (condition-case err (lookup-key m key) (error err))
                  (condition-case err (key-description key) (error err))
                  (and (vectorp key)
                       (condition-case err (single-key-description (aref key 0)) (error err))))
          lines)))
(dolist (description '((control meta 1.5) (a b) (a . 7) (control b . 7) (nil b) (control) nil 5
                       (H t) (C nil) (double control "x") (down click mouse-1) (up down drag S-foo)
                       (control ?@) (control ?_) (control ?~) (control ?1) (control 127) (control 1)
                       (A C H M S s click double triple up down drag mouse-1)))
  (push (format "%S: %S" description
                (condition-case err (event-convert-list description) (error err)))
        lines))
(key--line (define-key (make-sparse-keymap) [?a] [(control ?b) (a b)]))
(key--line (define-key (make-sparse-keymap) [?a] [(control ?b) ?a (meta f1)]))
(nreverse lines)
) t)
"##;

const EXPECTED: &[&str] = &[
    r#"(progn (define-key m (vector (make-symbol "zz-aa")) 'x) m) => (keymap (zz-aa . x))"#,
    r#"(eq (caadr m) (intern-soft "zz-aa")) => t"#,
    "(lookup-key m [zz-aa]) => x",
    r#"(lookup-key m (vector (make-symbol "zz-aa"))) => x"#,
    r#"(progn (define-key m (vector (make-symbol "zz-aa")) nil) m) => (keymap (zz-aa))"#,
    r#"(progn (define-key m (vector (make-symbol "S-C-zz-aa")) 'y) m) => (keymap (C-S-zz-aa . y) (zz-aa))"#,
    r#"(eq (caadr m) (intern-soft "C-S-zz-aa")) => t"#,
    r#"(progn (define-key m (vector (make-symbol "menu-bar") (make-symbol "file")) '("File" . foo)) m) => (keymap (menu-bar keymap (file "File" . foo)) (C-S-zz-aa . y) (zz-aa))"#,
    "(lookup-key m [menu-bar file]) => foo",
    r#"(progn (define-key m (vector (make-symbol "t")) 'default) (lookup-key m [zz-zz] t)) => default"#,
    r#"(progn (define-key m [remap] nil) (define-key m (vector (make-symbol "remap") (make-symbol "backward-char")) 'z) (lookup-key m [remap backward-char])) => z"#,
    r#"(progn (lookup-key m (vector (make-symbol "zz-bb"))) (intern-soft "zz-bb")) => zz-bb"#,
    r#"(progn (lookup-key m [M-C-zz-cc]) (intern-soft "C-M-zz-cc")) => C-M-zz-cc"#,
    r#"(event-convert-list (list 'control 'meta (make-symbol "zz-dd"))) => C-M-zz-dd"#,
    r#"(intern-soft "C-M-zz-dd") => C-M-zz-dd"#,
    "(list (eq item (cdr (assq 'i (cdr m)))) (eq (cdr item) (cddr (assq 'i (cdr m)))) (eq labelled (cdr (assq 'l (cdr m)))) (eq plain (cdr (assq 'p (cdr m))))) => (nil t nil t)",
    r#"[1.5]: (wrong-type-argument stringp 1.5) (wrong-type-argument stringp 1.5) (error "KEY must be an integer, cons, symbol, or string") (error "KEY must be an integer, cons, symbol, or string")"#,
    r#"["xx" 97]: (keymap ("xx" keymap (97 . x))) x "xx a" "xx""#,
    r#"[(1 . 2) 97]: (wrong-type-argument stringp (1 . 2)) 1 "C-a..C-b a" "C-a..C-b""#,
    r#"[(97 . foo)]: (wrong-type-argument characterp foo) nil "a" "a""#,
    r#"[(97 . "x")]: (wrong-type-argument characterp "x") nil "a" "a""#,
    r#"[[1]]: (wrong-type-argument stringp [1]) (wrong-type-argument stringp [1]) (error "KEY must be an integer, cons, symbol, or string") (error "KEY must be an integer, cons, symbol, or string")"#,
    r#"[("x" 1)]: (keymap ("x" . x)) x "x" "x""#,
    r#"[(1.5 1)]: (keymap (1.5 . x)) x (error "KEY must be an integer, cons, symbol, or string") (error "KEY must be an integer, cons, symbol, or string")"#,
    r#"[((1) 2)]: (wrong-type-argument characterp nil) nil (error "KEY must be an integer, cons, symbol, or string") (error "KEY must be an integer, cons, symbol, or string")"#,
    r#"[RET]: (error "To bind the key RET, use [?\\r], not [RET]") nil "<RET>" "<RET>""#,
    r#"[C-RET]: (error "To bind the key C-RET, use [?\\C-\\r], not [C-RET]") nil "C-<RET>" "C-<RET>""#,
    r#"[DEL]: (error "To bind the key DEL, use [?\\d], not [DEL]") nil "<DEL>" "<DEL>""#,
    r#"[SPC]: (error "To bind the key SPC, use [? ], not [SPC]") nil "<SPC>" "<SPC>""#,
    r#"[M-C-SPC]: (error "To bind the key C-M-SPC, use [?\\C-\\M- ], not [C-M-SPC]") nil "M-C-<SPC>" "M-C-<SPC>""#,
    r#"[ESC]: (error "To bind the key ESC, use [?\\e], not [ESC]") nil "<ESC>" "<ESC>""#,
    r#"[LFD]: (keymap (LFD . x)) x "<LFD>" "<LFD>""#,
    r#"[TAB]: (error "To bind the key TAB, use [?\\t], not [TAB]") nil "<TAB>" "<TAB>""#,
    r#"[S-s-TAB]: (error "To bind the key S-s-TAB, use [?\\S-\\s-\\t], not [S-s-TAB]") nil "S-s-<TAB>" "S-s-<TAB>""#,
    r#"[xRET]: (keymap (xRET . x)) x "<xRET>" "<xRET>""#,
    r#"[x-RET]: (keymap (x-RET . x)) x "<x-RET>" "<x-RET>""#,
    r#"[(mouse-1 1)]: (error "Two bases given in one event") (error "Two bases given in one event") (error "Two bases given in one event") (error "Two bases given in one event")"#,
    r#"[(foo bar)]: (error "Two bases given in one event") (error "Two bases given in one event") (error "Two bases given in one event") (error "Two bases given in one event")"#,
    r#"[(mouse-1 (1 2)) (foo 2.0)]: (keymap (mouse-1 keymap (foo . x))) x "<mouse-1> <foo>" "<mouse-1>""#,
    r#"[(keymap)]: (error "‘keymap’ is reserved for embedded parent maps") nil "<keymap>" "<keymap>""#,
    r#"[(keymap (x))]: (keymap (keymap . x)) nil "<keymap>" "<keymap>""#,
    r#"[C-keymap]: (keymap (C-keymap . x)) x "C-<keymap>" "C-<keymap>""#,
    "5: (wrong-type-argument arrayp 5) (wrong-type-argument arrayp 5) (wrong-type-argument sequencep 5) nil",
    r#"(1 2): (wrong-type-argument arrayp (1 2)) (wrong-type-argument arrayp (1 2)) "C-a C-b" nil"#,
    "x: (wrong-type-argument arrayp x) (wrong-type-argument arrayp x) (wrong-type-argument sequencep x) nil",
    r#"[help-echo]: (keymap (help-echo . x)) x "<help-echo>" "<help-echo>""#,
    r#"[(help-echo a b)]: (keymap (help-echo . x)) x "<help-echo>" "<help-echo>""#,
    r#"[(nil a)]: (keymap (97 . x)) x "a" "a""#,
    r#"[(control)]: (keymap (control . x)) x "<control>" "<control>""#,
    r#"[(control t)]: (keymap (20 . x)) x "C-t" "C-t""#,
    r#"[(control 65)]: (keymap (33554433 . x)) x "C-S-a" "C-S-a""#,
    r#"[(control 63)]: (keymap (67108927 . x)) x "C-?" "C-?""#,
    r#"[(control 91)]: (keymap (27 . x)) x "ESC" "ESC""#,
    r#"[(shift 122)]: (keymap (90 . x)) x "Z" "Z""#,
    r#"[(up 122)]: (keymap (123 . x)) x "{" "{""#,
    r#"[(meta control 200)]: (keymap (27 keymap (67109064 . x))) x "C-M-È" "C-M-È""#,
    r#"[(control nil)]: (keymap (C-nil . x)) x "C-<nil>" "C-<nil>""#,
    r#"[-134217631]: (keymap (27 keymap (97 . x))) x "M-a" "M-a""#,
    r#"[-1]: (keymap (27 keymap (134217727 . x))) x "A-C-H-M-S-s-\377" "A-C-H-M-S-s-\377""#,
    r#"[97 -134217631]: (keymap (97 keymap (27 keymap (97 . x)))) x "a M-a" "a""#,
    r#"(control meta 1.5): (error "Invalid base event")"#,
    r#"(a b): (error "Two bases given in one event")"#,
    "(a . 7): 97",
    "(control b . 7): 2",
    "(nil b): 98",
    "(control): control",
    "nil: nil",
    "5: nil",
    "(H t): 16777332",
    "(C nil): C-nil",
    r#"(double control "x"): (error "Invalid base event")"#,
    "(down click mouse-1): down-mouse-1",
    "(up down drag S-foo): up-down-drag-S-foo",
    "(control 64): 0",
    "(control 95): 31",
    "(control 126): 67108990",
    "(control 49): 67108913",
    "(control 127): 67108991",
    "(control 1): 1",
    "(A C H M S s click double triple up down drag mouse-1): A-C-H-M-S-s-double-triple-up-down-drag-mouse-1",
    r#"(define-key (make-sparse-keymap) [97] [(control 98) (a b)]) => (error (error "Two bases given in one event"))"#,
    "(define-key (make-sparse-keymap) [97] [(control 98) 97 (meta f1)]) => [2 97 M-f1]",
];

#[test]
fn define_key_reads_events_like_emacs() {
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
