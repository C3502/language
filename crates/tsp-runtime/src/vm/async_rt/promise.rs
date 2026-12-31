use super::*;

pub(super) fn run_reaction(id: ObjId) {
    // The reaction has already been removed from the microtask queue, so root
    // it (and transitively its child/source) before it can allocate.
    let _reaction_root = RootGuard::new(VmValue::obj(id));
    let Some(reaction) = reaction_snapshot(id) else {
        return;
    };
    let source = reaction.source_value;
    if reaction.kind == REACTION_ASYNC_RESUME {
        let _source_root = RootGuard::new(source);
        let Some(task_id) = reaction.child else {
            return;
        };
        let _task_root = RootGuard::new(VmValue::obj(task_id));
        with_heap(|heap| {
            let _ = heap.with_object_mut(task_id, |object| {
                if let HeapObject::AsyncTask(task) = object {
                    task.awaited_value = source;
                    task.awaited_rejected = reaction.source_rejected;
                }
            });
        });
        resume_async_task(task_id);
        return;
    }
    if reaction.kind == REACTION_ASYNC_GEN_RESUME {
        let _source_root = RootGuard::new(source);
        let Some(generator_id) = reaction.child else {
            return;
        };
        let _generator_root = RootGuard::new(VmValue::obj(generator_id));
        with_heap(|heap| {
            let _ = heap.with_object_mut(generator_id, |object| {
                if let HeapObject::AsyncGenerator(generator) = object {
                    generator.awaited_value = source;
                    generator.awaited_rejected = reaction.source_rejected;
                }
            });
        });
        resume_async_generator(generator_id);
        return;
    }
    if reaction.kind == REACTION_ASYNC_GEN_SETTLE {
        finish_async_gen_settle(&reaction);
        return;
    }
    if reaction.kind == REACTION_ASYNC_GEN_PUMP {
        let Some(generator_id) = reaction.child else {
            return;
        };
        let _generator_root = RootGuard::new(VmValue::obj(generator_id));
        resume_pump_reaction(generator_id);
        return;
    }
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
            Some(crate::vm::collections::standard_enum(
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
                let errors = crate::vm::array::array_new(&result_values);
                let _error_root = RootGuard::new(error);
                let _errors_root = RootGuard::new(errors);
                crate::vm::object::member_set(error, "errors", errors);
                set_promise(aggregate, VmPromiseState::Rejected, error);
            } else {
                set_promise(
                    aggregate,
                    VmPromiseState::Fulfilled,
                    crate::vm::array::array_new(&result_values),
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
        let result = crate::vm::object::call_value(reaction.callback, &[]);
        if error_pending() {
            set_promise(child, VmPromiseState::Rejected, error::try_take().value);
        } else if is_promise(result) {
            let _roots = RootGuard::new_many(&[child, result, source]);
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
    let result = crate::vm::object::call_value(handler, &[source]);
    if error_pending() {
        set_promise(child, VmPromiseState::Rejected, error::try_take().value);
    } else {
        adopt(child, result);
    }
}

pub fn promise_new() -> VmValue {
    register_promise_finish_hooks(drain_jobs, report_rejections);
    crate::vm::object::install_promise_hooks(super::promise_member_get, super::promise_call_method);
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
    let _input_roots = RootGuard::new_many(
        &std::iter::once(receiver)
            .chain(args.iter().copied())
            .collect::<Vec<_>>(),
    );
    let child = promise_new();
    let _child_root = RootGuard::new(child);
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
    let _input_roots = RootGuard::new_many(
        &std::iter::once(receiver)
            .chain(args.iter().copied())
            .collect::<Vec<_>>(),
    );
    let child = promise_new();
    let _child_root = RootGuard::new(child);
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

pub(super) fn iterable_values(value: VmValue) -> Option<Vec<VmValue>> {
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
        let iterator = crate::vm::object::member_get(value, "iterator");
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
    crate::vm::array::items_snapshot(array).into()
}

fn combinator(value: VmValue, kind: u8) -> VmValue {
    let _value_root = RootGuard::new(value);
    let Some(items) = iterable_values(value) else {
        if error_pending() {
            return promise_rejected(error::try_take().value);
        }
        return promise_rejected(error::std_error_new("TypeError", "value is not iterable"));
    };
    let _items_root = RootGuard::new_many(&items);
    let aggregate = promise_new();
    if items.is_empty() {
        return match kind {
            REACTION_ANY => {
                let _aggregate_root = RootGuard::new(aggregate);
                let error = error::std_error_new("AggregateError", "All promises were rejected");
                let _error_root = RootGuard::new(error);
                let errors = crate::vm::array::array_new(&[]);
                let _errors_root = RootGuard::new(errors);
                crate::vm::object::member_set(error, "errors", errors);
                set_promise(aggregate, VmPromiseState::Rejected, error);
                aggregate
            }
            _ => {
                set_promise(
                    aggregate,
                    VmPromiseState::Fulfilled,
                    crate::vm::array::array_new(&[]),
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
        roots.push(promise);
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
        roots.push(reaction);
        attach(promise, reaction);
    }
    aggregate
}

pub fn promise_all(value: VmValue, mode: Option<VmValue>) -> VmValue {
    let settled = mode.is_some_and(|mode| {
        mode.as_int() == Some(1)
            || matches!(
                crate::vm::object::object_snapshot(mode),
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
    let record = crate::vm::object::plain_object();
    crate::vm::object::member_set(record, "promise", promise);
    crate::vm::object::member_set(
        record,
        "resolve",
        crate::vm::object::bound_method(promise, "resolve"),
    );
    crate::vm::object::member_set(
        record,
        "reject",
        crate::vm::object::bound_method(promise, "reject"),
    );
    record
}
