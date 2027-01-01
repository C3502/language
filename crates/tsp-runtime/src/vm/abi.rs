//! ABI types shared by the safe Rust VM and generated/native callers.
//!
//! The VM deliberately uses a small handle value instead of exposing the
//! native runtime's raw heap pointers.  Raw pointers in this module are only
//! metadata/FFI pointers; they are never stored in a [`crate::vm::heap::HeapObject`].

use std::ffi::{c_char, CStr};
use std::mem::{align_of, size_of};
use std::ptr;
use std::slice;

use crate::core::date;

use super::heap::ObjId;

/// Dynamic value tags.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VmValTag {
    Undefined = 0,
    Null = 1,
    Bool = 2,
    Int = 3,
    Float = 4,
    Obj = 5,
}

/// A 16-byte tagged value.  Object payloads contain an [`ObjId`] in their
/// low 32 bits.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VmValue {
    pub tag: u32,
    pub payload: u64,
}

impl VmValue {
    pub const fn undefined() -> Self {
        Self {
            tag: VmValTag::Undefined as u32,
            payload: 0,
        }
    }

    pub const fn null() -> Self {
        Self {
            tag: VmValTag::Null as u32,
            payload: 0,
        }
    }

    pub const fn bool(value: bool) -> Self {
        Self {
            tag: VmValTag::Bool as u32,
            payload: value as u64,
        }
    }

    pub const fn int(value: i64) -> Self {
        Self {
            tag: VmValTag::Int as u32,
            payload: value as u64,
        }
    }

    pub const fn float(value: f64) -> Self {
        Self {
            tag: VmValTag::Float as u32,
            payload: value.to_bits(),
        }
    }

    pub const fn obj(id: ObjId) -> Self {
        Self {
            tag: VmValTag::Obj as u32,
            payload: id.0 as u64,
        }
    }

    pub const fn tag(self) -> Option<VmValTag> {
        match self.tag {
            0 => Some(VmValTag::Undefined),
            1 => Some(VmValTag::Null),
            2 => Some(VmValTag::Bool),
            3 => Some(VmValTag::Int),
            4 => Some(VmValTag::Float),
            5 => Some(VmValTag::Obj),
            _ => None,
        }
    }

    pub const fn as_bool(self) -> Option<bool> {
        if self.tag == VmValTag::Bool as u32 {
            Some(self.payload != 0)
        } else {
            None
        }
    }

    pub const fn as_int(self) -> Option<i64> {
        if self.tag == VmValTag::Int as u32 {
            Some(self.payload as i64)
        } else {
            None
        }
    }

    pub const fn as_float(self) -> Option<f64> {
        if self.tag == VmValTag::Float as u32 {
            Some(f64::from_bits(self.payload))
        } else {
            None
        }
    }

    pub const fn as_obj(self) -> Option<ObjId> {
        if self.tag == VmValTag::Obj as u32 {
            Some(ObjId(self.payload as u32))
        } else {
            None
        }
    }

    pub const fn is_undefined(self) -> bool {
        self.tag == VmValTag::Undefined as u32
    }

    pub const fn is_null(self) -> bool {
        self.tag == VmValTag::Null as u32
    }

    pub const fn is_nullish(self) -> bool {
        self.is_undefined() || self.is_null()
    }

    pub const fn is_bool(self) -> bool {
        self.tag == VmValTag::Bool as u32
    }

    pub const fn is_int(self) -> bool {
        self.tag == VmValTag::Int as u32
    }

    pub const fn is_float(self) -> bool {
        self.tag == VmValTag::Float as u32
    }

    pub const fn is_obj(self) -> bool {
        self.tag == VmValTag::Obj as u32
    }
}

/// Result used by explicit error propagation (`try`/`catch`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VmResult {
    pub rejected: bool,
    pub value: VmValue,
}

