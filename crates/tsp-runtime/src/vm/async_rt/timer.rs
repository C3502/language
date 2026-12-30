use super::*;

pub fn timer_new(delay_ms: f64, callback: VmValue, kind: u8, signal: Option<VmValue>) -> VmValue {
    let _roots = RootGuard::new_many(&[callback, signal.unwrap_or_else(VmValue::undefined)]);
    register_timer_step_hook(step_timer_jobs);
    crate::vm::object::install_timer_hooks(timer_member_get, timer_call_method);
    let promise = if kind == 0 || kind == 1 {
        promise_new()
    } else {
        VmValue::undefined()
    };
    let _promise_root = RootGuard::new(promise);
    let now = timer::now_ms() as f64;
    let timer_value = alloc_object(HeapObject::Timer(VmTimer {
        callback,
        promise,
        abort_reason: VmValue::undefined(),
        signal: signal.and_then(|value| value.as_obj()),
        listener: None,
        deadline_ms: now + delay_ms.max(0.0),
        delay_ms: delay_ms.max(0.0),
        sequence: TIMER_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        kind,
        active: true,
        interval_ticks: 0,
        interval_pending: Vec::new(),
        interval_disposed: false,
    }));
    if let Some(id) = timer_value.as_obj() {
        with_runtime(|runtime| runtime.active_timers.push(id));
    }
    if let Some(signal) = signal {
        let listener =
            abort_signal_call_method(signal, "addEventListener", &[VmValue::undefined()]);
        if let (Some(timer_id), Some(listener_id)) = (timer_value.as_obj(), listener.as_obj()) {
            with_heap(|heap| {
                let _ = heap.with_object_mut(timer_id, |object| {
                    if let HeapObject::Timer(timer) = object {
                        timer.listener = Some(listener_id);
                    }
                });
                let _ = heap.with_object_mut(listener_id, |object| {
                    if let HeapObject::AbortListener(listener) = object {
                        listener.timer = Some(timer_id);
                        if kind != 0 && kind != 2 {
                            listener.promise = promise;
                        }
                    }
                });
            });
        }
    }
    timer_value
}

pub fn timer_dispose(value: VmValue) {
    if let Some(id) = value.as_obj() {
        let pending = with_heap(|heap| {
            let mut pending = Vec::new();
            let _ = heap.with_object_mut(id, |object| {
                if let HeapObject::Timer(timer) = object {
                    timer.active = false;
                    if timer.kind == 2 && !timer.interval_disposed {
                        timer.interval_disposed = true;
                        pending = std::mem::take(&mut timer.interval_pending);
                    }
                }
            });
            pending
        });
        with_runtime(|runtime| runtime.active_timers.retain(|timer_id| *timer_id != id));
        let done = collections::iterator_result(false, VmValue::undefined());
        for promise in pending {
            set_promise(promise, VmPromiseState::Fulfilled, done);
        }
    }
}

pub fn timer_reset(value: VmValue, args: &[VmValue]) {
    let delay = args
        .first()
        .and_then(|value| value.as_int())
        .unwrap_or_else(|| {
            with_heap(|heap| match value.as_obj().and_then(|id| heap.object(id)) {
                Some(HeapObject::Timer(timer)) => timer.delay_ms as i64,
                _ => trap("expected a Timer"),
            })
        });
    if let Some(id) = value.as_obj() {
        if delay < 0 {
            trap("Timer duration must be a non-negative Int");
        }
        with_heap(|heap| {
            let _ = heap.with_object_mut(id, |object| {
                if let HeapObject::Timer(timer) = object {
                    timer.delay_ms = delay.max(0) as f64;
                    timer.deadline_ms = timer::now_ms() as f64 + timer.delay_ms;
                    timer.sequence = TIMER_SEQUENCE.fetch_add(1, Ordering::Relaxed);
                    timer.active = true;
                }
            });
        });
        with_runtime(|runtime| {
            if !runtime.active_timers.contains(&id) {
                runtime.active_timers.push(id);
            }
        });
    }
}

