use super::*;

pub fn promise_builtin(name: &str, args: &[VmValue]) -> VmValue {
    match name {
        "Promise" | "Promise.constructor" => {
            let promise = promise_new();
            let executor = args.first().copied().unwrap_or_else(VmValue::undefined);
            if !is_callable(executor) {
                trap("Promise constructor expects an executor function");
            }
            let resolve = crate::vm::object::bound_method(promise, "resolve");
            let reject = crate::vm::object::bound_method(promise, "reject");
            let _ = crate::vm::object::call_value(executor, &[resolve, reject]);
            if error_pending() {
                promise_reject(promise, error::try_take().value);
            }
            promise
        }
        "Promise.resolve" => {
            promise_resolved(args.first().copied().unwrap_or_else(VmValue::undefined))
        }
        "Promise.reject" => {
            promise_rejected(args.first().copied().unwrap_or_else(VmValue::undefined))
        }
        "Promise.all" => promise_all(
            args.first().copied().unwrap_or_else(VmValue::undefined),
            args.get(1).copied(),
        ),
        "Promise.allSettled" => {
            promise_all_settled(args.first().copied().unwrap_or_else(VmValue::undefined))
        }
        "Promise.any" => promise_any(args.first().copied().unwrap_or_else(VmValue::undefined)),
        "Promise.race" => promise_race(args.first().copied().unwrap_or_else(VmValue::undefined)),
        "Promise.withResolvers" => promise_with_resolvers(),
        _ => trap(&format!("unknown Promise builtin: {name}")),
    }
}
