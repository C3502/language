use std::ffi::CStr;
use std::sync::atomic::{AtomicUsize, Ordering};

use tsp_runtime::vm::async_rt::{self, GeneratorStep};
use tsp_runtime::vm::c_abi;
use tsp_runtime::vm::heap::HeapObject;
use tsp_runtime::vm::object;
use tsp_runtime::vm::RootGuard;
use tsp_runtime::vm::{
    alloc_object, array, collections, reset_runtime_for_tests, set_stress_gc, with_heap,
    with_stress_gc, VmArray, VmValue,
};

fn no_op(_: &str, _: &[VmValue]) -> VmValue {
    VmValue::undefined()
}

static ABORT_CALLBACKS: AtomicUsize = AtomicUsize::new(0);

fn abort_callback(_: &str, _: &[VmValue]) -> VmValue {
    ABORT_CALLBACKS.fetch_add(1, Ordering::Relaxed);
    VmValue::undefined()
}

fn double_plus_index(_: &str, args: &[VmValue]) -> VmValue {
    VmValue::int(
        args.first()
            .and_then(|value| value.as_int())
            .unwrap_or_default()
            * 2
            + args
                .get(1)
                .and_then(|value| value.as_int())
                .unwrap_or_default(),
    )
}

fn parity(_: &str, args: &[VmValue]) -> VmValue {
    VmValue::int(
        args.first()
            .and_then(|value| value.as_int())
            .unwrap_or_default()
            % 2,
    )
}

fn generator_step(frame: &mut async_rt::VmGeneratorFrame, done: &mut bool) -> VmValue {
    if frame.state == 0 {
        frame.state = 1;
        VmValue::int(1)
    } else {
        *done = true;
        VmValue::int(2)
    }
}

/// Suspends at an `await` (using slot 2 as the awaited promise), then yields
/// the value held in slot 1 before completing.
fn async_generator_step(frame: &mut async_rt::VmAsyncGenFrame, status: &mut u8) -> VmValue {
    match frame.state {
        0 => {
            let awaited = unsafe { *frame.slots.add(2) };
            frame.state = 1;
            async_rt::async_gen_suspend_await(frame.generator, awaited);
            *status = async_rt::TSP_ASYNC_GEN_AWAIT;
            VmValue::undefined()
        }
        1 => {
            assert_eq!(frame.awaited_value.as_int(), Some(7));
            let held = unsafe { *frame.slots.add(1) };
            frame.state = 2;
            *status = async_rt::TSP_ASYNC_GEN_YIELD;
            held
        }
        _ => {
            *status = async_rt::TSP_ASYNC_GEN_DONE;
            VmValue::undefined()
        }
    }
}

#[test]
fn stress_gc_covers_async_collections_and_disposal_dispatch() {
    reset_runtime_for_tests();
    with_stress_gc(|| {
        let callback = object::builtin_new("noop", no_op);
        let _callback_root = RootGuard::new(callback);
        let promise = async_rt::promise_resolved(VmValue::int(1));
        let _promise_root = RootGuard::new(promise);
        let chained = async_rt::promise_then(promise, &[callback]);
        let _ = async_rt::promise_catch(chained, &[callback]);
        let _ = async_rt::promise_finally(promise, &[callback]);

        let values = array::array_new(&[
            async_rt::promise_resolved(VmValue::int(1)),
            async_rt::promise_resolved(VmValue::int(2)),
        ]);
        let _values_root = RootGuard::new(values);
        let _ = async_rt::promise_all(values, None);
        let _ = async_rt::promise_all_settled(values);
        let _ = async_rt::promise_any(values);
        let _ = async_rt::promise_race(values);

        let controller = async_rt::abort_controller_new();
        let _controller_root = RootGuard::new(controller);
        let signal = object::member_get(controller, "signal");
        let _signal_root = RootGuard::new(signal);
        let timeout = async_rt::timers_builtin("AbortSignal.timeout", &[VmValue::int(0)]);
        let _timeout_root = RootGuard::new(timeout);
        let _ = object::call_method(timeout, "throwIfAborted", &[]);
        object::call_method(signal, "abort", &[VmValue::int(7)]);

        let generator =
            async_rt::generator_new(GeneratorStep::Rust(generator_step), 0, VmValue::undefined());
        assert!(object::call_method(generator, "__tsp_dispose_if_present", &[]).is_undefined());

        let array = array::array_new(&[VmValue::int(1)]);
        let iterator = collections::call_collection_method(array, "iterator", &[]);
        assert!(object::call_method(iterator, "__tsp_dispose_if_present", &[]).is_undefined());

        let meta = tsp_runtime::vm::abi::VmClassMeta {
            name: c"StressObject".as_ptr(),
            type_id: 0xABCDEF01,
            parent_type_id: 0,
            interfaces: std::ptr::null(),
            interface_count: 0,
            methods: std::ptr::null(),
            method_count: 0,
            static_methods: std::ptr::null(),
            static_method_count: 0,
            static_fields: std::ptr::null(),
            static_field_count: 0,
            static_values: std::ptr::null_mut(),
            fields: std::ptr::null(),
            field_count: 0,
        };
        let custom = unsafe { c_abi::tsp_obj_new(&meta) };
        assert!(object::call_method(custom, "__tsp_dispose_if_present", &[]).is_undefined());
        unsafe {
            c_abi::tsp_member_set(custom, c"dispose".as_ptr(), callback);
        }
        assert!(object::call_method(custom, "__tsp_dispose_if_present", &[]).is_undefined());
    });
    set_stress_gc(false);
}

