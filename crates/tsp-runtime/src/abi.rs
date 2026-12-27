//! C ABI mirror of `crates/tsp-backend-c/runtime/tsp_runtime.h`.
//!
//! Every representation type is `#[repr(C)]`; the companion C header carries
//! the same layout assertions so native code and Rust cannot drift silently.

/// Tagged value discriminants, matching `TspTag` / `TspValTag` in C.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(non_camel_case_types)]
pub enum TspTag {
    TSP_VAL_UNDEFINED = 0,
    TSP_VAL_NULL = 1,
    TSP_VAL_BOOL = 2,
    TSP_VAL_INT = 3,
    TSP_VAL_FLOAT = 4,
    TSP_VAL_OBJ = 5,
}

/// Backwards-compatible spelling used by the C runtime.
pub type TspValTag = TspTag;

/// Heap object discriminants, matching `TspObjKind` in C.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(non_camel_case_types)]
pub enum TspObjKind {
    TSP_OBJ_STRING = 0,
    TSP_OBJ_ARRAY = 1,
    TSP_OBJ_TUPLE = 2,
    TSP_OBJ_OBJECT = 3,
    TSP_OBJ_ENUM = 4,
    TSP_OBJ_CLOSURE = 5,
    TSP_OBJ_BOX = 6,
    TSP_OBJ_BOUND_METHOD = 7,
    TSP_OBJ_PROMISE = 8,
    TSP_OBJ_MAP = 9,
    TSP_OBJ_SET = 10,
    TSP_OBJ_ERROR = 11,
    TSP_OBJ_CLASS = 12,
    TSP_OBJ_BUILTIN = 13,
    TSP_OBJ_ITERATOR = 14,
    TSP_OBJ_REACTION = 15,
    TSP_OBJ_GENERATOR = 16,
    TSP_OBJ_DATE = 17,
    TSP_OBJ_REGEXP = 18,
    TSP_OBJ_ABORT_CONTROLLER = 19,
    TSP_OBJ_ABORT_SIGNAL = 20,
    TSP_OBJ_TIMER = 21,
    TSP_OBJ_ABORT_LISTENER = 22,
}

/// Status returned by the Rust-backed `tsp_rt_*` C entry points.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TspRtStatus {
    Ok = 0,
    InvalidArgument = 1,
    AllocationFailed = 2,
    InvalidUtf8 = 3,
    InvalidBase64 = 4,
    OutOfRange = 5,
    IoError = 6,
}

/// Ownership-transferring byte buffer returned by Rust.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TspRtBytes {
    pub data: *mut u8,
    pub len: usize,
}

/// Common garbage-collected object header.
#[repr(C)]
pub struct TspHeader {
    pub kind: TspObjKind,
    pub type_id: u32,
    pub gc_mark: u8,
    pub gc_next: *mut TspHeader,
}

