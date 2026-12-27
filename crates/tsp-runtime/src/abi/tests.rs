use super::*;
use std::ffi::{c_char, CStr};
use std::mem::{align_of, offset_of, size_of};

#[test]
fn tag_and_object_kinds_match_c_discriminants() {
    assert_eq!(TspTag::TSP_VAL_UNDEFINED as i32, 0);
    assert_eq!(TspTag::TSP_VAL_OBJ as i32, 5);
    assert_eq!(TspObjKind::TSP_OBJ_STRING as i32, 0);
    assert_eq!(TspObjKind::TSP_OBJ_GENERATOR as i32, 16);
    assert_eq!(TspObjKind::TSP_OBJ_DATE as i32, 17);
    assert_eq!(size_of::<TspTag>(), 4);
    assert_eq!(align_of::<TspTag>(), 4);
    assert_eq!(size_of::<TspObjKind>(), 4);
    assert_eq!(size_of::<TspRtStatus>(), 4);
}

#[cfg(target_pointer_width = "64")]
#[test]
fn core_header_value_and_result_layout_match_c() {
    assert_eq!(size_of::<TspHeader>(), 24);
    assert_eq!(align_of::<TspHeader>(), 8);
    assert_eq!(offset_of!(TspHeader, kind), 0);
    assert_eq!(offset_of!(TspHeader, type_id), 4);
    assert_eq!(offset_of!(TspHeader, gc_mark), 8);
    assert_eq!(offset_of!(TspHeader, gc_next), 16);

    assert_eq!(size_of::<TspValue>(), 16);
    assert_eq!(align_of::<TspValue>(), 8);
    assert_eq!(offset_of!(TspValue, tag), 0);
    assert_eq!(offset_of!(TspValue, r#as), 8);

    assert_eq!(size_of::<TspResult>(), 24);
    assert_eq!(align_of::<TspResult>(), 8);
    assert_eq!(offset_of!(TspResult, rejected), 0);
    assert_eq!(offset_of!(TspResult, value), 8);
}

#[cfg(target_pointer_width = "64")]
#[test]
fn string_and_ffi_buffer_layout_match_c() {
    assert_eq!(size_of::<TspString>(), 40);
    assert_eq!(align_of::<TspString>(), 8);
    assert_eq!(offset_of!(TspString, header), 0);
    assert_eq!(offset_of!(TspString, byte_len), 24);
    assert_eq!(offset_of!(TspString, length), 32);
    assert_eq!(offset_of!(TspString, bytes), 40);

    assert_eq!(size_of::<TspRtBytes>(), 16);
    assert_eq!(align_of::<TspRtBytes>(), 8);
    assert_eq!(offset_of!(TspRtBytes, data), 0);
    assert_eq!(offset_of!(TspRtBytes, len), 8);
    assert_eq!(size_of::<TspFn>(), size_of::<*const ()>());
    assert_eq!(align_of::<TspFn>(), align_of::<*const ()>());
    assert_eq!(size_of::<TspRootFrame>(), 24);
}

#[cfg(target_pointer_width = "64")]
#[test]
fn representative_container_layouts_match_c() {
    assert_eq!(size_of::<TspArray>(), 104);
    assert_eq!(align_of::<TspArray>(), 8);
    assert_eq!(offset_of!(TspArray, header), 0);
    assert_eq!(offset_of!(TspArray, items), 24);
    assert_eq!(offset_of!(TspArray, length), 32);
    assert_eq!(offset_of!(TspArray, capacity), 36);
    assert_eq!(offset_of!(TspArray, regexp_match), 40);
    assert_eq!(offset_of!(TspArray, regexp_index), 48);
    assert_eq!(offset_of!(TspArray, regexp_input), 56);
    assert_eq!(offset_of!(TspArray, regexp_groups), 72);
    assert_eq!(offset_of!(TspArray, regexp_indices), 88);

    assert_eq!(size_of::<TspTuple>(), 40);
    assert_eq!(offset_of!(TspTuple, is_readonly), 36);

    assert_eq!(size_of::<TspEnum>(), 48);
    assert_eq!(offset_of!(TspEnum, payload), 40);

    assert_eq!(size_of::<TspClosure>(), 48);
    assert_eq!(offset_of!(TspClosure, fn_), 24);
    assert_eq!(offset_of!(TspClosure, captures), 40);

    assert_eq!(size_of::<TspBox>(), 40);
    assert_eq!(offset_of!(TspBox, value), 24);
}

#[cfg(target_pointer_width = "32")]
#[test]
fn core_layout_is_sane_on_32_bit_targets() {
    assert!(size_of::<TspHeader>() >= 12);
    assert!(size_of::<TspValue>() >= 12);
    assert_eq!(offset_of!(TspString, bytes), size_of::<TspString>());
    assert_eq!(offset_of!(TspRtBytes, data), 0);
}

#[test]
fn enum_discriminants_and_statuses_match_c_header() {
    assert_eq!(TspIteratorMode::TSP_ITERATOR_MODE_ENTRIES as i32, 3);
    assert_eq!(TspGeneratorStatus::TSP_GENERATOR_DISPOSED as i32, 4);
    assert_eq!(TspPromiseState::TSP_PROMISE_REJECTED as i32, 2);
    assert_eq!(TspReactionKind::TSP_REACTION_THEN as i32, 0);
    assert_eq!(TspReactionKind::TSP_REACTION_ADOPT as i32, 1);
    assert_eq!(TspReactionKind::TSP_REACTION_FINALLY as i32, 2);
    assert_eq!(TspReactionKind::TSP_REACTION_FINALLY_FORWARD as i32, 3);
    assert_eq!(TspReactionKind::TSP_REACTION_ALL as i32, 4);
    assert_eq!(TspReactionKind::TSP_REACTION_AWAIT as i32, 5);
    assert_eq!(TspReactionKind::TSP_REACTION_ANY as i32, 6);
    assert_eq!(TspReactionKind::TSP_REACTION_RACE as i32, 7);
    assert_eq!(TspReactionKind::TSP_REACTION_ALL_SETTLED as i32, 8);
    assert_eq!(TspRtStatus::Ok as i32, 0);
    assert_eq!(TspRtStatus::OutOfRange as i32, 5);
    assert_eq!(size_of::<TspIteratorMode>(), 4);
    assert_eq!(size_of::<TspGeneratorStatus>(), 4);
    assert_eq!(size_of::<TspPromiseState>(), 4);
    assert_eq!(size_of::<TspReactionKind>(), 4);
}

#[cfg(target_pointer_width = "64")]
#[test]
fn remaining_abi_layouts_match_static_asserts_in_c_header() {
    assert_eq!(
        (size_of::<TspMethodEntry>(), align_of::<TspMethodEntry>()),
        (24, 8)
    );
    assert_eq!(
        (size_of::<TspFieldEntry>(), align_of::<TspFieldEntry>()),
        (16, 8)
    );
    assert_eq!(
        (size_of::<TspClassMeta>(), align_of::<TspClassMeta>()),
        (104, 8)
    );
    assert_eq!(
        (size_of::<TspEnumMeta>(), align_of::<TspEnumMeta>()),
        (32, 8)
    );
    assert_eq!(
        (size_of::<TspTypeDesc>(), align_of::<TspTypeDesc>()),
        (32, 8)
    );
    assert_eq!((size_of::<TspField>(), align_of::<TspField>()), (24, 8));
    assert_eq!((size_of::<TspObject>(), align_of::<TspObject>()), (64, 8));
    assert_eq!((size_of::<TspEnum>(), align_of::<TspEnum>()), (48, 8));
    assert_eq!((size_of::<TspBox>(), align_of::<TspBox>()), (40, 8));
    assert_eq!(
        (size_of::<TspBoundMethod>(), align_of::<TspBoundMethod>()),
        (72, 8)
    );
    assert_eq!((size_of::<TspError>(), align_of::<TspError>()), (104, 8));
    assert_eq!((size_of::<TspClass>(), align_of::<TspClass>()), (48, 8));
    assert_eq!((size_of::<TspBuiltin>(), align_of::<TspBuiltin>()), (48, 8));
    assert_eq!(offset_of!(TspBuiltin, header), 0);
    assert_eq!(offset_of!(TspBuiltin, call), 24);
    assert_eq!(offset_of!(TspBuiltin, name), 32);
    assert_eq!(offset_of!(TspBuiltin, member), 40);
    assert_eq!((size_of::<TspDate>(), align_of::<TspDate>()), (40, 8));
    assert_eq!(
        (size_of::<TspIterator>(), align_of::<TspIterator>()),
        (80, 8)
    );
    assert_eq!(
        (size_of::<TspGenerator>(), align_of::<TspGenerator>()),
        (120, 8)
    );
    assert_eq!(
        (
            size_of::<TspPromiseReaction>(),
            align_of::<TspPromiseReaction>()
        ),
        (160, 8)
    );
    assert_eq!(
        (size_of::<TspPromise>(), align_of::<TspPromise>()),
        (112, 8)
    );
    assert_eq!(
        (size_of::<TspMapEntry>(), align_of::<TspMapEntry>()),
        (72, 8)
    );
    assert_eq!(
        (size_of::<TspSetEntry>(), align_of::<TspSetEntry>()),
        (32, 8)
    );
    assert_eq!((size_of::<TspMap>(), align_of::<TspMap>()), (64, 8));
    assert_eq!((size_of::<TspSet>(), align_of::<TspSet>()), (64, 8));

    assert_eq!(offset_of!(TspIterator, source), 24);
    assert_eq!(offset_of!(TspIterator, index), 40);
    assert_eq!(offset_of!(TspIterator, mode), 44);
    assert_eq!(offset_of!(TspIterator, aux), 48);
    assert_eq!(offset_of!(TspIterator, done), 64);
    assert_eq!(offset_of!(TspIterator, custom_next), 72);
    assert_eq!(offset_of!(TspGenerator, step_fn), 24);
    assert_eq!(offset_of!(TspGenerator, status), 36);
    assert_eq!(offset_of!(TspGenerator, self_), 56);
    assert_eq!(offset_of!(TspGenerator, dispose_requested), 112);
    assert_eq!(offset_of!(TspPromiseReaction, kind), 24);
    assert_eq!(offset_of!(TspPromiseReaction, source_rejected), 120);
    assert_eq!(offset_of!(TspPromiseReaction, next), 152);
    assert_eq!(offset_of!(TspPromise, state), 24);
    assert_eq!(offset_of!(TspPromise, value), 32);
    assert_eq!(offset_of!(TspPromise, reactions_head), 48);
    assert_eq!(offset_of!(TspPromise, in_unhandled), 104);
}

unsafe extern "C" fn builtin_abi_probe(
    module: *const c_char,
    argc: u32,
    _args: *mut TspValue,
) -> TspValue {
    let module_matches = unsafe { CStr::from_ptr(module) }.to_bytes() == b"probe.module";
    TspValue {
        tag: TspTag::TSP_VAL_INT,
        r#as: TspValuePayload {
            i: if module_matches { i64::from(argc) } else { -1 },
        },
    }
}

#[test]
fn builtin_callback_slot_is_callable_and_nullable() {
    let module = c"probe.module";
    let name = c"probe";
    let member = c"method";
    let builtin = TspBuiltin {
        // The callback test only exercises the public field ordering and
        // function-pointer ABI; the header contents are not observed.
        header: unsafe { std::mem::zeroed() },
        call: Some(builtin_abi_probe),
        name: name.as_ptr(),
        member: member.as_ptr(),
    };

    let result = unsafe {
        builtin
            .call
            .expect("TspBuiltin.call must occupy the callback slot")(
            module.as_ptr(),
            3,
            std::ptr::null_mut(),
        )
    };
    assert_eq!(result.tag, TspTag::TSP_VAL_INT);
    assert_eq!(unsafe { result.r#as.i }, 3);
    assert!(TspBuiltinCall::None.is_none());
}
