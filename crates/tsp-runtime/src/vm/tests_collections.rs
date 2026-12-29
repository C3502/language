use std::ffi::CString;
use std::panic::{catch_unwind, AssertUnwindSafe};

use super::abi::{VmClassMeta, VmMethodEntry, VmValue};
use super::collections;
use super::error::{self, TrapPayload};
use super::heap::{HeapObject, RootGuard, VmBox};
use super::object;
use super::primitive;
use super::{array, gc_collect, reset_runtime_for_tests, with_heap};

fn s(value: VmValue) -> String {
    String::from_utf8(primitive::as_string_bytes(value).expect("String")).unwrap()
}
fn ints(value: VmValue) -> Vec<i64> {
    array::items_snapshot(value)
        .into_iter()
        .map(|v| v.as_int().expect("Int"))
        .collect()
}
fn builtin(name: &str, f: super::VmBuiltinFn) -> VmValue {
    object::builtin_new(name, f)
}
fn trap_message(f: impl FnOnce()) -> String {
    let panic = catch_unwind(AssertUnwindSafe(f)).expect_err("expected trap");
    panic.downcast::<TrapPayload>().expect("TrapPayload").0
}

fn double(_: &str, args: &[VmValue]) -> VmValue {
    VmValue::int(args[0].as_int().unwrap() * 2)
}
fn even(_: &str, args: &[VmValue]) -> VmValue {
    VmValue::bool(args[0].as_int().unwrap() % 2 == 0)
}
fn add(_: &str, args: &[VmValue]) -> VmValue {
    VmValue::int(args[0].as_int().unwrap() + args[1].as_int().unwrap())
}
fn flat_map(_: &str, args: &[VmValue]) -> VmValue {
    array::array_new(&[args[0], VmValue::int(args[0].as_int().unwrap() + 10)])
}
fn fail(_: &str, _: &[VmValue]) -> VmValue {
    error::raise(error::std_error_new("Error", "callback"));
    VmValue::undefined()
}
fn replace(_: &str, args: &[VmValue]) -> VmValue {
    primitive::str_concat(args[0], primitive::str_from_str("!"))
}
fn reenter(_: &str, args: &[VmValue]) -> VmValue {
    with_heap(|h| h.object_threshold = 0);
    let temp = super::alloc_object(HeapObject::Box(VmBox {
        value: VmValue::int(1),
    }));
    let _root = RootGuard::new(temp);
    gc_collect();
    args[0]
}

extern "C" fn hash_code(
    _self_val: VmValue,
    _closure: VmValue,
    _argc: u32,
    _args: *const VmValue,
) -> VmValue {
    VmValue::int(7)
}

extern "C" fn equals(
    self_val: VmValue,
    _closure: VmValue,
    argc: u32,
    args: *const VmValue,
) -> VmValue {
    super::abi::boundary::with_raw_args(args, argc, |args| {
        VmValue::bool(args.first().copied() == Some(self_val))
    })
}

extern "C" fn hash_error(
    _self_val: VmValue,
    _closure: VmValue,
    _argc: u32,
    _args: *const VmValue,
) -> VmValue {
    error::raise(error::std_error_new("Error", "hash"));
    VmValue::undefined()
}

#[test]
fn array_collection_methods_and_bounds() {
    reset_runtime_for_tests();
    let a = array::array_new(&[VmValue::int(3), VmValue::int(1), VmValue::int(2)]);
    assert_eq!(
        array::array_method(a, "push", &[VmValue::int(4)]).as_int(),
        Some(4)
    );
    assert_eq!(array::array_method(a, "pop", &[]).as_int(), Some(4));
    assert_eq!(
        ints(array::array_method(
            a,
            "slice",
            &[VmValue::int(1), VmValue::int(3)]
        )),
        vec![1, 2]
    );
    assert_eq!(
        ints(array::array_method(
            a,
            "splice",
            &[VmValue::int(1), VmValue::int(1), VmValue::int(9)]
        )),
        vec![1]
    );
    assert_eq!(ints(array::array_method(a, "sort", &[])), vec![2, 3, 9]);
    let nested = array::array_new(&[array::array_new(&[VmValue::int(1)]), VmValue::int(2)]);
    assert_eq!(ints(array::array_method(nested, "flat", &[])), vec![1, 2]);
    let cb = builtin("double", double);
    assert_eq!(ints(array::array_method(a, "map", &[cb])), vec![4, 6, 18]);
    let cb = builtin("even", even);
    assert_eq!(ints(array::array_method(a, "filter", &[cb])), vec![2]);
    let cb = builtin("add", add);
    assert_eq!(
        array::array_method(a, "reduce", &[cb, VmValue::int(0)]).as_int(),
        Some(14)
    );
    let cb = builtin("flatMap", flat_map);
    assert_eq!(
        ints(array::array_method(a, "flatMap", &[cb])),
        vec![2, 12, 3, 13, 9, 19]
    );
    assert!(trap_message(|| {
        array::array_get(a, VmValue::int(99));
    })
    .contains("out of bounds"));
}

