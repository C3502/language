use super::*;

pub fn primitive_member_get(value: VmValue, name: &str) -> VmValue {
    crate::vm::object::bound_method(value, name)
}
fn primitive_to_string(value: VmValue, args: &[VmValue]) -> VmValue {
    if value.is_int() {
        let radix = args.first().and_then(|v| v.as_int()).unwrap_or(10);
        crate::vm::primitive::str_from_str(
            &int_fmt::to_string_radix(value.as_int().unwrap(), radix)
                .unwrap_or_else(|| trap("toString radix out of range")),
        )
    } else if value.is_float() {
        let value = value.as_float().unwrap();
        if let Some(radix) = args.first().and_then(|v| v.as_int()) {
            if !(2..=36).contains(&radix) {
                trap("toString radix out of range");
            }
            crate::vm::primitive::str_from_str(
                &float_fmt::to_string_radix(value, radix as u32)
                    .unwrap_or_else(|_| trap("toString radix out of range")),
            )
        } else {
            crate::vm::primitive::str_from_str(&float_fmt::to_string(value))
        }
    } else {
        crate::vm::primitive::to_string(value)
    }
}
pub fn primitive_call_method(receiver: VmValue, name: &str, args: &[VmValue]) -> VmValue {
    match name {
        "toString" => primitive_to_string(receiver, args),
        "clone" => receiver,
        "equals" => VmValue::bool(
            args.first()
                .is_some_and(|v| crate::vm::primitive::eq(receiver, *v)),
        ),
        "compareTo" => {
            let other = args.first().copied().unwrap_or_else(VmValue::undefined);
            let left = number(receiver);
            let right = number(other);
            left.partial_cmp(&right).map_or_else(unordered, ordering)
        }
        "hashCode" => {
            if receiver.is_int() {
                receiver
            } else if let Some(value) = receiver.as_bool() {
                VmValue::int(if value { 1 } else { 0 })
            } else {
                VmValue::int(crate::vm::primitive::float_hash_code(number(receiver)))
            }
        }
        "toFixed" => {
            let digits = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            if !(0..=100).contains(&digits) {
                trap("toFixed digits out of range");
            }
            crate::vm::primitive::str_from_str(
                &float_fmt::to_fixed(number(receiver), digits as u32)
                    .unwrap_or_else(|_| trap("toFixed failed")),
            )
        }
        "toExponential" => {
            let digits = args.first().and_then(|v| v.as_int());
            if digits.is_some_and(|v| !(-1..=100).contains(&v)) {
                trap("toExponential digits out of range");
            }
            crate::vm::primitive::str_from_str(
                &float_fmt::to_exponential(
                    number(receiver),
                    digits.and_then(|v| (v >= 0).then_some(v as u32)),
                )
                .unwrap_or_else(|_| trap("toExponential failed")),
            )
        }
        "toPrecision" => {
            let precision = args.first().and_then(|v| v.as_int());
            if precision == Some(0) || precision.is_some_and(|v| !(-1..=100).contains(&v)) {
                trap("toPrecision precision out of range");
            }
            crate::vm::primitive::str_from_str(
                &float_fmt::to_precision(
                    number(receiver),
                    precision.and_then(|v| (v >= 0).then_some(v as u32)),
                )
                .unwrap_or_else(|_| trap("toPrecision failed")),
            )
        }
        "isFinite" => VmValue::bool(number(receiver).is_finite()),
        "isNaN" => VmValue::bool(number(receiver).is_nan()),
        "isInteger" => {
            VmValue::bool(number(receiver).is_finite() && number(receiver).fract() == 0.0)
        }
        "isSafeInteger" => VmValue::bool(
            number(receiver).is_finite()
                && number(receiver).fract() == 0.0
                && number(receiver).abs() <= 9_007_199_254_740_991.0,
        ),
        _ => trap(&format!("primitive method not found: {name}")),
    }
}
pub fn primitive_builtin(name: &str, args: &[VmValue]) -> VmValue {
    match name {
        "String.fromCharCode" => crate::vm::primitive::str_from_utf16_units(
            &args
                .iter()
                .map(|value| int_arg(*value, "String.fromCharCode expects Int") as u16)
                .collect::<Vec<_>>(),
        ),
        "String.fromCodePoint" => {
            let mut units = Vec::new();
            for value in args {
                let code = int_arg(*value, "String.fromCodePoint expects Int");
                if !(0..=0x10FFFF).contains(&code) {
                    trap("invalid code point");
                }
                if code >= 0x10000 {
                    let value = (code - 0x10000) as u32;
                    units.push((0xD800 + (value >> 10)) as u16);
                    units.push((0xDC00 + (value & 0x3FF)) as u16);
                } else {
                    units.push(code as u16);
                }
            }
            crate::vm::primitive::str_from_utf16_units(&units)
        }
        "Array.from" => {
            if let Some(value) = args.first().copied() {
                crate::vm::collections::iterable_to_array(value)
            } else {
                crate::vm::array::array_new(&[])
            }
        }
        "Int" => VmValue::int(args.first().map_or(0, |v| {
            v.as_int()
                .or_else(|| v.as_float().map(|x| x as i64))
                .or_else(|| v.as_bool().map(i64::from))
                .unwrap_or_else(|| trap("cannot convert value to Int"))
        })),
        "Float" => VmValue::float(args.first().map_or(0.0, |value| number(*value))),
        "Boolean" => VmValue::bool(
            args.first()
                .is_some_and(|v| crate::vm::primitive::truthy(*v)),
        ),
        "String" => crate::vm::primitive::to_string(
            args.first().copied().unwrap_or_else(VmValue::undefined),
        ),
        "Error" => crate::vm::error::std_error_create(args),
        "Int.parse" => {
            let radix = args.get(1).and_then(|v| v.as_int()).unwrap_or(10);
            if !(2..=36).contains(&radix) {
                trap("Int.parse radix out of range");
            }
            let Some(value) = args
                .first()
                .copied()
                .filter(|value| crate::vm::primitive::is_string(*value))
            else {
                return crate::vm::async_rt::promise_rejected(crate::vm::error::std_error_new(
                    "Error",
                    "Int.parse expects a String",
                ));
            };
            match parse::int(&string_bytes(value, "String"), radix) {
                Ok(value) => crate::vm::async_rt::promise_resolved(VmValue::int(value)),
                Err(_) => crate::vm::async_rt::promise_rejected(crate::vm::error::std_error_new(
                    "Error",
                    "invalid Int text",
                )),
            }
        }
        "Float.parse" => {
            let Some(value) = args
                .first()
                .copied()
                .filter(|value| crate::vm::primitive::is_string(*value))
            else {
                return crate::vm::async_rt::promise_rejected(crate::vm::error::std_error_new(
                    "Error",
                    "Float.parse expects a String",
                ));
            };
            match parse::float(&string_bytes(value, "String")) {
                Ok(value) => crate::vm::async_rt::promise_resolved(VmValue::float(value)),
                Err(_) => crate::vm::async_rt::promise_rejected(crate::vm::error::std_error_new(
                    "Error",
                    "invalid Float text",
                )),
            }
        }
        "Int.getMinValue" => VmValue::int(i64::MIN),
        "Int.getMaxValue" => VmValue::int(i64::MAX),
        "Float.getEpsilon" => VmValue::float(f64::EPSILON),
        "Float.getMinValue" => VmValue::float(f64::from_bits(1)),
        "Float.getMaxValue" => VmValue::float(f64::MAX),
        "Float.getNaN" => VmValue::float(f64::NAN),
        "Float.getPositiveInfinity" => VmValue::float(f64::INFINITY),
        "Float.getNegativeInfinity" => VmValue::float(f64::NEG_INFINITY),
        _ => trap(&format!("unknown primitive builtin: {name}")),
    }
}

