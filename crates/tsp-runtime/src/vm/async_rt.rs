//! Cooperative async runtime for the safe handle VM.
//!
//! The implementation deliberately snapshots heap state before calling user
//! code.  No `RefCell` borrow is held while a `VmFn` or a Rust callback runs.

use crate::core::timer;
use std::sync::atomic::{AtomicU64, Ordering};

use super::abi::{VmObjKind, VmValue};
use super::collections;
use super::error::{self, error_pending, trap};
use super::heap::{
    HeapObject, RootGuard, VmAbortController, VmAbortListener, VmAbortSignal, VmGenerator,
    VmGeneratorStatus, VmPromise, VmPromiseState, VmReaction, VmTimer,
};
use super::{alloc_object, with_heap, with_runtime, ObjId};

const REACTION_THEN: u8 = 0;
const REACTION_FINALLY: u8 = 1;
const REACTION_ALL: u8 = 2;
const REACTION_SETTLED: u8 = 3;
const REACTION_ANY: u8 = 4;
const REACTION_RACE: u8 = 5;
const REACTION_ADOPT: u8 = 6;
const REACTION_FINALLY_FORWARD: u8 = 7;
const REACTION_AWAIT: u8 = 8;
static TIMER_SEQUENCE: AtomicU64 = AtomicU64::new(1);

pub const PROMISE_SETTLED_RESULT: u32 = super::stdlib::PROMISE_SETTLED_RESULT;
pub const SETTLE_MODE: u32 = super::stdlib::SETTLE_MODE;
pub const ITERATOR_RESULT: u32 = super::stdlib::ITERATOR_RESULT;

/// ABI-shaped generator frame used by generated state-machine adapters.
#[repr(C)]
pub struct VmGeneratorFrame {
    pub state: i32,
    pub ctrl: i32,
    pub ctrl_loop: u32,
    pub slots: *mut VmValue,
    pub self_val: VmValue,
    pub dispose_requested: bool,
}

/// Safe generator step callback. `done` is set by the callback when it returns.
pub type GeneratorStep = fn(&mut VmGeneratorFrame, &mut bool) -> VmValue;

fn is_callable(value: VmValue) -> bool {
    matches!(
        value
            .as_obj()
            .and_then(|id| with_heap(|h| h.object(id).map(HeapObject::kind))),
        Some(
            VmObjKind::Closure
                | VmObjKind::BoundMethod
                | VmObjKind::Builtin
                | VmObjKind::MethodGroup
        )
    )
}

fn promise_snapshot(value: VmValue) -> VmPromise {
    let Some(id) = value.as_obj() else {
        trap("expected a Promise");
    };
    with_heap(|heap| match heap.object(id) {
        Some(HeapObject::Promise(promise)) => promise.clone(),
        _ => trap("expected a Promise"),
    })
}

fn promise_id(value: VmValue) -> ObjId {
    value
        .as_obj()
        .filter(|id| with_heap(|h| matches!(h.object(*id), Some(HeapObject::Promise(_)))))
        .unwrap_or_else(|| trap("expected a Promise"))
}

fn set_promise(value: VmValue, state: VmPromiseState, result: VmValue) {
    let id = promise_id(value);
    let (reactions, was_pending) = with_heap(|heap| {
        let mut reactions = Vec::new();
        let mut was_pending = false;
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::Promise(promise) = object {
                if promise.state == VmPromiseState::Pending {
                    was_pending = true;
                    promise.state = state;
                    promise.value = result;
                    reactions = std::mem::take(&mut promise.reactions);
                }
            }
        });
        (reactions, was_pending)
    });
    if !was_pending {
        return;
    }
    for reaction_id in &reactions {
        let _ = with_heap(|heap| {
            heap.with_object_mut(*reaction_id, |object| {
                if let HeapObject::Reaction(reaction) = object {
                    reaction.source_value = result;
                    reaction.source_rejected = state == VmPromiseState::Rejected;
                }
            })
        });
    }
    let handled = with_heap(|heap| {
        heap.object(id)
            .and_then(|object| match object {
                HeapObject::Promise(promise) => Some(promise.handled),
                _ => None,
            })
            .unwrap_or(false)
    });
    with_runtime(|runtime| {
        runtime.active_timers.retain(|timer_id| *timer_id != id);
        if state == VmPromiseState::Rejected
            && !handled
            && !runtime.unhandled_rejections.contains(&id)
        {
            runtime.unhandled_rejections.push(id);
        }
        runtime.microtasks.extend(reactions);
    });
}