/// Heap object kinds.  `MethodGroup` is a Rust-only extension: the C runtime
/// represents the same value as a bound method carrying overload slots.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VmObjKind {
    String = 0,
    Array = 1,
    Tuple = 2,
    Object = 3,
    Enum = 4,
    Closure = 5,
    Box = 6,
    BoundMethod = 7,
    Promise = 8,
    Map = 9,
    Set = 10,
    Error = 11,
    Class = 12,
    Builtin = 13,
    Iterator = 14,
    Reaction = 15,
    Generator = 16,
    Date = 17,
    RegExp = 18,
    AbortController = 19,
    AbortSignal = 20,
    Timer = 21,
    AbortListener = 22,
    MethodGroup = 23,
    AsyncTask = 24,
    AsyncGenerator = 25,
    EffectControl = 26,
}

impl VmObjKind {
    pub const fn from_u32(value: u32) -> Option<Self> {
        Some(match value {
            0 => Self::String,
            1 => Self::Array,
            2 => Self::Tuple,
            3 => Self::Object,
            4 => Self::Enum,
            5 => Self::Closure,
            6 => Self::Box,
            7 => Self::BoundMethod,
            8 => Self::Promise,
            9 => Self::Map,
            10 => Self::Set,
            11 => Self::Error,
            12 => Self::Class,
            13 => Self::Builtin,
            14 => Self::Iterator,
            15 => Self::Reaction,
            16 => Self::Generator,
            17 => Self::Date,
            18 => Self::RegExp,
            19 => Self::AbortController,
            20 => Self::AbortSignal,
            21 => Self::Timer,
            22 => Self::AbortListener,
            23 => Self::MethodGroup,
            24 => Self::AsyncTask,
            25 => Self::AsyncGenerator,
            26 => Self::EffectControl,
            _ => return None,
        })
    }
}

impl TryFrom<u32> for VmObjKind {
    type Error = ();

    fn try_from(value: u32) -> Result<Self, ()> {
        Self::from_u32(value).ok_or(())
    }
}

/// C-callable generated function signature.
pub type VmFn =
    extern "C" fn(self_val: VmValue, closure: VmValue, argc: u32, args: *const VmValue) -> VmValue;

/// ABI-shaped generator frame used by generated state-machine adapters.
#[repr(C)]
#[derive(Debug)]
pub struct VmGeneratorFrame {
    pub state: i32,
    pub ctrl: i32,
    pub ctrl_loop: u32,
    pub slots: *mut VmValue,
    pub self_val: VmValue,
    pub dispose_requested: bool,
    /// Value supplied to the most recent `next(value)` call. Effect steppers
    /// read it after a suspended `PerformEffect` as the `resume` argument.
    pub input: VmValue,
    /// Set by an effectful generator step when it returned a pending effect
    /// operation instead of a user-visible yield.
    pub pending_effect: bool,
    /// True when the frame is resumed through `throw(error)`: `input` carries
    /// the error to raise at the suspended `PerformEffect` / `yield` site.
    pub input_throw: bool,
}

/// C-callable generated generator step signature.
pub type VmGeneratorStep = extern "C" fn(*mut VmGeneratorFrame, *mut bool) -> VmValue;

/// ABI-shaped async task frame used by generated state-machine adapters.
#[repr(C)]
#[derive(Debug)]
pub struct VmAsyncFrame {
    pub state: i32,
    pub ctrl: i32,
    pub ctrl_loop: i32,
    pub slots: *mut VmValue,
    pub self_val: VmValue,
    pub task: VmValue,
    pub awaited_value: VmValue,
    pub awaited_rejected: bool,
}

/// C-callable generated async step signature. `suspended` is set by the
/// callback when it returns at a resumable `await` boundary.
pub type VmAsyncStep = extern "C" fn(*mut VmAsyncFrame, *mut bool) -> VmValue;

/// ABI-shaped frame for a stackless `async function*` state machine.
#[repr(C)]
#[derive(Debug)]
pub struct VmAsyncGenFrame {
    pub state: i32,
    pub ctrl: i32,
    pub ctrl_loop: i32,
    pub slots: *mut VmValue,
    pub self_val: VmValue,
    pub generator: VmValue,
    pub awaited_value: VmValue,
    pub awaited_rejected: bool,
    pub dispose_requested: bool,
}

/// C-callable generated async-generator step. The callback writes one of the
/// `TSP_ASYNC_GEN_*` values through `status`.
pub type VmAsyncGenStep = extern "C" fn(*mut VmAsyncGenFrame, *mut u8) -> VmValue;

