use super::*;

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