#[test]
fn stress_gc_keeps_promise_aggregate_values_alive() {
    reset_runtime_for_tests();
    with_stress_gc(|| {
        let value = alloc_object(HeapObject::Array(VmArray {
            items: vec![VmValue::int(42)],
            regexp_match: false,
            regexp_index: i64::MIN,
            regexp_input: VmValue::undefined(),
            regexp_groups: VmValue::undefined(),
            regexp_indices: VmValue::undefined(),
        }));
        let input = array::array_new(&[async_rt::promise_resolved(value)]);
        let _input_root = RootGuard::new(input);
        let all = async_rt::promise_all(input, None);
        let _all_root = RootGuard::new(all);
        async_rt::drain_jobs();
        assert_eq!(
            object::member_get(async_rt::await_value(all), "length").as_int(),
            Some(1)
        );
    });
    set_stress_gc(false);
}

#[test]
fn c_abi_rejects_invalid_kinds_and_null_pointers() {
    reset_runtime_for_tests();
    assert!(!c_abi::tsp_is_obj_kind(VmValue::undefined(), u32::MAX));
    unsafe {
        assert!(!c_abi::tsp_instanceof(
            VmValue::undefined(),
            std::ptr::null()
        ));
        assert!(c_abi::tsp_checked_cast(VmValue::undefined(), std::ptr::null()).is_undefined());
        assert!(c_abi::tsp_obj_new(std::ptr::null()).is_undefined());
        c_abi::tsp_gc_push_roots(std::ptr::null_mut(), std::ptr::null_mut(), 0);
        c_abi::tsp_gc_pop_roots(std::ptr::null_mut());
        c_abi::tsp_gc_add_root(std::ptr::null_mut(), 0);
    }
}

#[test]
fn c_abi_traps_are_reported_without_unwinding() {
    reset_runtime_for_tests();

    let value = c_abi::tsp_box_get(VmValue::undefined());
    assert!(value.is_undefined());
    assert!(c_abi::tsp_error_pending());
    let error = c_abi::tsp_try_take().value;
    assert!(object::member_get(error, "message").is_obj());

    let value = unsafe { c_abi::tsp_member_get(VmValue::undefined(), c"missing".as_ptr()) };
    assert!(value.is_undefined());
    assert!(c_abi::tsp_error_pending());
    let _ = c_abi::tsp_try_take();
}

#[test]
fn c_abi_comparison_traps_are_reported_without_unwinding() {
    reset_runtime_for_tests();

    let string = tsp_runtime::vm::primitive::str_from_str("value");
    assert!(c_abi::tsp_lt(VmValue::int(1), string).is_undefined());
    assert!(c_abi::tsp_error_pending());
    let _ = c_abi::tsp_try_take();

    assert_eq!(c_abi::tsp_str_cmp(VmValue::int(1), VmValue::int(2)), 0);
    assert!(c_abi::tsp_error_pending());
    let _ = c_abi::tsp_try_take();
}

#[test]
fn stress_gc_supports_array_from_mapper_and_map_group_by() {
    reset_runtime_for_tests();
    with_stress_gc(|| {
        let input = array::array_new(&[VmValue::int(1), VmValue::int(2)]);
        let _input_root = RootGuard::new(input);
        let mapper = object::builtin_new("double-plus-index", double_plus_index);
        let _mapper_root = RootGuard::new(mapper);

        let mut args = [input, mapper];
        let mapped = unsafe {
            c_abi::primitives::tsp_primitive_builtin(c"Array.from".as_ptr(), 2, args.as_mut_ptr())
        };
        let _mapped_root = RootGuard::new(mapped);
        assert_eq!(
            collections::call_collection_method(mapped, "at", &[VmValue::int(0)]).as_int(),
            Some(2)
        );
        assert_eq!(
            collections::call_collection_method(mapped, "at", &[VmValue::int(1)]).as_int(),
            Some(5)
        );

        let callback = object::builtin_new("parity", parity);
        let _callback_root = RootGuard::new(callback);
        let mut args = [input, callback];
        let grouped = unsafe {
            c_abi::tsp_collections_builtin(c"Map.groupBy".as_ptr(), 2, args.as_mut_ptr())
        };
        let _grouped_root = RootGuard::new(grouped);
        let evens = collections::map_method(grouped, "get", &[VmValue::int(0)]);
        let odds = collections::map_method(grouped, "get", &[VmValue::int(1)]);
        assert_eq!(
            collections::call_collection_method(evens, "at", &[VmValue::int(0)]).as_int(),
            Some(2)
        );
        assert_eq!(
            collections::call_collection_method(odds, "at", &[VmValue::int(0)]).as_int(),
            Some(1)
        );
    });
    set_stress_gc(false);
}

