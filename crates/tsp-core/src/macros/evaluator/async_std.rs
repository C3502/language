//! Macro evaluator: `std/async` (Promise, AbortController, AbortSignal, Timer).

use super::stdlib::{unsupported_method, unsupported_static};
use super::*;

pub(in crate::macros) fn error_value(message: impl Into<String>) -> MacroValue {
    MacroValue::Error(std::rc::Rc::new(std::cell::RefCell::new(MacroErrorValue {
        name: "Error".to_owned(),
        message: message.into(),
        cause: None,
        stack: None,
    })))
}

fn fulfilled_handle(value: MacroValue) -> PromiseHandle {
    std::rc::Rc::new(std::cell::RefCell::new(MacroPromise {
        outcome: Some(MacroPromiseOutcome::Fulfilled(value)),
        locked: true,
        reactions: Vec::new(),
        dependents: Vec::new(),
    }))
}

pub(in crate::macros) fn pending_promise() -> PromiseHandle {
    std::rc::Rc::new(std::cell::RefCell::new(MacroPromise {
        outcome: None,
        locked: false,
        reactions: Vec::new(),
        dependents: Vec::new(),
    }))
}

pub(in crate::macros) fn settled_fulfilled(value: MacroValue) -> MacroValue {
    MacroValue::Promise(fulfilled_handle(value))
}

pub(in crate::macros) fn settled_rejected(reason: MacroValue) -> MacroValue {
    MacroValue::Promise(std::rc::Rc::new(std::cell::RefCell::new(MacroPromise {
        outcome: Some(MacroPromiseOutcome::Rejected(reason)),
        locked: true,
        reactions: Vec::new(),
        dependents: Vec::new(),
    })))
}

fn promise_handle_for(value: MacroValue) -> PromiseHandle {
    match value {
        MacroValue::Promise(handle) => handle,
        other => fulfilled_handle(other),
    }
}

fn promise_resolve_value(value: MacroValue) -> MacroValue {
    match value {
        MacroValue::Promise(_) => value,
        other => settled_fulfilled(other),
    }
}

pub(in crate::macros) fn settled_result_value(
    member: &str,
    field: &str,
    payload: MacroValue,
) -> MacroValue {
    MacroValue::EnumValue(std::rc::Rc::new(MacroEnumValue {
        enum_name: "Promise.SettledResult".to_owned(),
        member: member.to_owned(),
        fields: vec![(field.to_owned(), payload)],
    }))
}

fn native_closure(body: NativeClosure, name: &str) -> MacroValue {
    MacroValue::Closure(std::rc::Rc::new(MacroClosure {
        module: 0,
        type_parameters: HashSet::new(),
        parameters: Vec::new(),
        body: MacroClosureBody::Native(body),
        captured: Vec::new(),
        this_value: None,
        super_value: None,
        is_async: false,
        name: Some(name.to_owned()),
    }))
}

fn closure_argument(value: Option<&MacroValue>) -> Option<MacroValue> {
    match value {
        Some(value @ MacroValue::Closure(_)) => Some(value.clone()),
        _ => None,
    }
}

pub(in crate::macros) fn new_abort_signal() -> AbortSignalHandle {
    std::rc::Rc::new(std::cell::RefCell::new(MacroAbortSignal {
        aborted: false,
        reason: None,
        listeners: Vec::new(),
        next_listener_id: 0,
        waiters: Vec::new(),
        dependents: Vec::new(),
        timeout_due: None,
    }))
}

pub(in crate::macros) fn construct_abort_controller() -> MacroValue {
    MacroValue::NativeObject(MacroNativeObject::AbortController(new_abort_signal()))
}

fn abort_reason(signal: &AbortSignalHandle) -> MacroValue {
    signal
        .borrow()
        .reason
        .clone()
        .unwrap_or_else(|| error_value("Aborted"))
}

fn iterator_result(member: &str, value: MacroValue) -> MacroValue {
    MacroValue::EnumValue(std::rc::Rc::new(MacroEnumValue {
        enum_name: "IteratorResult".to_owned(),
        member: member.to_owned(),
        fields: vec![("value".to_owned(), value)],
    }))
}

pub(in crate::macros) fn read_native_member(
    span: Span,
    object: &MacroNativeObject,
    name: &str,
) -> MacroResult<MacroValue> {
    match object {
        MacroNativeObject::AbortSignal(signal) => match name {
            "aborted" => Ok(MacroValue::Boolean(signal.borrow().aborted)),
            "reason" => Ok(signal
                .borrow()
                .reason
                .clone()
                .unwrap_or(MacroValue::Undefined)),
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("AbortSignal does not expose macro field `{name}`"),
            )),
        },
        MacroNativeObject::AbortController(signal) => match name {
            "signal" => Ok(MacroValue::NativeObject(MacroNativeObject::AbortSignal(
                signal.clone(),
            ))),
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("AbortController does not expose macro field `{name}`"),
            )),
        },
        MacroNativeObject::Timer(timer) => match name {
            "active" => Ok(MacroValue::Boolean(timer.borrow().active)),
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("Timer does not expose macro field `{name}`"),
            )),
        },
        MacroNativeObject::Interval(interval) => match name {
            "active" => Ok(MacroValue::Boolean(interval.borrow().active)),
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("Interval does not expose macro field `{name}`"),
            )),
        },
        MacroNativeObject::Disposable(_) => Err(MacroError::new(
            span,
            "macro-execution",
            format!("Disposable does not expose macro field `{name}`"),
        )),
    }
}

