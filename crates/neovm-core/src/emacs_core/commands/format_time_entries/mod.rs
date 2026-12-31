//! `format-time-string` (GNU `timefns.c`), a core-side Lisp entry.
//!
//! The strftime engine and its argument helpers are text-layer code; this
//! entry stays in core because it binds the zone unit through
//! `timefns::zone_offset_name_for_time` (the peer T2 ruling keeps the zone
//! helper in core). It calls the text engine downward; the registered subr's
//! name, arity and module_path are unchanged (the declaration site stays in
//! `subrs/mod.rs`).

use crate::emacs_core::eval::Context;
use crate::emacs_core::format::{
    TimeToFormat, format_time, locale_conversion, unix_to_broken_down,
};
use crate::emacs_core::timefns::zone_offset_name_for_time;
use neovm_text::encoding::{decode_system_message_in_context, encode_system_message_in_context};
use neovm_value::error::{EvalResult, LispCondition, expect_min_args, signal};
use neovm_value::value::*;

/// Format TIME like C `strftime`, in the locale `system-time-locale` names.
/// The conversion works on bytes in `locale-coding-system`, which is why a
/// field width counts bytes and why the result is a decoded string.
pub(crate) fn builtin_format_time_string_in_context(
    ctx: &mut Context,
    args: &[Value],
) -> EvalResult {
    expect_min_args("format-time-string", &args, 1)?;
    if args.len() > 3 {
        return Err(signal(
            LispCondition::WrongNumberOfArguments,
            vec![
                Value::symbol("format-time-string"),
                Value::fixnum(args.len() as i64),
            ],
        ));
    }

    let time = args.get(1).copied().unwrap_or(Value::NIL);
    let (timestamp, nanos) = neovm_value::time_core::time_value_seconds_and_nanos(&time)?;
    if !args[0].is_string() {
        return Err(signal(
            LispCondition::WrongTypeArgument,
            vec![Value::symbol("stringp"), args[0]],
        ));
    }
    let format = encode_system_message_in_context(ctx, args[0])?;
    let format = format
        .as_lisp_string()
        .expect("encoding a string gives a string")
        .as_bytes()
        .to_vec();

    let (offset_secs, abbreviation) = zone_offset_name_for_time(args.get(2), timestamp)?;
    let tm = unix_to_broken_down(timestamp.saturating_add(offset_secs));
    if !tm.fits_c_time() {
        return Err(signal(
            LispCondition::Error,
            vec![Value::string("Specified time is not representable")],
        ));
    }
    let locale = ctx.visible_variable_value_or_nil("system-time-locale");
    let locale = locale.as_lisp_string().map(|name| name.as_bytes());
    let time = TimeToFormat {
        local: &tm,
        seconds: timestamp,
        nanos,
        zone_offset: offset_secs,
        zone_name: abbreviation.as_bytes(),
    };
    let formatted = format_time(&format, &time, &|modifier, conversion| {
        locale_conversion(locale, &time, modifier, conversion)
    })
    .ok_or_else(|| {
        signal(
            LispCondition::Error,
            vec![Value::string("Invalid time specification")],
        )
    })?;
    decode_system_message_in_context(ctx, &formatted)
}