#[test]
fn stress_gc_keeps_abort_signal_and_listeners_alive() {
    reset_runtime_for_tests();
    ABORT_CALLBACKS.store(0, Ordering::Relaxed);

    with_stress_gc(|| {
        let callback = object::builtin_new("abort-callback", abort_callback);
        let _callback_root = RootGuard::new(callback);
        let signal = async_rt::abort_signal_new();
        let _signal_root = RootGuard::new(signal);
        let signal_id = signal.as_obj().expect("AbortSignal object");

        let listener = object::call_method(signal, "addEventListener", &[callback]);
        let _listener_root = RootGuard::new(listener);
        let promise = object::call_method(signal, "waitAborted", &[]);
        let _promise_root = RootGuard::new(promise);

        async_rt::abort_signal_abort(signal, VmValue::int(7));

        assert!(with_heap(|heap| heap.is_alive(signal_id)));
        assert_eq!(ABORT_CALLBACKS.load(Ordering::Relaxed), 1);
        assert!(async_rt::await_value(promise).is_int());
    });
    set_stress_gc(false);
}

#[test]
fn stress_gc_keeps_async_generator_slots_and_queued_promises_alive() {
    reset_runtime_for_tests();
    with_stress_gc(|| {
        let awaited = async_rt::promise_new();
        let _awaited_root = RootGuard::new(awaited);

        // Both the captured slot value and the queued promises are only
        // reachable through the generator object; all roots created here are
        // dropped before the GC churn below.
        let (generator, first, second, dispose, held_id, second_id, dispose_id) = {
            let held = alloc_object(HeapObject::Array(VmArray {
                items: vec![VmValue::int(42)],
                regexp_match: false,
                regexp_index: i64::MIN,
                regexp_input: VmValue::undefined(),
                regexp_groups: VmValue::undefined(),
                regexp_indices: VmValue::undefined(),
            }));
            let _held_root = RootGuard::new(held);
            let generator = async_rt::async_gen_new(
                async_rt::AsyncGenStep::Rust(async_generator_step),
                4,
                VmValue::undefined(),
            );
            let _generator_root = RootGuard::new(generator);
            async_rt::async_gen_set_slot(generator, 1, held);
            async_rt::async_gen_set_slot(generator, 2, awaited);
            let first = async_rt::async_gen_next(generator);
            let second = async_rt::async_gen_next(generator);
            let dispose = async_rt::async_gen_dispose(generator);
            let held_id = held.as_obj().expect("array object");
            let second_id = second.as_obj().expect("promise object");
            let dispose_id = dispose.as_obj().expect("promise object");
            (
                generator, first, second, dispose, held_id, second_id, dispose_id,
            )
        };
        let _generator_root = RootGuard::new(generator);
        let _first_root = RootGuard::new(first);

        // Stress GC runs a full collection on every allocation, so these
        // allocations exercise tracing of slots and the queue: `held`,
        // `second` and `dispose` are only reachable through the generator.
        for index in 0..32 {
            let _ = array::array_new(&[VmValue::int(index)]);
        }
        assert!(with_heap(|heap| heap.is_alive(held_id)));
        assert!(with_heap(|heap| heap.is_alive(second_id)));
        assert!(with_heap(|heap| heap.is_alive(dispose_id)));

        async_rt::promise_resolve(awaited, VmValue::int(7));
        async_rt::drain_jobs();
        let _second_root = RootGuard::new(second);
        let _dispose_root = RootGuard::new(dispose);

        let first_value = async_rt::await_value(first);
        assert_eq!(object::enum_tag(first_value).as_int(), Some(0));
        let yielded = object::enum_field(first_value, 0);
        let yielded_id = yielded.as_obj().expect("yielded array object");
        assert_eq!(yielded_id, held_id);
        let items = with_heap(|heap| match heap.object(yielded_id) {
            Some(HeapObject::Array(array)) => array.items.clone(),
            _ => panic!("yielded value must still be the captured array"),
        });
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].as_int(), Some(42));

        // The queued `next()` behind the yield observes terminal completion,
        // and the queued `dispose()` fulfills with `undefined`.
        let second_value = async_rt::await_value(second);
        assert_eq!(object::enum_tag(second_value).as_int(), Some(1));
        assert!(async_rt::await_value(dispose).is_undefined());
    });
    set_stress_gc(false);
}

#[test]
fn c_abi_transient_string_truncates_internal_nul_and_is_bounded() {
    reset_runtime_for_tests();
    let value = c_abi::tsp_str_from_literal(b"a\0b".as_ptr().cast(), 3);
    let pointer = c_abi::tsp_value_to_cstr(value);
    assert_eq!(unsafe { CStr::from_ptr(pointer).to_bytes() }, b"a");

    for _ in 0..1024 {
        let _ = c_abi::tsp_value_to_cstr(VmValue::int(1));
    }
}