fn require_delay(value: Option<&MacroValue>, span: Span) -> MacroResult<i64> {
    match value {
        Some(MacroValue::Int(milliseconds)) => {
            if *milliseconds < 0 {
                Err(MacroError::new(
                    span,
                    "macro-execution",
                    "milliseconds must be nonnegative",
                ))
            } else {
                Ok(*milliseconds)
            }
        }
        Some(MacroValue::UInt(milliseconds)) => {
            Ok(i64::try_from(*milliseconds).unwrap_or(i64::MAX))
        }
        Some(MacroValue::Float(milliseconds)) => {
            if !milliseconds.is_finite() || *milliseconds < 0.0 {
                Err(MacroError::new(
                    span,
                    "macro-execution",
                    "milliseconds must be nonnegative",
                ))
            } else {
                Ok(milliseconds.trunc() as i64)
            }
        }
        _ => Err(MacroError::new(
            span,
            "macro-execution",
            "milliseconds must be an Int",
        )),
    }
}

impl<'a, 'b> Evaluator<'a, 'b> {
    pub(in crate::macros) fn resolve_promise_value(
        &mut self,
        handle: &PromiseHandle,
        value: MacroValue,
        span: Span,
    ) -> MacroResult<()> {
        if handle.borrow().locked {
            return Ok(());
        }
        if let MacroValue::Promise(inner) = &value {
            if std::rc::Rc::ptr_eq(handle, inner) {
                return Err(MacroError::new(
                    span,
                    "macro-execution",
                    "a promise cannot resolve to itself",
                ));
            }
            handle.borrow_mut().locked = true;
            let outcome = inner.borrow().outcome.clone();
            return match outcome {
                Some(outcome) => self.settle_promise(handle, outcome),
                None => {
                    inner.borrow_mut().dependents.push(handle.clone());
                    Ok(())
                }
            };
        }
        handle.borrow_mut().locked = true;
        self.settle_promise(handle, MacroPromiseOutcome::Fulfilled(value))
    }

    pub(in crate::macros) fn reject_promise_value(
        &mut self,
        handle: &PromiseHandle,
        reason: MacroValue,
        _span: Span,
    ) -> MacroResult<()> {
        if handle.borrow().locked {
            return Ok(());
        }
        handle.borrow_mut().locked = true;
        self.settle_promise(handle, MacroPromiseOutcome::Rejected(reason))
    }

    fn settle_promise(
        &mut self,
        handle: &PromiseHandle,
        outcome: MacroPromiseOutcome,
    ) -> MacroResult<()> {
        {
            let mut promise = handle.borrow_mut();
            if promise.outcome.is_some() {
                return Ok(());
            }
            promise.locked = true;
            promise.outcome = Some(outcome.clone());
        }
        let (reactions, dependents) = {
            let mut promise = handle.borrow_mut();
            (
                std::mem::take(&mut promise.reactions),
                std::mem::take(&mut promise.dependents),
            )
        };
        for dependent in dependents {
            self.settle_promise(&dependent, outcome.clone())?;
        }
        for reaction in reactions {
            self.run_promise_reaction(reaction, &outcome)?;
        }
        Ok(())
    }

    fn settle_from_outcome(
        &mut self,
        handle: &PromiseHandle,
        outcome: MacroPromiseOutcome,
        span: Span,
    ) -> MacroResult<()> {
        match outcome {
            MacroPromiseOutcome::Fulfilled(value) => {
                self.resolve_promise_value(handle, value, span)
            }
            MacroPromiseOutcome::Rejected(reason) => {
                self.reject_promise_value(handle, reason, span)
            }
        }
    }

    fn attach_reaction(
        &mut self,
        handle: &PromiseHandle,
        reaction: PromiseReaction,
    ) -> MacroResult<()> {
        let outcome = handle.borrow().outcome.clone();
        match outcome {
            Some(outcome) => self.run_promise_reaction(reaction, &outcome),
            None => {
                handle.borrow_mut().reactions.push(reaction);
                Ok(())
            }
        }
    }

    fn run_promise_handler(
        &mut self,
        handler: &MacroValue,
        argument: MacroValue,
        result: &PromiseHandle,
        span: Span,
    ) -> MacroResult<()> {
        let MacroValue::Closure(_) = handler else {
            return self.resolve_promise_value(result, argument, span);
        };
        match self.invoke_callback(handler, vec![argument], span) {
            Ok(value) => self.resolve_promise_value(result, value, span),
            Err(error) => match error.throw_value.as_deref().cloned() {
                Some(reason) => self.reject_promise_value(result, reason, span),
                None => Err(error),
            },
        }
    }

