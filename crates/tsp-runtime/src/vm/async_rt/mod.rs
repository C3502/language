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
    super::abi::platform::configure_stdio();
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

mod abort;
mod generator;
mod promise;
#[path = "timer.rs"]
mod timer_impl;

pub use abort::*;
pub use generator::*;
pub use promise::*;
pub use timer_impl::*;
