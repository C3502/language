//! Safe handle heap and iterative shadow-stack mark/sweep collector.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::mem::size_of;

use super::abi::{self, VmObjKind, VmRootFrame, VmValue};

/// Stable handle into the VM heap.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjId(pub u32);

impl ObjId {
    pub const fn raw(self) -> u32 {
        self.0
    }

    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Clone, Debug)]
pub struct VmString {
    pub bytes: Vec<u8>,
    pub utf16_len: usize,
}

#[derive(Clone, Debug)]
pub struct VmArray {
    pub items: Vec<VmValue>,
    pub regexp_match: bool,
    pub regexp_index: i64,
    pub regexp_input: VmValue,
    pub regexp_groups: VmValue,
    pub regexp_indices: VmValue,
}

#[derive(Clone, Debug)]
pub struct VmTuple {
    pub items: Vec<VmValue>,
    pub is_readonly: bool,
}

/// Runtime-private algebraic-effect protocol value.
///
/// User code cannot construct this heap kind. In particular, throwing a
/// user-created tuple or object with similar-looking fields must remain an
/// ordinary error and must never be mistaken for non-local effect control.
#[derive(Clone, Debug)]
pub struct VmEffectControl {
    /// 1 = return, 2 = break, 3 = continue, 4 = pending generator operation.
    pub kind: u8,
    pub target: i64,
    pub value: VmValue,
}

#[derive(Clone, Debug)]
pub struct VmField {
    pub name: String,
    pub value: VmValue,
}

#[derive(Clone, Debug)]
pub struct VmObject {
    pub meta_id: u32,
    pub fields: Vec<VmField>,
    pub bound_cache: Vec<ObjId>,
}

#[derive(Clone, Debug)]
pub struct VmEnum {
    pub meta_id: u32,
    pub variant: u32,
    pub payload: Vec<VmValue>,
}

#[derive(Clone, Debug)]
pub struct VmClosure {
    pub fn_index: u32,
    pub captures: Vec<VmValue>,
}

#[derive(Clone, Debug)]
pub struct VmBox {
    pub value: VmValue,
}

#[derive(Clone, Debug)]
pub struct VmBoundMethod {
    pub receiver: VmValue,
    pub name: String,
    pub start_meta_id: u32,
    pub is_static: bool,
}

#[derive(Clone, Debug)]
pub struct VmMethodGroup {
    pub receiver: VmValue,
    pub start_meta_id: u32,
    pub slots: Vec<String>,
    pub is_static: bool,
}

#[derive(Clone, Debug)]
pub struct VmError {
    pub name: VmValue,
    pub message: VmValue,
    pub cause: VmValue,
    pub stack: VmValue,
    pub errors: VmValue,
}

#[derive(Clone, Debug)]
pub struct VmClass {
    pub meta_id: u32,
    pub fields: Vec<VmField>,
}

#[derive(Clone, Debug)]
pub struct VmBuiltin {
    pub fn_index: u32,
    pub c_call: Option<extern "C" fn(*const std::ffi::c_char, u32, *const VmValue) -> VmValue>,
    pub name: String,
    pub member: Option<String>,
}

#[derive(Clone, Debug)]
pub struct VmMapEntry {
    pub key: VmValue,
    pub value: VmValue,
    pub hash: u64,
    pub alive: bool,
}

#[derive(Clone, Debug)]
pub struct VmMap {
    pub entries: Vec<VmMapEntry>,
    pub size: usize,
}

#[derive(Clone, Debug)]
pub struct VmSetEntry {
    pub value: VmValue,
    pub hash: u64,
    pub alive: bool,
}

#[derive(Clone, Debug)]
pub struct VmSet {
    pub entries: Vec<VmSetEntry>,
    pub size: usize,
}

