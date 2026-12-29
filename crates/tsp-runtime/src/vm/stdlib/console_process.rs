use super::*;

pub fn promise_builtin(name: &str, args: &[VmValue]) -> VmValue {
    crate::vm::async_rt::promise_builtin(name, args)
}

pub fn timers_builtin(name: &str, args: &[VmValue]) -> VmValue {
    crate::vm::async_rt::timers_builtin(name, args)
}
pub fn console_info(args: &[VmValue]) -> VmValue {
    println!(
        "{}",
        args.iter()
            .map(|v| display_text(&crate::vm::primitive::value_to_string(*v)))
            .collect::<Vec<_>>()
            .join(" ")
    );
    let _ = process::flush_stdout();
    VmValue::undefined()
}
pub fn console_error(args: &[VmValue]) -> VmValue {
    eprintln!(
        "{}",
        args.iter()
            .map(|v| display_text(&crate::vm::primitive::value_to_string(*v)))
            .collect::<Vec<_>>()
            .join(" ")
    );
    let _ = process::flush_stderr();
    VmValue::undefined()
}

fn display_text(bytes: &[u8]) -> String {
    crate::core::wtf8::decode(bytes)
        .into_iter()
        .map(|unit| match unit {
            crate::core::wtf8::CodeUnit::Scalar(value) => value,
            crate::core::wtf8::CodeUnit::Surrogate(_) => '\u{FFFD}',
        })
        .collect()
}
pub fn console_call(name: &str, args: &[VmValue]) -> VmValue {
    if name.ends_with("error") {
        console_error(args)
    } else {
        console_info(args)
    }
}
pub fn process_call(name: &str, args: &[VmValue]) -> VmValue {
    match name {
        "Process.getArguments" | "Process.args" => {
            PROGRAM_ARGS.with(|a| crate::vm::array::array_new(&a.borrow()))
        }
        "Process.getEnvironmentVariable" => process::environment(&String::from_utf8_lossy(
            &string_bytes(string_arg(args, 0, "environment name"), "String"),
        ))
        .map_or_else(VmValue::undefined, |v| {
            crate::vm::primitive::str_from_str(&v)
        }),
        "Process.getCurrentWorkingDirectory" | "Process.cwd" => process::current_dir().map_or_else(
            |_| trap("working directory is unavailable"),
            |p| crate::vm::primitive::str_from_str(&p.to_string_lossy()),
        ),
        "Process.exit" => process::exit(args.first().and_then(|v| v.as_int()).unwrap_or(0) as i32),
        _ => trap(&format!("unknown Process builtin: {name}")),
    }
}
thread_local! {static PROGRAM_ARGS: std::cell::RefCell<Vec<VmValue>>=const{std::cell::RefCell::new(Vec::new())};}
pub fn set_program_args(args: &[String]) {
    PROGRAM_ARGS.with(|a| {
        *a.borrow_mut() = args
            .iter()
            .map(|v| crate::vm::primitive::str_from_str(v))
            .collect()
    });
}

pub fn builtin_member(value: VmValue, name: &str) -> VmValue {
    crate::vm::object::member_get(value, name)
}
#[allow(dead_code)]
pub fn std_builtin(name: &str, _call: crate::vm::VmBuiltinFn) -> VmValue {
    crate::vm::object::builtin_new(name, _call)
}
pub fn collections_builtin(name: &str, args: &[VmValue]) -> VmValue {
    crate::vm::collections::collections_builtin(name, args)
}
pub fn call_json_builtin(name: &str, args: &[VmValue]) -> VmValue {
    crate::vm::json::call_json_builtin(name, args)
}
pub fn call_regexp_builtin(name: &str, args: &[VmValue]) -> VmValue {
    crate::vm::regexp::call_regexp_builtin(name, args)
}
pub fn error_member_get(receiver: VmValue, name: &str) -> VmValue {
    crate::vm::object::bound_method(receiver, name)
}
pub fn error_call_method(receiver: VmValue, name: &str, args: &[VmValue]) -> VmValue {
    if name == "toString" {
        let e = match crate::vm::object::object_snapshot(receiver) {
            Some(HeapObject::Error(e)) => e,
            _ => trap("expected Error"),
        };
        let n = crate::vm::primitive::to_string(e.name);
        let m = crate::vm::primitive::to_string(e.message);
        if crate::vm::primitive::str_utf16_len(n) == 0 {
            m
        } else if crate::vm::primitive::str_utf16_len(m) == 0 {
            n
        } else {
            crate::vm::primitive::str_concat(
                crate::vm::primitive::str_concat(n, crate::vm::primitive::str_from_str(": ")),
                m,
            )
        }
    } else if name == "equals" {
        VmValue::bool(
            args.first()
                .is_some_and(|v| crate::vm::primitive::eq(receiver, *v)),
        )
    } else {
        trap(&format!("Error method not found: {name}"))
    }
}