fn adopt(child: VmValue, value: VmValue) {
    let _roots = RootGuard::new_many(&[child, value]);
    if child == value {
        set_promise(
            child,
            VmPromiseState::Rejected,
            error::std_error_new("TypeError", "Chaining cycle detected"),
        );
        return;
    }
    if is_promise(value) {
        let reaction = alloc_object(HeapObject::Reaction(VmReaction {
            kind: REACTION_ADOPT,
            index: 0,
            source_rejected: false,
            original_rejected: false,
            await_done: false,
            child: child.as_obj(),
            aggregate: None,
            on_fulfilled: VmValue::undefined(),
            on_rejected: VmValue::undefined(),
            callback: VmValue::undefined(),
            source_value: VmValue::undefined(),
            original_value: VmValue::undefined(),
            next: None,
        }));
        attach(value, reaction);
    } else {
        set_promise(child, VmPromiseState::Fulfilled, value);
    }
}

fn is_promise(value: VmValue) -> bool {
    value
        .as_obj()
        .is_some_and(|id| with_heap(|h| matches!(h.object(id), Some(HeapObject::Promise(_)))))
}

fn attach(source: VmValue, reaction: VmValue) {
    let source_id = promise_id(source);
    let reaction_id = reaction
        .as_obj()
        .unwrap_or_else(|| trap("invalid Promise reaction"));
    let snapshot = promise_snapshot(source);
    with_heap(|heap| {
        let _ = heap.with_object_mut(reaction_id, |object| {
            if let HeapObject::Reaction(reaction) = object {
                reaction.source_value = snapshot.value;
                reaction.source_rejected = snapshot.state == VmPromiseState::Rejected;
            }
        });
        let _ = heap.with_object_mut(source_id, |object| {
            if let HeapObject::Promise(promise) = object {
                promise.handled = true;
                promise.reactions.push(reaction_id);
            }
        });
    });
    with_runtime(|runtime| {
        runtime.unhandled_rejections.retain(|id| *id != source_id);
    });
    if snapshot.state != VmPromiseState::Pending {
        with_runtime(|runtime| runtime.microtasks.push(reaction_id));
    }
}

fn reaction_snapshot(id: ObjId) -> Option<VmReaction> {
    with_heap(|heap| match heap.object(id) {
        Some(HeapObject::Reaction(reaction)) => Some(*reaction),
        _ => None,
    })
}

fn settle_child_from_reaction(reaction: &VmReaction, source: VmValue) {
    let Some(child) = reaction.child.map(VmValue::obj) else {
        return;
    };
    if reaction.kind == REACTION_ADOPT {
        if reaction.source_rejected {
            set_promise(child, VmPromiseState::Rejected, source);
        } else {
            adopt(child, source);
        }
    } else if reaction.kind == REACTION_FINALLY_FORWARD {
        set_promise(
            child,
            if reaction.original_rejected {
                VmPromiseState::Rejected
            } else {
                VmPromiseState::Fulfilled
            },
            reaction.original_value,
        );
    }
}