    fn run_promise_reaction(
        &mut self,
        reaction: PromiseReaction,
        outcome: &MacroPromiseOutcome,
    ) -> MacroResult<()> {
        let span = self.invocation_span;
        match reaction {
            PromiseReaction::Then {
                on_fulfilled,
                on_rejected,
                result,
            } => match outcome {
                MacroPromiseOutcome::Fulfilled(value) => match on_fulfilled {
                    Some(handler) => {
                        self.run_promise_handler(&handler, value.clone(), &result, span)
                    }
                    None => self.resolve_promise_value(&result, value.clone(), span),
                },
                MacroPromiseOutcome::Rejected(reason) => match on_rejected {
                    Some(handler) => {
                        self.run_promise_handler(&handler, reason.clone(), &result, span)
                    }
                    None => self.reject_promise_value(&result, reason.clone(), span),
                },
            },
            PromiseReaction::Finally { on_finally, result } => {
                if let Some(callback) = on_finally {
                    match self.invoke_callback(&callback, Vec::new(), span) {
                        Ok(MacroValue::Promise(cleanup)) => {
                            self.attach_reaction(
                                &cleanup,
                                PromiseReaction::FinallyAfterCleanup {
                                    original: outcome.clone(),
                                    result,
                                },
                            )?;
                        }
                        Ok(_) => self.settle_from_outcome(&result, outcome.clone(), span)?,
                        Err(error) => match error.throw_value.as_deref().cloned() {
                            Some(reason) => self.reject_promise_value(&result, reason, span)?,
                            None => return Err(error),
                        },
                    }
                } else {
                    self.settle_from_outcome(&result, outcome.clone(), span)?;
                }
                Ok(())
            }
            PromiseReaction::FinallyAfterCleanup { original, result } => match outcome {
                MacroPromiseOutcome::Fulfilled(_) => {
                    self.settle_from_outcome(&result, original, span)
                }
                MacroPromiseOutcome::Rejected(reason) => {
                    self.reject_promise_value(&result, reason.clone(), span)
                }
            },
            PromiseReaction::AggregateAll {
                state,
                index,
                all_settled,
            } => {
                let mut finish = None;
                {
                    let mut state = state.borrow_mut();
                    if state.done {
                        return Ok(());
                    }
                    match outcome {
                        MacroPromiseOutcome::Fulfilled(value) => {
                            state.results[index] = if all_settled {
                                settled_result_value("Fulfilled", "value", value.clone())
                            } else {
                                value.clone()
                            };
                            state.remaining -= 1;
                            if state.remaining == 0 {
                                state.done = true;
                                finish = Some(Ok(state.results.clone()));
                            }
                        }
                        MacroPromiseOutcome::Rejected(reason) => {
                            if all_settled {
                                state.results[index] =
                                    settled_result_value("Rejected", "reason", reason.clone());
                                state.remaining -= 1;
                                if state.remaining == 0 {
                                    state.done = true;
                                    finish = Some(Ok(state.results.clone()));
                                }
                            } else {
                                state.done = true;
                                finish = Some(Err(reason.clone()));
                            }
                        }
                    }
                }
                if let Some(finish) = finish {
                    let result = state.borrow().result.clone();
                    match finish {
                        Ok(results) => self.resolve_promise_value(
                            &result,
                            MacroValue::Array(results.into()),
                            span,
                        )?,
                        Err(reason) => self.reject_promise_value(&result, reason, span)?,
                    }
                }
                Ok(())
            }
            PromiseReaction::AggregateAny { state } => {
                let result = state.borrow().result.clone();
                let action = {
                    let mut state = state.borrow_mut();
                    if state.done {
                        return Ok(());
                    }
                    match outcome {
                        MacroPromiseOutcome::Fulfilled(value) => {
                            state.done = true;
                            Some(Ok(value.clone()))
                        }
                        MacroPromiseOutcome::Rejected(_) => {
                            state.remaining -= 1;
                            if state.remaining == 0 {
                                state.done = true;
                                Some(Err(()))
                            } else {
                                None
                            }
                        }
                    }
                };
                match action {
                    Some(Ok(value)) => self.resolve_promise_value(&result, value, span)?,
                    Some(Err(())) => self.reject_promise_value(
                        &result,
                        error_value("All promises were rejected"),
                        span,
                    )?,
                    None => {}
                }
                Ok(())
            }
            PromiseReaction::AggregateRace { state } => {
                let result = {
                    let mut state = state.borrow_mut();
                    if state.done {
                        return Ok(());
                    }
                    state.done = true;
                    state.result.clone()
                };
                self.settle_from_outcome(&result, outcome.clone(), span)
            }
        }
    }

