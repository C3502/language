use std::ffi::CString;
use std::panic::{catch_unwind, AssertUnwindSafe};

use super::abi::{self, VmClassMeta, VmEnumMeta, VmMethodEntry, VmTypeDesc, VmTypeKind, VmValue};
use super::error::{self, TrapPayload};
use super::heap::{HeapObject, RootGuard, VmBox, VmField};
use super::object;
use super::primitive;
use super::{gc_collect, pop_roots, push_roots, reset_runtime_for_tests, with_heap, Heap, ObjId};

fn trap_message(function: impl FnOnce()) -> String {
    let result = catch_unwind(AssertUnwindSafe(function));
    let payload = result.expect_err("expected a VM trap");
    payload
        .downcast::<TrapPayload>()
        .expect("unexpected panic payload")
        .0
}

extern "C" fn reentrant_callback(
    _self_val: VmValue,
    _closure: VmValue,
    argc: u32,
    args: *const VmValue,
) -> VmValue {
    with_heap(|heap| heap.object_threshold = 0);
    let temporary = super::alloc_object(HeapObject::Box(VmBox {
        value: VmValue::int(7),
    }));
    let root = RootGuard::new(temporary);
    gc_collect();
    assert!(with_heap(|heap| {
        heap.is_alive(
            root.get(0)
                .expect("temporary root")
                .as_obj()
                .expect("temporary root must be an object"),
        )
    }));
    abi::boundary::with_raw_args(args, argc, |args| {
        args.first()
            .copied()
            .unwrap_or_else(|| root.get(0).unwrap())
    })
}

extern "C" fn closure_add_capture(
    _self_val: VmValue,
    closure: VmValue,
    argc: u32,
    args: *const VmValue,
) -> VmValue {
    abi::boundary::with_raw_args(args, argc, |args| {
        let captured = object::closure_capture(closure, 0);
        primitive::iadd(captured, args.first().copied().unwrap_or(VmValue::int(0)))
    })
}

extern "C" fn get_raw(
    self_val: VmValue,
    _closure: VmValue,
    _argc: u32,
    _args: *const VmValue,
) -> VmValue {
    object::member_get(self_val, "raw")
}

extern "C" fn set_raw(
    self_val: VmValue,
    _closure: VmValue,
    argc: u32,
    args: *const VmValue,
) -> VmValue {
    abi::boundary::with_raw_args(args, argc, |args| {
        if let Some(value) = args.first().copied() {
            object::member_set(self_val, "raw", value);
        }
        VmValue::undefined()
    })
}

extern "C" fn increment(
    self_val: VmValue,
    _closure: VmValue,
    argc: u32,
    args: *const VmValue,
) -> VmValue {
    abi::boundary::with_raw_args(args, argc, |args| {
        let current = object::member_get(self_val, "raw");
        primitive::iadd(current, args.first().copied().unwrap_or(VmValue::int(1)))
    })
}

extern "C" fn overload_zero(
    _self_val: VmValue,
    _closure: VmValue,
    _argc: u32,
    _args: *const VmValue,
) -> VmValue {
    VmValue::int(10)
}

extern "C" fn overload_one(
    _self_val: VmValue,
    _closure: VmValue,
    _argc: u32,
    _args: *const VmValue,
) -> VmValue {
    VmValue::int(20)
}

