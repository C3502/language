//! Cooperative async runtime for the safe handle VM.
//!
//! The implementation deliberately snapshots heap state before calling user
//! code.  No `RefCell` borrow is held while a `VmFn` or a Rust callback runs.

use crate::core::timer;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

use super::abi::{self, VmAsyncGenStep, VmAsyncStep, VmGeneratorStep, VmObjKind, VmValue};
use super::collections;
use super::error::{self, error_pending, trap};
use super::heap::{
    HeapObject, RootGuard, VmAbortController, VmAbortListener, VmAbortSignal, VmAsyncGenRequest,
    VmAsyncGenRequestKind, VmAsyncGenerator, VmAsyncGeneratorStatus, VmAsyncTask, VmGenerator,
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
/// Resumes a suspended [`VmAsyncTask`] once its awaited promise settles.
const REACTION_ASYNC_RESUME: u8 = 9;
/// Resumes a suspended [`VmAsyncGenerator`] after its awaited value settled.
const REACTION_ASYNC_GEN_RESUME: u8 = 10;
/// Settles one async-generator request promise on its own microtask, matching
/// the extra promise hop of the JS async-generator wrapper.
const REACTION_ASYNC_GEN_SETTLE: u8 = 11;
/// Resumes a suspended async generator for a queued `dispose()` request via
/// the spec's deferred `AsyncGeneratorAwaitReturn` step.
const REACTION_ASYNC_GEN_PUMP: u8 = 12;
static TIMER_SEQUENCE: AtomicU64 = AtomicU64::new(1);
type TimerStepHook = fn() -> bool;
type PromiseFinishHooks = (fn(), fn() -> bool);
static TIMER_STEP_HOOK: OnceLock<TimerStepHook> = OnceLock::new();
static PROMISE_FINISH_HOOKS: OnceLock<PromiseFinishHooks> = OnceLock::new();

pub fn register_timer_step_hook(hook: fn() -> bool) {
    let _ = TIMER_STEP_HOOK.set(hook);
}

pub fn try_step_timer_jobs() -> bool {
    TIMER_STEP_HOOK.get().is_some_and(|hook| hook())
}

pub fn register_promise_finish_hooks(drain: fn(), report: fn() -> bool) {
    let _ = PROMISE_FINISH_HOOKS.set((drain, report));
}

pub const PROMISE_SETTLED_RESULT: u32 = super::stdlib::PROMISE_SETTLED_RESULT;
pub const SETTLE_MODE: u32 = super::stdlib::SETTLE_MODE;
pub const ITERATOR_RESULT: u32 = super::stdlib::ITERATOR_RESULT;

pub use super::abi::{VmAsyncFrame, VmAsyncGenFrame, VmGeneratorFrame};

pub const TSP_ASYNC_GEN_DONE: u8 = 0;
pub const TSP_ASYNC_GEN_YIELD: u8 = 1;
pub const TSP_ASYNC_GEN_AWAIT: u8 = 2;

/// Generator step callback. `done` is set by the callback when it returns.
#[derive(Clone, Copy, Debug)]
pub enum GeneratorStep {
    Rust(fn(&mut VmGeneratorFrame, &mut bool) -> VmValue),
    C(VmGeneratorStep),
}

impl GeneratorStep {
    pub fn call(self, frame: &mut VmGeneratorFrame, done: &mut bool) -> VmValue {
        match self {
            Self::Rust(step) => step(frame, done),
            Self::C(step) => abi::boundary::invoke_generator_step(step, frame, done),
        }
    }
}

/// Async step callback. `suspended` is set by the callback when it returns at
/// an `await` boundary.
#[derive(Clone, Copy, Debug)]
pub enum AsyncStep {
    Rust(fn(&mut VmAsyncFrame, &mut bool) -> VmValue),
    C(VmAsyncStep),
}

impl AsyncStep {
    pub fn call(self, frame: &mut VmAsyncFrame, suspended: &mut bool) -> VmValue {
        match self {
            Self::Rust(step) => step(frame, suspended),
            Self::C(step) => abi::boundary::invoke_async_step(step, frame, suspended),
        }
    }
}

/// Async-generator step callback. The callback writes one of
/// [`TSP_ASYNC_GEN_DONE`], [`TSP_ASYNC_GEN_YIELD`] or
/// [`TSP_ASYNC_GEN_AWAIT`] through `status`.
#[derive(Clone, Copy, Debug)]
pub enum AsyncGenStep {
    Rust(fn(&mut VmAsyncGenFrame, &mut u8) -> VmValue),
    C(VmAsyncGenStep),
}

impl AsyncGenStep {
    pub fn call(self, frame: &mut VmAsyncGenFrame, status: &mut u8) -> VmValue {
        match self {
            Self::Rust(step) => step(frame, status),
            Self::C(step) => abi::boundary::invoke_async_gen_step(step, frame, status),
        }
    }
}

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

pub fn init_program(args: &[String]) {
    with_runtime(|runtime| runtime.program_args = args.to_vec());
    super::stdlib::set_program_args(args);
    super::abi::platform::configure_stdio();
}

pub fn finish_program() -> i32 {
    loop {
        if let Some((drain, _)) = PROMISE_FINISH_HOOKS.get() {
            drain();
        }
        if !try_step_timer_jobs() {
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
    i32::from(
        PROMISE_FINISH_HOOKS
            .get()
            .is_some_and(|(_, report)| report()),
    )
}

mod abort;
mod async_gen;
mod coroutine;
mod generator;
mod promise;
mod promise_builtins;
#[path = "timer.rs"]
mod timer_impl;
#[path = "timers.rs"]
mod timers;

pub use abort::*;
pub use async_gen::*;
pub use coroutine::*;
pub use generator::*;
pub use promise::*;
pub use promise_builtins::*;
pub use timer_impl::*;
pub use timers::*;