    fn invoke_callback(
        &mut self,
        callback: &MacroValue,
        arguments: Vec<MacroValue>,
        span: Span,
    ) -> MacroResult<MacroValue> {
        match callback {
            MacroValue::Closure(closure) => self.invoke_closure(&closure.clone(), arguments, span),
            other => Err(MacroError::new(
                span,
                "macro-execution",
                format!(
                    "macro callback must be a function, got {}",
                    other.type_description()
                ),
            )),
        }
    }

    pub(in crate::macros) fn async_result(
        &mut self,
        result: MacroResult<MacroValue>,
        span: Span,
    ) -> MacroResult<MacroValue> {
        let promise = pending_promise();
        match result {
            Ok(value) => self.resolve_promise_value(&promise, value, span)?,
            Err(error) => match error.throw_value.as_deref().cloned() {
                Some(reason) => self.reject_promise_value(&promise, reason, span)?,
                None => return Err(error),
            },
        }
        Ok(MacroValue::Promise(promise))
    }

    pub(in crate::macros) fn await_value(
        &mut self,
        span: Span,
        value: MacroValue,
    ) -> MacroResult<MacroValue> {
        let mut current = value;
        loop {
            let MacroValue::Promise(handle) = &current else {
                return Ok(current);
            };
            let handle = handle.clone();
            if let Some(outcome) = handle.borrow().outcome.clone() {
                match outcome {
                    MacroPromiseOutcome::Fulfilled(inner) => {
                        current = inner;
                        continue;
                    }
                    MacroPromiseOutcome::Rejected(reason) => {
                        let mut error = MacroError::new(
                            span,
                            "macro-execution",
                            format!(
                                "macro Promise rejected: {}",
                                macro_rejection_message(&reason)
                            ),
                        );
                        error.throw_value = Some(Box::new(reason));
                        return Err(error);
                    }
                }
            }
            let next_due = self
                .state
                .scheduled_timers
                .iter()
                .filter_map(|(due, scheduled)| {
                    let active = match scheduled {
                        MacroScheduledTimer::Callback { timer, .. } => timer.borrow().active,
                        MacroScheduledTimer::AbortSignal { signal, .. } => !signal.borrow().aborted,
                    };
                    active.then_some(*due)
                })
                .min();
            let Some(due) = next_due else { break };
            let delta = due.saturating_sub(self.state.virtual_clock).max(0);
            self.state.tick(span)?;
            self.advance_timers(delta, span)?;
        }
        settle_promise_value(current, span)
    }

    pub(in crate::macros) fn construct_promise(
        &mut self,
        span: Span,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        let executor = match arguments.into_iter().next() {
            Some(executor @ MacroValue::Closure(_)) => executor,
            _ => {
                return Err(MacroError::new(
                    span,
                    "macro-execution",
                    "Promise executor must be a function",
                ))
            }
        };
        let handle = pending_promise();
        let resolve = native_closure(
            NativeClosure::PromiseResolve(std::rc::Rc::downgrade(&handle)),
            "resolve",
        );
        let reject = native_closure(
            NativeClosure::PromiseReject(std::rc::Rc::downgrade(&handle)),
            "reject",
        );
        match self.invoke_callback(&executor, vec![resolve, reject], span) {
            Ok(_) => {}
            Err(error) => match error.throw_value.as_deref().cloned() {
                Some(reason) => self.reject_promise_value(&handle, reason, span)?,
                None => return Err(error),
            },
        }
        Ok(MacroValue::Promise(handle))
    }

    pub(in crate::macros) fn call_promise_static(
        &mut self,
        span: Span,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match name {
            "resolve" => {
                let value = arguments
                    .into_iter()
                    .next()
                    .unwrap_or(MacroValue::Undefined);
                Ok(promise_resolve_value(value))
            }
            "reject" => {
                let reason = arguments
                    .into_iter()
                    .next()
                    .unwrap_or(MacroValue::Undefined);
                Ok(settled_rejected(reason))
            }
            "withResolvers" => {
                let promise = pending_promise();
                let resolve = native_closure(
                    NativeClosure::PromiseResolve(std::rc::Rc::downgrade(&promise)),
                    "resolve",
                );
                let reject = native_closure(
                    NativeClosure::PromiseReject(std::rc::Rc::downgrade(&promise)),
                    "reject",
                );
                Ok(MacroValue::EnumValue(std::rc::Rc::new(MacroEnumValue {
                    enum_name: "Promise.WithResolvers".to_owned(),
                    member: "WithResolvers".to_owned(),
                    fields: vec![
                        ("promise".to_owned(), MacroValue::Promise(promise)),
                        ("resolve".to_owned(), resolve),
                        ("reject".to_owned(), reject),
                    ],
                })))
            }
            "all" => self.promise_all(span, &arguments),
            "any" => self.promise_any(span, &arguments),
            "race" => self.promise_race(span, &arguments),
            _ => Err(unsupported_static("Promise", name, span)),
        }
    }

