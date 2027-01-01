//! Pending errors, fatal traps, and Error object construction.

use std::cell::RefCell;

use super::abi::{VmResult, VmValue};
use super::heap::{HeapObject, RootGuard, VmError};
use super::{alloc_object, with_heap};

/// Payload used by the default test-friendly trap implementation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrapPayload(pub String);

pub type TrapHook = fn(&str) -> !;

thread_local! {
    static TRAP_HOOK: RefCell<Option<TrapHook>> = const { RefCell::new(None) };
}

/// Install a process-local trap hook.  A hook may panic, abort, or transfer
/// control to an embedding environment; the normal hook is intentionally
/// panic-based so unit tests can catch traps without terminating the runner.
pub fn set_trap_hook(hook: Option<TrapHook>) {
    TRAP_HOOK.with(|slot| *slot.borrow_mut() = hook);
}

pub(crate) fn reset_trap_hook() {
    set_trap_hook(None);
}

/// Fatal runtime trap.
pub fn trap(message: &str) -> ! {
    let hook = TRAP_HOOK.with(|slot| *slot.borrow());
    if let Some(hook) = hook {
        hook(message);
    }
    eprintln!("Trap: {message}");
    std::panic::panic_any(TrapPayload(message.to_owned()));
}

/// Store a pending language-level error.
pub fn raise(error: VmValue) {
    with_heap(|heap| heap.pending_error = Some(error));
}

pub fn error_pending() -> bool {
    with_heap(|heap| heap.pending_error.is_some())
}

pub fn try_take() -> VmResult {
    with_heap(|heap| match heap.pending_error.take() {
        Some(value) => VmResult {
            rejected: true,
            value,
        },
        None => VmResult {
            rejected: false,
            value: VmValue::undefined(),
        },
    })
}

/// Construct an Error with UTF-8 input strings.
pub fn std_error_new(name: &str, message: &str) -> VmValue {
    std_error_new_bytes(name.as_bytes(), message.as_bytes())
}

fn std_error_new_bytes(name: &[u8], message: &[u8]) -> VmValue {
    let error = alloc_object(HeapObject::Error(VmError {
        name: VmValue::undefined(),
        message: VmValue::undefined(),
        cause: VmValue::undefined(),
        stack: VmValue::undefined(),
        errors: VmValue::undefined(),
    }));
    // Reserve roots for every intermediate string before allocating any of
    // them.  A low GC threshold or a nested allocator must not collect the
    // name while the message is being created.
    let mut roots = RootGuard::new_many(&[
        error,
        VmValue::undefined(),
        VmValue::undefined(),
        VmValue::undefined(),
    ]);
    let name_value = super::primitive::str_from_bytes(name);
    roots.set(1, name_value);
    let message_value = super::primitive::str_from_bytes(message);
    roots.set(2, message_value);

    let mut stack_text = Vec::with_capacity(name.len() + message.len() + 2);
    if name.is_empty() && message.is_empty() {
        stack_text.extend_from_slice(b"Error");
    } else {
        stack_text.extend_from_slice(name);
        if !message.is_empty() {
            stack_text.extend_from_slice(b": ");
            stack_text.extend_from_slice(message);
        }
    }
    let stack_value = super::primitive::str_from_bytes(&stack_text);
    roots.set(3, stack_value);
    with_heap(|heap| {
        let _ = heap.with_object_mut(error.as_obj().expect("error handle"), |object| {
            if let HeapObject::Error(error) = object {
                error.name = name_value;
                error.message = message_value;
                error.stack = stack_value;
            }
        });
    });
    error
}

fn is_error_value(value: VmValue) -> bool {
    match super::object::object_snapshot(value) {
        Some(HeapObject::Error(_)) => true,
        Some(HeapObject::Object(object)) => super::object::meta_is_error(object.meta_id),
        _ => false,
    }
}

fn ensure_error(roots: &mut RootGuard, value: VmValue) -> VmValue {
    if is_error_value(value) {
        return value;
    }
    let message = super::primitive::to_string(value);
    let message_index = roots.push(message);
    let message = roots
        .get(message_index)
        .and_then(super::primitive::as_string_bytes)
        .unwrap_or_default();
    let error = std_error_new_bytes(b"Error", &message);
    let error_index = roots.push(error);
    roots.get(error_index).unwrap_or_else(VmValue::undefined)
}

