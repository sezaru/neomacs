//! `dbus-message-internal` — GNU `Fdbus_message_internal`.

use std::ffi::CString;

use dbus::Message;
use dbus::arg::IterAppend;
use dbus::strings::{BusName, ErrorName};

use neovm_eval::emacs_core::eval::Context;
use neovm_value::error::{Flow, LispCondition, expect_min_args, signal};
use neovm_value::value::Value;

use super::connection::{self, BusKey, dbus_error, dbus_error_with_arg};
use super::types::{append_arg, is_type_keyword, object_to_arg_type};

pub(super) fn message_internal(ctx: &mut Context, args: &[Value]) -> Result<Value, Flow> {
    expect_min_args("dbus-message-internal", args, 4)?;
    // GNU `Fdbus_message_internal` (`src/dbusbind.c:1373-1376`):
    // `CHECK_FIXNAT (message_type)` signals `wholenump` for non-fixnum or
    // negative values, then `XD_SIGNAL2 ("Invalid message type", message_type)`.
    let Some(mtype) = args[0].as_fixnum().filter(|&n| n >= 0) else {
        return Err(signal(
            LispCondition::WrongTypeArgument,
            vec![Value::symbol("wholenump"), args[0]],
        ));
    };
    if !(0..=4).contains(&mtype) {
        return Err(dbus_error_with_arg("Invalid message type", args[0]));
    }
    let bus = args[1];
    let key = BusKey::from_lisp(bus, false, ctx.symbol_mode())?;
    let service = args[2];

    let (path, interface, member, serial, error_name, handler, mut count) = match mtype {
        1 | 4 => {
            if args.len() < 6 {
                return Err(signal(
                    LispCondition::WrongNumberOfArguments,
                    vec![
                        Value::symbol("dbus-message-internal"),
                        Value::fixnum(args.len() as i64),
                    ],
                ));
            }
            let handler = if mtype == 1 {
                if args.len() < 7 {
                    return Err(signal(
                        LispCondition::WrongNumberOfArguments,
                        vec![
                            Value::symbol("dbus-message-internal"),
                            Value::fixnum(args.len() as i64),
                        ],
                    ));
                }
                args[6]
            } else {
                Value::NIL
            };
            (
                args[3],
                args[4],
                args[5],
                0u32,
                Value::NIL,
                handler,
                if mtype == 1 { 7 } else { 6 },
            )
        }
        2 | 3 => {
            let min_args = if mtype == 3 { 5 } else { 4 };
            if args.len() < min_args {
                return Err(signal(
                    LispCondition::WrongNumberOfArguments,
                    vec![
                        Value::symbol("dbus-message-internal"),
                        Value::fixnum(args.len() as i64),
                    ],
                ));
            }
            let serial = args[3].as_fixnum().unwrap_or(0) as u32;
            let error_name = if mtype == 3 { args[4] } else { Value::NIL };
            (
                Value::NIL,
                Value::NIL,
                Value::NIL,
                serial,
                error_name,
                Value::NIL,
                min_args,
            )
        }
        _ => (
            Value::NIL,
            Value::NIL,
            Value::NIL,
            0,
            Value::NIL,
            Value::NIL,
            3,
        ),
    };

    if mtype == 0 {
        while count < args.len() {
            let dtype = object_to_arg_type(args[count])?;
            if count + 1 < args.len() && is_type_keyword(args[count]) {
                count += 1;
            }
            let _ = dtype;
            count += 1;
        }
        return Ok(Value::T);
    }

    // The text of an error is a part of its creation.
    let mut error_text = None;
    if mtype == 3 {
        let typed = usize::from(args.get(count) == Some(&Value::keyword_by_name(":string")));
        if let Some(text) = args.get(count + typed).and_then(|text| text.as_utf8_str()) {
            error_text = Some(text.to_owned());
            count += typed + 1;
        }
    }

    let mut message = build_message(
        mtype, service, path, interface, member, serial, error_name, error_text,
    )?;

    while count + 1 < args.len()
        && (args[count] == Value::keyword_by_name(":timeout")
            || args[count] == Value::keyword_by_name(":authorizable")
            || args[count] == Value::keyword_by_name(":keep-fd"))
    {
        if args[count] == Value::keyword_by_name(":keep-fd") {
            count += 1;
        } else {
            count += 2;
        }
    }

    {
        let mut iter = IterAppend::new(&mut message);
        while count < args.len() {
            let dtype = object_to_arg_type(args[count])?;
            let value = if count + 1 < args.len() && is_type_keyword(args[count]) {
                count += 1;
                args[count]
            } else {
                args[count]
            };
            append_arg(&mut iter, dtype, value)?;
            count += 1;
        }
    }

    if mtype == 0 {
        return Ok(Value::T);
    }

    let serial = connection::with_channel(&key, bus, |channel| {
        let serial = dbus::channel::Channel::send(channel, message)
            .map_err(|()| dbus_error("Cannot send message"))?;
        channel.flush();
        Ok(serial)
    })?;

    if handler.is_nil() {
        return Ok(Value::NIL);
    }

    let key_lisp = Value::list(vec![
        Value::keyword_by_name(":serial"),
        key.to_lisp(),
        Value::fixnum(serial as i64),
    ]);
    if let Some(table) = ctx.builtin_var_value_by_name("dbus-registered-objects-table") {
        neovm_eval::emacs_core::builtins::builtin_puthash(&[key_lisp, handler, table])?;
    }
    Ok(key_lisp)
}