/// A linked C shadow-stack frame.
#[repr(C)]
#[derive(Debug)]
pub struct VmRootFrame {
    pub slots: *mut VmValue,
    pub count: usize,
    pub prev: *mut VmRootFrame,
}

impl Default for VmRootFrame {
    fn default() -> Self {
        Self {
            slots: ptr::null_mut(),
            count: 0,
            prev: ptr::null_mut(),
        }
    }
}

/// One instance or static method entry in class metadata.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct VmMethodEntry {
    pub name: *const c_char,
    pub fn_: VmFn,
    pub min_args: u32,
    pub max_args: u32,
}

/// One instance or static field entry in class metadata.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct VmFieldEntry {
    pub name: *const c_char,
    pub index: u32,
}

/// Class metadata supplied by generated code.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct VmClassMeta {
    pub name: *const c_char,
    pub type_id: u32,
    pub parent_type_id: u32,
    pub interfaces: *const u32,
    pub interface_count: u32,
    pub methods: *const VmMethodEntry,
    pub method_count: u32,
    pub static_methods: *const VmMethodEntry,
    pub static_method_count: u32,
    pub static_fields: *const VmFieldEntry,
    pub static_field_count: u32,
    pub static_values: *mut VmValue,
    pub fields: *const VmFieldEntry,
    pub field_count: u32,
}

/// Enum metadata supplied by generated code.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct VmEnumMeta {
    pub name: *const c_char,
    pub type_id: u32,
    pub variant_names: *const *const c_char,
    pub variant_count: u32,
}

unsafe impl Sync for VmEnumMeta {}

/// Runtime type descriptor used by `instanceof` and checked casts.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VmTypeKind {
    Unknown = 0,
    Int = 1,
    Float = 2,
    String = 3,
    Bool = 4,
    Null = 5,
    Undefined = 6,
    Class = 7,
    Interface = 8,
    Enum = 9,
    Union = 10,
    Intersection = 11,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct VmTypeDesc {
    pub kind: VmTypeKind,
    pub type_id: u32,
    pub name: *const c_char,
    pub members: *const *const VmTypeDesc,
    pub member_count: u32,
}

const _: () = {
    assert!(size_of::<VmValue>() == 16);
    assert!(align_of::<VmValue>() == 8);
    assert!(size_of::<VmResult>() == 24);
    assert!(align_of::<VmResult>() == 8);
};

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<VmRootFrame>() == 24);
    assert!(align_of::<VmRootFrame>() == 8);
    assert!(size_of::<VmMethodEntry>() == 24);
    assert!(align_of::<VmMethodEntry>() == 8);
    assert!(size_of::<VmFieldEntry>() == 16);
    assert!(align_of::<VmFieldEntry>() == 8);
    assert!(size_of::<VmClassMeta>() == 104);
    assert!(align_of::<VmClassMeta>() == 8);
    assert!(size_of::<VmEnumMeta>() == 32);
    assert!(align_of::<VmEnumMeta>() == 8);
    assert!(size_of::<VmTypeDesc>() == 32);
    assert!(align_of::<VmTypeDesc>() == 8);
    assert!(size_of::<VmGeneratorFrame>() == 72);
    assert!(align_of::<VmGeneratorFrame>() == 8);
    assert!(size_of::<VmAsyncFrame>() == 80);
    assert!(align_of::<VmAsyncFrame>() == 8);
    assert!(size_of::<VmAsyncGenFrame>() == 80);
    assert!(align_of::<VmAsyncGenFrame>() == 8);
};

/// Unsafe operations are kept at this one FFI boundary.  The rest of the VM
/// only receives owned Rust values and slices from these helpers.
pub(crate) mod boundary {
    use super::*;

    pub(crate) fn c_str_to_string(pointer: *const c_char) -> String {
        if pointer.is_null() {
            return String::new();
        }
        // Metadata pointers are supplied by generated/native code and are
        // required to point at a NUL-terminated string.
        unsafe { CStr::from_ptr(pointer) }
            .to_string_lossy()
            .into_owned()
    }