/// Tagged dynamic value.
#[repr(C)]
#[derive(Clone, Copy)]
pub union TspValuePayload {
    pub b: bool,
    pub i: i64,
    pub f: f64,
    pub obj: *mut TspHeader,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TspValue {
    pub tag: TspTag,
    pub r#as: TspValuePayload,
}

#[repr(C)]
pub struct TspResult {
    pub rejected: bool,
    pub value: TspValue,
}

#[repr(C)]
pub struct TspClosure {
    pub header: TspHeader,
    pub fn_: TspFn,
    pub capture_count: u32,
    pub captures: *mut TspValue,
}

/// Generated TSP function entry point.
pub type TspFn =
    Option<unsafe extern "C" fn(TspValue, *mut TspClosure, u32, *mut TspValue) -> TspValue>;

#[repr(C)]
pub struct TspMethodEntry {
    pub name: *const std::ffi::c_char,
    pub fn_: TspFn,
    pub min_args: u32,
    pub max_args: u32,
}

#[repr(C)]
pub struct TspFieldEntry {
    pub name: *const std::ffi::c_char,
    pub index: u32,
}

#[repr(C)]
pub struct TspClassMeta {
    pub name: *const std::ffi::c_char,
    pub type_id: u32,
    pub parent_type_id: u32,
    pub interfaces: *const u32,
    pub interface_count: u32,
    pub methods: *const TspMethodEntry,
    pub method_count: u32,
    pub static_methods: *const TspMethodEntry,
    pub static_method_count: u32,
    pub static_fields: *const TspFieldEntry,
    pub static_field_count: u32,
    pub static_values: *mut TspValue,
    pub fields: *const TspFieldEntry,
    pub field_count: u32,
}

#[repr(C)]
pub struct TspEnumMeta {
    pub name: *const std::ffi::c_char,
    pub type_id: u32,
    pub variant_names: *const *const std::ffi::c_char,
    pub variant_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(non_camel_case_types)]
pub enum TspTypeKind {
    TSP_TYPE_UNKNOWN = 0,
    TSP_TYPE_INT = 1,
    TSP_TYPE_FLOAT = 2,
    TSP_TYPE_STRING = 3,
    TSP_TYPE_BOOL = 4,
    TSP_TYPE_NULL = 5,
    TSP_TYPE_UNDEFINED = 6,
    TSP_TYPE_CLASS = 7,
    TSP_TYPE_INTERFACE = 8,
    TSP_TYPE_ENUM = 9,
    TSP_TYPE_UNION = 10,
    TSP_TYPE_INTERSECTION = 11,
}

#[repr(C)]
pub struct TspTypeDesc {
    pub kind: TspTypeKind,
    pub type_id: u32,
    pub name: *const std::ffi::c_char,
    pub members: *const *const TspTypeDesc,
    pub member_count: u32,
}

/// Canonical WTF-8 string with an inline byte tail.
#[repr(C)]
pub struct TspString {
    pub header: TspHeader,
    pub byte_len: usize,
    pub length: usize,
    pub bytes: [u8; 0],
}

#[repr(C)]
pub struct TspArray {
    pub header: TspHeader,
    pub items: *mut TspValue,
    pub length: u32,
    pub capacity: u32,
    pub regexp_match: bool,
    pub regexp_index: i64,
    pub regexp_input: TspValue,
    pub regexp_groups: TspValue,
    pub regexp_indices: TspValue,
}

// Keep this guard in sync with the C11 asserts for TspArray in tsp_runtime_ffi.h.
#[cfg(target_pointer_width = "64")]
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<TspArray>() == 104);
    assert!(align_of::<TspArray>() == 8);
    assert!(offset_of!(TspArray, regexp_input) == 56);
    assert!(offset_of!(TspArray, regexp_groups) == 72);
    assert!(offset_of!(TspArray, regexp_indices) == 88);
};

#[repr(C)]
pub struct TspTuple {
    pub header: TspHeader,
    pub items: *mut TspValue,
    pub length: u32,
    pub is_readonly: bool,
}

#[repr(C)]
pub struct TspField {
    pub name: *const std::ffi::c_char,
    pub value: TspValue,
}

#[repr(C)]
pub struct TspBoundMethod {
    pub header: TspHeader,
    pub receiver: TspValue,
    pub name: *const std::ffi::c_char,
    pub start_meta: *const TspClassMeta,
    pub overloads: *const *const std::ffi::c_char,
    pub is_static: bool,
}

#[repr(C)]
pub struct TspObject {
    pub header: TspHeader,
    pub meta: *const TspClassMeta,
    pub fields: *mut TspField,
    pub field_count: u32,
    pub field_capacity: u32,
    pub bound_cache: *mut *mut TspBoundMethod,
    pub bound_count: u32,
    pub bound_capacity: u32,
}

#[repr(C)]
pub struct TspEnum {
    pub header: TspHeader,
    pub meta: *const TspEnumMeta,
    pub variant: u32,
    pub payload_count: u32,
    pub payload: *mut TspValue,
}

#[repr(C)]
pub struct TspBox {
    pub header: TspHeader,
    pub value: TspValue,
}

#[repr(C)]
pub struct TspError {
    pub header: TspHeader,
    pub name: TspValue,
    pub message: TspValue,
    pub cause: TspValue,
    pub stack: TspValue,
    pub errors: TspValue,
}

#[repr(C)]
pub struct TspClass {
    pub header: TspHeader,
    pub meta: *const TspClassMeta,
    pub fields: *mut TspField,
    pub field_count: u32,
    pub field_capacity: u32,
}

#[repr(C)]
pub struct TspBuiltin {
    pub header: TspHeader,
    pub call: TspBuiltinCall,
    pub name: *const std::ffi::c_char,
    pub member: *const std::ffi::c_char,
}

/// Callback stored in [`TspBuiltin::call`], matching `TspBuiltinCall` in the
/// public C runtime header. `Option` preserves the C function-pointer
/// representation while making the nullable slot explicit to Rust consumers.
pub type TspBuiltinCall =
    Option<unsafe extern "C" fn(*const std::ffi::c_char, u32, *mut TspValue) -> TspValue>;

#[repr(C)]
pub struct TspDate {
    pub header: TspHeader,
    pub milliseconds: f64,
    pub utc: bool,
}