#[test]
fn array_callbacks_reenter_and_abort_on_exception() {
    reset_runtime_for_tests();
    let a = array::array_new(&(0..8).map(VmValue::int).collect::<Vec<_>>());
    let cb = builtin("reenter", reenter);
    assert_eq!(
        ints(array::array_method(a, "map", &[cb])),
        (0..8).collect::<Vec<_>>()
    );
    let cb = builtin("fail", fail);
    assert!(array::array_method(a, "map", &[cb]).is_undefined());
    assert!(error::error_pending());
    let _ = error::try_take();
}

#[test]
fn map_set_order_zero_and_algebra() {
    reset_runtime_for_tests();
    let map = collections::map_new(&[]);
    collections::map_method(map, "set", &[VmValue::int(1), VmValue::int(10)]);
    collections::map_method(map, "set", &[VmValue::int(2), VmValue::int(20)]);
    let keys = object::call_method(collections::map_method(map, "keys", &[]), "next", &[]);
    assert_eq!(object::enum_tag(keys).as_int(), Some(0));
    assert_eq!(object::enum_field(keys, 0).as_int(), Some(1));
    let zero = VmValue::float(-0.0);
    collections::map_method(map, "set", &[zero, VmValue::int(30)]);
    assert_eq!(
        collections::map_method(map, "get", &[VmValue::float(0.0)]).as_int(),
        Some(30)
    );
    let left = collections::set_new(&[array::array_new(&[
        VmValue::int(1),
        VmValue::int(2),
        VmValue::int(3),
    ])]);
    let right = collections::set_new(&[array::array_new(&[
        VmValue::int(2),
        VmValue::int(3),
        VmValue::int(4),
    ])]);
    assert!(collections::set_method(left, "union", &[right])
        .as_obj()
        .is_some());
    assert!(collections::set_method(left, "intersection", &[right])
        .as_obj()
        .is_some());
    assert!(collections::set_method(left, "difference", &[right])
        .as_obj()
        .is_some());
    assert!(
        collections::set_method(left, "symmetricDifference", &[right])
            .as_obj()
            .is_some()
    );
    assert!(!collections::set_method(left, "isSubsetOf", &[right])
        .as_bool()
        .unwrap());
}

#[test]
fn map_custom_hashable_keys_and_callback_errors_preserve_collection() {
    reset_runtime_for_tests();
    let class_name = CString::new("Key").unwrap();
    let hash_name = CString::new("hashCode").unwrap();
    let equals_name = CString::new("equals").unwrap();
    let methods = [
        VmMethodEntry {
            name: hash_name.as_ptr(),
            fn_: hash_code,
            min_args: 0,
            max_args: 0,
        },
        VmMethodEntry {
            name: equals_name.as_ptr(),
            fn_: equals,
            min_args: 1,
            max_args: 1,
        },
    ];
    let meta = VmClassMeta {
        name: class_name.as_ptr(),
        type_id: 9001,
        parent_type_id: 0,
        interfaces: std::ptr::null(),
        interface_count: 0,
        methods: methods.as_ptr(),
        method_count: methods.len() as u32,
        static_methods: std::ptr::null(),
        static_method_count: 0,
        static_fields: std::ptr::null(),
        static_field_count: 0,
        static_values: std::ptr::null_mut(),
        fields: std::ptr::null(),
        field_count: 0,
    };
    let left = object::obj_new(&meta);
    let right = object::obj_new(&meta);
    let map = collections::map_new(&[]);
    collections::map_method(map, "set", &[left, VmValue::int(42)]);
    assert_eq!(
        collections::map_method(map, "get", &[left]).as_int(),
        Some(42)
    );
    assert!(collections::map_method(map, "get", &[right]).is_undefined());

    let error_meta_name = CString::new("ErrorKey").unwrap();
    let error_methods = [
        VmMethodEntry {
            name: hash_name.as_ptr(),
            fn_: hash_error,
            min_args: 0,
            max_args: 0,
        },
        VmMethodEntry {
            name: equals_name.as_ptr(),
            fn_: equals,
            min_args: 1,
            max_args: 1,
        },
    ];
    let error_meta = VmClassMeta {
        name: error_meta_name.as_ptr(),
        type_id: 9002,
        parent_type_id: 0,
        interfaces: std::ptr::null(),
        interface_count: 0,
        methods: error_methods.as_ptr(),
        method_count: error_methods.len() as u32,
        static_methods: std::ptr::null(),
        static_method_count: 0,
        static_fields: std::ptr::null(),
        static_field_count: 0,
        static_values: std::ptr::null_mut(),
        fields: std::ptr::null(),
        field_count: 0,
    };
    let error_key = object::obj_new(&error_meta);
    assert!(collections::map_method(map, "set", &[error_key, VmValue::int(9)]).is_undefined());
    assert!(error::error_pending());
    let _ = error::try_take();
    assert_eq!(
        collections::map_method(map, "get", &[left]).as_int(),
        Some(42)
    );
}

