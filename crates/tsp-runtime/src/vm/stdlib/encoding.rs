use super::*;

fn byte_values(value: VmValue) -> Vec<u8> {
    match crate::vm::object::object_snapshot(value) {
        Some(HeapObject::Array(array)) => array
            .items
            .into_iter()
            .map(|value| (int_arg(value, "byte array elements must be Int") as u64 & 0xff) as u8)
            .collect(),
        Some(HeapObject::Tuple(tuple)) => tuple
            .items
            .into_iter()
            .map(|value| (int_arg(value, "byte array elements must be Int") as u64 & 0xff) as u8)
            .collect(),
        _ => trap("expected a byte array"),
    }
}

fn array_bytes(bytes: &[u8]) -> VmValue {
    crate::vm::array::array_new(
        &bytes
            .iter()
            .map(|byte| VmValue::int(i64::from(*byte)))
            .collect::<Vec<_>>(),
    )
}

pub fn encoding_builtin(name: &str, args: &[VmValue]) -> VmValue {
    let url_safe = |value: Option<VmValue>| {
        value.and_then(|value| {
            value
                .as_int()
                .or_else(|| crate::vm::object::enum_tag(value).as_int())
        }) == Some(1)
    };
    match name {
        "Base64.encode" => {
            let bytes = args
                .first()
                .map(|v| byte_values(*v))
                .unwrap_or_else(|| trap("Base64.encode expects a byte array"));
            let alphabet = if url_safe(args.get(1).copied()) {
                encoding::Base64Alphabet::UrlSafe
            } else {
                encoding::Base64Alphabet::Standard
            };
            crate::vm::primitive::str_from_bytes(&encoding::base64_encode(&bytes, alphabet))
        }
        "Base64.decode" => {
            let text = string_bytes(
                string_arg(args, 0, "Base64.decode expects a String"),
                "String",
            );
            let alphabet = if url_safe(args.get(1).copied()) {
                encoding::Base64Alphabet::UrlSafe
            } else {
                encoding::Base64Alphabet::Standard
            };
            match encoding::base64_decode(&text, alphabet) {
                Ok(bytes) => array_bytes(&bytes),
                Err(_) => {
                    error::raise(error::std_error_new(
                        "Error",
                        "Base64.decode: invalid base64 text",
                    ));
                    VmValue::undefined()
                }
            }
        }
        "TextEncoding.encode" => {
            let bytes = encoding::utf8_encode(&string_bytes(
                string_arg(args, 0, "TextEncoding.encode expects a String"),
                "String",
            ));
            array_bytes(&bytes)
        }
        "TextEncoding.decode" => {
            let bytes = byte_values(args.first().copied().unwrap_or_else(VmValue::undefined));
            match encoding::utf8_decode(&bytes) {
                Ok(text) => crate::vm::primitive::str_from_bytes(&text),
                Err(_) => {
                    error::raise(error::std_error_new(
                        "Error",
                        "TextEncoding.decode: invalid UTF-8",
                    ));
                    VmValue::undefined()
                }
            }
        }
        _ => trap(&format!("unknown encoding builtin: {name}")),
    }
}