#[derive(Clone, Debug)]
pub struct VmIterator {
    pub source: VmValue,
    pub index: u32,
    pub mode: u8,
    pub aux: VmValue,
    pub done: bool,
    /// Rust-only iterator modes.  `0..3` are the collection modes used by
    /// the C-compatible surface (values/keys/entries); higher values are
    /// reserved for protocol iterators implemented by the safe VM.
    pub custom: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VmPromiseState {
    Pending,
    Fulfilled,
    Rejected,
}

#[derive(Clone, Debug)]
pub struct VmPromise {
    pub state: VmPromiseState,
    pub handled: bool,
    pub reported: bool,
    pub value: VmValue,
    pub reactions: Vec<ObjId>,
    pub aggregate_values: Vec<VmValue>,
    pub aggregate_remaining: usize,
    pub aggregate_kind: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VmGeneratorStatus {
    Suspended,
    Running,
    Completed,
    Disposed,
}

#[derive(Clone, Debug)]
pub struct VmGenerator {
    pub status: VmGeneratorStatus,
    pub state: i32,
    pub slots: Vec<VmValue>,
    pub self_val: VmValue,
    pub sub_iter: VmValue,
    pub return_value: VmValue,
    pub ctrl: i32,
    pub ctrl_loop: u32,
    pub dispose_requested: bool,
    /// Effect steppers use generator-shaped frames, but their suspensions are
    /// requests to an enclosing handler rather than user-visible yields.
    pub effectful: bool,
    pub effect_async: bool,
    /// A `function*` whose body performs algebraic effects. Unlike an effect
    /// stepper, its value is a user-visible iterator; some suspensions are
    /// pending operations rather than user yields.
    pub effect_generator: bool,
    pub step: Option<super::async_rt::GeneratorStep>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VmAsyncGeneratorStatus {
    SuspendedStart,
    SuspendedYield,
    Executing,
    Awaiting,
    Completed,
    Disposed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VmAsyncGenRequestKind {
    Next,
    Dispose,
}

#[derive(Clone, Debug)]
pub struct VmAsyncGenRequest {
    pub kind: VmAsyncGenRequestKind,
    pub promise: VmValue,
}

#[derive(Clone, Debug)]
pub struct VmAsyncGenerator {
    pub status: VmAsyncGeneratorStatus,
    pub state: i32,
    pub ctrl: i32,
    pub ctrl_loop: i32,
    pub slots: Vec<VmValue>,
    pub self_val: VmValue,
    pub awaited_value: VmValue,
    pub awaited_rejected: bool,
    pub dispose_requested: bool,
    pub pump_scheduled: bool,
    pub queue: VecDeque<VmAsyncGenRequest>,
    pub step: Option<super::async_rt::AsyncGenStep>,
}

/// Stackless coroutine frame for a compiled `async` function.
///
/// Every `VmValue` field is traced by the collector so a suspended task keeps
/// its captured locals, `this` binding, awaited value and result promise
/// alive while it waits for the next microtask.
#[derive(Clone, Debug)]
pub struct VmAsyncTask {
    pub state: i32,
    pub ctrl: i32,
    pub ctrl_loop: i32,
    pub slots: Vec<VmValue>,
    pub self_val: VmValue,
    pub result_promise: VmValue,
    pub awaited_value: VmValue,
    pub awaited_rejected: bool,
    pub completed: bool,
    pub step: Option<super::async_rt::AsyncStep>,
}

#[derive(Clone, Debug)]
pub struct VmDate {
    pub milliseconds: f64,
    pub utc: bool,
}

#[derive(Clone, Debug)]
pub struct VmRegExp {
    pub pattern: VmValue,
    pub source: VmValue,
    pub flags: VmValue,
    pub last_index: i64,
}

#[derive(Clone, Debug)]
pub struct VmAbortController {
    pub signal: ObjId,
}

#[derive(Clone, Debug)]
pub struct VmAbortSignal {
    pub reason: VmValue,
    pub listeners: Vec<ObjId>,
    pub aborted: bool,
}

#[derive(Clone, Debug)]
pub struct VmTimer {
    pub callback: VmValue,
    pub promise: VmValue,
    pub abort_reason: VmValue,
    pub signal: Option<ObjId>,
    pub listener: Option<ObjId>,
    pub deadline_ms: f64,
    pub delay_ms: f64,
    pub sequence: u64,
    pub kind: u8,
    pub active: bool,
    pub interval_ticks: u64,
    pub interval_pending: Vec<VmValue>,
    pub interval_disposed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VmReaction {
    pub kind: u8,
    pub index: usize,
    pub source_rejected: bool,
    pub original_rejected: bool,
    pub await_done: bool,
    pub child: Option<ObjId>,
    pub aggregate: Option<ObjId>,
    pub on_fulfilled: VmValue,
    pub on_rejected: VmValue,
    pub callback: VmValue,
    pub source_value: VmValue,
    pub original_value: VmValue,
    pub next: Option<ObjId>,
}

#[derive(Clone, Debug)]
pub struct VmAbortListener {
    pub callback: VmValue,
    pub promise: VmValue,
    pub timer: Option<ObjId>,
    pub signal: Option<ObjId>,
    pub target: Option<ObjId>,
    pub active: bool,
}

/// Every object in the handle heap owns only Rust data.  There are no raw
/// pointers or references to other objects.
#[derive(Clone, Debug)]
pub enum HeapObject {
    String(VmString),
    Array(VmArray),
    Tuple(VmTuple),
    EffectControl(VmEffectControl),
    Object(VmObject),
    Enum(VmEnum),
    Closure(VmClosure),
    Box(VmBox),
    BoundMethod(VmBoundMethod),
    MethodGroup(VmMethodGroup),
    Error(VmError),
    Class(VmClass),
    Builtin(VmBuiltin),
    Map(VmMap),
    Set(VmSet),
    Iterator(VmIterator),
    Promise(VmPromise),
    Generator(VmGenerator),
    AsyncTask(VmAsyncTask),
    AsyncGenerator(VmAsyncGenerator),
    Date(VmDate),
    RegExp(VmRegExp),
    AbortController(VmAbortController),
    AbortSignal(VmAbortSignal),
    Timer(VmTimer),
    Reaction(VmReaction),
    AbortListener(VmAbortListener),
}

impl HeapObject {
    pub fn kind(&self) -> VmObjKind {
        match self {
            Self::String(_) => VmObjKind::String,
            Self::Array(_) => VmObjKind::Array,
            Self::Tuple(_) => VmObjKind::Tuple,
            Self::EffectControl(_) => VmObjKind::EffectControl,
            Self::Object(_) => VmObjKind::Object,
            Self::Enum(_) => VmObjKind::Enum,
            Self::Closure(_) => VmObjKind::Closure,
            Self::Box(_) => VmObjKind::Box,
            Self::BoundMethod(_) => VmObjKind::BoundMethod,
            Self::MethodGroup(_) => VmObjKind::MethodGroup,
            Self::Error(_) => VmObjKind::Error,
            Self::Class(_) => VmObjKind::Class,
            Self::Builtin(_) => VmObjKind::Builtin,
            Self::Map(_) => VmObjKind::Map,
            Self::Set(_) => VmObjKind::Set,
            Self::Iterator(_) => VmObjKind::Iterator,
            Self::Promise(_) => VmObjKind::Promise,
            Self::Generator(_) => VmObjKind::Generator,
            Self::AsyncTask(_) => VmObjKind::AsyncTask,
            Self::AsyncGenerator(_) => VmObjKind::AsyncGenerator,
            Self::Date(_) => VmObjKind::Date,
            Self::RegExp(_) => VmObjKind::RegExp,
            Self::AbortController(_) => VmObjKind::AbortController,
            Self::AbortSignal(_) => VmObjKind::AbortSignal,
            Self::Timer(_) => VmObjKind::Timer,
            Self::Reaction(_) => VmObjKind::Reaction,
            Self::AbortListener(_) => VmObjKind::AbortListener,
        }
    }

    pub fn type_id(&self) -> u32 {
        match self {
            Self::Object(object) => object.meta_id,
            Self::Class(class_value) => class_value.meta_id,
            Self::Enum(enumeration) => enumeration.meta_id,
            _ => 0,
        }
    }

    /// Approximate the backing allocations accounted by the C collector.  The
    /// exact allocator layout is intentionally not exposed; capacities are
    /// tracked so large buffers still trigger collection.
    pub fn backing_bytes(&self) -> usize {
        let values = |count: usize| count.saturating_mul(size_of::<VmValue>());
        let fields = |entries: &Vec<VmField>| {
            entries
                .capacity()
                .saturating_mul(size_of::<VmField>())
                .saturating_add(entries.iter().map(|field| field.name.capacity()).sum())
        };
        match self {
            Self::String(string) => string.bytes.capacity(),
            Self::Array(array) => values(array.items.capacity()),
            Self::Tuple(tuple) => values(tuple.items.capacity()),
            Self::EffectControl(_) => 0,
            Self::Object(object) => fields(&object.fields).saturating_add(
                object
                    .bound_cache
                    .capacity()
                    .saturating_mul(size_of::<ObjId>()),
            ),
            Self::Enum(enumeration) => values(enumeration.payload.capacity()),
            Self::Closure(closure) => values(closure.captures.capacity()),
            Self::Box(_) => 0,
            Self::BoundMethod(method) => method.name.capacity(),
            Self::MethodGroup(group) => group
                .slots
                .capacity()
                .saturating_mul(size_of::<String>())
                .saturating_add(group.slots.iter().map(String::capacity).sum()),
            Self::Error(_) => 0,
            Self::Class(class_value) => fields(&class_value.fields),
            Self::Builtin(builtin) => {
                builtin.name.capacity() + builtin.member.as_ref().map_or(0, String::capacity)
            }
            Self::Map(map) => map
                .entries
                .capacity()
                .saturating_mul(size_of::<VmMapEntry>()),
            Self::Set(set) => map_set_bytes(set.entries.capacity()),
            Self::Iterator(_) => 0,
            Self::Promise(promise) => promise
                .reactions
                .capacity()
                .saturating_mul(size_of::<ObjId>()),
            Self::Generator(generator) => values(generator.slots.capacity()),
            Self::AsyncTask(task) => values(task.slots.capacity()),
            Self::AsyncGenerator(generator) => values(generator.slots.capacity()).saturating_add(
                generator
                    .queue
                    .capacity()
                    .saturating_mul(size_of::<VmAsyncGenRequest>()),
            ),
            Self::Date(_) => 0,
            Self::RegExp(_) => 0,
            Self::AbortController(_) => 0,
            Self::AbortSignal(signal) => signal
                .listeners
                .capacity()
                .saturating_mul(size_of::<ObjId>()),
            Self::Timer(_) => 0,
            Self::Reaction(_) => 0,
            Self::AbortListener(_) => 0,
        }
    }

    pub fn collect_child_ids(&self, output: &mut Vec<ObjId>) {
        match self {
            Self::String(_) | Self::Date(_) | Self::Builtin(_) => {}
            Self::Array(array) => {
                array
                    .items
                    .iter()
                    .copied()
                    .for_each(|value| push_value_child(output, value));
                if array.regexp_match {
                    push_value_child(output, array.regexp_input);
                    push_value_child(output, array.regexp_groups);
                    push_value_child(output, array.regexp_indices);
                }
            }
            Self::Tuple(tuple) => tuple
                .items
                .iter()
                .copied()
                .for_each(|value| push_value_child(output, value)),
            Self::EffectControl(control) => push_value_child(output, control.value),
            Self::Object(object) => {
                object
                    .fields
                    .iter()
                    .for_each(|field| push_value_child(output, field.value));
                object
                    .bound_cache
                    .iter()
                    .copied()
                    .for_each(|id| output.push(id));
            }
            Self::Enum(enumeration) => {
                enumeration
                    .payload
                    .iter()
                    .copied()
                    .for_each(|value| push_value_child(output, value));
            }
            Self::Closure(closure) => closure
                .captures
                .iter()
                .copied()
                .for_each(|value| push_value_child(output, value)),
            Self::Box(box_value) => push_value_child(output, box_value.value),
            Self::BoundMethod(method) => push_value_child(output, method.receiver),
            Self::MethodGroup(group) => push_value_child(output, group.receiver),
            Self::Error(error) => {
                push_value_child(output, error.name);
                push_value_child(output, error.message);
                push_value_child(output, error.cause);
                push_value_child(output, error.stack);
                push_value_child(output, error.errors);
            }
            Self::Class(class_value) => {
                class_value
                    .fields
                    .iter()
                    .for_each(|field| push_value_child(output, field.value));
            }
            Self::Map(map) => {
                for entry in &map.entries {
                    if entry.alive {
                        push_value_child(output, entry.key);
                        push_value_child(output, entry.value);
                    }
                }
            }
            Self::Set(set) => {
                for entry in &set.entries {
                    if entry.alive {
                        push_value_child(output, entry.value);
                    }
                }
            }
            Self::Iterator(iterator) => {
                push_value_child(output, iterator.source);
                push_value_child(output, iterator.aux);
            }
            Self::Promise(promise) => {
                push_value_child(output, promise.value);
                promise
                    .aggregate_values
                    .iter()
                    .copied()
                    .for_each(|value| push_value_child(output, value));
                promise
                    .reactions
                    .iter()
                    .copied()
                    .for_each(|id| output.push(id));
            }
            Self::Generator(generator) => {
                push_value_child(output, generator.self_val);
                push_value_child(output, generator.sub_iter);
                push_value_child(output, generator.return_value);
                generator
                    .slots
                    .iter()
                    .copied()
                    .for_each(|value| push_value_child(output, value));
            }
            Self::AsyncTask(task) => {
                push_value_child(output, task.self_val);
                push_value_child(output, task.result_promise);
                push_value_child(output, task.awaited_value);
                task.slots
                    .iter()
                    .copied()
                    .for_each(|value| push_value_child(output, value));
            }
            Self::AsyncGenerator(generator) => {
                push_value_child(output, generator.self_val);
                push_value_child(output, generator.awaited_value);
                generator
                    .slots
                    .iter()
                    .copied()
                    .for_each(|value| push_value_child(output, value));
                generator
                    .queue
                    .iter()
                    .map(|request| request.promise)
                    .for_each(|value| push_value_child(output, value));
            }
            Self::RegExp(regexp) => {
                push_value_child(output, regexp.pattern);
                push_value_child(output, regexp.source);
                push_value_child(output, regexp.flags);
            }
            Self::AbortController(controller) => output.push(controller.signal),
            Self::AbortSignal(signal) => {
                push_value_child(output, signal.reason);
                signal
                    .listeners
                    .iter()
                    .copied()
                    .for_each(|id| output.push(id));
            }
            Self::Timer(timer) => {
                push_value_child(output, timer.callback);
                push_value_child(output, timer.promise);
                push_value_child(output, timer.abort_reason);
                if let Some(id) = timer.signal {
                    output.push(id);
                }
                if let Some(id) = timer.listener {
                    output.push(id);
                }
                timer
                    .interval_pending
                    .iter()
                    .copied()
                    .for_each(|value| push_value_child(output, value));
            }
            Self::Reaction(reaction) => {
                if let Some(id) = reaction.child {
                    output.push(id);
                }
                if let Some(id) = reaction.aggregate {
                    output.push(id);
                }
                push_value_child(output, reaction.on_fulfilled);
                push_value_child(output, reaction.on_rejected);
                push_value_child(output, reaction.callback);
                push_value_child(output, reaction.source_value);
                push_value_child(output, reaction.original_value);
                if let Some(id) = reaction.next {
                    output.push(id);
                }
            }
            Self::AbortListener(listener) => {
                push_value_child(output, listener.callback);
                push_value_child(output, listener.promise);
                if let Some(id) = listener.timer {
                    output.push(id);
                }
                if let Some(id) = listener.signal {
                    output.push(id);
                }
                if let Some(id) = listener.target {
                    output.push(id);
                }
            }
        }
    }
}

pub(crate) fn object_roots(object: &HeapObject) -> Vec<VmValue> {
    let mut ids = Vec::new();
    object.collect_child_ids(&mut ids);
    ids.into_iter().map(VmValue::obj).collect()
}

fn push_value_child(output: &mut Vec<ObjId>, value: VmValue) {
    if let Some(id) = value.as_obj() {
        output.push(id);
    }
}

fn map_set_bytes(capacity: usize) -> usize {
    capacity.saturating_mul(size_of::<VmSetEntry>())
}

#[derive(Clone, Debug)]
pub struct HeapSlot {
    pub marked: bool,
    pub object: HeapObject,
}

thread_local! {
    static RUST_ROOTS: RefCell<Vec<VmValue>> = const { RefCell::new(Vec::new()) };
}

/// A temporary Rust root.  It is independent of the runtime `RefCell`, so it
/// remains usable while a nested C callback re-enters the VM.
pub struct RootGuard {
    start: usize,
    len: usize,
}

impl RootGuard {
    pub fn new(value: VmValue) -> Self {
        let start = RUST_ROOTS.with(|roots| {
            let mut roots = roots.borrow_mut();
            let start = roots.len();
            roots.push(value);
            start
        });
        Self { start, len: 1 }
    }

    pub fn new_many(values: &[VmValue]) -> Self {
        let start = RUST_ROOTS.with(|roots| {
            let mut roots = roots.borrow_mut();
            let start = roots.len();
            roots.extend_from_slice(values);
            start
        });
        Self {
            start,
            len: values.len(),
        }
    }

    pub fn push(&mut self, value: VmValue) -> usize {
        RUST_ROOTS.with(|roots| {
            let mut roots = roots.borrow_mut();
            debug_assert_eq!(
                roots.len(),
                self.start + self.len,
                "RootGuard roots were mutated out of LIFO order"
            );
            roots.push(value);
            self.len += 1;
            roots.len() - self.start - 1
        })
    }

    pub fn set(&mut self, index: usize, value: VmValue) {
        RUST_ROOTS.with(|roots| {
            let mut roots = roots.borrow_mut();
            if let Some(slot) = roots.get_mut(self.start + index) {
                *slot = value;
            }
        });
    }

    pub fn get(&self, index: usize) -> Option<VmValue> {
        RUST_ROOTS.with(|roots| roots.borrow().get(self.start + index).copied())
    }
}

impl Drop for RootGuard {
    fn drop(&mut self) {
        RUST_ROOTS.with(|roots| {
            let mut roots = roots.borrow_mut();
            debug_assert_eq!(
                roots.len(),
                self.start + self.len,
                "RootGuard roots were mutated out of LIFO order"
            );
            roots.truncate(self.start);
        });
    }
}

pub(crate) fn clear_rust_roots() {
    RUST_ROOTS.with(|roots| roots.borrow_mut().clear());
}

pub use super::reset_runtime_for_tests;

/// The handle heap.  The root-frame pointer is an FFI shadow-stack link, not a
/// pointer stored in a heap object.
pub struct Heap {
    pub(crate) slots: Vec<Option<HeapSlot>>,
    pub(crate) free_list: Vec<u32>,
    pub(crate) global_roots: Vec<VmValue>,
    pub(crate) external_roots: Vec<(*mut VmValue, usize)>,
    pub(crate) root_frame_head: *mut VmRootFrame,
    pub(crate) pending_error: Option<VmValue>,
    pub(crate) live_count: usize,
    pub(crate) allocations_since_gc: usize,
    pub(crate) object_threshold: usize,
    pub(crate) bytes_allocated: usize,
    pub(crate) byte_threshold: usize,
    pub(crate) stress_gc: bool,
    pub(crate) gc_in_progress: bool,
}

impl Default for Heap {
    fn default() -> Self {
        Self::new()
    }
}

impl Heap {
    pub fn new() -> Self {
        Self {
            slots: Vec::new(),
            free_list: Vec::new(),
            global_roots: Vec::new(),
            external_roots: Vec::new(),
            root_frame_head: std::ptr::null_mut(),
            pending_error: None,
            live_count: 0,
            allocations_since_gc: 0,
            object_threshold: 1024,
            bytes_allocated: 0,
            byte_threshold: 256 * 1024,
            stress_gc: false,
            gc_in_progress: false,
        }
    }

    pub fn needs_collect(&self) -> bool {
        self.allocations_since_gc >= self.object_threshold
            || self.bytes_allocated >= self.byte_threshold
    }

    pub fn alloc(&mut self, object: HeapObject) -> ObjId {
        if self.needs_collect() {
            let roots = object_roots(&object);
            self.collect_with_roots(&roots);
        }
        self.alloc_unchecked(object)
    }

    pub fn alloc_unchecked(&mut self, object: HeapObject) -> ObjId {
        let bytes = object.backing_bytes();
        self.bytes_allocated = self
            .bytes_allocated
            .checked_add(bytes)
            .unwrap_or_else(|| super::error::trap("garbage collector byte accounting overflow"));
        let id = if let Some(index) = self.free_list.pop() {
            self.slots[index as usize] = Some(HeapSlot {
                marked: false,
                object,
            });
            ObjId(index)
        } else {
            let index = self.slots.len();
            let index = u32::try_from(index)
                .unwrap_or_else(|_| super::error::trap("too many objects in heap"));
            self.slots.push(Some(HeapSlot {
                marked: false,
                object,
            }));
            ObjId(index)
        };
        self.live_count += 1;
        self.allocations_since_gc += 1;
        id
    }

    pub fn object(&self, id: ObjId) -> Option<&HeapObject> {
        self.slots
            .get(id.index())?
            .as_ref()
            .map(|slot| &slot.object)
    }

    pub fn is_alive(&self, id: ObjId) -> bool {
        self.object(id).is_some()
    }

    pub fn with_object_mut<R>(
        &mut self,
        id: ObjId,
        function: impl FnOnce(&mut HeapObject) -> R,
    ) -> Option<R> {
        let slot = self.slots.get_mut(id.index())?.as_mut()?;
        let before = slot.object.backing_bytes();
        let result = function(&mut slot.object);
        let after = slot.object.backing_bytes();
        if after >= before {
            self.bytes_allocated = self.bytes_allocated.saturating_add(after - before);
        } else {
            self.bytes_allocated = self.bytes_allocated.saturating_sub(before - after);
        }
        Some(result)
    }

    pub fn collect(&mut self) {
        self.collect_with_roots(&[]);
    }

    pub fn collect_with_roots(&mut self, extra_roots: &[VmValue]) {
        if self.gc_in_progress {
            return;
        }
        self.gc_in_progress = true;
        let mut work = Vec::new();
        for value in self.global_roots.iter().copied() {
            mark_value(&mut self.slots, &mut work, value);
        }
        abi::boundary::visit_external_roots(&self.external_roots, |value| {
            mark_value(&mut self.slots, &mut work, value);
        });
        if let Some(value) = self.pending_error {
            mark_value(&mut self.slots, &mut work, value);
        }
        for value in extra_roots.iter().copied() {
            mark_value(&mut self.slots, &mut work, value);
        }
        abi::boundary::visit_root_frames(self.root_frame_head, |value| {
            mark_value(&mut self.slots, &mut work, value);
        });
        RUST_ROOTS.with(|roots| {
            for value in roots.borrow().iter().copied() {
                mark_value(&mut self.slots, &mut work, value);
            }
        });

        let mut children = Vec::new();
        while let Some(id) = work.pop() {
            children.clear();
            if let Some(slot) = self.slots.get(id.index()).and_then(Option::as_ref) {
                slot.object.collect_child_ids(&mut children);
            }
            for child in children.iter().copied() {
                mark_id(&mut self.slots, &mut work, child);
            }
        }

        let mut live_count = 0;
        let mut bytes_allocated: usize = 0;
        for (index, slot) in self.slots.iter_mut().enumerate() {
            let Some(slot_ref) = slot.as_ref() else {
                continue;
            };
            if slot_ref.marked {
                let bytes = slot_ref.object.backing_bytes();
                if let Some(slot_ref) = slot.as_mut() {
                    slot_ref.marked = false;
                }
                live_count += 1;
                bytes_allocated = bytes_allocated.saturating_add(bytes);
            } else {
                *slot = None;
                self.free_list.push(index as u32);
            }
        }
        self.live_count = live_count;
        self.bytes_allocated = bytes_allocated;
        self.allocations_since_gc = 0;
        self.object_threshold = live_count.saturating_mul(2).max(1024);
        self.byte_threshold = bytes_allocated.saturating_mul(2).saturating_add(256 * 1024);
        self.gc_in_progress = false;
    }

    pub fn add_root(&mut self, value: VmValue) -> usize {
        self.global_roots.push(value);
        self.global_roots.len() - 1
    }

    pub fn live_count(&self) -> usize {
        self.live_count
    }

    pub fn bytes_allocated(&self) -> usize {
        self.bytes_allocated
    }

    pub fn free_list_len(&self) -> usize {
        self.free_list.len()
    }

    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }
}

fn mark_value(slots: &mut [Option<HeapSlot>], work: &mut Vec<ObjId>, value: VmValue) {
    if let Some(id) = value.as_obj() {
        mark_id(slots, work, id);
    }
}

fn mark_id(slots: &mut [Option<HeapSlot>], work: &mut Vec<ObjId>, id: ObjId) {
    if let Some(Some(slot)) = slots.get_mut(id.index()) {
        if !slot.marked {
            slot.marked = true;
            work.push(id);
        }
    }
}

/// Link a C-compatible root frame into the current runtime's shadow stack.
pub fn push_roots(frame: &mut VmRootFrame, slots: &mut [VmValue]) {
    super::with_heap(|heap| {
        abi::boundary::link_root_frame(&mut heap.root_frame_head, frame, slots);
    });
}

/// Unlink a root frame.  Out-of-order removal is supported for defensive
/// compatibility with generated/native callers.
pub fn pop_roots(frame: &mut VmRootFrame) {
    super::with_heap(|heap| {
        abi::boundary::unlink_root_frame(&mut heap.root_frame_head, frame);
    });
}