fn class_meta_fixture() -> (
    VmClassMeta,
    VmClassMeta,
    Vec<CString>,
    Vec<VmMethodEntry>,
    Vec<VmMethodEntry>,
) {
    let base_name = CString::new("Base").unwrap();
    let derived_name = CString::new("Derived").unwrap();
    let get_name = CString::new("get_value").unwrap();
    let set_name = CString::new("set_value").unwrap();
    let increment_name = CString::new("inc").unwrap();
    let overload_name = CString::new("over").unwrap();
    let names = vec![
        base_name,
        derived_name,
        get_name,
        set_name,
        increment_name,
        overload_name,
    ];
    let base_methods = vec![
        VmMethodEntry {
            name: names[2].as_ptr(),
            fn_: get_raw,
            min_args: 0,
            max_args: 0,
        },
        VmMethodEntry {
            name: names[3].as_ptr(),
            fn_: set_raw,
            min_args: 1,
            max_args: 1,
        },
    ];
    let derived_methods = vec![
        VmMethodEntry {
            name: names[4].as_ptr(),
            fn_: increment,
            min_args: 1,
            max_args: 1,
        },
        VmMethodEntry {
            name: names[5].as_ptr(),
            fn_: overload_zero,
            min_args: 0,
            max_args: 0,
        },
        VmMethodEntry {
            name: names[5].as_ptr(),
            fn_: overload_one,
            min_args: 1,
            max_args: 1,
        },
    ];
    let base = VmClassMeta {
        name: names[0].as_ptr(),
        type_id: 100,
        parent_type_id: 0,
        interfaces: std::ptr::null(),
        interface_count: 0,
        methods: base_methods.as_ptr(),
        method_count: base_methods.len() as u32,
        static_methods: std::ptr::null(),
        static_method_count: 0,
        static_fields: std::ptr::null(),
        static_field_count: 0,
        static_values: std::ptr::null_mut(),
        fields: std::ptr::null(),
        field_count: 0,
    };
    let derived = VmClassMeta {
        name: names[1].as_ptr(),
        type_id: 101,
        parent_type_id: 100,
        interfaces: std::ptr::null(),
        interface_count: 0,
        methods: derived_methods.as_ptr(),
        method_count: derived_methods.len() as u32,
        static_methods: std::ptr::null(),
        static_method_count: 0,
        static_fields: std::ptr::null(),
        static_field_count: 0,
        static_values: std::ptr::null_mut(),
        fields: std::ptr::null(),
        field_count: 0,
    };
    (base, derived, names, base_methods, derived_methods)
}

#[test]
fn handle_allocation_reuses_free_slots() {
    reset_runtime_for_tests();
    let mut heap = Heap::new();
    let first = heap.alloc(HeapObject::Box(VmBox {
        value: VmValue::undefined(),
    }));
    assert_eq!(first, ObjId(0));
    heap.collect();
    assert_eq!(heap.live_count(), 0);
    assert_eq!(heap.free_list_len(), 1);
    let second = heap.alloc(HeapObject::Box(VmBox {
        value: VmValue::null(),
    }));
    assert_eq!(second, first);
}

#[test]
fn deep_linked_list_survives_gc_without_stack_overflow() {
    reset_runtime_for_tests();
    let mut root = RootGuard::new(VmValue::undefined());
    for _ in 0..12_000 {
        let previous = root.get(0).unwrap();
        let node = super::alloc_object(HeapObject::Box(VmBox { value: previous }));
        root.set(0, node);
    }
    gc_collect();
    assert!(with_heap(|heap| heap.live_count() >= 12_000));
    drop(root);
    gc_collect();
    assert_eq!(with_heap(|heap| heap.live_count()), 0);
}

#[test]
fn cyclic_graph_is_collected() {
    reset_runtime_for_tests();
    let mut roots = RootGuard::new_many(&[VmValue::undefined(), VmValue::undefined()]);
    let first = super::alloc_object(HeapObject::Box(VmBox {
        value: VmValue::undefined(),
    }));
    let second = super::alloc_object(HeapObject::Box(VmBox { value: first }));
    roots.set(0, first);
    roots.set(1, second);
    with_heap(|heap| {
        let _ = heap.with_object_mut(first.as_obj().unwrap(), |object| {
            if let HeapObject::Box(box_value) = object {
                box_value.value = second;
            }
        });
    });
    drop(roots);
    gc_collect();
    assert_eq!(with_heap(|heap| heap.live_count()), 0);
}

#[test]
fn rust_and_c_root_frames_preserve_handles() {
    reset_runtime_for_tests();
    let value = super::alloc_object(HeapObject::Box(VmBox {
        value: VmValue::int(42),
    }));
    let rust_root = RootGuard::new(value);
    gc_collect();
    assert!(with_heap(|heap| heap.is_alive(value.as_obj().unwrap())));
    drop(rust_root);

    let value = super::alloc_object(HeapObject::Box(VmBox {
        value: VmValue::int(43),
    }));
    let mut slots = [value];
    let mut frame = super::VmRootFrame::default();
    push_roots(&mut frame, &mut slots);
    gc_collect();
    assert!(with_heap(|heap| heap.is_alive(value.as_obj().unwrap())));
    pop_roots(&mut frame);
    gc_collect();
    assert!(!with_heap(|heap| heap.is_alive(value.as_obj().unwrap())));
}

