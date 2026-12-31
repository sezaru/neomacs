//! The documentation of primitives is the text of Emacs, without Rust source in it.

use crate::test_utils::runtime_startup_eval_one;

#[test]
fn documentation_of_primitives_has_no_rust_source() {
    crate::test_utils::init_test_tracing();
    assert_eq!(
        runtime_startup_eval_one(
            r##"(let (damaged)
  (mapatoms
   (lambda (symbol)
     (when (and (fboundp symbol)
                (subrp (symbol-function symbol))
                (string-match-p "#\\[\\|^ *pub " (or (documentation symbol t) "")))
       (push symbol damaged))))
  (list damaged
        (string-search "code letters do not\n use I/O to get the argument"
                       (documentation 'interactive t))))"##
        ),
        "OK (nil 603)"
    );
}
