use super::*;

pub fn abort_signal_new() -> VmValue {
    crate::vm::object::install_abort_signal_hook(abort_signal_call_method);
    alloc_object(HeapObject::AbortSignal(VmAbortSignal {
        reason: VmValue::undefined(),
        listeners: Vec::new(),
        aborted: false,
    }))
}

pub fn abort_controller_new() -> VmValue {
    let signal = abort_signal_new();
    let _root = RootGuard::new(signal);
    alloc_object(HeapObject::AbortController(VmAbortController {
        signal: signal.as_obj().unwrap(),
    }))
}

pub fn abort_controller_abort(controller: VmValue, reason: VmValue) {
    let signal = crate::vm::object::member_get(controller, "signal");
    abort_signal_abort(signal, reason);
}

pub fn abort_signal_abort(signal: VmValue, reason: VmValue) {
    let Some(id) = signal.as_obj() else {
        trap("expected an AbortSignal")
    };
    let _roots = RootGuard::new_many(&[signal, reason]);
    let abort_reason = reason;
    let listeners = with_heap(|heap| {
        let mut listeners = Vec::new();
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::AbortSignal(signal) = object {
                if !signal.aborted {
                    signal.aborted = true;
                    signal.reason = abort_reason;
                    listeners = std::mem::take(&mut signal.listeners);
                }
            }
        });
        listeners
    });
    let _listener_roots = RootGuard::new_many(
        &listeners
            .iter()
            .copied()
            .map(VmValue::obj)
            .collect::<Vec<_>>(),
    );
    for listener_id in listeners {
        let Some(listener) = with_heap(|heap| match heap.object(listener_id) {
            Some(HeapObject::AbortListener(listener)) => Some(listener.clone()),
            _ => None,
        }) else {
            continue;
        };
        if !listener.active {
            continue;
        }
        if let Some(timer_id) = listener.timer {
            let timer_value = VmValue::obj(timer_id);
            timer_dispose(timer_value);
            if let Some(promise) = with_heap(|heap| match heap.object(timer_id) {
                Some(HeapObject::Timer(timer)) => Some(timer.promise),
                _ => None,
            }) {
                if is_promise(promise) {
                    let failure = if reason.is_nullish() {
                        error::std_error_new("Error", "timer aborted")
                    } else {
                        reason
                    };
                    let is_sleep = with_heap(
                        |heap| matches!(heap.object(timer_id), Some(HeapObject::Timer(timer)) if timer.kind == 0),
                    );
                    if is_sleep {
                        set_promise(promise, VmPromiseState::Rejected, failure);
                    }
                }
            }
        }
        if listener.timer.is_none() && is_promise(listener.promise) {
            set_promise(listener.promise, VmPromiseState::Fulfilled, reason);
        }
        if let Some(target) = listener.target {
            abort_signal_abort(VmValue::obj(target), reason);
        }
        if is_callable(listener.callback) {
            let _ = crate::vm::object::call_value(listener.callback, &[reason]);
            if error_pending() {
                let _ = error::try_take();
            }
        }
    }
}

pub fn abort_signal_call_method(signal: VmValue, name: &str, args: &[VmValue]) -> VmValue {
    match name {
        "abort" => {
            abort_signal_abort(
                signal,
                args.first().copied().unwrap_or_else(VmValue::undefined),
            );
            VmValue::undefined()
        }
        "throwIfAborted" => {
            if crate::vm::primitive::truthy(crate::vm::object::member_get(signal, "aborted")) {
                error::raise(crate::vm::object::member_get(signal, "reason"));
            }
            VmValue::undefined()
        }
        "addEventListener" | "onAbort" => {
            let callback = args.first().copied().unwrap_or_else(VmValue::undefined);
            let _roots = RootGuard::new_many(&[signal, callback]);
            let listener = alloc_object(HeapObject::AbortListener(VmAbortListener {
                callback,
                promise: VmValue::undefined(),
                timer: None,
                signal: signal.as_obj(),
                target: None,
                active: true,
            }));
            let _listener_root = RootGuard::new(listener);
            if crate::vm::primitive::truthy(crate::vm::object::member_get(signal, "aborted")) {
                if is_callable(callback) {
                    let _ = crate::vm::object::call_value(
                        callback,
                        &[crate::vm::object::member_get(signal, "reason")],
                    );
                }
            } else if let Some(id) = signal.as_obj() {
                with_heap(|heap| {
                    let _ = heap.with_object_mut(id, |object| {
                        if let HeapObject::AbortSignal(signal) = object {
                            signal.listeners.push(listener.as_obj().unwrap());
                        }
                    });
                });
            }
            listener
        }
        "waitAborted" => {
            let _signal_root = RootGuard::new(signal);
            if crate::vm::primitive::truthy(crate::vm::object::member_get(signal, "aborted")) {
                return promise_resolved(crate::vm::object::member_get(signal, "reason"));
            }
            let promise = promise_new();
            let _promise_root = RootGuard::new(promise);
            let listener =
                abort_signal_call_method(signal, "addEventListener", &[VmValue::undefined()]);
            let _listener_root = RootGuard::new(listener);
            if let Some(id) = listener.as_obj() {
                with_heap(|heap| {
                    let _ = heap.with_object_mut(id, |object| {
                        if let HeapObject::AbortListener(listener) = object {
                            listener.promise = promise;
                        }
                    });
                });
            }
            promise
        }
        _ => trap(&format!("AbortSignal method not found: {name}")),
    }
}

pub fn abort_listener_dispose(value: VmValue) {
    let Some(listener_id) = value.as_obj() else {
        return;
    };
    let signal_id = with_heap(|heap| match heap.object(listener_id) {
        Some(HeapObject::AbortListener(listener)) if listener.active => listener.signal,
        _ => None,
    });
    if let Some(signal_id) = signal_id {
        with_heap(|heap| {
            let _ = heap.with_object_mut(signal_id, |object| {
                if let HeapObject::AbortSignal(signal) = object {
                    signal.listeners.retain(|id| *id != listener_id);
                }
            });
        });
    }
    with_heap(|heap| {
        let _ = heap.with_object_mut(listener_id, |object| {
            if let HeapObject::AbortListener(listener) = object {
                listener.active = false;
                listener.signal = None;
                listener.timer = None;
            }
        });
    });
}