#[test]
fn reentrant_callback_can_allocate_and_collect() {
    reset_runtime_for_tests();
    let callback = object::closure_new(reentrant_callback, &[]);
    let argument = super::alloc_object(HeapObject::Box(VmBox {
        value: VmValue::int(9),
    }));
    let returned = object::call_value(callback, &[argument]);
    assert_eq!(returned, argument);
    let root = RootGuard::new(returned);
    gc_collect();
    assert!(with_heap(
        |heap| heap.is_alive(root.get(0).unwrap().as_obj().unwrap())
    ));
}

#[test]
fn checked_int_ops_and_float_edges_match_runtime_rules() {
    reset_runtime_for_tests();
    assert_eq!(
        primitive::iadd(VmValue::int(2), VmValue::int(3)),
        VmValue::int(5)
    );
    assert_eq!(
        primitive::irem(VmValue::int(i64::MIN), VmValue::int(-1)),
        VmValue::int(0)
    );
    assert_eq!(
        trap_message(|| {
            let _ = primitive::iadd(VmValue::int(i64::MAX), VmValue::int(1));
        }),
        "integer overflow in addition"
    );
    assert_eq!(
        trap_message(|| {
            let _ = primitive::idiv(VmValue::int(1), VmValue::int(0));
        }),
        "division by zero"
    );
    assert_eq!(
        trap_message(|| {
            let _ = primitive::ipow(VmValue::int(2), VmValue::int(-1));
        }),
        "negative exponent in integer power"
    );
    assert!(primitive::fneg(VmValue::float(0.0))
        .as_float()
        .unwrap()
        .is_sign_negative());
    assert!(!primitive::eq(
        VmValue::float(f64::NAN),
        VmValue::float(f64::NAN)
    ));
    assert!(primitive::fdiv(VmValue::float(1.0), VmValue::float(0.0))
        .as_float()
        .unwrap()
        .is_infinite());
}

#[test]
fn wtf8_concat_and_utf16_indexing_use_code_units() {
    reset_runtime_for_tests();
    let emoji = primitive::str_from_str("😀");
    assert_eq!(primitive::str_utf16_len(emoji), 2);
    let high = primitive::str_index(emoji, VmValue::int(0));
    let low = primitive::str_index(emoji, VmValue::int(1));
    assert_eq!(primitive::str_utf16_len(high), 1);
    assert_eq!(primitive::str_utf16_len(low), 1);
    let joined = primitive::str_concat(high, low);
    assert_eq!(primitive::str_utf16_len(joined), 2);
    assert_eq!(
        primitive::as_string_bytes(joined),
        primitive::as_string_bytes(emoji)
    );
}

