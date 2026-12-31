//! Stackless coroutine scheduling for compiled `async function*` functions.
//!
//! Requests are stored in a FIFO queue on the generator object.  A step never
//! holds a heap borrow across generated C code: slots are moved into a rooted
//! buffer and linked into the VM shadow stack, then restored after the step.
//! `yield` and `await` both return from the generated C state machine; neither
//! path blocks the native stack.

use super::*;
use std::collections::VecDeque;

use crate::vm::abi::VmRootFrame;
use crate::vm::{pop_roots, push_roots};

/// Allocates a lazy-starting, FIFO-queued async generator object.
pub fn async_gen_new(step: AsyncGenStep, slot_count: usize, self_val: VmValue) -> VmValue {
    crate::vm::object::install_generator_hooks(generator_member_get, generator_call_method);
    let _self_root = RootGuard::new(self_val);
    alloc_object(HeapObject::AsyncGenerator(VmAsyncGenerator {
        status: VmAsyncGeneratorStatus::SuspendedStart,
        state: 0,
        ctrl: 0,
        ctrl_loop: 0,
        slots: vec![VmValue::undefined(); slot_count],
        self_val,
        awaited_value: VmValue::undefined(),
        awaited_rejected: false,
        dispose_requested: false,
        pump_scheduled: false,
        queue: VecDeque::new(),
        step: Some(step),
    }))
}

/// Seeds one capture/parameter slot before the body has ever started.
pub fn async_gen_set_slot(generator: VmValue, index: u32, value: VmValue) {
    let Some(id) = generator.as_obj() else {
        return;
    };
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::AsyncGenerator(generator) = object {
                if let Some(slot) = generator.slots.get_mut(index as usize) {
                    *slot = value;
                }
            }
        });
    });
}

/// Registers the promise that a generated `await` boundary is waiting on.
pub fn async_gen_suspend_await(generator: VmValue, awaited_value: VmValue) {
    let _roots = RootGuard::new_many(&[generator, awaited_value]);
    let Some(generator_id) = generator.as_obj() else {
        return;
    };
    let promise = promise_resolved(awaited_value);
    let _promise_root = RootGuard::new(promise);
    let reaction = alloc_object(HeapObject::Reaction(VmReaction {
        kind: REACTION_ASYNC_GEN_RESUME,
        index: 0,
        source_rejected: false,
        original_rejected: false,
        await_done: false,
        child: Some(generator_id),
        aggregate: None,
        on_fulfilled: VmValue::undefined(),
        on_rejected: VmValue::undefined(),
        callback: VmValue::undefined(),
        source_value: VmValue::undefined(),
        original_value: VmValue::undefined(),
        next: None,
    }));
    attach(promise, reaction);
}

pub fn async_gen_next(value: VmValue) -> VmValue {
    enqueue_request(value, VmAsyncGenRequestKind::Next)
}

pub fn async_gen_dispose(value: VmValue) -> VmValue {
    enqueue_request(value, VmAsyncGenRequestKind::Dispose)
}

/// How a queued request's promise is resolved once the generator produces its
/// outcome.  `Next` requests expose an `IteratorResult`; `Dispose` requests
/// fulfil with `undefined`; an uncaught step exception rejects the head
/// request with the thrown value.
const SETTLE_YIELD: usize = 0;
const SETTLE_DONE: usize = 1;
const SETTLE_VALUE: usize = 2;

enum EnqueueAction {
    None,
    Pump,
    PumpDeferred,
    Settle {
        mode: usize,
        value: VmValue,
        rejected: bool,
        immediate: bool,
    },
}

/// What the pump should do after a step yielded to its head request.
enum AfterYield {
    /// No request is queued; the generator stays suspended.
    Stop,
    /// A normal request is queued and resumes synchronously, like
    /// `AsyncGeneratorResumeNext` does for a non-return completion.
    ResumeNext,
    /// A `dispose()` request is queued.  ECMAScript routes it through
    /// `AsyncGeneratorAwaitReturn`, which resumes the body on a later
    /// microtask than ordinary `next()` requests.
    AwaitReturn,
}