fn run_reaction(id: ObjId) {
    let Some(reaction) = reaction_snapshot(id) else {
        return;
    };
    let source = reaction.source_value;
    if reaction.kind == REACTION_AWAIT {
        let _ = with_heap(|heap| {
            heap.with_object_mut(id, |object| {
                if let HeapObject::Reaction(reaction) = object {
                    reaction.await_done = true;
                }
            })
        });
        return;
    }
    if reaction.kind == REACTION_ADOPT || reaction.kind == REACTION_FINALLY_FORWARD {
        settle_child_from_reaction(&reaction, source);
        return;
    }
    if matches!(
        reaction.kind,
        REACTION_ALL | REACTION_SETTLED | REACTION_ANY | REACTION_RACE
    ) {
        let Some(aggregate) = reaction.aggregate.map(VmValue::obj) else {
            return;
        };
        let aggregate_state = promise_snapshot(aggregate).state;
        if aggregate_state != VmPromiseState::Pending {
            return;
        }
        if reaction.kind == REACTION_ALL && reaction.source_rejected {
            set_promise(aggregate, VmPromiseState::Rejected, source);
            return;
        }
        if reaction.kind == REACTION_RACE {
            set_promise(
                aggregate,
                if reaction.source_rejected {
                    VmPromiseState::Rejected
                } else {
                    VmPromiseState::Fulfilled
                },
                source,
            );
            return;
        }
        if reaction.kind == REACTION_ANY && !reaction.source_rejected {
            set_promise(aggregate, VmPromiseState::Fulfilled, source);
            return;
        }
        let mut finished = false;
        let mut result_values = Vec::new();
        let settled_value = if reaction.kind == REACTION_SETTLED {
            Some(super::collections::standard_enum(
                "SettledResult",
                PROMISE_SETTLED_RESULT,
                &["Fulfilled", "Rejected"],
                u32::from(reaction.source_rejected),
                &[source],
            ))
        } else {
            None
        };
        with_heap(|heap| {
            let _ = heap.with_object_mut(aggregate.as_obj().unwrap(), |object| {
                if let HeapObject::Promise(promise) = object {
                    promise.aggregate_values[reaction.index] = settled_value.unwrap_or(source);
                    promise.aggregate_remaining = promise.aggregate_remaining.saturating_sub(1);
                    finished = promise.aggregate_remaining == 0;
                    result_values = promise.aggregate_values.clone();
                }
            });
        });
        if finished {
            if reaction.kind == REACTION_ANY {
                let _roots = RootGuard::new_many(&[aggregate, reaction.source_value]);
                let error = error::std_error_new("AggregateError", "All promises were rejected");
                let errors = super::array::array_new(&result_values);
                let _error_root = RootGuard::new(error);
                let _errors_root = RootGuard::new(errors);
                super::object::member_set(error, "errors", errors);
                set_promise(aggregate, VmPromiseState::Rejected, error);
            } else {
                set_promise(
                    aggregate,
                    VmPromiseState::Fulfilled,
                    super::array::array_new(&result_values),
                );
            }
        }
        return;
    }
    let handler = if reaction.source_rejected {
        reaction.on_rejected
    } else {
        reaction.on_fulfilled
    };
    let Some(child) = reaction.child.map(VmValue::obj) else {
        return;
    };
    if reaction.kind == REACTION_FINALLY {
        if !is_callable(reaction.callback) {
            set_promise(
                child,
                if reaction.source_rejected {
                    VmPromiseState::Rejected
                } else {
                    VmPromiseState::Fulfilled
                },
                source,
            );
            return;
        }
        let result = super::object::call_value(reaction.callback, &[]);
        if error_pending() {
            set_promise(child, VmPromiseState::Rejected, error::try_take().value);
        } else if is_promise(result) {
            let forward = alloc_object(HeapObject::Reaction(VmReaction {
                kind: REACTION_FINALLY_FORWARD,
                index: 0,
                source_rejected: false,
                original_rejected: reaction.source_rejected,
                await_done: false,
                child: child.as_obj(),
                aggregate: None,
                on_fulfilled: VmValue::undefined(),
                on_rejected: VmValue::undefined(),
                callback: VmValue::undefined(),
                source_value: VmValue::undefined(),
                original_value: source,
                next: None,
            }));
            attach(result, forward);
        } else {
            set_promise(
                child,
                if reaction.source_rejected {
                    VmPromiseState::Rejected
                } else {
                    VmPromiseState::Fulfilled
                },
                source,
            );
        }
        return;
    }
    if !is_callable(handler) {
        if reaction.source_rejected {
            set_promise(child, VmPromiseState::Rejected, source);
        } else {
            adopt(child, source);
        }
        return;
    }
    let result = super::object::call_value(handler, &[source]);
    if error_pending() {
        set_promise(child, VmPromiseState::Rejected, error::try_take().value);
    } else {
        adopt(child, result);
    }
}