    fn promise_all(&mut self, span: Span, arguments: &[MacroValue]) -> MacroResult<MacroValue> {
        let values = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
        let items = self.iterable_values(&values, span)?;
        let all_settled = matches!(
            arguments.get(1),
            Some(MacroValue::Int(1) | MacroValue::UInt(1))
        );
        if items.is_empty() {
            return Ok(settled_fulfilled(MacroValue::Array(Vec::new().into())));
        }
        let result = pending_promise();
        let state = std::rc::Rc::new(std::cell::RefCell::new(AggregateState {
            result: result.clone(),
            results: vec![MacroValue::Undefined; items.len()],
            remaining: items.len(),
            done: false,
        }));
        for (index, item) in items.into_iter().enumerate() {
            let handle = promise_handle_for(item);
            self.attach_reaction(
                &handle,
                PromiseReaction::AggregateAll {
                    state: state.clone(),
                    index,
                    all_settled,
                },
            )?;
        }
        Ok(MacroValue::Promise(result))
    }

    fn promise_any(&mut self, span: Span, arguments: &[MacroValue]) -> MacroResult<MacroValue> {
        let values = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
        let items = self.iterable_values(&values, span)?;
        if items.is_empty() {
            return Ok(settled_rejected(error_value("All promises were rejected")));
        }
        let result = pending_promise();
        let state = std::rc::Rc::new(std::cell::RefCell::new(AggregateState {
            result: result.clone(),
            results: Vec::new(),
            remaining: items.len(),
            done: false,
        }));
        for item in items {
            let handle = promise_handle_for(item);
            self.attach_reaction(
                &handle,
                PromiseReaction::AggregateAny {
                    state: state.clone(),
                },
            )?;
        }
        Ok(MacroValue::Promise(result))
    }

    fn promise_race(&mut self, span: Span, arguments: &[MacroValue]) -> MacroResult<MacroValue> {
        let values = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
        let items = self.iterable_values(&values, span)?;
        let result = pending_promise();
        if items.is_empty() {
            return Ok(MacroValue::Promise(result));
        }
        let state = std::rc::Rc::new(std::cell::RefCell::new(AggregateState {
            result: result.clone(),
            results: Vec::new(),
            remaining: items.len(),
            done: false,
        }));
        for item in items {
            let handle = promise_handle_for(item);
            self.attach_reaction(
                &handle,
                PromiseReaction::AggregateRace {
                    state: state.clone(),
                },
            )?;
        }
        Ok(MacroValue::Promise(result))
    }

    pub(in crate::macros) fn call_promise_method(
        &mut self,
        span: Span,
        handle: PromiseHandle,
        name: &str,
        arguments: &[MacroValue],
    ) -> MacroResult<MacroValue> {
        let result = pending_promise();
        match name {
            "then" => {
                let on_fulfilled = closure_argument(arguments.first());
                let on_rejected = closure_argument(arguments.get(1));
                self.attach_reaction(
                    &handle,
                    PromiseReaction::Then {
                        on_fulfilled,
                        on_rejected,
                        result: result.clone(),
                    },
                )?;
            }
            "catch" => {
                let on_rejected = closure_argument(arguments.first());
                self.attach_reaction(
                    &handle,
                    PromiseReaction::Then {
                        on_fulfilled: None,
                        on_rejected,
                        result: result.clone(),
                    },
                )?;
            }
            "finally" => {
                let on_finally = closure_argument(arguments.first());
                let reaction = match on_finally {
                    Some(callback) => PromiseReaction::Finally {
                        on_finally: Some(callback),
                        result: result.clone(),
                    },
                    None => PromiseReaction::Then {
                        on_fulfilled: None,
                        on_rejected: None,
                        result: result.clone(),
                    },
                };
                self.attach_reaction(&handle, reaction)?;
            }
            _ => return Err(unsupported_method("Promise", name, span)),
        }
        Ok(MacroValue::Promise(result))
    }

    pub(in crate::macros) fn call_abort_signal_static(
        &mut self,
        span: Span,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match name {
            "abort" => {
                let signal = new_abort_signal();
                self.abort_signal(&signal, arguments.into_iter().next())?;
                Ok(MacroValue::NativeObject(MacroNativeObject::AbortSignal(
                    signal,
                )))
            }
            "timeout" => {
                let delay = require_delay(arguments.first(), span)?;
                let signal = new_abort_signal();
                let due = self.state.virtual_clock.saturating_add(delay);
                signal.borrow_mut().timeout_due = Some(due);
                self.state.scheduled_timers.push((
                    due,
                    MacroScheduledTimer::AbortSignal {
                        signal: signal.clone(),
                        reason: error_value("The operation was aborted due to timeout"),
                    },
                ));
                Ok(MacroValue::NativeObject(MacroNativeObject::AbortSignal(
                    signal,
                )))
            }
            "any" => {
                let values = arguments
                    .into_iter()
                    .next()
                    .unwrap_or(MacroValue::Undefined);
                let signals = self.iterable_values(&values, span)?;
                let combined = new_abort_signal();
                for value in signals {
                    let MacroValue::NativeObject(MacroNativeObject::AbortSignal(signal)) = value
                    else {
                        return Err(MacroError::new(
                            span,
                            "macro-execution",
                            "AbortSignal.any requires AbortSignal elements",
                        ));
                    };
                    if signal.borrow().aborted {
                        let reason = signal.borrow().reason.clone();
                        self.abort_signal(&combined, reason)?;
                        break;
                    }
                    signal.borrow_mut().dependents.push(combined.clone());
                }
                Ok(MacroValue::NativeObject(MacroNativeObject::AbortSignal(
                    combined,
                )))
            }
            _ => Err(unsupported_static("AbortSignal", name, span)),
        }
    }

