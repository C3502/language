use super::{object, primitive, reset_runtime_for_tests, stdlib, VmValue};

fn s(value: &str) -> VmValue {
    primitive::str_from_str(value)
}

#[test]
fn string_utf16_and_callbacks() {
    reset_runtime_for_tests();
    let value = s("A😀B");
    assert_eq!(stdlib::string_member_get(value, "length").as_int(), Some(4));
    assert_eq!(primitive::str_char_code_at(value, 1), Some(0xD83D));
    assert_eq!(
        stdlib::string_call_method(value, "codePointAt", &[VmValue::int(1)]).as_int(),
        Some(0x1F600)
    );
    assert_eq!(
        primitive::as_string_bytes(stdlib::string_call_method(
            value,
            "padStart",
            &[VmValue::int(6), s("x")]
        )),
        Some("xxA😀B".as_bytes().to_vec())
    );
    assert_eq!(
        primitive::as_string_bytes(stdlib::string_call_method(
            s("aba"),
            "replaceAll",
            &[s("a"), s("x")]
        )),
        Some(b"xbx".to_vec())
    );
}

#[test]
fn primitive_math_and_formatting() {
    reset_runtime_for_tests();
    assert_eq!(
        stdlib::primitive_builtin("Int.parse", &[s("ff"), VmValue::int(16)]).as_int(),
        Some(255)
    );
    assert_eq!(
        primitive::as_string_bytes(stdlib::primitive_call_method(
            VmValue::int(255),
            "toString",
            &[VmValue::int(16)]
        )),
        Some(b"ff".to_vec())
    );
    assert_eq!(
        stdlib::math_call(
            "Math.clamp",
            &[
                VmValue::float(4.0),
                VmValue::float(0.0),
                VmValue::float(3.0)
            ]
        )
        .as_float(),
        Some(3.0)
    );
    assert_eq!(
        stdlib::math_call(
            "Math.sumPrecise",
            &[VmValue::float(0.1), VmValue::float(0.2)]
        )
        .as_float(),
        Some(0.30000000000000004)
    );
    assert!(stdlib::math_call("Math.round", &[VmValue::float(-0.4)])
        .as_float()
        .is_some_and(|value| value == 0.0 && value.is_sign_negative()));
}

#[test]
fn synchronous_parsing_errors_are_raised() {
    reset_runtime_for_tests();
    let value = stdlib::primitive_builtin("Int.parse", &[s("nope")]);
    assert!(value.is_undefined());
    assert!(super::error::error_pending());
    let error = super::error::try_take().value;
    assert_eq!(
        primitive::as_string_bytes(object::member_get(error, "message")),
        Some(b"Int.parse: invalid digit \"n\"".to_vec())
    );

    let decoded = stdlib::encoding_builtin("Base64.decode", &[s("@@")]);
    assert!(decoded.is_undefined());
    assert!(super::error::error_pending());
    let error = super::error::try_take().value;
    assert_eq!(
        primitive::as_string_bytes(object::member_get(error, "message")),
        Some(b"Base64.decode: invalid base64 text".to_vec())
    );
}

#[test]
fn date_and_encoding() {
    reset_runtime_for_tests();
    let date = stdlib::date_builtin(
        "Date.create",
        &[
            VmValue::int(2024),
            VmValue::int(2),
            VmValue::int(29),
            VmValue::int(0),
            VmValue::int(0),
            VmValue::int(0),
            VmValue::int(0),
            VmValue::int(0),
        ],
    );
    assert_eq!(
        primitive::as_string_bytes(stdlib::date_call_method(date, "toIsoString", &[])),
        Some(b"2024-02-29T00:00:00.000Z".to_vec())
    );
    assert_eq!(
        primitive::as_string_bytes(stdlib::encoding_builtin(
            "Base64.encode",
            &[super::array::array_new(&[
                VmValue::int(72),
                VmValue::int(105)
            ])]
        )),
        Some(b"SGk=".to_vec())
    );
    let bytes = stdlib::encoding_builtin("TextEncoding.encode", &[s("hi")]);
    assert_eq!(
        primitive::as_string_bytes(stdlib::encoding_builtin("TextEncoding.decode", &[bytes])),
        Some(b"hi".to_vec())
    );
}

#[test]
fn process_arguments_and_error_dispatch_are_handle_safe() {
    reset_runtime_for_tests();
    stdlib::set_program_args(&["tsp".to_owned(), "--test".to_owned()]);
    let args = stdlib::process_call("Process.args", &[]);
    assert_eq!(object::member_get(args, "length").as_int(), Some(2));
    let error = super::error::std_error_new("Error", "boom");
    assert_eq!(
        primitive::as_string_bytes(stdlib::error_call_method(error, "toString", &[])),
        Some(b"Error: boom".to_vec())
    );
}

#[test]
fn error_to_string_member_is_a_callable_bound_method() {
    reset_runtime_for_tests();
    let error = super::error::std_error_new("Error", "boom");
    let method = object::member_get(error, "toString");
    assert!(matches!(
        object::object_snapshot(method),
        Some(super::HeapObject::BoundMethod(_))
    ));
    assert_eq!(
        primitive::as_string_bytes(object::call_value(method, &[])),
        Some(b"Error: boom".to_vec())
    );
}