pub fn promise_new() -> VmValue {
    alloc_object(HeapObject::Promise(VmPromise {
        state: VmPromiseState::Pending,
        handled: false,
        reported: false,
        value: VmValue::undefined(),
        reactions: Vec::new(),
        aggregate_values: Vec::new(),
        aggregate_remaining: 0,
        aggregate_kind: 0,
    }))
}

pub fn promise_resolved(value: VmValue) -> VmValue {
    if is_promise(value) {
        return value;
    }
    let _value_root = RootGuard::new(value);
    let promise = promise_new();
    let _promise_root = RootGuard::new(promise);
    set_promise(promise, VmPromiseState::Fulfilled, value);
    promise
}

pub fn promise_rejected(reason: VmValue) -> VmValue {
    let _reason_root = RootGuard::new(reason);
    let promise = promise_new();
    let _promise_root = RootGuard::new(promise);
    set_promise(promise, VmPromiseState::Rejected, reason);
    promise
}

pub fn promise_resolve(receiver: VmValue, value: VmValue) {
    adopt(receiver, value);
}

pub fn promise_reject(receiver: VmValue, reason: VmValue) {
    set_promise(receiver, VmPromiseState::Rejected, reason);
}

pub fn promise_then(receiver: VmValue, args: &[VmValue]) -> VmValue {
    let child = promise_new();
    let reaction = alloc_object(HeapObject::Reaction(VmReaction {
        kind: REACTION_THEN,
        index: 0,
        source_rejected: false,
        original_rejected: false,
        await_done: false,
        child: child.as_obj(),
        aggregate: None,
        on_fulfilled: args.first().copied().unwrap_or_else(VmValue::undefined),
        on_rejected: args.get(1).copied().unwrap_or_else(VmValue::undefined),
        callback: VmValue::undefined(),
        source_value: VmValue::undefined(),
        original_value: VmValue::undefined(),
        next: None,
    }));
    let source = promise_snapshot(receiver);
    with_heap(|heap| {
        if let Some(id) = reaction.as_obj() {
            let _ = heap.with_object_mut(id, |object| {
                if let HeapObject::Reaction(reaction) = object {
                    reaction.source_value = source.value;
                    reaction.source_rejected = source.state == VmPromiseState::Rejected;
                }
            });
        }
    });
    attach(receiver, reaction);
    child
}

pub fn promise_catch(receiver: VmValue, args: &[VmValue]) -> VmValue {
    promise_then(
        receiver,
        &[
            VmValue::undefined(),
            args.first().copied().unwrap_or_else(VmValue::undefined),
        ],
    )
}

pub fn promise_finally(receiver: VmValue, args: &[VmValue]) -> VmValue {
    let child = promise_new();
    let reaction = alloc_object(HeapObject::Reaction(VmReaction {
        kind: REACTION_FINALLY,
        index: 0,
        source_rejected: false,
        original_rejected: false,
        await_done: false,
        child: child.as_obj(),
        aggregate: None,
        on_fulfilled: VmValue::undefined(),
        on_rejected: VmValue::undefined(),
        callback: args.first().copied().unwrap_or_else(VmValue::undefined),
        source_value: VmValue::undefined(),
        original_value: VmValue::undefined(),
        next: None,
    }));
    let source = promise_snapshot(receiver);
    with_heap(|heap| {
        if let Some(id) = reaction.as_obj() {
            let _ = heap.with_object_mut(id, |object| {
                if let HeapObject::Reaction(reaction) = object {
                    reaction.source_value = source.value;
                    reaction.source_rejected = source.state == VmPromiseState::Rejected;
                }
            });
        }
    });
    attach(receiver, reaction);
    child
}

