use super::*;

pub fn string_member_get(receiver: VmValue, name: &str) -> VmValue {
    if name == "length" {
        return VmValue::int(crate::vm::primitive::str_utf16_len(receiver) as i64);
    }
    crate::vm::object::bound_method(receiver, name)
}

fn replace_callback(receiver: VmValue, search: VmValue, callback: VmValue, all: bool) -> VmValue {
    let source_len = crate::vm::primitive::str_utf16_len(receiver) as i64;
    let needle_len = crate::vm::primitive::str_utf16_len(search) as i64;
    if all && needle_len == 0 {
        let mut output = crate::vm::primitive::str_from_str("");
        let mut roots = RootGuard::new_many(&[receiver, search, callback, output]);
        for index in 0..=source_len {
            let matched = crate::vm::primitive::str_from_str("");
            roots.push(matched);
            let replacement =
                crate::vm::object::call_value(callback, &[matched, VmValue::int(index), receiver]);
            let replacement = crate::vm::primitive::to_string(replacement);
            output = crate::vm::primitive::str_concat(output, replacement);
            if index < source_len {
                let unit = crate::vm::primitive::str_slice_units(receiver, index, index + 1);
                output = crate::vm::primitive::str_concat(output, unit);
            }
            roots.set(3, output);
        }
        return output;
    }
    let mut cursor = 0i64;
    let mut output = crate::vm::primitive::str_from_str("");
    let mut replaced = false;
    let mut roots = RootGuard::new_many(&[receiver, search, callback, output]);
    loop {
        let found = crate::vm::primitive::str_slice_units(receiver, cursor, source_len);
        let relative = crate::vm::primitive::str_slice_units(
            found,
            0,
            crate::vm::primitive::str_utf16_len(found) as i64,
        );
        let pos = find_units(relative, search, 0);
        if pos < 0 {
            break;
        }
        let absolute = cursor + pos;
        let matched =
            crate::vm::primitive::str_slice_units(receiver, absolute, absolute + needle_len);
        let replacement =
            crate::vm::object::call_value(callback, &[matched, VmValue::int(absolute), receiver]);
        let replacement = crate::vm::primitive::to_string(replacement);
        let prefix = crate::vm::primitive::str_slice_units(receiver, cursor, absolute);
        output = crate::vm::primitive::str_concat(output, prefix);
        output = crate::vm::primitive::str_concat(output, replacement);
        roots.set(3, output);
        replaced = true;
        if !all {
            cursor = absolute + needle_len;
            break;
        }
        cursor = if needle_len == 0 {
            absolute + 1
        } else {
            absolute + needle_len
        };
        if cursor > source_len {
            break;
        }
    }
    if !replaced {
        return receiver;
    }
    crate::vm::primitive::str_concat(
        output,
        crate::vm::primitive::str_slice_units(receiver, cursor, source_len),
    )
}