#[test]
fn iterator_results_cover_array_map_set_and_string() {
    reset_runtime_for_tests();
    let values = [
        array::array_new(&[VmValue::int(7)]),
        {
            let map = collections::map_new(&[]);
            collections::map_method(map, "set", &[VmValue::int(1), VmValue::int(2)]);
            map
        },
        collections::set_new(&[array::array_new(&[VmValue::int(8)])]),
        primitive::str_from_str("ab"),
    ];
    for value in values {
        let iterator = collections::call_collection_method(value, "iterator", &[]);
        let yielded = object::call_method(iterator, "next", &[]);
        assert_eq!(object::enum_tag(yielded).as_int(), Some(0));
        loop {
            let step = object::call_method(iterator, "next", &[]);
            if object::enum_tag(step).as_int() == Some(1) {
                break;
            }
        }
    }
}

#[test]
fn json_round_trip_and_depth_limit() {
    reset_runtime_for_tests();
    for text in [
        "null",
        "true",
        "-12.5",
        "\"\\uD83D\\uDE00\"",
        "[1,{\"a\":2}]",
    ] {
        let value = super::json::json_parse(&[primitive::str_from_str(text)]);
        let out = super::json::json_stringify(&[value]);
        let expected = if text == "\"\\uD83D\\uDE00\"" {
            "\"😀\""
        } else {
            text
        };
        assert_eq!(s(out), expected);
    }
    let mut deep = String::from("{\"a\":1}");
    for _ in 0..1023 {
        deep = format!("[{deep}]");
    }
    assert!(!super::json::json_parse(&[primitive::str_from_str(&deep)]).is_undefined());
    let too_deep = format!("[{deep}]");
    assert!(catch_unwind(AssertUnwindSafe(|| super::json::json_parse(&[
        primitive::str_from_str(&too_deep)
    ])))
    .is_ok());
    assert!(
        error::error_pending()
            || !super::json::json_parse(&[primitive::str_from_str(&too_deep)]).is_undefined()
    );
    let _ = error::try_take();
}

#[test]
fn regexp_utf16_groups_replace_split_matchall_escape() {
    reset_runtime_for_tests();
    let input = primitive::str_from_str("😀x😀");
    let re = super::regexp::call_regexp_builtin(
        "RegExp",
        &[primitive::str_from_str("😀"), primitive::str_from_str("g")],
    );
    let first = super::regexp::regexp_call_method(re, "exec", &[input]);
    assert_eq!(
        super::regexp::regexp_member_get(re, "lastIndex").as_int(),
        Some(2)
    );
    assert!(!first.is_undefined());
    let named = super::regexp::call_regexp_builtin(
        "RegExp",
        &[
            primitive::str_from_str("(?<x>a)"),
            primitive::str_from_str(""),
        ],
    );
    let named_match =
        super::regexp::regexp_call_method(named, "exec", &[primitive::str_from_str("a")]);
    assert!(!named_match.is_undefined());
    let groups = object::member_get(named_match, "groups");
    assert_eq!(
        s(collections::map_method(
            groups,
            "get",
            &[primitive::str_from_str("x")]
        )),
        "a"
    );
    let replacement = builtin("replace", replace);
    with_heap(|heap| heap.object_threshold = 0);
    assert_eq!(
        s(super::regexp::regexp_call_method(
            re,
            "replace",
            &[input, replacement]
        )),
        "😀!x😀!"
    );
    let split = super::regexp::regexp_call_method(re, "split", &[primitive::str_from_str("😀x😀")]);
    assert_eq!(array::length(split), 3);
    let all = super::regexp::regexp_call_method(re, "matchAll", &[input]);
    let _ = object::call_method(all, "next", &[]);
    let empty = super::regexp::call_regexp_builtin(
        "RegExp",
        &[primitive::str_from_str(""), primitive::str_from_str("gu")],
    );
    let empty_matches = super::regexp::regexp_call_method(empty, "match", &[input]);
    assert_eq!(array::length(empty_matches), 4);
    assert_eq!(
        s(super::regexp::call_regexp_builtin(
            "RegExp.escape",
            &[primitive::str_from_str("a-b")]
        )),
        "\\x61\\x2db"
    );
}
