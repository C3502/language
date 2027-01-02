use super::*;
use crate::vm::abi::VmRootFrame;
use crate::vm::{pop_roots, push_roots};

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
    generator_new_with_kind(step, slot_count, self_val, false, false, false)
}

pub fn effect_new(step: GeneratorStep, slot_count: usize, self_val: VmValue) -> VmValue {
    generator_new_with_kind(step, slot_count, self_val, true, false, false)
}

pub fn effect_async_new(step: GeneratorStep, slot_count: usize, self_val: VmValue) -> VmValue {
    generator_new_with_kind(step, slot_count, self_val, true, true, false)
}

/// Allocates a generator whose body may suspend on algebraic-effect
/// operations. Its value is a user-visible iterator; a step that performs an
/// operation yields a pending descriptor instead of an `IteratorResult`.
pub fn effect_generator_new(step: GeneratorStep, slot_count: usize, self_val: VmValue) -> VmValue {
    generator_new_with_kind(step, slot_count, self_val, false, false, true)
}

fn generator_new_with_kind(
    step: GeneratorStep,
    slot_count: usize,
    self_val: VmValue,
    effectful: bool,
    effect_async: bool,
    effect_generator: bool,
) -> VmValue {
    crate::vm::object::install_generator_hooks(generator_member_get, generator_call_method);
    let mut slots = vec![VmValue::undefined(); slot_count];
    let frame = VmGeneratorFrame {
        state: 0,
        ctrl: 0,
        ctrl_loop: 0,
        slots: slots.as_mut_ptr(),
        self_val,
        dispose_requested: false,
        input: VmValue::undefined(),
        pending_effect: false,
        input_throw: false,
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
        effectful,
        effect_async,
        effect_generator,
        step: Some(step),
    }))
}

pub fn generator_next(value: VmValue) -> VmValue {
    generator_next_with_input(value, VmValue::undefined())
}

pub fn generator_next_with_input(value: VmValue, input: VmValue) -> VmValue {
    generator_resume_with(value, input, false)
}

/// Resumes a generator by throwing `error` at its suspended `yield` /
/// `PerformEffect` point (`generator.throw(error)` semantics).
pub fn generator_throw_with_input(value: VmValue, error: VmValue) -> VmValue {
    generator_resume_with(value, error, true)
}

fn generator_resume_with(value: VmValue, input: VmValue, input_throw: bool) -> VmValue {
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
        if input_throw {
            error::raise(input);
            return VmValue::undefined();
        }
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
    let _roots = RootGuard::new_many(&[
        value,
        snapshot.self_val,
        snapshot.sub_iter,
        snapshot.return_value,
    ]);
    // The generated step writes freshly allocated values straight into the
    // live `slots` buffer.  Link that buffer into the shadow stack rather than
    // rooting a copy taken at entry, otherwise a GC triggered mid-step can
    // reclaim objects written after the snapshot was taken.
    let mut root_frame = VmRootFrame::default();
    push_roots(&mut root_frame, &mut slots);
    let mut done = false;
    let mut frame = VmGeneratorFrame {
        state: snapshot.state,
        ctrl: snapshot.ctrl,
        ctrl_loop: snapshot.ctrl_loop,
        slots: slots.as_mut_ptr(),
        self_val: snapshot.self_val,
        dispose_requested: snapshot.dispose_requested,
        input,
        pending_effect: false,
        input_throw,
    };
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::Generator(generator) = object {
                generator.status = VmGeneratorStatus::Running;
            }
        });
    });
    let result = step.call(&mut frame, &mut done);
    pop_roots(&mut root_frame);
    let callback_failed = error_pending();
    let pending_effect = frame.pending_effect;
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
    if snapshot.effect_generator && pending_effect && !done {
        return wrap_effect_generator_pending(result);
    }
    collections::iterator_result(!done, result)
}

fn wrap_effect_generator_pending(pending: VmValue) -> VmValue {
    alloc_effect_control(4, 0, pending)
}

pub fn is_effect_generator_pending(value: VmValue) -> bool {
    matches!(
        crate::vm::object::object_snapshot(value),
        Some(HeapObject::EffectControl(control)) if control.kind == 4
    )
}