#[allow(clippy::too_many_arguments)]
fn build_message(
    mtype: i64,
    service: Value,
    path: Value,
    interface: Value,
    member: Value,
    serial: u32,
    error_name: Value,
    error_text: Option<String>,
) -> Result<Message, Flow> {
    let dest = optional_string(service)?;
    let message = match mtype {
        1 => Message::new_method_call(
            dest.as_deref().unwrap_or("org.freedesktop.DBus"),
            require_string(path)?,
            require_string(interface)?,
            require_string(member)?,
        )
        .map_err(|err| dbus_error(&err))?,
        4 => {
            let mut signal = Message::new_signal(
                require_string(path)?,
                require_string(interface)?,
                require_string(member)?,
            )
            .map_err(|err| dbus_error(&err))?;
            signal.set_destination(bus_name(dest)?);
            signal
        }
        2 | 3 => {
            let unable = || dbus_error("Unable to create a return message");
            if serial == 0 {
                return Err(unable());
            }
            // libdbus makes a reply only out of the call that it answers.
            let mut call = Message::new_method_call("a.a", "/", "a.a", "a")
                .map_err(|error| dbus_error(&error))?;
            call.set_serial(serial);
            let mut reply = if mtype == 2 {
                call.method_return()
            } else {
                let name = ErrorName::new(require_string(error_name)?)
                    .map_err(|error| dbus_error(&error))?;
                let text = CString::new(error_text.unwrap_or_default()).map_err(|_| unable())?;
                call.error(&name, &text)
            };
            reply.set_destination(bus_name(dest)?);
            reply
        }
        _ => return Err(dbus_error("Invalid message type")),
    };
    Ok(message)
}

fn bus_name(name: Option<String>) -> Result<Option<BusName<'static>>, Flow> {
    name.map(BusName::new)
        .transpose()
        .map_err(|error| dbus_error(&error))
}

fn require_string(value: Value) -> Result<String, Flow> {
    value.as_utf8_str().map(str::to_owned).ok_or_else(|| {
        signal(
            LispCondition::WrongTypeArgument,
            vec![Value::symbol("stringp"), value],
        )
    })
}

fn optional_string(value: Value) -> Result<Option<String>, Flow> {
    if value.is_nil() {
        Ok(None)
    } else {
        require_string(value).map(Some)
    }
}