pub fn math_call(name: &str, args: &[VmValue]) -> VmValue {
    let name = match name {
        "getEulerNumber" => "Math.E",
        "getNaturalLogarithmOf2" => "Math.LN2",
        "getNaturalLogarithmOf10" => "Math.LN10",
        "getLogarithm2OfE" => "Math.LOG2E",
        "getLogarithm10OfE" => "Math.LOG10E",
        "getSquareRootOf2" => "Math.SQRT2",
        "getSquareRootOfHalf" => "Math.SQRT1_2",
        "abs" => "Math.abs",
        "ceil" => "Math.ceil",
        "trunc" => "Math.trunc",
        "truncate" => "Math.trunc",
        "cubeRoot" => "Math.cbrt",
        "hypotenuse" => "Math.hypot",
        "exponential" => "Math.exp",
        "exponentialMinusOne" => "Math.expm1",
        "naturalLogarithm" => "Math.log",
        "naturalLogarithmOnePlus" => "Math.log1p",
        "logarithm2" => "Math.log2",
        "logarithm10" => "Math.log10",
        "sine" => "Math.sin",
        "cosine" => "Math.cos",
        "tangent" => "Math.tan",
        "arcSine" => "Math.asin",
        "arcCosine" => "Math.acos",
        "arcTangent" => "Math.atan",
        "arcTangent2" => "Math.atan2",
        "hyperbolicSine" => "Math.sinh",
        "hyperbolicCosine" => "Math.cosh",
        "hyperbolicTangent" => "Math.tanh",
        "inverseHyperbolicSine" => "Math.asinh",
        "inverseHyperbolicCosine" => "Math.acosh",
        "inverseHyperbolicTangent" => "Math.atanh",
        "sign" => "Math.sign",
        "sqrt" => "Math.sqrt",
        "cbrt" => "Math.cbrt",
        "pow" => "Math.pow",
        "power" => "Math.pow",
        "exp" => "Math.exp",
        "expm1" => "Math.expm1",
        "log" => "Math.log",
        "log10" => "Math.log10",
        "log2" => "Math.log2",
        "log1p" => "Math.log1p",
        "sin" => "Math.sin",
        "cos" => "Math.cos",
        "tan" => "Math.tan",
        "asin" => "Math.asin",
        "acos" => "Math.acos",
        "atan" => "Math.atan",
        "atan2" => "Math.atan2",
        "sinh" => "Math.sinh",
        "cosh" => "Math.cosh",
        "tanh" => "Math.tanh",
        "asinh" => "Math.asinh",
        "acosh" => "Math.acosh",
        "atanh" => "Math.atanh",
        "hypot" => "Math.hypot",
        "min" => "Math.min",
        "max" => "Math.max",
        "imul" => "Math.imul",
        "clz32" => "Math.clz32",
        "fround" => "Math.fround",
        "sumPrecise" => "Math.sumPrecise",
        _ => name,
    };
    let n = |i| number(args.get(i).copied().unwrap_or_else(VmValue::undefined));
    static RANDOM_STATE: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);
    let random64 = || {
        let mut state = RANDOM_STATE.load(Ordering::Relaxed);
        loop {
            let mut next = state ^ (state << 13);
            next ^= next >> 7;
            next ^= next << 17;
            match RANDOM_STATE.compare_exchange_weak(
                state,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break next,
                Err(actual) => state = actual,
            }
        }
    };
    match name {
        "getPi" => VmValue::float(std::f64::consts::PI),
        "absolute" => VmValue::float(math::absolute(n(0))),
        "floor" => VmValue::float(math::floor(n(0))),
        "ceiling" => VmValue::float(math::ceiling(n(0))),
        "round" => VmValue::float(math::round(n(0))),
        "squareRoot" => VmValue::float(math::square_root(n(0))),
        "minimum" => args
            .iter()
            .map(|v| number(*v))
            .reduce(math::minimum)
            .map(VmValue::float)
            .unwrap_or(VmValue::float(f64::INFINITY)),
        "maximum" => args
            .iter()
            .map(|v| number(*v))
            .reduce(math::maximum)
            .map(VmValue::float)
            .unwrap_or(VmValue::float(f64::NEG_INFINITY)),
        "clamp" => VmValue::float(
            math::clamp(n(0), n(1), n(2))
                .unwrap_or_else(|_| trap("Math.clamp lower bound exceeds upper bound")),
        ),
        "Math.PI" => VmValue::float(std::f64::consts::PI),
        "Math.E" => VmValue::float(std::f64::consts::E),
        "Math.LN2" => VmValue::float(std::f64::consts::LN_2),
        "Math.LN10" => VmValue::float(std::f64::consts::LN_10),
        "Math.LOG2E" => VmValue::float(std::f64::consts::LOG2_E),
        "Math.LOG10E" => VmValue::float(std::f64::consts::LOG10_E),
        "Math.SQRT1_2" => VmValue::float(std::f64::consts::FRAC_1_SQRT_2),
        "Math.SQRT2" => VmValue::float(std::f64::consts::SQRT_2),
        "Math.abs" => VmValue::float(math::absolute(n(0))),
        "Math.ceil" => VmValue::float(math::ceiling(n(0))),
        "Math.floor" => VmValue::float(math::floor(n(0))),
        "Math.round" => VmValue::float(math::round(n(0))),
        "Math.trunc" => VmValue::float(math::truncate(n(0))),
        "Math.sign" => VmValue::float(math::sign(n(0))),
        "Math.sqrt" => VmValue::float(math::square_root(n(0))),
        "Math.cbrt" => VmValue::float(math::cube_root(n(0))),
        "Math.pow" => VmValue::float(math::pow(n(0), n(1))),
        "Math.exp" => VmValue::float(math::exponential(n(0))),
        "Math.expm1" => VmValue::float(math::exponential_minus_one(n(0))),
        "Math.log" => VmValue::float(math::natural_logarithm(n(0))),
        "Math.log10" => VmValue::float(math::logarithm10(n(0))),
        "Math.log2" => VmValue::float(math::logarithm2(n(0))),
        "Math.log1p" => VmValue::float(math::natural_logarithm_one_plus(n(0))),
        "Math.sin" => VmValue::float(math::sine(n(0))),
        "Math.cos" => VmValue::float(math::cosine(n(0))),
        "Math.tan" => VmValue::float(math::tangent(n(0))),
        "Math.asin" => VmValue::float(math::arc_sine(n(0))),
        "Math.acos" => VmValue::float(math::arc_cosine(n(0))),
        "Math.atan" => VmValue::float(math::arc_tangent(n(0))),
        "Math.atan2" => VmValue::float(math::arc_tangent2(n(0), n(1))),
        "Math.sinh" => VmValue::float(math::hyperbolic_sine(n(0))),
        "Math.cosh" => VmValue::float(math::hyperbolic_cosine(n(0))),
        "Math.tanh" => VmValue::float(math::hyperbolic_tangent(n(0))),
        "Math.asinh" => VmValue::float(math::inverse_hyperbolic_sine(n(0))),
        "Math.acosh" => VmValue::float(math::inverse_hyperbolic_cosine(n(0))),
        "Math.atanh" => VmValue::float(math::inverse_hyperbolic_tangent(n(0))),
        "Math.hypot" => VmValue::float(math::hypotenuse(
            &args.iter().map(|v| number(*v)).collect::<Vec<_>>(),
        )),
        "Math.min" => args
            .iter()
            .map(|v| number(*v))
            .reduce(math::minimum)
            .map(VmValue::float)
            .unwrap_or(VmValue::float(f64::INFINITY)),
        "Math.max" => args
            .iter()
            .map(|v| number(*v))
            .reduce(math::maximum)
            .map(VmValue::float)
            .unwrap_or(VmValue::float(f64::NEG_INFINITY)),
        "Math.clamp" => VmValue::float(
            math::clamp(n(0), n(1), n(2))
                .unwrap_or_else(|_| trap("Math.clamp lower bound exceeds upper bound")),
        ),
        "Math.imul" => VmValue::int(math::imul(
            int_arg(
                args.first().copied().unwrap_or_else(VmValue::undefined),
                "Math.imul expects Int",
            ),
            int_arg(
                args.get(1).copied().unwrap_or_else(VmValue::undefined),
                "Math.imul expects Int",
            ),
        )),
        "Math.clz32" => VmValue::int(math::clz32(int_arg(
            args.first().copied().unwrap_or_else(VmValue::undefined),
            "Math.clz32 expects Int",
        ))),
        "Math.fround" => VmValue::float((n(0) as f32) as f64),
        "Math.sumPrecise" => {
            let values = if args.len() == 1
                && crate::vm::primitive::is_obj_kind(args[0], VmObjKind::Array)
            {
                crate::vm::array::items_snapshot(args[0])
            } else {
                args.to_vec()
            };
            VmValue::float(math::sum_precise(
                &values.iter().map(|v| number(*v)).collect::<Vec<_>>(),
            ))
        }
        "random" | "Math.random" if args.is_empty() => {
            VmValue::float((random64() >> 11) as f64 / ((1u64 << 53) as f64))
        }
        "random" if args.len() >= 2 => {
            let low = int_arg(args[0], "random expects two Int arguments");
            let high = int_arg(args[1], "random expects two Int arguments");
            if low > high {
                trap("random minimum is greater than maximum");
            }
            let span = (high as u64).wrapping_sub(low as u64);
            if span == u64::MAX {
                VmValue::int(random64() as i64)
            } else {
                let bound = span + 1;
                let threshold = (0u64.wrapping_sub(bound)) % bound;
                let mut sample = random64();
                while sample < threshold {
                    sample = random64();
                }
                VmValue::int((low as u64).wrapping_add(sample % bound) as i64)
            }
        }
        _ => trap(&format!("unknown Math builtin: {name}")),
    }
}
