//! Safe Rust handle-GC VM core.
//!
//! The VM is intentionally independent from the existing C ABI runtime.  It
//! uses stable `ObjId` handles, an explicit shadow root stack, and short
//! `RefCell` borrows so user callbacks may safely re-enter the runtime.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

pub mod abi;
#[forbid(unsafe_code)]
pub mod array;
#[forbid(unsafe_code)]
pub mod async_rt;
pub mod c_abi;
#[forbid(unsafe_code)]
pub mod collections;
#[forbid(unsafe_code)]
pub mod error;
#[forbid(unsafe_code)]
pub mod heap;
#[forbid(unsafe_code)]
pub mod json;
#[forbid(unsafe_code)]
pub mod object;
#[forbid(unsafe_code)]
pub mod primitive;
#[forbid(unsafe_code)]
pub mod regexp;
#[forbid(unsafe_code)]
pub mod stdlib;

#[cfg(test)]
#[forbid(unsafe_code)]
mod tests;
#[cfg(test)]
#[forbid(unsafe_code)]
mod tests_async;
#[cfg(test)]
#[forbid(unsafe_code)]
mod tests_collections;
#[cfg(test)]
#[forbid(unsafe_code)]
mod tests_stdlib;

pub use abi::{
    VmClassMeta, VmEnumMeta, VmFieldEntry, VmFn, VmMethodEntry, VmObjKind, VmResult, VmRootFrame,
    VmTypeDesc, VmTypeKind, VmValTag, VmValue,
};
pub use heap::{
    pop_roots, push_roots, Heap, HeapObject, HeapSlot, ObjId, RootGuard, VmAbortController,
    VmAbortListener, VmAbortSignal, VmArray, VmAsyncGenRequest, VmAsyncGenRequestKind,
    VmAsyncGenerator, VmAsyncGeneratorStatus, VmAsyncTask, VmBoundMethod, VmBox, VmBuiltin,
    VmClass, VmClosure, VmDate, VmEffectControl, VmEnum, VmError, VmField, VmGenerator,
    VmGeneratorStatus, VmIterator, VmMap, VmMapEntry, VmMethodGroup, VmObject, VmPromise,
    VmPromiseState, VmReaction, VmRegExp, VmSet, VmSetEntry, VmString, VmTimer, VmTuple,
};

/// Safe Rust callback used for builtins registered by VM clients.
pub type VmBuiltinFn = fn(&str, &[VmValue]) -> VmValue;

/// Owned copy of C class method metadata.
#[derive(Clone, Debug)]
pub struct MethodMeta {
    pub name: String,
    pub fn_index: u32,
    pub min_args: u32,
    pub max_args: u32,
}

/// Owned copy of C class field metadata.
#[derive(Clone, Debug)]
pub struct FieldMeta {
    pub name: String,
    pub index: u32,
}

/// Owned class metadata retained by the handle runtime.
#[derive(Clone, Debug)]
pub struct ClassMeta {
    pub name: String,
    pub type_id: u32,
    pub parent_type_id: u32,
    pub interfaces: Vec<u32>,
    pub methods: Vec<MethodMeta>,
    pub static_methods: Vec<MethodMeta>,
    pub static_fields: Vec<FieldMeta>,
    pub static_values: Vec<VmValue>,
    pub fields: Vec<FieldMeta>,
}

/// Owned enum metadata retained by the handle runtime.
#[derive(Clone, Debug)]
pub struct EnumMetaInfo {
    pub name: String,
    pub type_id: u32,
    pub variants: Vec<String>,
}

pub struct RuntimeState {
    pub(crate) heap: Heap,
    pub(crate) classes: BTreeMap<u32, ClassMeta>,
    pub(crate) enums: BTreeMap<u32, EnumMetaInfo>,
    pub(crate) functions: Vec<VmFn>,
    pub(crate) builtins: Vec<VmBuiltinFn>,
    pub(crate) microtasks: Vec<ObjId>,
    pub(crate) active_timers: Vec<ObjId>,
    pub(crate) unhandled_rejections: Vec<ObjId>,
    pub(crate) program_args: Vec<String>,
    /// Keyed capability bags pushed by capability-aware call sites. Values are
    /// rooted while a call is in flight.
    pub(crate) capability_scopes: Vec<HashMap<String, VmValue>>,
}