    pub(crate) fn read_u32s(pointer: *const u32, count: u32) -> Vec<u32> {
        let count = count as usize;
        if count == 0 {
            return Vec::new();
        }
        if pointer.is_null() {
            return vec![0; count];
        }
        unsafe { slice::from_raw_parts(pointer, count) }.to_vec()
    }

    pub(crate) fn read_vm_values(pointer: *const VmValue, count: u32) -> Vec<VmValue> {
        let count = count as usize;
        if count == 0 {
            return Vec::new();
        }
        if pointer.is_null() {
            return vec![VmValue::undefined(); count];
        }
        unsafe { slice::from_raw_parts(pointer, count) }.to_vec()
    }

    pub(crate) fn read_method_entries(
        pointer: *const VmMethodEntry,
        count: u32,
    ) -> Vec<VmMethodEntry> {
        let count = count as usize;
        if count == 0 {
            return Vec::new();
        }
        if pointer.is_null() {
            return Vec::new();
        }
        unsafe { slice::from_raw_parts(pointer, count) }.to_vec()
    }

    pub(crate) fn read_field_entries(
        pointer: *const VmFieldEntry,
        count: u32,
    ) -> Vec<VmFieldEntry> {
        let count = count as usize;
        if count == 0 {
            return Vec::new();
        }
        if pointer.is_null() {
            return Vec::new();
        }
        unsafe { slice::from_raw_parts(pointer, count) }.to_vec()
    }

    pub(crate) fn read_c_str_array(pointer: *const *const c_char, count: u32) -> Vec<String> {
        let count = count as usize;
        if count == 0 || pointer.is_null() {
            return Vec::new();
        }
        unsafe { slice::from_raw_parts(pointer, count) }
            .iter()
            .map(|entry| c_str_to_string(*entry))
            .collect()
    }

    pub(crate) fn invoke_vm_fn(
        function: VmFn,
        self_val: VmValue,
        closure: VmValue,
        args: &[VmValue],
    ) -> VmValue {
        let pointer = if args.is_empty() {
            ptr::null()
        } else {
            args.as_ptr()
        };
        function(self_val, closure, args.len() as u32, pointer)
    }

    pub fn invoke_generator_step(
        step: VmGeneratorStep,
        frame: &mut VmGeneratorFrame,
        done: &mut bool,
    ) -> VmValue {
        step(frame as *mut VmGeneratorFrame, done as *mut bool)
    }

    pub fn invoke_async_step(
        step: VmAsyncStep,
        frame: &mut VmAsyncFrame,
        suspended: &mut bool,
    ) -> VmValue {
        step(frame as *mut VmAsyncFrame, suspended as *mut bool)
    }

    pub fn invoke_async_gen_step(
        step: VmAsyncGenStep,
        frame: &mut VmAsyncGenFrame,
        status: &mut u8,
    ) -> VmValue {
        step(frame as *mut VmAsyncGenFrame, status as *mut u8)
    }

    /// Reads the owning task handle out of an async frame supplied by
    /// generated C code.  The frame is only ever constructed by the VM for
    /// the duration of one step call, so the pointer is valid here.
    pub(crate) fn async_frame_task(frame: *const VmAsyncFrame) -> VmValue {
        if frame.is_null() {
            return VmValue::undefined();
        }
        unsafe { (*frame).task }
    }

    pub(crate) fn async_gen_frame_generator(frame: *const VmAsyncGenFrame) -> VmValue {
        if frame.is_null() {
            return VmValue::undefined();
        }
        unsafe { (*frame).generator }
    }

    #[cfg(test)]
    pub fn with_raw_args<R>(
        args: *const VmValue,
        argc: u32,
        function: impl FnOnce(&[VmValue]) -> R,
    ) -> R {
        let argc = argc as usize;
        if argc == 0 {
            return function(&[]);
        }
        assert!(
            !args.is_null(),
            "VmFn passed a null args pointer for argc > 0"
        );
        let args = unsafe { slice::from_raw_parts(args, argc) };
        function(args)
    }