fn iterable_values(value: VmValue) -> Option<Vec<VmValue>> {
    let kind = value
        .as_obj()
        .and_then(|id| with_heap(|h| h.object(id).map(HeapObject::kind)));
    if !matches!(
        kind,
        Some(
            VmObjKind::Array
                | VmObjKind::Tuple
                | VmObjKind::String
                | VmObjKind::Map
                | VmObjKind::Set
                | VmObjKind::Iterator
                | VmObjKind::Generator
        )
    ) && matches!(kind, Some(VmObjKind::Object))
    {
        let iterator = super::object::member_get(value, "iterator");
        if iterator.is_undefined() {
            return None;
        }
    } else if kind.is_none() {
        return None;
    }
    let array = collections::iterable_to_array(value);
    if error_pending() {
        return None;
    }
    super::array::items_snapshot(array).into()
}

fn combinator(value: VmValue, kind: u8) -> VmValue {
    let Some(items) = iterable_values(value) else {
        if error_pending() {
            return promise_rejected(error::try_take().value);
        }
        return promise_rejected(error::std_error_new("TypeError", "value is not iterable"));
    };
    let aggregate = promise_new();
    if items.is_empty() {
        return match kind {
            REACTION_ANY => {
                let _aggregate_root = RootGuard::new(aggregate);
                let error = error::std_error_new("AggregateError", "All promises were rejected");
                let _error_root = RootGuard::new(error);
                let errors = super::array::array_new(&[]);
                let _errors_root = RootGuard::new(errors);
                super::object::member_set(error, "errors", errors);
                set_promise(aggregate, VmPromiseState::Rejected, error);
                aggregate
            }
            _ => {
                set_promise(
                    aggregate,
                    VmPromiseState::Fulfilled,
                    super::array::array_new(&[]),
                );
                aggregate
            }
        };
    }
    if let Some(id) = aggregate.as_obj() {
        with_heap(|heap| {
            let _ = heap.with_object_mut(id, |object| {
                if let HeapObject::Promise(promise) = object {
                    promise.aggregate_values = vec![VmValue::undefined(); items.len()];
                    promise.aggregate_remaining = items.len();
                    promise.aggregate_kind = kind;
                }
            });
        });
    }
    let mut roots = RootGuard::new_many(&[aggregate]);
    for (index, item) in items.into_iter().enumerate() {
        let promise = promise_resolved(item);
        let reaction = alloc_object(HeapObject::Reaction(VmReaction {
            kind,
            index,
            source_rejected: promise_snapshot(promise).state == VmPromiseState::Rejected,
            original_rejected: false,
            await_done: false,
            child: None,
            aggregate: aggregate.as_obj(),
            on_fulfilled: VmValue::undefined(),
            on_rejected: VmValue::undefined(),
            callback: VmValue::undefined(),
            source_value: promise_snapshot(promise).value,
            original_value: VmValue::undefined(),
            next: None,
        }));
        roots.push(promise);
        attach(promise, reaction);
    }
    aggregate
}

pub fn promise_all(value: VmValue, mode: Option<VmValue>) -> VmValue {
    let settled = mode.is_some_and(|mode| {
        mode.as_int() == Some(1)
            || matches!(
                super::object::object_snapshot(mode),
                Some(HeapObject::Enum(enumeration))
                    if enumeration.meta_id == SETTLE_MODE && enumeration.variant == 1
            )
    });
    combinator(
        value,
        if settled {
            REACTION_SETTLED
        } else {
            REACTION_ALL
        },
    )
}
pub fn promise_all_settled(value: VmValue) -> VmValue {
    combinator(value, REACTION_SETTLED)
}
pub fn promise_any(value: VmValue) -> VmValue {
    combinator(value, REACTION_ANY)
}
pub fn promise_race(value: VmValue) -> VmValue {
    combinator(value, REACTION_RACE)
}

pub fn promise_with_resolvers() -> VmValue {
    let promise = promise_new();
    let record = super::object::plain_object();
    super::object::member_set(record, "promise", promise);
    super::object::member_set(
        record,
        "resolve",
        super::object::bound_method(promise, "resolve"),
    );
    super::object::member_set(
        record,
        "reject",
        super::object::bound_method(promise, "reject"),
    );
    record
}

fn step_microtask() -> bool {
    let id = with_runtime(|runtime| {
        if runtime.microtasks.is_empty() {
            None
        } else {
            Some(runtime.microtasks.remove(0))
        }
    });
    let Some(id) = id else {
        return false;
    };
    run_reaction(id);
    true
}

