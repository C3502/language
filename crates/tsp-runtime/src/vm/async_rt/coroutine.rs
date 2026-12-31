//! Stackless coroutine scheduling for compiled `async` functions.
//!
//! Every non-generator `async` function is compiled to a C11 `switch (state)`
//! state machine whose locals live in `VmAsyncTask::slots`.  Calling the
//! function allocates a task plus its result promise and synchronously runs
//! the step until the first `await`, at which point the step returns with
//! `suspended == true` and the task waits for a `REACTION_ASYNC_RESUME`
//! microtask.

use super::*;
use crate::vm::abi::VmRootFrame;
use crate::vm::{pop_roots, push_roots};

/// Allocates a fresh pending task with a `Pending` result promise.
pub fn async_new(step: AsyncStep, slot_count: usize, self_val: VmValue) -> VmValue {
    let _self_root = RootGuard::new(self_val);
    let promise = promise_new();
    let _promise_root = RootGuard::new(promise);
    alloc_object(HeapObject::AsyncTask(VmAsyncTask {
        state: 0,
        ctrl: 0,
        ctrl_loop: 0,
        slots: vec![VmValue::undefined(); slot_count],
        self_val,
        result_promise: promise,
        awaited_value: VmValue::undefined(),
        awaited_rejected: false,
        completed: false,
        step: Some(step),
    }))
}

/// Seeds one capture/parameter slot before the task is started.
pub fn async_set_slot(task: VmValue, index: u32, value: VmValue) {
    let Some(id) = task.as_obj() else {
        return;
    };
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::AsyncTask(task) = object {
                if let Some(slot) = task.slots.get_mut(index as usize) {
                    *slot = value;
                }
            }
        });
    });
}

/// Suspends the running task on `awaited_value`.
///
/// The awaited value is lifted through `promise_resolved` so that awaiting a
/// plain value still resumes through the microtask queue, matching the
/// ECMAScript `await` ordering.
pub fn async_suspend(task: VmValue, awaited_value: VmValue) {
    let _roots = RootGuard::new_many(&[task, awaited_value]);
    let Some(task_id) = task.as_obj() else {
        return;
    };
    let promise = promise_resolved(awaited_value);
    let _promise_root = RootGuard::new(promise);
    let reaction = alloc_object(HeapObject::Reaction(VmReaction {
        kind: REACTION_ASYNC_RESUME,
        index: 0,
        source_rejected: false,
        original_rejected: false,
        await_done: false,
        child: Some(task_id),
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

/// Starts a task: runs the first step synchronously (up to the first `await`
/// or completion) and returns the task's result promise.
pub fn async_start(task: VmValue) -> VmValue {
    let Some(id) = task.as_obj() else {
        trap("expected an async task");
    };
    let promise = with_heap(|heap| match heap.object(id) {
        Some(HeapObject::AsyncTask(task)) => task.result_promise,
        _ => trap("expected an async task"),
    });
    let _roots = RootGuard::new_many(&[task, promise]);
    step_async_task(id);
    promise
}

/// Resumes a suspended task from a settled await reaction.
pub fn resume_async_task(task_id: ObjId) {
    step_async_task(task_id);
}

/// Runs one step of the state machine owned by `task_id`.
///
/// Borrow safety: the heap borrow is released before the C step function is
/// invoked.  The task's slot vector is moved out into `slots`, its live
/// buffer is linked into the shadow root stack for the whole call (so values
/// written by generated code survive any collection), and all task handles
/// are protected by a [`RootGuard`].  The resulting frame state is written
/// back to the heap object only after the step returns.
fn step_async_task(task_id: ObjId) -> VmValue {
    let snapshot = with_heap(|heap| match heap.object(task_id) {
        Some(HeapObject::AsyncTask(task)) => Some(task.clone()),
        _ => None,
    });
    let Some(snapshot) = snapshot else {
        return VmValue::undefined();
    };
    if snapshot.completed {
        return VmValue::undefined();
    }
    let Some(step) = snapshot.step else {
        return VmValue::undefined();
    };
    let task_value = VmValue::obj(task_id);
    let mut roots = RootGuard::new_many(&[
        task_value,
        snapshot.self_val,
        snapshot.result_promise,
        snapshot.awaited_value,
    ]);
    let mut slots = snapshot.slots;
    for slot in slots.iter().copied() {
        roots.push(slot);
    }
    let mut suspended = false;
    let mut frame = VmAsyncFrame {
        state: snapshot.state,
        ctrl: snapshot.ctrl,
        ctrl_loop: snapshot.ctrl_loop,
        slots: slots.as_mut_ptr(),
        self_val: snapshot.self_val,
        task: task_value,
        awaited_value: snapshot.awaited_value,
        awaited_rejected: snapshot.awaited_rejected,
    };
    let mut root_frame = VmRootFrame::default();
    push_roots(&mut root_frame, &mut slots);
    let result = step.call(&mut frame, &mut suspended);
    with_heap(|heap| {
        let _ = heap.with_object_mut(task_id, |object| {
            if let HeapObject::AsyncTask(task) = object {
                task.state = frame.state;
                task.ctrl = frame.ctrl;
                task.ctrl_loop = frame.ctrl_loop;
                task.awaited_value = frame.awaited_value;
                task.awaited_rejected = frame.awaited_rejected;
                if suspended {
                    task.slots = slots;
                } else {
                    task.completed = true;
                    task.slots.clear();
                }
            }
        });
    });
    pop_roots(&mut root_frame);
    if suspended {
        return VmValue::undefined();
    }
    let result_promise = snapshot.result_promise;
    let _result_root = RootGuard::new(result);
    if error_pending() {
        let error = error::try_take().value;
        set_promise(result_promise, VmPromiseState::Rejected, error);
    } else {
        adopt(result_promise, result);
    }
    result_promise
}
