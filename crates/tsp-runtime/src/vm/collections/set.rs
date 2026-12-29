use super::*;

pub(super) fn set_like_size(other: VmValue) -> i64 {
    let size = object::member_get(other, "size");
    if error_pending() {
        return 0;
    }
    size.as_int()
        .filter(|size| *size >= 0)
        .unwrap_or_else(|| trap("set-like size must be a non-negative Int"))
}

pub(super) fn set_like_has(other: VmValue, value: VmValue) -> bool {
    let result = object::call_method(other, "has", &[value]);
    primitive::truthy(result)
}

pub(super) fn set_like_keys(other: VmValue) -> VmValue {
    let keys = object::call_method(other, "keys", &[]);
    if error_pending() {
        return VmValue::undefined();
    }
    iterable_to_array(keys)
}

pub(super) fn set_algebra(receiver: VmValue, method: &str, other: VmValue) -> VmValue {
    let result = empty_set();
    let _roots = RootGuard::new_many(&[receiver, other, result]);
    let (entries, receiver_size) = set_entries(receiver);
    match method {
        "difference" => {
            for entry in entries.into_iter().filter(|entry| entry.alive) {
                if !set_like_has(other, entry.value) {
                    if error_pending() {
                        return VmValue::undefined();
                    }
                    if !set_insert(result, entry.value) {
                        return VmValue::undefined();
                    }
                } else if error_pending() {
                    return VmValue::undefined();
                }
            }
        }
        "intersection" => {
            let other_size = set_like_size(other);
            if error_pending() {
                return VmValue::undefined();
            }
            if receiver_size as i64 <= other_size {
                for entry in entries.into_iter().filter(|entry| entry.alive) {
                    if set_like_has(other, entry.value) {
                        if error_pending() || !set_insert(result, entry.value) {
                            return VmValue::undefined();
                        }
                    } else if error_pending() {
                        return VmValue::undefined();
                    }
                }
            } else {
                let keys = set_like_keys(other);
                if error_pending() {
                    return VmValue::undefined();
                }
                for key in array::items_snapshot(keys) {
                    if set_find(receiver, key).flatten().is_some() {
                        if error_pending() || !set_insert(result, key) {
                            return VmValue::undefined();
                        }
                    } else if error_pending() {
                        return VmValue::undefined();
                    }
                }
            }
        }
        "symmetricDifference" => {
            for entry in entries.into_iter().filter(|entry| entry.alive) {
                if !set_like_has(other, entry.value) {
                    if error_pending() || !set_insert(result, entry.value) {
                        return VmValue::undefined();
                    }
                } else if error_pending() {
                    return VmValue::undefined();
                }
            }
            let keys = set_like_keys(other);
            if error_pending() {
                return VmValue::undefined();
            }
            for key in array::items_snapshot(keys) {
                if set_find(receiver, key).flatten().is_none() {
                    if error_pending() || !set_insert(result, key) {
                        return VmValue::undefined();
                    }
                } else if error_pending() {
                    return VmValue::undefined();
                }
            }
        }
        "union" => {
            for entry in entries.into_iter().filter(|entry| entry.alive) {
                if !set_insert(result, entry.value) {
                    return VmValue::undefined();
                }
            }
            let keys = set_like_keys(other);
            if error_pending() {
                return VmValue::undefined();
            }
            for key in array::items_snapshot(keys) {
                if !set_insert(result, key) {
                    return VmValue::undefined();
                }
            }
        }
        _ => trap("unknown set algebra method"),
    }
    result
}

pub(super) fn set_predicate(receiver: VmValue, method: &str, other: VmValue) -> VmValue {
    let _roots = RootGuard::new_many(&[receiver, other]);
    let (entries, receiver_size) = set_entries(receiver);
    let other_size = set_like_size(other);
    if error_pending() {
        return VmValue::undefined();
    }
    match method {
        "isDisjointFrom" => {
            if receiver_size as i64 <= other_size {
                for entry in entries.into_iter().filter(|entry| entry.alive) {
                    if set_like_has(other, entry.value) {
                        return if error_pending() {
                            VmValue::undefined()
                        } else {
                            VmValue::bool(false)
                        };
                    }
                    if error_pending() {
                        return VmValue::undefined();
                    }
                }
            } else {
                let keys = set_like_keys(other);
                if error_pending() {
                    return VmValue::undefined();
                }
                for key in array::items_snapshot(keys) {
                    if set_find(receiver, key).flatten().is_some() {
                        return if error_pending() {
                            VmValue::undefined()
                        } else {
                            VmValue::bool(false)
                        };
                    }
                    if error_pending() {
                        return VmValue::undefined();
                    }
                }
            }
            VmValue::bool(true)
        }
        "isSubsetOf" => {
            if receiver_size as i64 > other_size {
                return VmValue::bool(false);
            }
            for entry in entries.into_iter().filter(|entry| entry.alive) {
                if !set_like_has(other, entry.value) {
                    return if error_pending() {
                        VmValue::undefined()
                    } else {
                        VmValue::bool(false)
                    };
                }
                if error_pending() {
                    return VmValue::undefined();
                }
            }
            VmValue::bool(true)
        }
        "isSupersetOf" => {
            if (receiver_size as i64) < other_size {
                return VmValue::bool(false);
            }
            let keys = set_like_keys(other);
            if error_pending() {
                return VmValue::undefined();
            }
            for key in array::items_snapshot(keys) {
                if set_find(receiver, key).flatten().is_none() {
                    return if error_pending() {
                        VmValue::undefined()
                    } else {
                        VmValue::bool(false)
                    };
                }
                if error_pending() {
                    return VmValue::undefined();
                }
            }
            VmValue::bool(true)
        }
        _ => trap("unknown set predicate method"),
    }
}