pub fn drain_jobs() {
    while step_microtask() {}
}

pub fn report_rejections() -> bool {
    let ids = with_runtime(|runtime| std::mem::take(&mut runtime.unhandled_rejections));
    let mut reported = false;
    for id in ids {
        let should_report = with_heap(|heap| {
            let mut result = false;
            let _ = heap.with_object_mut(id, |object| {
                if let HeapObject::Promise(promise) = object {
                    if promise.state == VmPromiseState::Rejected
                        && !promise.handled
                        && !promise.reported
                    {
                        promise.reported = true;
                        result = true;
                    }
                }
            });
            result
        });
        if should_report {
            let reason = with_heap(|heap| match heap.object(id) {
                Some(HeapObject::Promise(promise)) => promise.value,
                _ => VmValue::undefined(),
            });
            eprintln!(
                "Uncaught (in promise) {}",
                super::primitive::to_string(reason).as_obj().map_or_else(
                    || "<value>".to_owned(),
                    |id| with_heap(|h| match h.object(id) {
                        Some(HeapObject::String(s)) =>
                            String::from_utf8_lossy(&s.bytes).into_owned(),
                        _ => "<value>".to_owned(),
                    })
                )
            );
            reported = true;
        }
    }
    reported
}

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
        if !step_microtask() && !step_timer_jobs() {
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
    let result = step(&mut frame, &mut done);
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
            let _ = step(&mut frame, &mut done);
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
        super::object::bound_method(receiver, name)
    }
}

pub fn generator_call_method(receiver: VmValue, name: &str, _args: &[VmValue]) -> VmValue {
    match name {
        "next" => generator_next(receiver),
        "dispose" | "__tsp_dispose_if_present" => generator_dispose(receiver),
        "iterator" | "Symbol.iterator" => receiver,
        _ => trap(&format!("Generator method not found: {name}")),
    }
}

pub fn abort_signal_new() -> VmValue {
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
    let signal = super::object::member_get(controller, "signal");
    abort_signal_abort(signal, reason);
}