fn enqueue_request(value: VmValue, kind: VmAsyncGenRequestKind) -> VmValue {
    let promise = promise_new();
    let _roots = RootGuard::new_many(&[value, promise]);
    let Some(id) = value.as_obj() else {
        return promise;
    };
    let mut action = EnqueueAction::None;
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            let HeapObject::AsyncGenerator(generator) = object else {
                return;
            };
            match generator.status {
                // A generator disposed through `dispose()` mirrors the JS
                // wrapper's `disposed` fast path: an already-resolved promise
                // with no extra `.then` hop.
                VmAsyncGeneratorStatus::Disposed => {
                    action = EnqueueAction::Settle {
                        mode: match kind {
                            VmAsyncGenRequestKind::Next => SETTLE_DONE,
                            VmAsyncGenRequestKind::Dispose => SETTLE_VALUE,
                        },
                        value: VmValue::undefined(),
                        rejected: false,
                        immediate: true,
                    };
                }
                // Natural completion still routes through the wrapper's
                // `.then` mapping, so the answer settles one microtask later.
                VmAsyncGeneratorStatus::Completed => {
                    if kind == VmAsyncGenRequestKind::Dispose {
                        generator.status = VmAsyncGeneratorStatus::Disposed;
                    }
                    action = EnqueueAction::Settle {
                        mode: match kind {
                            VmAsyncGenRequestKind::Next => SETTLE_DONE,
                            VmAsyncGenRequestKind::Dispose => SETTLE_VALUE,
                        },
                        value: VmValue::undefined(),
                        rejected: false,
                        immediate: false,
                    };
                }
                // Disposing a generator that never started completes it
                // without executing the body, like the JS wrapper's
                // `generator === null` branch.
                VmAsyncGeneratorStatus::SuspendedStart
                    if kind == VmAsyncGenRequestKind::Dispose && generator.queue.is_empty() =>
                {
                    generator.status = VmAsyncGeneratorStatus::Disposed;
                    generator.slots.clear();
                    action = EnqueueAction::Settle {
                        mode: SETTLE_VALUE,
                        value: VmValue::undefined(),
                        rejected: false,
                        immediate: true,
                    };
                }
                _ => {
                    generator
                        .queue
                        .push_back(VmAsyncGenRequest { kind, promise });
                    if matches!(
                        generator.status,
                        VmAsyncGeneratorStatus::SuspendedStart
                            | VmAsyncGeneratorStatus::SuspendedYield
                    ) && !generator.pump_scheduled
                    {
                        if generator.status == VmAsyncGeneratorStatus::SuspendedYield
                            && kind == VmAsyncGenRequestKind::Dispose
                        {
                            // `return()` on a suspended-yield generator waits
                            // for one extra promise job (`AwaitReturn`)
                            // before the `finally` block starts.
                            action = EnqueueAction::PumpDeferred;
                        } else {
                            // Ordinary `next()` resumes synchronously.
                            action = EnqueueAction::Pump;
                        }
                    }
                }
            }
        });
    });
    match action {
        EnqueueAction::None => {}
        EnqueueAction::Pump => pump_async_generator(id),
        EnqueueAction::PumpDeferred => schedule_pump(id),
        EnqueueAction::Settle {
            mode,
            value,
            rejected,
            immediate,
        } => {
            if immediate {
                settle_now(promise, mode, value, rejected);
            } else {
                schedule_settle(promise, mode, value, rejected);
            }
        }
    }
    promise
}

/// Resumes a generator after its awaited promise reaction has stored the
/// settled value.
pub fn resume_async_generator(generator_id: ObjId) {
    pump_async_generator(generator_id);
}