pub fn unwrap_effect_generator_pending(value: VmValue) -> VmValue {
    match crate::vm::object::object_snapshot(value) {
        Some(HeapObject::EffectControl(control)) if control.kind == 4 => control.value,
        _ => trap("invalid effect generator pending descriptor"),
    }
}

pub fn is_effect_frame(value: VmValue) -> bool {
    value.as_obj().is_some_and(|id| {
        with_heap(|heap| {
            matches!(heap.object(id), Some(HeapObject::Generator(generator)) if generator.effectful)
        })
    })
}

pub fn effect_step(
    value: VmValue,
    has_input: bool,
    input: VmValue,
    input_throw: bool,
    done: &mut bool,
) -> VmValue {
    let result = generator_resume_with(
        value,
        if has_input {
            input
        } else {
            VmValue::undefined()
        },
        has_input && input_throw,
    );
    if error_pending() {
        *done = true;
        return VmValue::undefined();
    }
    match crate::vm::object::object_snapshot(result) {
        Some(HeapObject::Enum(result)) if result.payload.len() == 1 => {
            *done = result.variant == 1;
            result.payload[0]
        }
        _ => trap("invalid effect frame step result"),
    }
}

pub fn marker_kind_public(value: VmValue) -> i64 {
    marker_kind(value)
}

pub fn effect_control_new(kind: i64, target: i64, value: VmValue) -> VmValue {
    if !(1..=3).contains(&kind) {
        trap("invalid effect control kind");
    }
    alloc_effect_control(kind as u8, target, value)
}

fn alloc_effect_control(kind: u8, target: i64, value: VmValue) -> VmValue {
    let _root = RootGuard::new(value);
    alloc_object(HeapObject::EffectControl(crate::vm::VmEffectControl {
        kind,
        target,
        value,
    }))
}

pub fn effect_control_kind(value: VmValue) -> i64 {
    match crate::vm::object::object_snapshot(value) {
        Some(HeapObject::EffectControl(control)) => i64::from(control.kind),
        _ => 0,
    }
}

pub fn effect_control_target(value: VmValue) -> i64 {
    match crate::vm::object::object_snapshot(value) {
        Some(HeapObject::EffectControl(control)) => control.target,
        _ => 0,
    }
}

pub fn effect_control_value(value: VmValue) -> VmValue {
    match crate::vm::object::object_snapshot(value) {
        Some(HeapObject::EffectControl(control)) => control.value,
        _ => VmValue::undefined(),
    }
}

/// Reads an integer field out of a runtime-private control object.
pub fn encoded_control_int(value: VmValue, index: i64) -> i64 {
    match index {
        0 => effect_control_kind(value),
        1 => effect_control_target(value),
        _ => 0,
    }
}

fn marker_kind(value: VmValue) -> i64 {
    let kind = effect_control_kind(value);
    match kind {
        1..=3 => kind,
        _ => 0,
    }
}

/// Removes a non-local control marker (return / break / continue) from the
/// pending-error channel. `kind_out` is 1 for return, 2 for break, 3 for
/// continue and 0 when the pending error is an ordinary error. For a return
/// marker the return value is returned; for jump markers the payload is the
/// target loop id, reported through `target_out`.
pub fn take_effect_control(kind_out: &mut i64, target_out: &mut i64) -> VmValue {
    *kind_out = 0;
    *target_out = 0;
    if !error_pending() {
        return VmValue::undefined();
    }
    let pending = error::try_take().value;
    let kind = marker_kind(pending);
    if kind == 0 {
        error::raise(pending);
        return VmValue::undefined();
    }
    let payload = effect_control_value(pending);
    let target = effect_control_target(pending);
    *kind_out = kind;
    *target_out = target;
    if kind == 1 {
        payload
    } else {
        VmValue::undefined()
    }
}

