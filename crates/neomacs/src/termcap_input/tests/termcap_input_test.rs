use super::super::terminal_capabilities::{
    FlagCapability, StringCapability, TerminalCapabilityDatabase,
};
use super::{function_keys, numbered_function_key_capability};

#[test]
fn numbered_function_key_capabilities_match_gnu_ranges() {
    assert_eq!(numbered_function_key_capability(10), None);
    assert_eq!(numbered_function_key_capability(11).as_deref(), Some("F1"));
    assert_eq!(numbered_function_key_capability(19).as_deref(), Some("F9"));
    assert_eq!(numbered_function_key_capability(20).as_deref(), Some("FA"));
    assert_eq!(numbered_function_key_capability(45).as_deref(), Some("FZ"));
    assert_eq!(numbered_function_key_capability(46).as_deref(), Some("Fa"));
    assert_eq!(numbered_function_key_capability(63).as_deref(), Some("Fr"));
    assert_eq!(numbered_function_key_capability(64), None);
}

struct KeysOfTmux;

impl TerminalCapabilityDatabase for KeysOfTmux {
    fn get_string(&mut self, cap: StringCapability<'_>) -> Option<Vec<u8>> {
        let sequence: &[u8] = match cap {
            StringCapability::Termcap("ku") => b"\x1bOA",
            StringCapability::Termcap("kI") => b"\x1b[2~",
            StringCapability::Termcap("kD") => b"\x1b[3~",
            _ => return None,
        };
        Some(sequence.to_vec())
    }

    fn get_termcap_number(&mut self, _cap: &str) -> Option<i32> {
        None
    }

    fn get_flag(&mut self, _cap: FlagCapability<'_>) -> bool {
        false
    }
}

/// With `delete` the key would be translated to DEL and delete backwards.
#[test]
fn the_keys_keep_the_names_of_the_terminal_description() {
    let mut eval = neovm_core::emacs_core::eval_hook_installers::new_context();
    eval.define_terminal_function_keys(eval.current_kboard(), &function_keys(&mut KeysOfTmux));
    let keys = eval
        .eval_str(
            r#"(prin1-to-string
                (mapcar (lambda (keys) (lookup-key input-decode-map keys))
                        '("\e[3~" "\e[2~" "\eOA" "\e[A")))"#,
        )
        .expect("keys");
    assert_eq!(
        keys.as_utf8_str(),
        Some("([deletechar] [insertchar] [up] nil)")
    );
}