/// Runs the queued head request until the generated state machine reaches
/// another `await`, `yield`, completion, or an uncaught exception.
///
/// When a step yields or completes while more requests are queued, the next
/// request is resumed synchronously in the same job (matching the engine's
/// `AsyncGeneratorResumeNext`), so a chained `yield` never recurses through
/// the Rust stack.
pub fn pump_async_generator(generator_id: ObjId) {
    loop {
        let generator_value = VmValue::obj(generator_id);
        let _generator_root = RootGuard::new(generator_value);
        let Some((snapshot, mut slots)) = begin_generator_step(generator_id) else {
            return;
        };
        let Some(step) = snapshot.step else {
            with_heap(|heap| {
                let _ = heap.with_object_mut(generator_id, |object| {
                    if let HeapObject::AsyncGenerator(generator) = object {
                        generator.status = VmAsyncGeneratorStatus::Completed;
                        generator.slots.clear();
                    }
                });
            });
            return;
        };

        let mut roots =
            RootGuard::new_many(&[generator_value, snapshot.self_val, snapshot.awaited_value]);
        for slot in slots.iter().copied() {
            roots.push(slot);
        }
        for request in &snapshot.queue {
            roots.push(request.promise);
        }

        let mut frame = VmAsyncGenFrame {
            state: snapshot.state,
            ctrl: snapshot.ctrl,
            ctrl_loop: snapshot.ctrl_loop,
            slots: slots.as_mut_ptr(),
            self_val: snapshot.self_val,
            generator: generator_value,
            awaited_value: snapshot.awaited_value,
            awaited_rejected: snapshot.awaited_rejected,
            dispose_requested: snapshot.dispose_requested,
        };
        let mut root_frame = VmRootFrame::default();
        push_roots(&mut root_frame, &mut slots);
        let mut status = TSP_ASYNC_GEN_DONE;
        let result = step.call(&mut frame, &mut status);
        roots.push(result);
        let failed = error_pending();

        with_heap(|heap| {
            let _ = heap.with_object_mut(generator_id, |object| {
                if let HeapObject::AsyncGenerator(generator) = object {
                    generator.state = frame.state;
                    generator.ctrl = frame.ctrl;
                    generator.ctrl_loop = frame.ctrl_loop;
                    generator.awaited_value = frame.awaited_value;
                    generator.awaited_rejected = frame.awaited_rejected;
                    generator.dispose_requested = frame.dispose_requested;
                    match status {
                        TSP_ASYNC_GEN_AWAIT => {
                            generator.status = VmAsyncGeneratorStatus::Awaiting;
                            generator.slots = slots;
                        }
                        TSP_ASYNC_GEN_YIELD => {
                            generator.status = VmAsyncGeneratorStatus::SuspendedYield;
                            generator.slots = slots;
                        }
                        _ => {
                            generator.slots.clear();
                        }
                    }
                }
            });
        });
        pop_roots(&mut root_frame);

        match status {
            TSP_ASYNC_GEN_AWAIT => return,
            TSP_ASYNC_GEN_YIELD => match finish_yield(generator_id, result) {
                AfterYield::ResumeNext => {}
                AfterYield::Stop | AfterYield::AwaitReturn => return,
            },
            _ => {
                finish_done(generator_id, result, failed);
                return;
            }
        }
    }
}

fn begin_generator_step(generator_id: ObjId) -> Option<(VmAsyncGenerator, Vec<VmValue>)> {
    with_heap(|heap| {
        heap.with_object_mut(generator_id, |object| {
            let HeapObject::AsyncGenerator(generator) = object else {
                return None;
            };
            if generator.queue.is_empty() {
                return None;
            }
            if !matches!(
                generator.status,
                VmAsyncGeneratorStatus::SuspendedStart
                    | VmAsyncGeneratorStatus::SuspendedYield
                    | VmAsyncGeneratorStatus::Awaiting
            ) {
                return None;
            }
            if generator.status == VmAsyncGeneratorStatus::SuspendedYield
                && generator
                    .queue
                    .front()
                    .is_some_and(|request| request.kind == VmAsyncGenRequestKind::Dispose)
            {
                generator.dispose_requested = true;
            }
            generator.status = VmAsyncGeneratorStatus::Executing;
            generator.pump_scheduled = false;
            let snapshot = generator.clone();
            let slots = std::mem::take(&mut generator.slots);
            Some((snapshot, slots))
        })?
    })
}