/// Borrowed mutable root span tracked by the native collector.
#[repr(C)]
pub struct TspRootFrame {
    pub slots: *mut TspValue,
    pub count: usize,
    pub prev: *mut TspRootFrame,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(non_camel_case_types)]
pub enum TspIteratorMode {
    TSP_ITERATOR_MODE_DEFAULT = 0,
    TSP_ITERATOR_MODE_KEYS = 1,
    TSP_ITERATOR_MODE_VALUES = 2,
    TSP_ITERATOR_MODE_ENTRIES = 3,
}

#[repr(C)]
pub struct TspIterator {
    pub header: TspHeader,
    pub source: TspValue,
    pub index: u32,
    pub mode: u8,
    pub aux: TspValue,
    pub done: bool,
    pub custom_next: Option<unsafe extern "C" fn(*mut TspIterator) -> TspValue>,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(non_camel_case_types)]
pub enum TspGeneratorStatus {
    TSP_GENERATOR_CREATED = 0,
    TSP_GENERATOR_RUNNING = 1,
    TSP_GENERATOR_SUSPENDED = 2,
    TSP_GENERATOR_COMPLETED = 3,
    TSP_GENERATOR_DISPOSED = 4,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(non_camel_case_types)]
pub enum TspPromiseState {
    TSP_PROMISE_PENDING = 0,
    TSP_PROMISE_FULFILLED = 1,
    TSP_PROMISE_REJECTED = 2,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(non_camel_case_types)]
pub enum TspReactionKind {
    TSP_REACTION_THEN = 0,
    TSP_REACTION_ADOPT = 1,
    TSP_REACTION_FINALLY = 2,
    TSP_REACTION_FINALLY_FORWARD = 3,
    TSP_REACTION_ALL = 4,
    TSP_REACTION_AWAIT = 5,
    TSP_REACTION_ANY = 6,
    TSP_REACTION_RACE = 7,
    TSP_REACTION_ALL_SETTLED = 8,
}

pub type TspGeneratorStep = Option<unsafe extern "C" fn(*mut TspGenerator, *mut bool) -> TspValue>;

#[repr(C)]
pub struct TspGenerator {
    pub header: TspHeader,
    pub step_fn: TspGeneratorStep,
    pub state: i32,
    pub status: TspGeneratorStatus,
    pub slots: *mut TspValue,
    pub slot_count: u32,
    pub self_: TspValue,
    pub sub_iter: TspValue,
    pub return_value: TspValue,
    pub ctrl: i32,
    pub ctrl_loop: u32,
    pub dispose_requested: bool,
}

#[repr(C)]
pub struct TspMapEntry {
    pub header: TspHeader,
    pub key: TspValue,
    pub value: TspValue,
    pub hash: u64,
    pub alive: bool,
}

#[repr(C)]
pub struct TspSetEntry {
    pub value: TspValue,
    pub hash: u64,
    pub alive: bool,
}

#[repr(C)]
pub struct TspPromiseReaction {
    pub header: TspHeader,
    pub kind: TspReactionKind,
    pub child: *mut TspPromise,
    pub aggregate: *mut TspPromise,
    pub index: u32,
    pub on_fulfilled: TspValue,
    pub on_rejected: TspValue,
    pub callback: TspValue,
    pub source_value: TspValue,
    pub source_rejected: bool,
    pub original_value: TspValue,
    pub original_rejected: bool,
    pub await_done: bool,
    pub next: *mut TspPromiseReaction,
}

#[repr(C)]
pub struct TspPromise {
    pub header: TspHeader,
    pub state: TspPromiseState,
    pub handled: bool,
    pub reported: bool,
    pub value: TspValue,
    pub reactions_head: *mut TspPromiseReaction,
    pub reactions_tail: *mut TspPromiseReaction,
    pub all_values: *mut TspValue,
    pub all_count: u32,
    pub all_remaining: u32,
    pub pending_next: *mut TspPromise,
    pub unhandled_prev: *mut TspPromise,
    pub unhandled_next: *mut TspPromise,
    pub in_unhandled: bool,
}

#[repr(C)]
pub struct TspMap {
    pub header: TspHeader,
    pub entries: *mut TspMapEntry,
    pub index: *mut u32,
    pub index_capacity: u32,
    pub index_used: u32,
    pub size: u32,
    pub count: u32,
    pub capacity: u32,
}

#[repr(C)]
pub struct TspSet {
    pub header: TspHeader,
    pub items: *mut TspSetEntry,
    pub index: *mut u32,
    pub index_capacity: u32,
    pub index_used: u32,
    pub size: u32,
    pub count: u32,
    pub capacity: u32,
}

#[cfg(test)]
mod tests;