/// Chains a later resource-disposal failure onto earlier failures.
///
/// The latest error remains the reported value. An existing cause chain is
/// preserved and the earlier error is appended to its tail; non-Error values
/// are boxed as `Error(String(value))`. Reused or cyclic errors are left
/// unchanged when adding a link would create a cycle.
pub fn dispose_chain(previous: VmValue, next: VmValue) -> VmValue {
    let mut roots = RootGuard::new_many(&[previous, next]);
    let older = ensure_error(&mut roots, previous);
    let newer = ensure_error(&mut roots, next);
    if newer == older {
        return newer;
    }

    let mut newer_links = vec![newer];
    let mut cursor = newer;
    let tail = loop {
        let cause = super::object::member_get(cursor, "cause");
        if cause.is_nullish() {
            break cursor;
        }
        if cause == older {
            return newer;
        }
        if !is_error_value(cause) {
            let boxed = ensure_error(&mut roots, cause);
            super::object::member_set(cursor, "cause", boxed);
            cursor = boxed;
            continue;
        }
        if newer_links.contains(&cause) {
            return newer;
        }
        newer_links.push(cause);
        cursor = cause;
    };

    let mut older_links = Vec::new();
    let mut probe = older;
    while is_error_value(probe) && !older_links.contains(&probe) {
        if newer_links.contains(&probe) {
            return newer;
        }
        older_links.push(probe);
        probe = super::object::member_get(probe, "cause");
    }
    super::object::member_set(tail, "cause", older);
    newer
}

/// Construct `Error(String(args[0]))`, optionally assigning `cause=args[1]`.
pub fn std_error_create(args: &[VmValue]) -> VmValue {
    let mut roots = RootGuard::new_many(args);
    let message = args
        .first()
        .copied()
        .map(super::primitive::to_string)
        .unwrap_or_else(|| super::primitive::str_from_bytes(b""));
    let message_index = roots.push(message);
    let message_bytes = roots
        .get(message_index)
        .and_then(super::primitive::as_string_bytes)
        .unwrap_or_default();
    let error = std_error_new_bytes(b"Error", &message_bytes);
    roots.push(error);
    if let Some(cause) = args.get(1).copied() {
        with_heap(|heap| {
            let _ = heap.with_object_mut(error.as_obj().expect("error handle"), |object| {
                if let HeapObject::Error(error) = object {
                    error.cause = cause;
                }
            });
        });
    }
    error
}

/// Initializes an `Error` subclass instance in place for `super(...)`.
///
/// `name` defaults to the receiver's own class name, `message` is the first
/// argument (or `""` when omitted/undefined), `cause` is the second argument
/// when provided, and `stack` holds the same synthesized `name: message`
/// summary as [`std_error_new`].
pub fn error_init(target: VmValue, args: &[VmValue]) -> VmValue {
    let Some(snapshot) = super::object::object_snapshot(target) else {
        return target;
    };
    let name = match &snapshot {
        HeapObject::Object(object) => super::object::class_meta(object.meta_id)
            .map(|meta| meta.name)
            .unwrap_or_else(|| "Error".to_owned()),
        _ => "Error".to_owned(),
    };
    let mut roots = RootGuard::new_many(args);
    let target_index = roots.push(target);
    let name_value = super::primitive::str_from_bytes(name.as_bytes());
    let name_index = roots.push(name_value);
    let message_value = match args.first().copied() {
        Some(value) if !value.is_undefined() => super::primitive::to_string(value),
        _ => super::primitive::str_from_bytes(b""),
    };
    let message_index = roots.push(message_value);
    let message_bytes = roots
        .get(message_index)
        .and_then(super::primitive::as_string_bytes)
        .unwrap_or_default();
    let mut stack_text = name.into_bytes();
    if !message_bytes.is_empty() {
        stack_text.extend_from_slice(b": ");
        stack_text.extend_from_slice(&message_bytes);
    }
    let stack_value = super::primitive::str_from_bytes(&stack_text);
    let stack_index = roots.push(stack_value);
    let cause = args.get(1).copied().unwrap_or_else(VmValue::undefined);
    let target = roots.get(target_index).unwrap_or(target);
    super::object::member_set(
        target,
        "name",
        roots.get(name_index).unwrap_or_else(VmValue::undefined),
    );
    super::object::member_set(
        target,
        "message",
        roots.get(message_index).unwrap_or_else(VmValue::undefined),
    );
    super::object::member_set(target, "cause", cause);
    super::object::member_set(
        target,
        "stack",
        roots.get(stack_index).unwrap_or_else(VmValue::undefined),
    );
    target
}