/// Completes the head request for a yielded value.  The returned action tells
/// the pump whether the next queued request resumes in this job or waits for
/// the deferred `AwaitReturn` microtask.
fn finish_yield(generator_id: ObjId, value: VmValue) -> AfterYield {
    let _value_root = RootGuard::new(value);
    let (request, next_kind) = with_heap(|heap| {
        let mut request = None;
        let mut next_kind = None;
        let _ = heap.with_object_mut(generator_id, |object| {
            if let HeapObject::AsyncGenerator(generator) = object {
                request = generator.queue.pop_front();
                next_kind = generator.queue.front().map(|request| request.kind);
                generator.status = VmAsyncGeneratorStatus::SuspendedYield;
            }
        });
        (request, next_kind)
    });
    let Some(request) = request else {
        return AfterYield::Stop;
    };
    let _request_root = RootGuard::new(request.promise);
    // The settle reaction stands in for the JS wrapper's `.then` mapping, so
    // the head promise resolves one microtask after the step produced its
    // result.  The queued next request must not be resumed before that
    // reaction: a `next()` resumes synchronously, while a `dispose()` goes
    // through `AwaitReturn` and is scheduled after the settle reaction.
    match request.kind {
        VmAsyncGenRequestKind::Next => {
            schedule_settle(request.promise, SETTLE_YIELD, value, false);
        }
        VmAsyncGenRequestKind::Dispose => {
            schedule_settle(request.promise, SETTLE_VALUE, VmValue::undefined(), false);
        }
    }
    match next_kind {
        None => AfterYield::Stop,
        Some(VmAsyncGenRequestKind::Next) => AfterYield::ResumeNext,
        Some(VmAsyncGenRequestKind::Dispose) => {
            schedule_pump(generator_id);
            AfterYield::AwaitReturn
        }
    }
}

fn finish_done(generator_id: ObjId, value: VmValue, failed: bool) {
    let _value_root = RootGuard::new(value);
    let (head, rest) = with_heap(|heap| {
        let mut head = None;
        let mut rest = VecDeque::new();
        let _ = heap.with_object_mut(generator_id, |object| {
            if let HeapObject::AsyncGenerator(generator) = object {
                head = generator.queue.pop_front();
                rest = std::mem::take(&mut generator.queue);
                generator.slots.clear();
                generator.awaited_value = VmValue::undefined();
                generator.awaited_rejected = false;
                generator.pump_scheduled = false;
                let final_status = if head
                    .as_ref()
                    .is_some_and(|request| request.kind == VmAsyncGenRequestKind::Dispose)
                {
                    VmAsyncGeneratorStatus::Disposed
                } else {
                    VmAsyncGeneratorStatus::Completed
                };
                generator.status = final_status;
            }
        });
        (head, rest)
    });
    let error_value = if failed {
        error::try_take().value
    } else {
        VmValue::undefined()
    };
    let _error_root = RootGuard::new(error_value);
    let outstanding = head
        .iter()
        .chain(rest.iter())
        .map(|request| request.promise)
        .collect::<Vec<_>>();
    let _outstanding_roots = RootGuard::new_many(&outstanding);

    if let Some(request) = head {
        if failed {
            schedule_settle(request.promise, SETTLE_VALUE, error_value, true);
        } else {
            match request.kind {
                VmAsyncGenRequestKind::Next => {
                    schedule_settle(request.promise, SETTLE_DONE, value, false);
                }
                VmAsyncGenRequestKind::Dispose => {
                    schedule_settle(request.promise, SETTLE_VALUE, VmValue::undefined(), false);
                }
            }
        }
    }

    // Requests queued behind the request that completed observe a terminal
    // iterator.  Only the request that drove completion receives its return
    // value; later `next()` calls use the standard Done(undefined) result.
    for request in rest {
        match request.kind {
            VmAsyncGenRequestKind::Next => {
                schedule_settle(request.promise, SETTLE_DONE, VmValue::undefined(), false);
            }
            VmAsyncGenRequestKind::Dispose => {
                schedule_settle(request.promise, SETTLE_VALUE, VmValue::undefined(), false);
            }
        }
    }
}