    pub(in crate::macros) fn call_timer_static(
        &mut self,
        span: Span,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match name {
            "sleep" => self.timer_sleep(span, &arguments),
            "timeout" => self.timer_timeout(span, arguments),
            "interval" => self.timer_interval(span, &arguments),
            _ => Err(unsupported_static("Timer", name, span)),
        }
    }

    fn timer_sleep(&mut self, span: Span, arguments: &[MacroValue]) -> MacroResult<MacroValue> {
        let delay = require_delay(arguments.first(), span)?;
        let signal = match arguments.get(1) {
            None | Some(MacroValue::Undefined) => None,
            Some(MacroValue::NativeObject(MacroNativeObject::AbortSignal(signal))) => {
                Some(signal.clone())
            }
            Some(other) => {
                return Err(MacroError::new(
                    span,
                    "macro-execution",
                    format!(
                        "Timer.sleep requires an AbortSignal, got {}",
                        other.type_description()
                    ),
                ))
            }
        };
        if signal
            .as_ref()
            .is_some_and(|signal| signal.borrow().aborted)
        {
            return Ok(settled_rejected(abort_reason(
                signal.as_ref().expect("signal checked"),
            )));
        }
        self.advance_timers(delay, span)?;
        if let Some(signal) = &signal {
            if signal.borrow().aborted {
                return Ok(settled_rejected(abort_reason(signal)));
            }
        }
        Ok(settled_fulfilled(MacroValue::Undefined))
    }

    fn timer_timeout(&mut self, span: Span, arguments: Vec<MacroValue>) -> MacroResult<MacroValue> {
        let delay = require_delay(arguments.first(), span)?;
        match arguments.get(1) {
            Some(callback @ MacroValue::Closure(_)) => {
                let callback = callback.clone();
                let timer = std::rc::Rc::new(std::cell::RefCell::new(MacroTimer {
                    delay,
                    active: true,
                    callback: Some(callback.clone()),
                }));
                let due = self.state.virtual_clock.saturating_add(delay);
                self.state.scheduled_timers.push((
                    due,
                    MacroScheduledTimer::Callback {
                        timer: timer.clone(),
                        callback,
                    },
                ));
                Ok(MacroValue::NativeObject(MacroNativeObject::Timer(timer)))
            }
            Some(MacroValue::Promise(task)) => {
                let result = pending_promise();
                self.attach_reaction(
                    task,
                    PromiseReaction::Then {
                        on_fulfilled: None,
                        on_rejected: None,
                        result: result.clone(),
                    },
                )?;
                if result.borrow().outcome.is_none() {
                    let reject = native_closure(
                        NativeClosure::RejectWith(
                            std::rc::Rc::downgrade(&result),
                            error_value("Operation timed out"),
                        ),
                        "reject",
                    );
                    let timer = std::rc::Rc::new(std::cell::RefCell::new(MacroTimer {
                        delay,
                        active: true,
                        callback: Some(reject.clone()),
                    }));
                    let due = self.state.virtual_clock.saturating_add(delay);
                    self.state.scheduled_timers.push((
                        due,
                        MacroScheduledTimer::Callback {
                            timer,
                            callback: reject,
                        },
                    ));
                }
                Ok(MacroValue::Promise(result))
            }
            None | Some(MacroValue::Undefined) => Ok(settled_fulfilled(MacroValue::Undefined)),
            Some(other) => Ok(settled_fulfilled(other.clone())),
        }
    }

    fn timer_interval(&mut self, span: Span, arguments: &[MacroValue]) -> MacroResult<MacroValue> {
        let delay = require_delay(arguments.first(), span)?;
        let signal = match arguments.get(1) {
            None | Some(MacroValue::Undefined) => None,
            Some(MacroValue::NativeObject(MacroNativeObject::AbortSignal(signal))) => {
                Some(signal.clone())
            }
            Some(other) => {
                return Err(MacroError::new(
                    span,
                    "macro-execution",
                    format!(
                        "Timer.interval requires an AbortSignal, got {}",
                        other.type_description()
                    ),
                ))
            }
        };
        let aborted = signal
            .as_ref()
            .is_some_and(|signal| signal.borrow().aborted);
        Ok(MacroValue::NativeObject(MacroNativeObject::Interval(
            std::rc::Rc::new(std::cell::RefCell::new(MacroInterval {
                delay,
                active: !aborted,
                signal,
                next_tick: 0,
            })),
        )))
    }