pub fn abort_signal_abort(signal: VmValue, reason: VmValue) {
    let Some(id) = signal.as_obj() else {
        trap("expected an AbortSignal")
    };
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
            let _ = super::object::call_value(listener.callback, &[reason]);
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
            if super::primitive::truthy(super::object::member_get(signal, "aborted")) {
                error::raise(super::object::member_get(signal, "reason"));
            }
            VmValue::undefined()
        }
        "addEventListener" | "onAbort" => {
            let callback = args.first().copied().unwrap_or_else(VmValue::undefined);
            let listener = alloc_object(HeapObject::AbortListener(VmAbortListener {
                callback,
                promise: VmValue::undefined(),
                timer: None,
                signal: signal.as_obj(),
                target: None,
                active: true,
            }));
            if super::primitive::truthy(super::object::member_get(signal, "aborted")) {
                if is_callable(callback) {
                    let _ = super::object::call_value(
                        callback,
                        &[super::object::member_get(signal, "reason")],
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
            if super::primitive::truthy(super::object::member_get(signal, "aborted")) {
                return promise_resolved(super::object::member_get(signal, "reason"));
            }
            let promise = promise_new();
            let listener =
                abort_signal_call_method(signal, "addEventListener", &[VmValue::undefined()]);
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

pub fn timer_new(delay_ms: f64, callback: VmValue, kind: u8, signal: Option<VmValue>) -> VmValue {
    let promise = if kind == 0 || kind == 1 {
        promise_new()
    } else {
        VmValue::undefined()
    };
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
                let _ = super::object::call_value(snapshot.callback, &[]);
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
        return super::object::member_get(receiver, name);
    }
    super::object::bound_method(receiver, name)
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

pub fn promise_member_get(receiver: VmValue, name: &str) -> VmValue {
    super::object::bound_method(receiver, name)
}

pub fn promise_call_method(receiver: VmValue, name: &str, args: &[VmValue]) -> VmValue {
    match name {
        "then" => promise_then(receiver, args),
        "catch" => promise_catch(receiver, args),
        "finally" => promise_finally(receiver, args),
        "resolve" => {
            promise_resolve(
                receiver,
                args.first().copied().unwrap_or_else(VmValue::undefined),
            );
            VmValue::undefined()
        }
        "reject" => {
            promise_reject(
                receiver,
                args.first().copied().unwrap_or_else(VmValue::undefined),
            );
            VmValue::undefined()
        }
        _ => trap(&format!("Promise method not found: {name}")),
    }
}

pub fn promise_builtin(name: &str, args: &[VmValue]) -> VmValue {
    match name {
        "Promise" | "Promise.constructor" => {
            let promise = promise_new();
            let executor = args.first().copied().unwrap_or_else(VmValue::undefined);
            if !is_callable(executor) {
                trap("Promise constructor expects an executor function");
            }
            let resolve = super::object::bound_method(promise, "resolve");
            let reject = super::object::bound_method(promise, "reject");
            let _ = super::object::call_value(executor, &[resolve, reject]);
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
            let delay = args
                .first()
                .and_then(|value| value.as_int())
                .unwrap_or_else(|| trap("AbortSignal.timeout duration must be a non-negative Int"));
            if delay < 0 {
                trap("AbortSignal.timeout duration must be a non-negative Int");
            }
            let timer = timer_new(delay as f64, VmValue::undefined(), 3, None);
            if let (Some(timer_id), Some(signal_id)) = (timer.as_obj(), signal.as_obj()) {
                with_heap(|heap| {
                    let _ = heap.with_object_mut(timer_id, |object| {
                        if let HeapObject::Timer(timer) = object {
                            timer.signal = Some(signal_id);
                            timer.abort_reason =
                                error::std_error_new("Error", "aborted by timeout");
                        }
                    });
                });
            }
            signal
        }
        "AbortSignal.any" => {
            let items = iterable_values(args.first().copied().unwrap_or_else(VmValue::undefined))
                .unwrap_or_else(|| trap("AbortSignal.any expects an iterable"));
            let combined = abort_signal_new();
            for item in items {
                let is_signal = item.as_obj().is_some_and(|id| {
                    with_heap(|heap| matches!(heap.object(id), Some(HeapObject::AbortSignal(_))))
                });
                if !is_signal {
                    trap("AbortSignal.any expects AbortSignal values");
                }
                if super::primitive::truthy(super::object::member_get(item, "aborted")) {
                    abort_signal_abort(combined, super::object::member_get(item, "reason"));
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
                if super::primitive::truthy(super::object::member_get(signal, "aborted")) {
                    let reason = super::object::member_get(signal, "reason");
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
                super::primitive::truthy(super::object::member_get(*signal, "aborted"))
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

pub fn init_program(args: &[String]) {
    with_runtime(|runtime| runtime.program_args = args.to_vec());
    super::stdlib::set_program_args(args);
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        unsafe extern "C" {
            fn __acrt_iob_func(index: u32) -> *mut core::ffi::c_void;
            fn _setmode(fd: i32, mode: i32) -> i32;
            fn _fileno(stream: *mut core::ffi::c_void) -> i32;
        }
        const O_BINARY: i32 = 0x8000;
        unsafe {
            let stdout = std::io::stdout();
            let stderr = std::io::stderr();
            let _ = (stdout.as_raw_handle(), stderr.as_raw_handle());
            let _ = _setmode(_fileno(__acrt_iob_func(1)), O_BINARY);
            let _ = _setmode(_fileno(__acrt_iob_func(2)), O_BINARY);
        }
    }
}

pub fn finish_program() -> i32 {
    loop {
        drain_jobs();
        if !step_timer_jobs() {
            break;
        }
    }
    if error_pending() {
        let result = error::try_take();
        eprintln!(
            "Uncaught {}",
            super::primitive::to_string(result.value)
                .as_obj()
                .map_or_else(
                    || "<value>".to_owned(),
                    |id| with_heap(|h| match h.object(id) {
                        Some(HeapObject::String(s)) =>
                            String::from_utf8_lossy(&s.bytes).into_owned(),
                        _ => "<value>".to_owned(),
                    })
                )
        );
        return 1;
    }
    i32::from(report_rejections())
}
