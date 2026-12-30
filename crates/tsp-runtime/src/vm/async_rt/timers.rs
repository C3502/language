use super::*;

pub fn timers_builtin(name: &str, args: &[VmValue]) -> VmValue {
    let delay_arg = |label: &str| {
        let value = args.first().copied().unwrap_or_else(VmValue::undefined);
        let delay = value
            .as_int()
            .unwrap_or_else(|| trap(&format!("{label} duration must be a non-negative Int")));
        if delay < 0 {
            trap(&format!("{label} duration must be a non-negative Int"));
        }
        delay as f64
    };
    match name {
        "AbortController" | "AbortController.constructor" => abort_controller_new(),
        "AbortSignal.abort" => {
            let signal = abort_signal_new();
            abort_signal_abort(
                signal,
                args.first().copied().unwrap_or_else(VmValue::undefined),
            );
            signal
        }
        "AbortSignal.timeout" => {
            let signal = abort_signal_new();
            let _signal_root = RootGuard::new(signal);
            let delay = args
                .first()
                .and_then(|value| value.as_int())
                .unwrap_or_else(|| trap("AbortSignal.timeout duration must be a non-negative Int"));
            if delay < 0 {
                trap("AbortSignal.timeout duration must be a non-negative Int");
            }
            let abort_reason = error::std_error_new("Error", "aborted by timeout");
            let _reason_root = RootGuard::new(abort_reason);
            let timer = timer_new(delay as f64, VmValue::undefined(), 3, None);
            let _timer_root = RootGuard::new(timer);
            if let (Some(timer_id), Some(signal_id)) = (timer.as_obj(), signal.as_obj()) {
                with_heap(|heap| {
                    let _ = heap.with_object_mut(timer_id, |object| {
                        if let HeapObject::Timer(timer) = object {
                            timer.signal = Some(signal_id);
                            timer.abort_reason = abort_reason;
                        }
                    });
                });
            }
            signal
        }
        "AbortSignal.any" => {
            let items = iterable_values(args.first().copied().unwrap_or_else(VmValue::undefined))
                .unwrap_or_else(|| trap("AbortSignal.any expects an iterable"));
            let _items_root = RootGuard::new_many(&items);
            let combined = abort_signal_new();
            let _combined_root = RootGuard::new(combined);
            for item in items {
                let is_signal = item.as_obj().is_some_and(|id| {
                    with_heap(|heap| matches!(heap.object(id), Some(HeapObject::AbortSignal(_))))
                });
                if !is_signal {
                    trap("AbortSignal.any expects AbortSignal values");
                }
                if crate::vm::primitive::truthy(crate::vm::object::member_get(item, "aborted")) {
                    abort_signal_abort(combined, crate::vm::object::member_get(item, "reason"));
                    break;
                }
                let listener = alloc_object(HeapObject::AbortListener(VmAbortListener {
                    callback: VmValue::undefined(),
                    promise: VmValue::undefined(),
                    timer: None,
                    signal: item.as_obj(),
                    target: combined.as_obj(),
                    active: true,
                }));
                if let Some(signal_id) = item.as_obj() {
                    with_heap(|heap| {
                        let _ = heap.with_object_mut(signal_id, |object| {
                            if let HeapObject::AbortSignal(signal) = object {
                                signal.listeners.push(listener.as_obj().unwrap());
                            }
                        });
                    });
                }
            }
            combined
        }
        "Timer.sleep" => {
            let delay = delay_arg("Timer.sleep");
            if let Some(signal) = args.get(1).copied() {
                if crate::vm::primitive::truthy(crate::vm::object::member_get(signal, "aborted")) {
                    let reason = crate::vm::object::member_get(signal, "reason");
                    return promise_rejected(if reason.is_nullish() {
                        error::std_error_new("Error", "timer aborted")
                    } else {
                        reason
                    });
                }
            }
            let timer = timer_new(delay, VmValue::undefined(), 0, args.get(1).copied());
            with_heap(|heap| match timer.as_obj().and_then(|id| heap.object(id)) {
                Some(HeapObject::Timer(timer)) => timer.promise,
                _ => trap("failed to create Timer.sleep promise"),
            })
        }
        "Timer.interval" => {
            let delay = delay_arg("Timer.interval");
            let timer = timer_new(delay, VmValue::undefined(), 2, args.get(1).copied());
            if args.get(1).is_some_and(|signal| {
                crate::vm::primitive::truthy(crate::vm::object::member_get(*signal, "aborted"))
            }) {
                timer_dispose(timer);
            }
            timer
        }
        "Timer.delay" | "Timer.timeout" | "Timer.setTimeout" => {
            let delay = delay_arg("Timer");
            timer_new(
                delay,
                args.get(1).copied().unwrap_or_else(VmValue::undefined),
                1,
                None,
            )
        }
        "Timer.cancel" | "Timer.clearTimeout" => {
            if let Some(value) = args.first() {
                timer_dispose(*value);
            }
            VmValue::undefined()
        }
        _ => trap(&format!("unknown timer builtin: {name}")),
    }
}