/// Consumes a break/continue marker whose target loop id is `expected`,
/// returning the marker kind (2 = break, 3 = continue). Non-matching pending
/// errors (including other targets) stay pending.
pub fn take_effect_jump(expected: i64) -> Option<i64> {
    if !error_pending() {
        return None;
    }
    let pending = error::try_take().value;
    let kind = marker_kind(pending);
    if kind == 2 || kind == 3 {
        let target = effect_control_target(pending);
        if target == expected {
            return Some(kind);
        }
    }
    error::raise(pending);
    None
}

/// Re-raises a non-local jump marker after it propagated through an effect
/// frame whose driver does not own the target loop.
pub fn raise_effect_jump(kind: i64, target: i64) {
    error::raise(effect_control_new(kind, target, VmValue::undefined()));
}

/// Re-raises a non-local return marker after an enclosing driver has
/// inspected or temporarily unwrapped it.
pub fn raise_effect_control(kind: i64, target: i64, value: VmValue) {
    error::raise(effect_control_new(kind, target, value));
}

fn take_return_marker() -> Option<VmValue> {
    let mut kind = 0;
    let mut target = 0;
    let value = take_effect_control(&mut kind, &mut target);
    if kind == 1 {
        return Some(value);
    }
    if kind == 2 || kind == 3 {
        raise_effect_jump(kind, target);
    }
    None
}

/// Consumes a non-local-return marker from the pending-error channel. The
/// marker is private to the effect protocol; ordinary errors are restored.
pub fn take_effect_return() -> Option<VmValue> {
    take_return_marker()
}

/// Drives an effect-marked frame that is not nested in another effectful
/// computation.  Any operation left over here has no enclosing handler.
pub fn effect_run(value: VmValue) -> VmValue {
    if !is_effect_frame(value) {
        return value;
    }
    let is_async = with_heap(|heap| {
        value.as_obj().is_some_and(|id| {
            matches!(heap.object(id), Some(HeapObject::Generator(generator)) if generator.effect_async)
        })
    });
    let has_input = false;
    let input = VmValue::undefined();
    let mut done = false;
    let result = effect_step(value, has_input, input, false, &mut done);
    if error_pending() {
        if let Some(returned) = take_return_marker() {
            return if is_async {
                async_return(returned)
            } else {
                returned
            };
        }
        return if is_async {
            async_return(VmValue::undefined())
        } else {
            VmValue::undefined()
        };
    }
    if done {
        return if is_async {
            async_return(result)
        } else {
            result
        };
    }
    trap("unhandled algebraic effect");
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
            let _roots = RootGuard::new_many(&[value, snapshot.self_val, snapshot.sub_iter]);
            // The disposer step writes into the live slot buffer; link it into
            // the shadow stack so objects allocated during the step stay rooted.
            let mut root_frame = VmRootFrame::default();
            push_roots(&mut root_frame, &mut slots);
            let mut frame = VmGeneratorFrame {
                state: snapshot.state,
                ctrl: snapshot.ctrl,
                ctrl_loop: snapshot.ctrl_loop,
                slots: slots.as_mut_ptr(),
                self_val: snapshot.self_val,
                dispose_requested: true,
                input: VmValue::undefined(),
                pending_effect: false,
                input_throw: false,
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
            pop_roots(&mut root_frame);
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

pub fn generator_call_method(receiver: VmValue, name: &str, args: &[VmValue]) -> VmValue {
    let is_async_generator = receiver.as_obj().is_some_and(|id| {
        with_heap(|heap| matches!(heap.object(id), Some(HeapObject::AsyncGenerator(_))))
    });
    match name {
        "next" if is_async_generator => async_gen_next(receiver),
        "next" => generator_next_with_input(
            receiver,
            args.first().copied().unwrap_or_else(VmValue::undefined),
        ),
        "throw" if !is_async_generator => generator_throw_with_input(
            receiver,
            args.first().copied().unwrap_or_else(VmValue::undefined),
        ),
        "dispose" | "__tsp_dispose_if_present" if is_async_generator => async_gen_dispose(receiver),
        "dispose" | "__tsp_dispose_if_present" => generator_dispose(receiver),
        "iterator" | "Symbol.iterator" => receiver,
        _ => trap(&format!("Generator method not found: {name}")),
    }
}