/// Queues a microtask that settles one async-generator request promise.
fn schedule_settle(promise: VmValue, mode: usize, value: VmValue, rejected: bool) {
    let _roots = RootGuard::new_many(&[promise, value]);
    let reaction = alloc_object(HeapObject::Reaction(VmReaction {
        kind: REACTION_ASYNC_GEN_SETTLE,
        index: mode,
        source_rejected: rejected,
        original_rejected: false,
        await_done: false,
        child: promise.as_obj(),
        aggregate: None,
        on_fulfilled: VmValue::undefined(),
        on_rejected: VmValue::undefined(),
        callback: VmValue::undefined(),
        source_value: value,
        original_value: VmValue::undefined(),
        next: None,
    }));
    let reaction_id = reaction
        .as_obj()
        .unwrap_or_else(|| trap("invalid async-generator settle reaction"));
    with_runtime(|runtime| runtime.microtasks.push(reaction_id));
}

/// Settles an async-generator request promise from its queued settle
/// reaction, adding the same one-hop delay as the JS wrapper's `.then`.
pub(crate) fn finish_async_gen_settle(reaction: &VmReaction) {
    let Some(child) = reaction.child else {
        return;
    };
    let promise = VmValue::obj(child);
    let _roots = RootGuard::new_many(&[promise, reaction.source_value]);
    if reaction.source_rejected {
        set_promise(promise, VmPromiseState::Rejected, reaction.source_value);
        return;
    }
    match reaction.index {
        SETTLE_YIELD => {
            let result = collections::iterator_result(true, reaction.source_value);
            let _result_root = RootGuard::new(result);
            set_promise(promise, VmPromiseState::Fulfilled, result);
        }
        SETTLE_DONE => {
            let result = collections::iterator_result(false, reaction.source_value);
            let _result_root = RootGuard::new(result);
            set_promise(promise, VmPromiseState::Fulfilled, result);
        }
        _ => set_promise(promise, VmPromiseState::Fulfilled, reaction.source_value),
    }
}

fn settle_now(promise: VmValue, mode: usize, value: VmValue, rejected: bool) {
    let _roots = RootGuard::new_many(&[promise, value]);
    if rejected {
        set_promise(promise, VmPromiseState::Rejected, value);
        return;
    }
    match mode {
        SETTLE_YIELD => {
            let result = collections::iterator_result(true, value);
            let _result_root = RootGuard::new(result);
            set_promise(promise, VmPromiseState::Fulfilled, result);
        }
        SETTLE_DONE => {
            let result = collections::iterator_result(false, value);
            let _result_root = RootGuard::new(result);
            set_promise(promise, VmPromiseState::Fulfilled, result);
        }
        _ => set_promise(promise, VmPromiseState::Fulfilled, value),
    }
}

fn schedule_pump(generator_id: ObjId) {
    let already_scheduled = with_heap(|heap| {
        let mut already_scheduled = true;
        let _ = heap.with_object_mut(generator_id, |object| {
            if let HeapObject::AsyncGenerator(generator) = object {
                if !generator.pump_scheduled {
                    generator.pump_scheduled = true;
                    already_scheduled = false;
                }
            }
        });
        already_scheduled
    });
    if already_scheduled {
        return;
    }
    let generator_value = VmValue::obj(generator_id);
    let _root = RootGuard::new(generator_value);
    let reaction = alloc_object(HeapObject::Reaction(VmReaction {
        kind: REACTION_ASYNC_GEN_PUMP,
        index: 0,
        source_rejected: false,
        original_rejected: false,
        await_done: false,
        child: Some(generator_id),
        aggregate: None,
        on_fulfilled: VmValue::undefined(),
        on_rejected: VmValue::undefined(),
        callback: VmValue::undefined(),
        source_value: VmValue::undefined(),
        original_value: VmValue::undefined(),
        next: None,
    }));
    let reaction_id = reaction
        .as_obj()
        .unwrap_or_else(|| trap("invalid async-generator pump reaction"));
    with_runtime(|runtime| runtime.microtasks.push(reaction_id));
}

pub(crate) fn resume_pump_reaction(generator_id: ObjId) {
    with_heap(|heap| {
        let _ = heap.with_object_mut(generator_id, |object| {
            if let HeapObject::AsyncGenerator(generator) = object {
                generator.pump_scheduled = false;
            }
        });
    });
    pump_async_generator(generator_id);
}