    pub(crate) fn visit_root_frames(mut head: *const VmRootFrame, mut visit: impl FnMut(VmValue)) {
        while !head.is_null() {
            let frame = unsafe { &*head };
            if frame.count > 0 && !frame.slots.is_null() {
                let slots = unsafe { slice::from_raw_parts(frame.slots, frame.count) };
                for value in slots {
                    visit(*value);
                }
            }
            head = frame.prev;
        }
    }

    pub(crate) fn link_root_frame(
        head: &mut *mut VmRootFrame,
        frame: &mut VmRootFrame,
        slots: &mut [VmValue],
    ) {
        frame.slots = slots.as_mut_ptr();
        frame.count = slots.len();
        frame.prev = *head;
        *head = frame;
    }

    pub(crate) fn unlink_root_frame(head: &mut *mut VmRootFrame, frame: &mut VmRootFrame) {
        let target = frame as *mut VmRootFrame;
        let mut cursor = head;
        while !(*cursor).is_null() {
            if *cursor == target {
                let current = *cursor;
                *cursor = unsafe { (*current).prev };
                frame.slots = ptr::null_mut();
                frame.count = 0;
                frame.prev = ptr::null_mut();
                return;
            }
            let current = *cursor;
            cursor = unsafe { &mut (*current).prev };
        }
        frame.slots = ptr::null_mut();
        frame.count = 0;
        frame.prev = ptr::null_mut();
    }

    pub(crate) fn read_type_members(desc: &VmTypeDesc) -> Vec<VmTypeDesc> {
        let count = desc.member_count as usize;
        if count == 0 || desc.members.is_null() {
            return Vec::new();
        }
        unsafe { slice::from_raw_parts(desc.members, count) }
            .iter()
            .filter(|pointer| !pointer.is_null())
            .map(|pointer| unsafe { **pointer })
            .collect()
    }

    pub(crate) fn visit_external_roots(
        roots: &[(*mut VmValue, usize)],
        mut visit: impl FnMut(VmValue),
    ) {
        for &(slots, count) in roots {
            if count != 0 && !slots.is_null() {
                // SAFETY: external roots are registered by the C ABI with a
                // live pointer and count, and are only read during GC.
                let values = unsafe { slice::from_raw_parts(slots, count) };
                for value in values.iter().copied() {
                    visit(value);
                }
            }
        }
    }
}

/// Platform-specific operations that must cross a small, audited FFI boundary.
pub(crate) mod platform {
    use super::*;

    #[cfg(unix)]
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct HostTm {
        sec: i32,
        min: i32,
        hour: i32,
        mday: i32,
        mon: i32,
        year: i32,
        wday: i32,
        yday: i32,
        isdst: i32,
        gmtoff: i64,
        zone: *const u8,
    }

    #[cfg(windows)]
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct HostTm {
        sec: i32,
        min: i32,
        hour: i32,
        mday: i32,
        mon: i32,
        year: i32,
        wday: i32,
        yday: i32,
        isdst: i32,
    }

    #[cfg(unix)]
    unsafe extern "C" {
        fn localtime_r(time: *const i64, result: *mut HostTm) -> *mut HostTm;
        fn mktime(time: *mut HostTm) -> i64;
    }

    #[cfg(windows)]
    unsafe extern "C" {
        fn _localtime64_s(result: *mut HostTm, time: *const i64) -> i32;
        fn _mktime64(time: *mut HostTm) -> i64;
    }

    #[cfg(any(unix, windows))]
    fn host_localtime(seconds: i64, result: &mut HostTm) -> bool {
        unsafe {
            #[cfg(unix)]
            {
                !localtime_r(&seconds, result).is_null()
            }
            #[cfg(windows)]
            {
                _localtime64_s(result, &seconds) == 0
            }
        }
    }

    #[cfg(any(unix, windows))]
    fn host_mktime(time: &mut HostTm) -> i64 {
        unsafe {
            #[cfg(unix)]
            {
                mktime(time)
            }
            #[cfg(windows)]
            {
                _mktime64(time)
            }
        }
    }