    pub(in crate::macros) fn call_native_method(
        &mut self,
        span: Span,
        object: &MacroNativeObject,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match object {
            MacroNativeObject::AbortController(signal) => match name {
                "abort" => {
                    self.abort_signal(&signal.clone(), arguments.into_iter().next())?;
                    Ok(MacroValue::Undefined)
                }
                "dispose" => {
                    self.abort_signal(&signal.clone(), None)?;
                    Ok(MacroValue::Undefined)
                }
                _ => Err(unsupported_method("AbortController", name, span)),
            },
            MacroNativeObject::AbortSignal(signal) => match name {
                "onAbort" => {
                    let listener = match arguments.first() {
                        Some(listener @ MacroValue::Closure(_)) => listener.clone(),
                        _ => {
                            return Err(MacroError::new(
                                span,
                                "macro-execution",
                                "AbortSignal.onAbort requires a listener",
                            ))
                        }
                    };
                    let aborted = {
                        let signal = signal.borrow();
                        signal.aborted.then(|| signal.reason.clone())
                    };
                    if let Some(reason) = aborted {
                        self.invoke_callback(
                            &listener,
                            vec![reason.unwrap_or(MacroValue::Undefined)],
                            span,
                        )?;
                        return Ok(MacroValue::NativeObject(MacroNativeObject::Disposable(
                            std::rc::Rc::new(std::cell::RefCell::new(MacroDisposable {
                                active: false,
                                signal: None,
                                listener_id: 0,
                            })),
                        )));
                    }
                    let id = {
                        let mut signal = signal.borrow_mut();
                        let id = signal.next_listener_id;
                        signal.next_listener_id += 1;
                        signal.listeners.push((id, listener));
                        id
                    };
                    Ok(MacroValue::NativeObject(MacroNativeObject::Disposable(
                        std::rc::Rc::new(std::cell::RefCell::new(MacroDisposable {
                            active: true,
                            signal: Some(signal.clone()),
                            listener_id: id,
                        })),
                    )))
                }
                "waitAborted" => {
                    let (aborted, reason, due) = {
                        let signal = signal.borrow();
                        (signal.aborted, signal.reason.clone(), signal.timeout_due)
                    };
                    if aborted {
                        return Ok(settled_fulfilled(reason.unwrap_or(MacroValue::Undefined)));
                    }
                    if let Some(due) = due {
                        let delta = due.saturating_sub(self.state.virtual_clock).max(0);
                        self.advance_timers(delta, span)?;
                        let (aborted, reason) = {
                            let signal = signal.borrow();
                            (signal.aborted, signal.reason.clone())
                        };
                        if aborted {
                            return Ok(settled_fulfilled(reason.unwrap_or(MacroValue::Undefined)));
                        }
                    }
                    let promise = pending_promise();
                    signal.borrow_mut().waiters.push(promise.clone());
                    Ok(MacroValue::Promise(promise))
                }
                _ => Err(unsupported_method("AbortSignal", name, span)),
            },
            MacroNativeObject::Timer(timer) => match name {
                "dispose" => {
                    let mut timer = timer.borrow_mut();
                    timer.active = false;
                    timer.callback = None;
                    Ok(MacroValue::Undefined)
                }
                "reset" => {
                    let mut delay = timer.borrow().delay;
                    if let Some(value) = arguments.first() {
                        if !matches!(value, MacroValue::Undefined) {
                            delay = require_delay(Some(value), span)?;
                        }
                    }
                    let callback = {
                        let mut timer = timer.borrow_mut();
                        timer.delay = delay;
                        timer.active = true;
                        timer.callback.clone()
                    };
                    if let Some(callback) = callback {
                        let due = self.state.virtual_clock.saturating_add(delay);
                        let mut found = false;
                        for (entry_due, scheduled) in &mut self.state.scheduled_timers {
                            if let MacroScheduledTimer::Callback {
                                timer: scheduled_timer,
                                callback: scheduled_callback,
                            } = scheduled
                            {
                                if std::rc::Rc::ptr_eq(scheduled_timer, timer) {
                                    *entry_due = due;
                                    *scheduled_callback = callback.clone();
                                    found = true;
                                    break;
                                }
                            }
                        }
                        if !found {
                            self.state.scheduled_timers.push((
                                due,
                                MacroScheduledTimer::Callback {
                                    timer: timer.clone(),
                                    callback,
                                },
                            ));
                        }
                    }
                    Ok(MacroValue::Undefined)
                }
                _ => Err(unsupported_method("Timer", name, span)),
            },
            MacroNativeObject::Disposable(disposable) => match name {
                "dispose" => {
                    let (signal, id, active) = {
                        let mut disposable = disposable.borrow_mut();
                        let active = disposable.active;
                        disposable.active = false;
                        (disposable.signal.clone(), disposable.listener_id, active)
                    };
                    if active {
                        if let Some(signal) = signal {
                            signal
                                .borrow_mut()
                                .listeners
                                .retain(|(listener_id, _)| *listener_id != id);
                        }
                    }
                    Ok(MacroValue::Undefined)
                }
                _ => Err(unsupported_method("Disposable", name, span)),
            },
            MacroNativeObject::Interval(interval) => match name {
                "dispose" => {
                    interval.borrow_mut().active = false;
                    Ok(MacroValue::Undefined)
                }
                "next" => {
                    let (active, signal, tick, delay) = {
                        let mut interval = interval.borrow_mut();
                        let active = interval.active;
                        let tick = interval.next_tick;
                        if active {
                            interval.next_tick += 1;
                        }
                        (active, interval.signal.clone(), tick, interval.delay)
                    };
                    if let Some(signal) = &signal {
                        if signal.borrow().aborted {
                            return Ok(settled_rejected(abort_reason(signal)));
                        }
                    }
                    if !active {
                        return Ok(settled_fulfilled(iterator_result(
                            "Done",
                            MacroValue::Undefined,
                        )));
                    }
                    self.advance_timers(delay, span)?;
                    if let Some(signal) = &signal {
                        if signal.borrow().aborted {
                            return Ok(settled_rejected(abort_reason(signal)));
                        }
                    }
                    Ok(settled_fulfilled(iterator_result(
                        "Yield",
                        MacroValue::Int(tick),
                    )))
                }
                _ => Err(unsupported_method("Interval", name, span)),
            },
        }
    }