pub fn string_call_method(receiver: VmValue, name: &str, args: &[VmValue]) -> VmValue {
    let text = string_bytes(receiver, "expected a String");
    match name {
        "toString" | "clone" => receiver,
        "iterator" => crate::vm::collections::iterator_new(receiver, 0),
        "equals" => VmValue::bool(
            args.first()
                .is_some_and(|v| crate::vm::primitive::str_eq(receiver, *v)),
        ),
        "compareTo" => ordering(
            crate::vm::primitive::str_cmp(
                receiver,
                args.first().copied().unwrap_or_else(VmValue::undefined),
            )
            .cmp(&0),
        ),
        "hashCode" => VmValue::int(crate::vm::primitive::string_hash_bytes(&text) as i64),
        "charAt" => {
            let i = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            if i < 0 || i >= crate::vm::primitive::str_utf16_len(receiver) as i64 {
                crate::vm::primitive::str_from_str("")
            } else {
                crate::vm::primitive::str_index(receiver, VmValue::int(i))
            }
        }
        "charCodeAt" => VmValue::int(
            crate::vm::primitive::str_char_code_at(
                receiver,
                args.first().and_then(|v| v.as_int()).unwrap_or(0),
            )
            .map_or(-1, i64::from),
        ),
        "codePointAt" => {
            let i = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            let Some(u) = crate::vm::primitive::str_char_code_at(receiver, i) else {
                return VmValue::undefined();
            };
            if (0xD800..=0xDBFF).contains(&u)
                && crate::vm::primitive::str_char_code_at(receiver, i + 1)
                    .is_some_and(|v| (0xDC00..=0xDFFF).contains(&v))
            {
                VmValue::int(
                    0x10000
                        + ((u - 0xD800) << 10) as i64
                        + (crate::vm::primitive::str_char_code_at(receiver, i + 1).unwrap()
                            - 0xDC00) as i64,
                )
            } else {
                VmValue::int(u as i64)
            }
        }
        "at" => {
            let mut i = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            let len = crate::vm::primitive::str_utf16_len(receiver) as i64;
            if i < 0 {
                i += len;
            }
            if i < 0 || i >= len {
                VmValue::undefined()
            } else {
                crate::vm::primitive::str_index(receiver, VmValue::int(i))
            }
        }
        "slice" => {
            let len = crate::vm::primitive::str_utf16_len(receiver) as i64;
            let mut a = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            let mut b = args.get(1).and_then(|v| v.as_int()).unwrap_or(len);
            if a < 0 {
                a = (len + a).max(0)
            } else {
                a = a.min(len)
            };
            if b < 0 {
                b = (len + b).max(0)
            } else {
                b = b.min(len)
            };
            crate::vm::primitive::str_slice_units(receiver, a, b.max(a))
        }
        "substring" => {
            let len = crate::vm::primitive::str_utf16_len(receiver) as i64;
            let mut a = args
                .first()
                .and_then(|v| v.as_int())
                .unwrap_or(0)
                .clamp(0, len);
            let mut b = args
                .get(1)
                .and_then(|v| v.as_int())
                .unwrap_or(len)
                .clamp(0, len);
            if a > b {
                std::mem::swap(&mut a, &mut b);
            }
            crate::vm::primitive::str_slice_units(receiver, a, b)
        }
        "concat" => args.iter().fold(receiver, |acc, v| {
            crate::vm::primitive::str_concat(acc, crate::vm::primitive::to_string(*v))
        }),
        "repeat" => crate::vm::primitive::str_from_bytes(
            &string::repeat(
                &text,
                int_arg(
                    args.first().copied().unwrap_or_else(VmValue::undefined),
                    "repeat expects an Int",
                ),
            )
            .unwrap_or_else(|_| trap("repeat count is invalid")),
        ),
        "padStart" | "padEnd" => {
            let target = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            let fill = args
                .get(1)
                .filter(|v| crate::vm::primitive::is_string(**v))
                .copied()
                .unwrap_or_else(|| crate::vm::primitive::str_from_str(" "));
            crate::vm::primitive::str_from_bytes(
                &string::pad(
                    &text,
                    &string_bytes(fill, "expected a String"),
                    target,
                    name == "padStart",
                )
                .unwrap_or_else(|_| trap("padding is too large")),
            )
        }
        "trim" => crate::vm::primitive::str_from_bytes(&unicode::trim(&text)),
        "trimStart" => crate::vm::primitive::str_from_bytes(&unicode::trim_start(&text)),
        "trimEnd" => crate::vm::primitive::str_from_bytes(&unicode::trim_end(&text)),
        "toUpperCase" => crate::vm::primitive::str_from_bytes(&unicode::to_uppercase(&text)),
        "toLowerCase" => crate::vm::primitive::str_from_bytes(&unicode::to_lowercase(&text)),
        "normalize" => {
            let form = match args
                .first()
                .and_then(|v| crate::vm::primitive::as_string_bytes(*v))
                .as_deref()
            {
                None | Some(b"NFC") => string::NORMALIZE_NFC,
                Some(b"NFD") => string::NORMALIZE_NFD,
                Some(b"NFKC") => string::NORMALIZE_NFKC,
                Some(b"NFKD") => string::NORMALIZE_NFKD,
                _ => trap("invalid normalization form"),
            };
            crate::vm::primitive::str_from_bytes(
                &string::normalize(&text, form).unwrap_or_else(|_| trap("normalization failed")),
            )
        }
        "isWellFormed" => VmValue::bool(unicode::to_well_formed(&text) == text),
        "toWellFormed" => crate::vm::primitive::str_from_bytes(&unicode::to_well_formed(&text)),
        "startsWith" | "endsWith" | "includes" => {
            let needle = string_bytes(
                string_arg(args, 0, "String argument expected"),
                "String argument expected",
            );
            let pos = args
                .get(1)
                .and_then(|v| v.as_int())
                .unwrap_or(if name == "endsWith" {
                    crate::vm::primitive::str_utf16_len(receiver) as i64
                } else {
                    0
                });
            let hu = units(receiver);
            let nu = units(string_arg(args, 0, "String argument expected"));
            let p = pos.clamp(0, hu.len() as i64) as usize;
            let ok = match name {
                "startsWith" => hu.get(p..p + nu.len()).is_some_and(|x| x == nu),
                "endsWith" => p >= nu.len() && hu[p - nu.len()..p] == nu,
                _ => (p..=hu.len().saturating_sub(nu.len())).any(|i| hu[i..i + nu.len()] == nu),
            };
            let _ = needle;
            VmValue::bool(ok)
        }
        "indexOf" | "lastIndexOf" => {
            let needle = string_arg(args, 0, "String argument expected");
            let n = units(needle);
            let h = units(receiver);
            let pos = args
                .get(1)
                .and_then(|v| v.as_int())
                .unwrap_or(if name == "lastIndexOf" {
                    h.len() as i64
                } else {
                    0
                })
                .clamp(0, h.len() as i64) as usize;
            let result = if n.is_empty() {
                pos
            } else if name == "indexOf" {
                (pos..=h.len().saturating_sub(n.len()))
                    .find(|i| h[*i..*i + n.len()] == n)
                    .unwrap_or(usize::MAX)
            } else {
                (0..=pos.min(h.len().saturating_sub(n.len())))
                    .rev()
                    .find(|i| h[*i..*i + n.len()] == n)
                    .unwrap_or(usize::MAX)
            };
            VmValue::int(if result == usize::MAX {
                -1
            } else {
                result as i64
            })
        }
        "split" => {
            if args
                .first()
                .is_some_and(|v| crate::vm::primitive::is_obj_kind(*v, VmObjKind::RegExp))
            {
                return crate::vm::regexp::regexp_call_method(
                    args[0],
                    "split",
                    &[receiver, args.get(1).copied().unwrap_or(VmValue::int(-1))],
                );
            }
            let sep = args
                .first()
                .map(|v| string_bytes(*v, "split expects a String"));
            string_array(string::split(
                &text,
                sep.as_deref(),
                args.get(1).and_then(|v| v.as_int()).unwrap_or(-1),
            ))
        }
        "replace" | "replaceAll" => {
            let search = args.first().copied().unwrap_or_else(VmValue::undefined);
            let repl = args.get(1).copied().unwrap_or_else(VmValue::undefined);
            let all = name == "replaceAll";
            if crate::vm::primitive::is_obj_kind(search, VmObjKind::RegExp) {
                return crate::vm::regexp::regexp_call_method(search, name, &[receiver, repl]);
            }
            if callable(repl) {
                replace_callback(receiver, search, repl, all)
            } else {
                crate::vm::primitive::str_from_bytes(
                    &string::replace_all(
                        &text,
                        &string_bytes(search, "replace expects a String"),
                        &string_bytes(crate::vm::primitive::to_string(repl), "replacement"),
                        all,
                    )
                    .unwrap_or_else(|_| trap("replace failed")),
                )
            }
        }
        "match" | "search" | "matchAll" => {
            let re = args.first().copied().unwrap_or_else(VmValue::undefined);
            crate::vm::regexp::regexp_call_method(re, name, &[receiver])
        }
        _ => trap(&format!("String method not found: {name}")),
    }
}
