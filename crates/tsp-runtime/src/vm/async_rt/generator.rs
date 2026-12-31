use super::*;

pub fn async_return(value: VmValue) -> VmValue {
    if error_pending() {
        return promise_rejected(error::try_take().value);
    }
    let promise = promise_new();
    adopt(promise, value);
    promise
}

pub fn await_value(value: VmValue) -> VmValue {
    let promise = promise_resolved(value);
    // The awaited promise and its eventual value must remain live while
    // draining jobs.  A reaction may allocate enough temporary objects to
    // trigger GC before this function returns the snapshot below.
    let _roots = RootGuard::new_many(&[promise, value]);
    let reaction = alloc_object(HeapObject::Reaction(VmReaction {
        kind: REACTION_AWAIT,
        index: 0,
        source_rejected: false,
        original_rejected: false,
        await_done: false,
        child: None,
        aggregate: None,
        on_fulfilled: VmValue::undefined(),
        on_rejected: VmValue::undefined(),
        callback: VmValue::undefined(),
        source_value: VmValue::undefined(),
        original_value: VmValue::undefined(),
        next: None,
    }));
    let _reaction_root = RootGuard::new(reaction);
    attach(promise, reaction);
    loop {
        let done = with_heap(|heap| match reaction.as_obj() {
            Some(id) => match heap.object(id) {
                Some(HeapObject::Reaction(reaction)) => reaction.await_done,
                _ => false,
            },
            None => false,
        });
        if done {
            break;
        }
        if !step_microtask() && !try_step_timer_jobs() {
            trap("await on an unresolved Promise");
        }
    }
    let state = promise_snapshot(promise);
    if state.state == VmPromiseState::Rejected {
        error::raise(state.value);
        return VmValue::undefined();
    }
    state.value
}

pub fn generator_new(step: GeneratorStep, slot_count: usize, self_val: VmValue) -> VmValue {
    crate::vm::object::install_generator_hooks(generator_member_get, generator_call_method);
    let mut slots = vec![VmValue::undefined(); slot_count];
    let frame = VmGeneratorFrame {
        state: 0,
        ctrl: 0,
        ctrl_loop: 0,
        slots: slots.as_mut_ptr(),
        self_val,
        dispose_requested: false,
    };
    let _ = frame;
    let _root = RootGuard::new(self_val);
    alloc_object(HeapObject::Generator(VmGenerator {
        status: VmGeneratorStatus::Suspended,
        state: 0,
        slots,
        self_val,
        sub_iter: VmValue::undefined(),
        return_value: VmValue::undefined(),
        ctrl: 0,
        ctrl_loop: 0,
        dispose_requested: false,
        step: Some(step),
    }))
}

pub fn generator_next(value: VmValue) -> VmValue {
    let id = value
        .as_obj()
        .unwrap_or_else(|| trap("expected a generator"));
    let snapshot = with_heap(|heap| match heap.object(id) {
        Some(HeapObject::Generator(generator)) => generator.clone(),
        _ => trap("expected a generator"),
    });
    if snapshot.status == VmGeneratorStatus::Completed
        || snapshot.status == VmGeneratorStatus::Disposed
    {
        return collections::iterator_result(false, VmValue::undefined());
    }
    if snapshot.status == VmGeneratorStatus::Running {
        trap("generator is already running");
    }
    if error_pending() {
        with_heap(|heap| {
            let _ = heap.with_object_mut(id, |object| {
                if let HeapObject::Generator(generator) = object {
                    generator.status = VmGeneratorStatus::Completed;
                }
            });
        });
        return VmValue::undefined();
    }
    let Some(step) = snapshot.step else {
        return collections::iterator_result(false, VmValue::undefined());
    };
    let mut slots = snapshot.slots;
    let mut roots = RootGuard::new_many(&[
        value,
        snapshot.self_val,
        snapshot.sub_iter,
        snapshot.return_value,
    ]);
    for slot in slots.iter().copied() {
        roots.push(slot);
    }
    let mut done = false;
    let mut frame = VmGeneratorFrame {
        state: snapshot.state,
        ctrl: snapshot.ctrl,
        ctrl_loop: snapshot.ctrl_loop,
        slots: slots.as_mut_ptr(),
        self_val: snapshot.self_val,
        dispose_requested: snapshot.dispose_requested,
    };
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::Generator(generator) = object {
                generator.status = VmGeneratorStatus::Running;
            }
        });
    });
    let result = step.call(&mut frame, &mut done);
    let callback_failed = error_pending();
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::Generator(generator) = object {
                generator.state = frame.state;
                generator.ctrl = frame.ctrl;
                generator.ctrl_loop = frame.ctrl_loop;
                generator.dispose_requested = frame.dispose_requested;
                generator.slots = slots;
                generator.status = if callback_failed {
                    VmGeneratorStatus::Completed
                } else if done {
                    generator.return_value = result;
                    VmGeneratorStatus::Completed
                } else {
                    VmGeneratorStatus::Suspended
                };
            }
        });
    });
    if error_pending() {
        return VmValue::undefined();
    }
    collections::iterator_result(!done, result)
}