    pub(in crate::macros) fn abort_signal(
        &mut self,
        handle: &AbortSignalHandle,
        reason: Option<MacroValue>,
    ) -> MacroResult<()> {
        let (listeners, waiters, dependents) = {
            let mut signal = handle.borrow_mut();
            if signal.aborted {
                return Ok(());
            }
            signal.aborted = true;
            signal.reason = reason.clone();
            (
                std::mem::take(&mut signal.listeners),
                std::mem::take(&mut signal.waiters),
                std::mem::take(&mut signal.dependents),
            )
        };
        let span = self.invocation_span;
        let argument = reason.clone().unwrap_or(MacroValue::Undefined);
        for (_, listener) in listeners {
            self.invoke_callback(&listener, vec![argument.clone()], span)?;
        }
        for waiter in waiters {
            self.resolve_promise_value(&waiter, argument.clone(), span)?;
        }
        for dependent in dependents {
            self.abort_signal(&dependent, reason.clone())?;
        }
        Ok(())
    }

    pub(in crate::macros) fn advance_timers(
        &mut self,
        milliseconds: i64,
        span: Span,
    ) -> MacroResult<()> {
        let target = self.state.virtual_clock.saturating_add(milliseconds);
        loop {
            let mut best: Option<(usize, i64)> = None;
            for (index, (due, scheduled)) in self.state.scheduled_timers.iter().enumerate() {
                if *due > target {
                    continue;
                }
                let active = match scheduled {
                    MacroScheduledTimer::Callback { timer, .. } => timer.borrow().active,
                    MacroScheduledTimer::AbortSignal { signal, .. } => !signal.borrow().aborted,
                };
                if active && best.is_none_or(|(_, best_due)| *due < best_due) {
                    best = Some((index, *due));
                }
            }
            let Some((index, due)) = best else { break };
            let (_, scheduled) = self.state.scheduled_timers.remove(index);
            self.state.virtual_clock = self.state.virtual_clock.max(due);
            self.state.tick(span)?;
            match scheduled {
                MacroScheduledTimer::Callback { timer, callback } => {
                    let active = {
                        let mut timer = timer.borrow_mut();
                        if timer.active {
                            timer.active = false;
                            true
                        } else {
                            false
                        }
                    };
                    if active {
                        self.invoke_callback(&callback, Vec::new(), span)?;
                    }
                }
                MacroScheduledTimer::AbortSignal { signal, reason } => {
                    self.abort_signal(&signal, Some(reason))?;
                }
            }
        }
        self.state.virtual_clock = target;
        self.state
            .scheduled_timers
            .retain(|(_, scheduled)| match scheduled {
                MacroScheduledTimer::Callback { timer, .. } => timer.borrow().active,
                MacroScheduledTimer::AbortSignal { signal, .. } => !signal.borrow().aborted,
            });
        Ok(())
    }

    pub(in crate::macros) fn construct_settled_result(
        &self,
        span: Span,
        name: &str,
        arguments: &[MacroValue],
    ) -> MacroResult<MacroValue> {
        let payload = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
        match name {
            "Fulfilled" => Ok(settled_result_value("Fulfilled", "value", payload)),
            "Rejected" => Ok(settled_result_value("Rejected", "reason", payload)),
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("`Promise.SettledResult.{name}` is not supported in macro execution"),
            )),
        }
    }
}