pub fn step_timer_jobs() -> bool {
    let ids = with_runtime(|runtime| runtime.active_timers.clone());
    if ids.is_empty() {
        return false;
    }
    let now = timer::now_ms() as f64;
    let Some((id, deadline)) = ids
        .into_iter()
        .filter_map(|id| {
            with_heap(|heap| match heap.object(id) {
                Some(HeapObject::Timer(timer)) if timer.active => Some((id, timer.deadline_ms)),
                _ => None,
            })
        })
        .min_by(|a, b| {
            a.1.total_cmp(&b.1).then_with(|| {
                let sa = with_heap(|heap| match heap.object(a.0) {
                    Some(HeapObject::Timer(timer)) => timer.sequence,
                    _ => 0,
                });
                let sb = with_heap(|heap| match heap.object(b.0) {
                    Some(HeapObject::Timer(timer)) => timer.sequence,
                    _ => 0,
                });
                sa.cmp(&sb)
            })
        })
    else {
        with_runtime(|runtime| runtime.active_timers.clear());
        return false;
    };
    if deadline > now {
        timer::sleep_ms((deadline - now).ceil() as u64);
    }
    let Some(snapshot) = with_heap(|heap| match heap.object(id) {
        Some(HeapObject::Timer(timer)) => Some(timer.clone()),
        _ => None,
    }) else {
        return false;
    };
    if !snapshot.active {
        return true;
    }
    match snapshot.kind {
        0 => {
            timer_dispose(VmValue::obj(id));
            set_promise(
                snapshot.promise,
                VmPromiseState::Fulfilled,
                VmValue::undefined(),
            );
        }
        1 => {
            if is_promise(snapshot.promise) {
                set_promise(
                    snapshot.promise,
                    VmPromiseState::Fulfilled,
                    VmValue::undefined(),
                );
            }
            timer_dispose(VmValue::obj(id));
            if is_callable(snapshot.callback) {
                let _ = crate::vm::object::call_value(snapshot.callback, &[]);
            }
        }
        2 => {
            let (promise, tick, keep_active) = with_heap(|heap| {
                let mut result = (VmValue::undefined(), 0_u64, false);
                let _ = heap.with_object_mut(id, |object| {
                    if let HeapObject::Timer(timer) = object {
                        if let Some(promise) = timer.interval_pending.first().copied() {
                            timer.interval_pending.remove(0);
                            result = (
                                promise,
                                timer.interval_ticks,
                                !timer.interval_pending.is_empty(),
                            );
                            timer.interval_ticks = timer.interval_ticks.saturating_add(1);
                        }
                        timer.active = result.2;
                        if result.2 {
                            timer.deadline_ms = timer::now_ms() as f64 + timer.delay_ms;
                        }
                    }
                });
                result
            });
            if is_promise(promise) {
                set_promise(
                    promise,
                    VmPromiseState::Fulfilled,
                    collections::iterator_result(true, VmValue::int(tick as i64)),
                );
            }
            if !keep_active {
                with_runtime(|runtime| runtime.active_timers.retain(|timer_id| *timer_id != id));
            }
        }
        3 => {
            timer_dispose(VmValue::obj(id));
            if let Some(signal) = snapshot.signal {
                abort_signal_abort(VmValue::obj(signal), snapshot.abort_reason);
            }
        }
        _ => timer_dispose(VmValue::obj(id)),
    }
    true
}

pub fn timer_member_get(receiver: VmValue, name: &str) -> VmValue {
    if name == "active" {
        return crate::vm::object::member_get(receiver, name);
    }
    crate::vm::object::bound_method(receiver, name)
}

pub fn timer_call_method(receiver: VmValue, name: &str, args: &[VmValue]) -> VmValue {
    match name {
        "dispose" | "__tsp_dispose_if_present" => {
            timer_dispose(receiver);
            VmValue::undefined()
        }
        "reset" => {
            timer_reset(receiver, args);
            VmValue::undefined()
        }
        "next" => {
            let (is_interval, disposed) =
                with_heap(
                    |heap| match receiver.as_obj().and_then(|id| heap.object(id)) {
                        Some(HeapObject::Timer(timer)) => {
                            (timer.kind == 2, timer.interval_disposed)
                        }
                        _ => trap("expected a Timer"),
                    },
                );
            if !is_interval {
                trap("Timer.next is only available on intervals");
            }
            if disposed {
                return promise_resolved(collections::iterator_result(false, VmValue::undefined()));
            }
            let promise = promise_new();
            if let Some(id) = receiver.as_obj() {
                with_heap(|heap| {
                    let _ = heap.with_object_mut(id, |object| {
                        if let HeapObject::Timer(timer) = object {
                            timer.interval_pending.push(promise);
                            timer.active = true;
                            timer.deadline_ms = timer::now_ms() as f64 + timer.delay_ms;
                        }
                    });
                });
                with_runtime(|runtime| {
                    if !runtime.active_timers.contains(&id) {
                        runtime.active_timers.push(id);
                    }
                });
            }
            promise
        }
        "iterator" => receiver,
        _ => trap(&format!("Timer method not found: {name}")),
    }
}