#[test]
fn classes_accessors_super_methods_closures_enums_and_casts_work() {
    reset_runtime_for_tests();
    let (base, derived, _names, _base_methods, _derived_methods) = class_meta_fixture();
    object::register_class_meta(&base);
    let object_value = object::obj_new(&derived);
    object::member_set(object_value, "raw", VmValue::int(4));
    assert_eq!(object::member_get(object_value, "value"), VmValue::int(4));
    object::member_set(object_value, "value", VmValue::int(8));
    assert_eq!(object::member_get(object_value, "raw"), VmValue::int(8));
    assert_eq!(
        object::call_method(object_value, "inc", &[VmValue::int(2)]),
        VmValue::int(10)
    );
    assert_eq!(
        object::call_method(object_value, "over", &[]),
        VmValue::int(10)
    );
    assert_eq!(
        object::call_method(object_value, "over", &[VmValue::int(1)]),
        VmValue::int(20)
    );
    assert_eq!(
        object::member_get_super(object_value, &base, "value"),
        VmValue::int(8)
    );

    let boxed = object::box_new(VmValue::int(1));
    object::box_set(boxed, VmValue::int(6));
    assert_eq!(object::box_get(boxed), VmValue::int(6));
    let closure = object::closure_new(closure_add_capture, &[VmValue::int(5)]);
    assert_eq!(
        object::call_value(closure, &[VmValue::int(7)]),
        VmValue::int(12)
    );

    let enum_name = CString::new("Choice").unwrap();
    let variant_a = CString::new("A").unwrap();
    let variant_b = CString::new("B").unwrap();
    let variants = [variant_a.as_ptr(), variant_b.as_ptr()];
    let enum_meta = VmEnumMeta {
        name: enum_name.as_ptr(),
        type_id: 200,
        variant_names: variants.as_ptr(),
        variant_count: 2,
    };
    let tagged = object::enum_new(&enum_meta, 1, &[VmValue::int(99)]);
    assert_eq!(object::enum_tag(tagged), VmValue::int(1));
    assert_eq!(object::enum_field(tagged, 0), VmValue::int(99));
    assert_eq!(primitive::value_to_string(tagged), b"Choice.B(99)");

    let class_name = CString::new("Derived").unwrap();
    let desc = VmTypeDesc {
        kind: VmTypeKind::Class,
        type_id: 100,
        name: class_name.as_ptr(),
        members: std::ptr::null(),
        member_count: 0,
    };
    assert!(object::instanceof(object_value, &desc));
    assert_eq!(object::checked_cast(object_value, &desc), object_value);
}

#[test]
fn pending_error_raise_and_try_take_are_rooted() {
    reset_runtime_for_tests();
    let error = error::std_error_new("TypeError", "bad value");
    error::raise(error);
    assert!(error::error_pending());
    gc_collect();
    let result = error::try_take();
    assert!(result.rejected);
    assert_eq!(result.value, error);
    assert!(!error::error_pending());
    assert_eq!(primitive::value_to_string(error), b"TypeError: bad value");
}

#[test]
fn error_construction_roots_intermediate_strings_during_gc() {
    reset_runtime_for_tests();
    with_heap(|heap| {
        heap.object_threshold = 0;
        heap.byte_threshold = 0;
    });

    let error = error::std_error_new("TypeError", "bad value");
    let _root = RootGuard::new(error);
    assert_eq!(primitive::value_to_string(error), b"TypeError: bad value");
}

#[test]
fn disposal_chaining_preserves_existing_causes_and_boxes_non_errors() {
    reset_runtime_for_tests();
    let previous = error::std_error_new("Error", "previous");
    let own_cause = error::std_error_new("Error", "own");
    let newer = error::std_error_create(&[primitive::str_from_bytes(b"newer"), own_cause]);
    let chained = error::dispose_chain(previous, newer);
    assert_eq!(chained, newer);
    assert_eq!(object::member_get(chained, "cause"), own_cause);
    assert_eq!(object::member_get(own_cause, "cause"), previous);

    let boxed_newer = error::dispose_chain(previous, VmValue::int(7));
    assert_eq!(primitive::value_to_string(boxed_newer), b"Error: 7");
    assert_eq!(object::member_get(boxed_newer, "cause"), previous);

    let fresh_error = error::std_error_new("Error", "next");
    let boxed_previous = error::dispose_chain(VmValue::int(5), fresh_error);
    assert_eq!(boxed_previous, fresh_error);
    assert_eq!(
        primitive::value_to_string(object::member_get(boxed_previous, "cause")),
        b"Error: 5"
    );
}

#[test]
fn heap_children_are_safe_owned_values() {
    reset_runtime_for_tests();
    let child = super::alloc_object(HeapObject::String(super::VmString {
        bytes: b"child".to_vec(),
        utf16_len: 5,
    }));
    let parent = super::alloc_object(HeapObject::Object(super::VmObject {
        meta_id: 0,
        fields: vec![VmField {
            name: "child".to_owned(),
            value: child,
        }],
        bound_cache: Vec::new(),
    }));
    let root = RootGuard::new(parent);
    gc_collect();
    assert!(with_heap(|heap| heap.is_alive(child.as_obj().unwrap())));
    drop(root);
    gc_collect();
    assert_eq!(with_heap(|heap| heap.live_count()), 0);
}