impl RuntimeState {
    fn new() -> Self {
        let mut classes = BTreeMap::new();
        classes.insert(
            stdlib::ERROR_TYPE_ID,
            ClassMeta {
                name: "Error".to_owned(),
                type_id: stdlib::ERROR_TYPE_ID,
                parent_type_id: 0,
                interfaces: Vec::new(),
                methods: Vec::new(),
                static_methods: Vec::new(),
                static_fields: Vec::new(),
                static_values: Vec::new(),
                fields: Vec::new(),
            },
        );
        Self {
            heap: Heap::new(),
            classes,
            enums: BTreeMap::new(),
            functions: Vec::new(),
            builtins: Vec::new(),
            microtasks: Vec::new(),
            active_timers: Vec::new(),
            unhandled_rejections: Vec::new(),
            program_args: Vec::new(),
            capability_scopes: Vec::new(),
        }
    }

    pub(crate) fn register_function(&mut self, function: VmFn) -> u32 {
        if let Some((index, _)) = self
            .functions
            .iter()
            .enumerate()
            .find(|(_, existing)| **existing as usize == function as usize)
        {
            return index as u32;
        }
        let index = u32::try_from(self.functions.len())
            .unwrap_or_else(|_| error::trap("too many VM functions registered"));
        self.functions.push(function);
        index
    }

    pub(crate) fn function(&self, index: u32) -> Option<VmFn> {
        self.functions.get(index as usize).copied()
    }

    pub(crate) fn register_builtin(&mut self, builtin: VmBuiltinFn) -> u32 {
        if let Some((index, _)) = self.builtins.iter().enumerate().find(|(_, existing)| {
            let left = (**existing) as usize;
            let right = builtin as usize;
            left == right
        }) {
            return index as u32;
        }
        let index = u32::try_from(self.builtins.len())
            .unwrap_or_else(|_| error::trap("too many VM builtins registered"));
        self.builtins.push(builtin);
        index
    }

    pub(crate) fn builtin(&self, index: u32) -> Option<VmBuiltinFn> {
        self.builtins.get(index as usize).copied()
    }

    pub(crate) fn static_roots(&self) -> Vec<VmValue> {
        let mut roots = self
            .classes
            .values()
            .flat_map(|class| class.static_values.iter().copied())
            .collect::<Vec<_>>();
        roots.extend(self.microtasks.iter().copied().map(VmValue::obj));
        roots.extend(self.active_timers.iter().copied().map(VmValue::obj));
        roots.extend(self.unhandled_rejections.iter().copied().map(VmValue::obj));
        for scope in &self.capability_scopes {
            roots.extend(scope.values().copied());
        }
        roots
    }

    pub(crate) fn alloc_object(&mut self, object: HeapObject) -> VmValue {
        if (self.heap.stress_gc || self.heap.needs_collect()) && !self.heap.gc_in_progress {
            let object_roots = heap::object_roots(&object);
            let roots = self.static_roots();
            self.heap
                .collect_with_roots(&roots.into_iter().chain(object_roots).collect::<Vec<_>>());
        }
        VmValue::obj(self.heap.alloc_unchecked(object))
    }
}

thread_local! {
    static RUNTIME: RefCell<RuntimeState> = RefCell::new(RuntimeState::new());
}

/// Run a short-lived mutable borrow of the current thread's VM state.
///
/// Callers must not invoke a [`VmFn`] while the closure is executing.  VM
/// dispatch helpers copy the needed function pointer and metadata first, then
/// release this borrow before entering user code.
pub fn with_runtime<R>(function: impl FnOnce(&mut RuntimeState) -> R) -> R {
    RUNTIME.with(|runtime| function(&mut runtime.borrow_mut()))
}

/// Run a short-lived mutable borrow of the current thread's heap.
pub fn with_heap<R>(function: impl FnOnce(&mut Heap) -> R) -> R {
    RUNTIME.with(|runtime| function(&mut runtime.borrow_mut().heap))
}

/// Allocate a safe heap object in the current runtime.
pub fn alloc_object(object: HeapObject) -> VmValue {
    with_runtime(|runtime| runtime.alloc_object(object))
}

pub fn set_stress_gc(enabled: bool) {
    with_runtime(|runtime| runtime.heap.stress_gc = enabled);
}

pub fn stress_gc_enabled() -> bool {
    with_heap(|heap| heap.stress_gc)
}

pub fn with_stress_gc<R>(function: impl FnOnce() -> R) -> R {
    set_stress_gc(true);
    let result = function();
    set_stress_gc(false);
    result
}

/// Collect the current runtime, including class static values as roots.
pub fn gc_collect() {
    with_runtime(|runtime| {
        let roots = runtime.static_roots();
        runtime.heap.collect_with_roots(&roots);
    });
}

/// Replace all thread-local VM state.  This is primarily useful for isolated
/// unit tests and embedders that create independent VM sessions.
pub fn reset_runtime_for_tests() {
    RUNTIME.with(|runtime| {
        *runtime.borrow_mut() = RuntimeState::new();
    });
    heap::clear_rust_roots();
    error::reset_trap_hook();
    primitive::reset_format_state();
}