pub fn generator_dispose(value: VmValue) -> VmValue {
    let Some(id) = value.as_obj() else {
        return VmValue::undefined();
    };
    let snapshot = with_heap(|heap| match heap.object(id) {
        Some(HeapObject::Generator(generator)) => Some(generator.clone()),
        _ => None,
    });
    let Some(snapshot) = snapshot else {
        return VmValue::undefined();
    };
    if snapshot.status == VmGeneratorStatus::Running {
        trap("cannot dispose a running generator");
    }
    if snapshot.status == VmGeneratorStatus::Suspended {
        if let Some(step) = snapshot.step {
            let mut slots = snapshot.slots;
            let mut roots = RootGuard::new_many(&[value, snapshot.self_val, snapshot.sub_iter]);
            for slot in slots.iter().copied() {
                roots.push(slot);
            }
            let mut frame = VmGeneratorFrame {
                state: snapshot.state,
                ctrl: snapshot.ctrl,
                ctrl_loop: snapshot.ctrl_loop,
                slots: slots.as_mut_ptr(),
                self_val: snapshot.self_val,
                dispose_requested: true,
            };
            with_heap(|heap| {
                let _ = heap.with_object_mut(id, |object| {
                    if let HeapObject::Generator(generator) = object {
                        generator.dispose_requested = true;
                        generator.status = VmGeneratorStatus::Running;
                    }
                });
            });
            let mut done = false;
            let _ = step.call(&mut frame, &mut done);
            with_heap(|heap| {
                let _ = heap.with_object_mut(id, |object| {
                    if let HeapObject::Generator(generator) = object {
                        generator.state = frame.state;
                        generator.ctrl = frame.ctrl;
                        generator.ctrl_loop = frame.ctrl_loop;
                        generator.dispose_requested = frame.dispose_requested;
                        generator.slots = slots;
                        generator.status = VmGeneratorStatus::Disposed;
                    }
                });
            });
            return VmValue::undefined();
        }
    }
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::Generator(generator) = object {
                generator.dispose_requested = true;
                generator.status = VmGeneratorStatus::Disposed;
            }
        });
    });
    VmValue::undefined()
}

pub fn generator_member_get(receiver: VmValue, name: &str) -> VmValue {
    if name == "iterator" || name == "Symbol.iterator" {
        receiver
    } else {
        crate::vm::object::bound_method(receiver, name)
    }
}

pub fn generator_call_method(receiver: VmValue, name: &str, _args: &[VmValue]) -> VmValue {
    let is_async_generator = receiver.as_obj().is_some_and(|id| {
        with_heap(|heap| matches!(heap.object(id), Some(HeapObject::AsyncGenerator(_))))
    });
    match name {
        "next" if is_async_generator => async_gen_next(receiver),
        "next" => generator_next(receiver),
        "dispose" | "__tsp_dispose_if_present" if is_async_generator => async_gen_dispose(receiver),
        "dispose" | "__tsp_dispose_if_present" => generator_dispose(receiver),
        "iterator" | "Symbol.iterator" => receiver,
        _ => trap(&format!("Generator method not found: {name}")),
    }
}
