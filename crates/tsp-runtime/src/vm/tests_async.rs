use super::async_rt;
use super::error;
use super::heap::HeapObject;
use super::object;
use super::{reset_runtime_for_tests, VmValue};

extern "C" fn add_one(
    _self_val: VmValue,
    _closure: VmValue,
    _argc: u32,
    args: *const VmValue,
) -> VmValue {
    super::abi::boundary::with_raw_args(args, 1, |args| {
        let value = args[0];
        VmValue::int(value.as_int().unwrap_or_default() + 1)
    })
}

extern "C" fn no_op(
    _self_val: VmValue,
    _closure: VmValue,
    _argc: u32,
    _args: *const VmValue,
) -> VmValue {
    VmValue::undefined()
}

fn callback(function: super::VmFn) -> VmValue {
    object::closure_new(function, &[])
}

fn iterator_value(value: VmValue) -> (bool, VmValue) {
    match object::object_snapshot(value) {
        Some(HeapObject::Enum(enumeration)) => (enumeration.variant == 1, enumeration.payload[0]),
        _ => panic!("expected iterator result"),
    }
}

#[test]
fn promise_then_catch_finally_and_await() {
    reset_runtime_for_tests();
    let fulfilled = async_rt::promise_resolved(VmValue::int(4));
    let next = async_rt::promise_then(fulfilled, &[callback(add_one)]);
    assert_eq!(async_rt::await_value(next).as_int(), Some(5));

    let rejected = async_rt::promise_rejected(VmValue::int(9));
    let recovered = async_rt::promise_catch(rejected, &[callback(add_one)]);
    assert_eq!(async_rt::await_value(recovered).as_int(), Some(10));

    let final_value = async_rt::promise_finally(fulfilled, &[callback(no_op)]);
    assert_eq!(async_rt::await_value(final_value).as_int(), Some(4));
}

#[test]
fn promise_combinators_and_aggregate_error() {
    reset_runtime_for_tests();
    let values =
        super::array::array_new(&[async_rt::promise_resolved(VmValue::int(1)), VmValue::int(2)]);
    let all = async_rt::promise_all(values, None);
    let all_values = async_rt::await_value(all);
    assert_eq!(object::member_get(all_values, "length").as_int(), Some(2));

    let settled = async_rt::await_value(async_rt::promise_all_settled(values));
    assert_eq!(object::member_get(settled, "length").as_int(), Some(2));

    let any = async_rt::await_value(async_rt::promise_any(super::array::array_new(&[
        async_rt::promise_rejected(VmValue::int(1)),
        async_rt::promise_resolved(VmValue::int(3)),
    ])));
    assert_eq!(any.as_int(), Some(3));

    let race = async_rt::await_value(async_rt::promise_race(super::array::array_new(&[
        VmValue::int(7),
        VmValue::int(8),
    ])));
    assert_eq!(race.as_int(), Some(7));

    let settled_mode = super::collections::standard_enum(
        "SettleMode",
        async_rt::SETTLE_MODE,
        &["FailFast", "AllSettled"],
        1,
        &[],
    );
    let settled_via_all = async_rt::await_value(async_rt::promise_all(values, Some(settled_mode)));
    assert_eq!(
        object::member_get(settled_via_all, "length").as_int(),
        Some(2)
    );
}

#[test]
fn promise_cycle_and_non_iterable_reject() {
    reset_runtime_for_tests();
    let deferred = async_rt::promise_new();
    async_rt::promise_resolve(deferred, deferred);
    assert!(error::error_pending() || async_rt::await_value(deferred).is_undefined());
    if error::error_pending() {
        let _ = error::try_take();
    }
    let rejected = async_rt::promise_all(VmValue::int(1), None);
    assert!(async_rt::await_value(rejected).is_undefined());
    assert!(error::error_pending());
    let _ = error::try_take();
}

#[test]
fn rejected_async_return_sets_pending_error_on_await() {
    reset_runtime_for_tests();
    let error_value = super::error::std_error_new("Error", "nope");
    let promise = async_rt::async_return(async_rt::promise_rejected(error_value));
    assert!(async_rt::await_value(promise).is_undefined());
    assert!(error::error_pending());
    assert_eq!(error::try_take().value, error_value);
}

#[test]
fn generator_yield_return_and_dispose() {
    reset_runtime_for_tests();
    fn step(frame: &mut async_rt::VmGeneratorFrame, done: &mut bool) -> VmValue {
        if frame.state == 0 {
            frame.state = 1;
            VmValue::int(11)
        } else {
            *done = true;
            VmValue::int(22)
        }
    }
    let generator =
        async_rt::generator_new(async_rt::GeneratorStep::Rust(step), 0, VmValue::undefined());
    let first = async_rt::generator_next(generator);
    assert_eq!(iterator_value(first).1.as_int(), Some(11));
    let second = async_rt::generator_next(generator);
    assert_eq!(iterator_value(second).1.as_int(), Some(22));
    async_rt::generator_dispose(generator);
    assert!(iterator_value(async_rt::generator_next(generator)).0);
}

#[test]
fn timers_sleep_reset_and_abort() {
    reset_runtime_for_tests();
    let promise = async_rt::timers_builtin("Timer.sleep", &[VmValue::int(1)]);
    assert!(async_rt::await_value(promise).is_undefined());

    let controller = async_rt::abort_controller_new();
    let signal = object::member_get(controller, "signal");
    let pending_timer = async_rt::timer_new(1000.0, VmValue::undefined(), 0, Some(signal));
    let pending = object::object_snapshot(pending_timer)
        .and_then(|object| match object {
            HeapObject::Timer(timer) => Some(timer.promise),
            _ => None,
        })
        .unwrap();
    object::call_method(controller, "abort", &[]);
    assert!(async_rt::await_value(pending).is_undefined() || error::error_pending());
    async_rt::timer_reset(pending_timer, &[VmValue::int(1)]);
    async_rt::timer_dispose(pending_timer);
}

#[test]
fn timer_interval_yields_and_dispose_closes_waiters() {
    reset_runtime_for_tests();
    let interval = async_rt::timers_builtin("Timer.interval", &[VmValue::int(1)]);
    let first = object::call_method(interval, "next", &[]);
    let second = object::call_method(interval, "next", &[]);
    let first_result = async_rt::await_value(first);
    assert_eq!(iterator_value(first_result).1.as_int(), Some(0));
    let second_result = async_rt::await_value(second);
    assert_eq!(iterator_value(second_result).1.as_int(), Some(1));
    let pending = object::call_method(interval, "next", &[]);
    object::call_method(interval, "dispose", &[]);
    assert!(iterator_value(async_rt::await_value(pending)).0);
}

#[test]
fn init_program_updates_process_args() {
    reset_runtime_for_tests();
    async_rt::init_program(&["app".to_owned(), "--flag".to_owned()]);
    let args = super::stdlib::process_call("Process.args", &[]);
    assert_eq!(object::member_get(args, "length").as_int(), Some(2));
}