    #[cfg(any(unix, windows))]
    fn host_tm(components: &date::Components) -> Option<HostTm> {
        let year = i32::try_from(components.year - 1900).ok()?;
        Some(HostTm {
            sec: components.second,
            min: components.minute,
            hour: components.hour,
            mday: components.day,
            mon: components.month_index,
            year,
            ..HostTm::default()
        })
    }

    #[cfg(any(unix, windows))]
    fn matches_local(seconds: i64, wall: &HostTm) -> bool {
        let mut actual = HostTm::default();
        host_localtime(seconds, &mut actual)
            && wall.year == actual.year
            && wall.mon == actual.mon
            && wall.mday == actual.mday
            && wall.hour == actual.hour
            && wall.min == actual.min
            && wall.sec == actual.sec
    }

    #[cfg(any(unix, windows))]
    fn probe_local(wall: &HostTm, isdst: i32) -> Option<i64> {
        let mut probe = *wall;
        probe.isdst = isdst;
        let seconds = host_mktime(&mut probe);
        matches_local(seconds, wall).then_some(seconds)
    }

    pub(crate) fn local_components(milliseconds: f64) -> Option<date::Components> {
        #[cfg(any(unix, windows))]
        {
            let seconds = (milliseconds / 1000.0).floor() as i64;
            let mut tm = HostTm::default();
            if !host_localtime(seconds, &mut tm) {
                return None;
            }
            Some(date::Components {
                year: i64::from(tm.year) + 1900,
                month_index: tm.mon,
                day: tm.mday,
                weekday: (tm.wday + 6) % 7,
                hour: tm.hour,
                minute: tm.min,
                second: tm.sec,
                millisecond: (milliseconds - (seconds as f64) * 1000.0) as i32,
            })
        }
        #[cfg(not(any(unix, windows)))]
        {
            Some(date::utc_components(milliseconds))
        }
    }

    pub(crate) fn local_offset_minutes(milliseconds: f64) -> i64 {
        #[cfg(unix)]
        {
            let seconds = (milliseconds / 1000.0).floor() as i64;
            let mut tm = HostTm::default();
            if host_localtime(seconds, &mut tm) {
                return tm.gmtoff / 60;
            }
            0
        }
        #[cfg(windows)]
        {
            let Some(local) = local_components(milliseconds) else {
                return 0;
            };
            ((date::utc_milliseconds(&local) - milliseconds) / 60_000.0).round() as i64
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = milliseconds;
            0
        }
    }

    pub(crate) fn local_from_parts(components: &date::Components) -> Option<f64> {
        #[cfg(any(unix, windows))]
        {
            let wall = host_tm(components)?;
            /* An overlap can represent two instants; match JS by taking the earlier one. */
            let dst = probe_local(&wall, 1);
            let standard = probe_local(&wall, 0);
            let seconds = match (dst, standard) {
                (Some(dst), Some(standard)) => dst.min(standard),
                (Some(seconds), None) | (None, Some(seconds)) => seconds,
                (None, None) => {
                    /* Let the host normalize nonexistent local times in a spring-forward gap. */
                    let mut probe = wall;
                    probe.isdst = -1;
                    let seconds = host_mktime(&mut probe);
                    if seconds == -1 && !matches_local(seconds, &probe) {
                        return None;
                    }
                    seconds
                }
            };
            Some(seconds as f64 * 1000.0 + f64::from(components.millisecond))
        }
        #[cfg(not(any(unix, windows)))]
        {
            Some(date::utc_milliseconds(components))
        }
    }

    pub(crate) fn configure_stdio() {
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            unsafe extern "C" {
                fn __acrt_iob_func(index: u32) -> *mut core::ffi::c_void;
                fn _setmode(fd: i32, mode: i32) -> i32;
                fn _fileno(stream: *mut core::ffi::c_void) -> i32;
            }
            const O_BINARY: i32 = 0x8000;
            unsafe {
                let stdout = std::io::stdout();
                let stderr = std::io::stderr();
                let _ = (stdout.as_raw_handle(), stderr.as_raw_handle());
                for index in [1u32, 2u32] {
                    let fd = _fileno(__acrt_iob_func(index));
                    if fd >= 0 {
                        let _ = _setmode(fd, O_BINARY);
                    }
                }
            }
        }
    }
}
