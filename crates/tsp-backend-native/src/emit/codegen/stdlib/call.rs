//! Native codegen stdlib submodule.

use super::*;

impl<'a> Codegen<'a> {
    pub(in crate::emit) fn emit_stdlib_call(
        &mut self,
        op: &str,
        args: &[mir::MirExprId],
    ) -> String {
        match op {
            "Timer_sleep" => {
                let ms = self.std_word(args, 0, "0");
                let signal = self.std_word(args, 1, "0");
                return self.emit_std_i64(
                    "@tsp_timer_sleep",
                    &[format!("i64 {ms}"), format!("i64 {signal}")],
                );
            }
            "Timer_timeout" => {
                let ms = self.std_word(args, 0, "0");
                let second = self.std_word(args, 1, "0");
                return self.emit_std_i64(
                    "@tsp_timer_timeout",
                    &[format!("i64 {ms}"), format!("i64 {second}")],
                );
            }
            "Timer_interval" => {
                let ms = self.std_word(args, 0, "0");
                let signal = self.std_word(args, 1, "0");
                let class = self
                    .module
                    .classes
                    .iter()
                    .find(|class| class.name == "$TimerInterval")
                    .expect("the Timer interval class is registered before lowering");
                let class_id = class.class_id;
                let vtable = user_vtable_symbol(&class.name);
                return self.emit_std_i64(
                    "@tsp_timer_interval_new",
                    &[
                        format!("i64 {ms}"),
                        format!("i64 {signal}"),
                        format!("i64 {class_id}"),
                        format!("ptr {vtable}"),
                    ],
                );
            }
            _ => {}
        }
        for prefix in [
            "Int_Int8_",
            "Int_Int16_",
            "Int_Int32_",
            "Int_UInt8_",
            "Int_UInt16_",
            "Int_UInt32_",
            "Int_UInt64_",
        ] {
            if let Some(method) = op.strip_prefix(prefix) {
                if method == "getMinValue" || method == "getMaxValue" {
                    let (min, max) = match &op[..op.len() - method.len() - 1] {
                        "Int_Int8" => (-128, 127),
                        "Int_Int16" => (-32768, 32767),
                        "Int_Int32" => (-2147483648, 2147483647),
                        "Int_UInt8" => (0, 255),
                        "Int_UInt16" => (0, 65535),
                        "Int_UInt32" => (0, 4294967295),
                        "Int_UInt64" => (0, i64::MAX),
                        _ => unreachable!(),
                    };
                    return if method == "getMinValue" {
                        min.to_string()
                    } else {
                        max.to_string()
                    };
                }
                if method == "parse" {
                    let (min, max) = match &op[..op.len() - method.len() - 1] {
                        "Int_Int8" => (-128, 127),
                        "Int_Int16" => (-32768, 32767),
                        "Int_Int32" => (-2147483648, 2147483647),
                        "Int_UInt8" => (0, 255),
                        "Int_UInt16" => (0, 65535),
                        "Int_UInt32" => (0, 4294967295),
                        "Int_UInt64" => (0, i64::MAX),
                        _ => unreachable!(),
                    };
                    return self.emit_int_parse_promise(args, min, max);
                }
                return self.emit_stdlib_call(&format!("Int_{method}"), args);
            }
        }
        if let Some(method) = op.strip_prefix("Float_Float32_") {
            if matches!(
                method,
                "getEpsilon"
                    | "getMinValue"
                    | "getMaxValue"
                    | "getNaN"
                    | "getPositiveInfinity"
                    | "getNegativeInfinity"
            ) {
                let value = match method {
                    "getEpsilon" => f32::EPSILON as f64,
                    "getMinValue" => f32::from_bits(1) as f64,
                    "getMaxValue" => f32::MAX as f64,
                    "getNaN" => f32::NAN as f64,
                    "getPositiveInfinity" => f32::INFINITY as f64,
                    "getNegativeInfinity" => f32::NEG_INFINITY as f64,
                    _ => unreachable!(),
                };
                return (value.to_bits() as i64).to_string();
            }
            if method == "parse" {
                let text = self.std_word(args, 0, "0");
                let kind = args
                    .first()
                    .map(|id| self.expression_value_kind(*id))
                    .unwrap_or(MirValueKind::String);
                let text = if kind == MirValueKind::String || kind == MirValueKind::Unknown {
                    text
                } else {
                    self.emit_value_to_string(&text, kind)
                };
                let text_ptr = self.inttoptr(&text);
                return self.emit_parse_promise(
                    "@tsp_parse_float32_checked",
                    &[format!("ptr {text_ptr}")],
                    "@.tsp_invalid_float_str",
                );
            }
            return self.emit_stdlib_call(&format!("Float_{method}"), args);
        }
        // Static constants
        match op {
            "Float_getNaN" => return (f64::NAN.to_bits() as i64).to_string(),
            "Float_getPositiveInfinity" => return (f64::INFINITY.to_bits() as i64).to_string(),
            "Float_getNegativeInfinity" => return (f64::NEG_INFINITY.to_bits() as i64).to_string(),
            "Float_getEpsilon" => return (f64::EPSILON.to_bits() as i64).to_string(),
            "Float_getMaxValue" => return (f64::MAX.to_bits() as i64).to_string(),
            "Float_getMinValue" => return (f64::from_bits(1).to_bits() as i64).to_string(),
            "Int_getMinValue" => return i64::MIN.to_string(),
            "Int_getMaxValue" => return i64::MAX.to_string(),
            _ => {}
        }
        if let Some(sym) = op.strip_prefix("Symbol_") {
            let idx = match sym {
                "asyncIterator" => 0,
                "hasInstance" => 1,
                "isConcatSpreadable" => 2,
                "iterator" => 3,
                "match" => 4,
                "matchAll" => 5,
                "replace" => 6,
                "search" => 7,
                "species" => 8,
                "split" => 9,
                "toPrimitive" => 10,
                "toStringTag" => 11,
                "unscopables" => 12,
                _ => {
                    if sym == "toString" {
                        let recv = self.std_word(args, 0, "0");
                        let _rp = self.inttoptr(&recv);
                        return self
                            .emit_std_ptr("@tsp_symbol_to_string", &[format!("i64 {recv}")]);
                    } else if sym == "valueOf" {
                        return self.std_word(args, 0, "0");
                    } else if sym == "description" {
                        let recv = self.std_word(args, 0, "0");
                        let _ = self.inttoptr(&recv);
                        return self.emit_std_ptr("@tsp_symbol_desc", &[format!("i64 {recv}")]);
                    }
                    return "0".to_owned();
                }
            };
            return self.emit_std_i64(
                "@tsp_symbol_wellknown",
                &[format!("i64 {idx}"), "ptr null".to_owned()],
            );
        }
        if let Some(fname) = op.strip_prefix("Math_") {
            // `std/math` constant functions.
            let const_bits = |value: f64| (value.to_bits() as i64).to_string();
            match fname {
                "getEulerNumber" => return const_bits(std::f64::consts::E),
                "getPi" => return const_bits(std::f64::consts::PI),
                "getNaturalLogarithmOf2" => return const_bits(std::f64::consts::LN_2),
                "getNaturalLogarithmOf10" => return const_bits(std::f64::consts::LN_10),
                "getLogarithm2OfE" => return const_bits(std::f64::consts::LOG2_E),
                "getLogarithm10OfE" => return const_bits(std::f64::consts::LOG10_E),
                "getSquareRootOf2" => return const_bits(std::f64::consts::SQRT_2),
                "getSquareRootOfHalf" => return const_bits(std::f64::consts::FRAC_1_SQRT_2),
                _ => {}
            }
            if fname == "absolute_int" {
                let w = self.std_word(args, 0, "0");
                return self.emit_std_i64("@tsp_math_abs_int", &[format!("i64 {w}")]);
            }
            if fname == "absolute_float" {
                let w = self.std_word(args, 0, "0");
                let k = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Float);
                let d = self.std_to_double(&w, k);
                let r = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{r} = call double @fabs(double {d})"));
                return self.bitcast_double_to_i64(&r);
            }
            if fname == "sign_int" {
                let w = self.std_word(args, 0, "0");
                return self.emit_std_i64("@tsp_math_sign_int", &[format!("i64 {w}")]);
            }
            if fname == "sign_float" {
                let w = self.std_word(args, 0, "0");
                let k = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Float);
                let d = self.std_to_double(&w, k);
                let bits = self.bitcast_double_to_i64(&d);
                return self.emit_std_i64("@tsp_math_sign_float", &[format!("i64 {bits}")]);
            }
            if fname == "minimum_int" || fname == "maximum_int" {
                if args.is_empty() {
                    return "0".to_owned();
                }
                let is_min = fname == "minimum_int";
                let mut acc = self.std_word(args, 0, "0");
                for &arg in args.iter().skip(1) {
                    let w = self.emit_expression(arg);
                    let cmp = self.fn_ctx.fresh_reg();
                    let pred = if is_min { "slt" } else { "sgt" };
                    self.fn_ctx
                        .push_inst(&format!("{cmp} = icmp {pred} i64 {w}, {acc}"));
                    let nacc = self.fn_ctx.fresh_reg();
                    self.fn_ctx
                        .push_inst(&format!("{nacc} = select i1 {cmp}, i64 {w}, i64 {acc}"));
                    acc = nacc;
                }
                return acc;
            }
            if fname == "minimum_float" || fname == "maximum_float" {
                let is_min = fname == "minimum_float";
                if args.is_empty() {
                    let value = if is_min {
                        f64::INFINITY
                    } else {
                        f64::NEG_INFINITY
                    };
                    return (value.to_bits() as i64).to_string();
                }
                let first = args[0];
                let fw = self.emit_expression(first);
                let fk = self.expression_value_kind(first);
                let mut acc = self.std_to_double(&fw, fk);
                let intrinsic = if is_min {
                    "@llvm.minimum.f64"
                } else {
                    "@llvm.maximum.f64"
                };
                for &arg in args.iter().skip(1) {
                    let w = self.emit_expression(arg);
                    let k = self.expression_value_kind(arg);
                    let d = self.std_to_double(&w, k);
                    let nacc = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{nacc} = call double {intrinsic}(double {d}, double {acc})"
                    ));
                    acc = nacc;
                }
                return self.bitcast_double_to_i64(&acc);
            }
            if fname == "clamp_int" {
                let v = self.std_word(args, 0, "0");
                let lo = self.std_word(args, 1, "0");
                let hi = self.std_word(args, 2, "0");
                return self.emit_std_i64(
                    "@tsp_math_clamp_int",
                    &[format!("i64 {v}"), format!("i64 {lo}"), format!("i64 {hi}")],
                );
            }
            if fname == "clamp_float" {
                let mut call_args = Vec::new();
                for idx in 0..3 {
                    let w = self.std_word(args, idx, "0");
                    let k = args
                        .get(idx)
                        .map(|a| self.expression_value_kind(*a))
                        .unwrap_or(MirValueKind::Float);
                    let d = self.std_to_double(&w, k);
                    let bits = self.bitcast_double_to_i64(&d);
                    call_args.push(format!("i64 {bits}"));
                }
                return self.emit_std_i64("@tsp_math_clamp_float", &call_args);
            }
            if fname == "round" {
                let w = self.std_word(args, 0, "0");
                let k = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Float);
                let d = self.std_to_double(&w, k);
                let bits = self.bitcast_double_to_i64(&d);
                return self.emit_std_i64("@tsp_math_round", &[format!("i64 {bits}")]);
            }
            let unary_map: &[(&str, &str)] = &[
                ("ceiling", "@ceil"),
                ("floor", "@floor"),
                ("truncate", "@trunc"),
                ("squareRoot", "@sqrt"),
                ("cubeRoot", "@cbrt"),
                ("exponential", "@exp"),
                ("exponentialMinusOne", "@expm1"),
                ("naturalLogarithm", "@log"),
                ("naturalLogarithmOnePlus", "@log1p"),
                ("logarithm2", "@log2"),
                ("logarithm10", "@log10"),
                ("sine", "@sin"),
                ("cosine", "@cos"),
                ("tangent", "@tan"),
                ("arcSine", "@asin"),
                ("arcCosine", "@acos"),
                ("arcTangent", "@atan"),
                ("hyperbolicSine", "@sinh"),
                ("hyperbolicCosine", "@cosh"),
                ("hyperbolicTangent", "@tanh"),
                ("inverseHyperbolicSine", "@asinh"),
                ("inverseHyperbolicCosine", "@acosh"),
                ("inverseHyperbolicTangent", "@atanh"),
            ];
            if let Some(&(_, func)) = unary_map.iter().find(|(name, _)| *name == fname) {
                let w = self.std_word(args, 0, "0");
                let k = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Float);
                let d = self.std_to_double(&w, k);
                let r = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{r} = call double {func}(double {d})"));
                return self.bitcast_double_to_i64(&r);
            }
            if fname == "power" || fname == "arcTangent2" {
                let wa = self.std_word(args, 0, "0");
                let ka = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Float);
                let wb = self.std_word(args, 1, "0");
                let kb = args
                    .get(1)
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Float);
                let da = self.std_to_double(&wa, ka);
                let db = self.std_to_double(&wb, kb);
                let func = if fname == "power" { "@pow" } else { "@atan2" };
                let r = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{r} = call double {func}(double {da}, double {db})"
                ));
                return self.bitcast_double_to_i64(&r);
            }
            if fname == "hypotenuse" {
                if args.is_empty() {
                    return "0".to_owned();
                }
                let mut acc = "0.0".to_owned();
                for &arg in args {
                    let w = self.emit_expression(arg);
                    let k = self.expression_value_kind(arg);
                    let d = self.std_to_double(&w, k);
                    let nacc = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{nacc} = call double @hypot(double {acc}, double {d})"
                    ));
                    acc = nacc;
                }
                return self.bitcast_double_to_i64(&acc);
            }
            if fname == "sumPrecise" {
                let (shape, _) = self.parse_shape(args, 1);
                let arr_ptr = match shape[0] {
                    0 => self.emit_std_ptr("@tsp_array_empty", &[]),
                    2 => {
                        let src = self.emit_expression(args[0]);
                        let sp = self.inttoptr(&src);
                        let arr = self.emit_std_ptr("@tsp_string_to_array", &[format!("ptr {sp}")]);
                        self.inttoptr(&arr)
                    }
                    3 => {
                        let src = self.emit_expression(args[0]);
                        let sp = self.inttoptr(&src);
                        let arr = self.emit_std_ptr("@tsp_map_entries", &[format!("ptr {sp}")]);
                        self.inttoptr(&arr)
                    }
                    4 => {
                        let src = self.emit_expression(args[0]);
                        let sp = self.inttoptr(&src);
                        let arr = self.emit_std_ptr("@tsp_set_values", &[format!("ptr {sp}")]);
                        self.inttoptr(&arr)
                    }
                    5 => {
                        let islot = shape.get(1).copied().unwrap_or(-1);
                        let nslot = shape.get(2).copied().unwrap_or(0);
                        let src = self.emit_expression(args[0]);
                        let iter_word = if islot >= 0 {
                            self.emit_virtual_call_with_word(&src, islot as usize, &[])
                        } else {
                            src
                        };
                        self.emit_iterator_to_array(&iter_word, nslot)
                    }
                    _ => {
                        let src = self.emit_expression(args[0]);
                        self.inttoptr(&src)
                    }
                };
                return self.emit_std_i64("@tsp_math_sum_precise", &[format!("ptr {arr_ptr}")]);
            }
            if fname == "random_float" {
                return self.emit_std_i64("@tsp_math_rand_bits", &[]);
            }
            if fname == "random_int" {
                let lo = self.std_word(args, 0, "0");
                let hi = self.std_word(args, 1, "0");
                return self.emit_std_i64(
                    "@tsp_math_random_int",
                    &[format!("i64 {lo}"), format!("i64 {hi}")],
                );
            }
            return "0".to_owned();
        }

        match op {
            "Int_parse" => {
                let text = self.std_word(args, 0, "0");
                let kind = args
                    .first()
                    .map(|id| self.expression_value_kind(*id))
                    .unwrap_or(MirValueKind::String);
                let text = if kind == MirValueKind::String || kind == MirValueKind::Unknown {
                    text
                } else {
                    self.emit_value_to_string(&text, kind)
                };
                let radix = self.std_word(args, 1, "10");
                let text_ptr = self.inttoptr(&text);
                return self.emit_parse_promise(
                    "@tsp_parse_int_checked",
                    &[format!("ptr {text_ptr}"), format!("i64 {radix}")],
                    "@.tsp_invalid_int_str",
                );
            }
            "Float_parse" => {
                let text = self.std_word(args, 0, "0");
                let kind = args
                    .first()
                    .map(|id| self.expression_value_kind(*id))
                    .unwrap_or(MirValueKind::String);
                let text = if kind == MirValueKind::String || kind == MirValueKind::Unknown {
                    text
                } else {
                    self.emit_value_to_string(&text, kind)
                };
                let text_ptr = self.inttoptr(&text);
                return self.emit_parse_promise(
                    "@tsp_parse_float_checked",
                    &[format!("ptr {text_ptr}")],
                    "@.tsp_invalid_float_str",
                );
            }
            "RegExp_parse" => {
                let pattern = self.std_word(args, 0, "0");
                let flags = self.std_word(args, 1, "0");
                let pattern_ptr = self.inttoptr(&pattern);
                let flags_ptr = self.inttoptr(&flags);
                return self.emit_parse_promise(
                    "@tsp_regexp_parse_checked",
                    &[format!("ptr {pattern_ptr}"), format!("ptr {flags_ptr}")],
                    "@.tsp_invalid_regexp_str",
                );
            }
            "RegExp_escape" => {
                let text = self.std_word(args, 0, "0");
                let ptr = self.inttoptr(&text);
                return self.emit_std_ptr("@tsp_regexp_escape", &[format!("ptr {ptr}")]);
            }
            "Console_info" => {
                self.emit_console_call(args, "@tsp_console_info");
                return "0".to_owned();
            }
            "Console_warn" => {
                self.emit_console_call(args, "@tsp_console_warn");
                return "0".to_owned();
            }
            "Console_error" => {
                self.emit_console_call(args, "@tsp_console_error");
                return "0".to_owned();
            }
            "String" => {
                let w = self.std_word(args, 0, "0");
                let k = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::String);
                return match k {
                    MirValueKind::String => w,
                    MirValueKind::Unknown => {
                        self.emit_std_ptr("@tsp_render_unknown", &[format!("i64 {w}")])
                    }
                    MirValueKind::Int => {
                        self.emit_std_ptr("@tsp_int_to_string_heap", &[format!("i64 {w}")])
                    }
                    MirValueKind::Float => {
                        let d = self.bitcast_i64_to_double(&w);
                        self.emit_std_ptr("@tsp_float_to_string_heap", &[format!("double {d}")])
                    }
                    MirValueKind::Boolean => {
                        let is_t = self.is_nonzero(&w);
                        let p = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                            "{p} = select i1 {is_t}, ptr @.tsp_true_str, ptr @.tsp_false_str"
                        ));
                        self.ptrtoint(&p)
                    }
                    MirValueKind::Null => self.ptrtoint("@.tsp_null_str"),
                    MirValueKind::Undefined => self.ptrtoint("@.tsp_undefined_str"),
                    MirValueKind::Array => self.emit_value_to_string(&w, MirValueKind::Array),
                };
            }
            "Boolean" => {
                let w = self.std_word(args, 0, "0");
                let k = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Boolean);
                return match k {
                    MirValueKind::String | MirValueKind::Unknown => {
                        let p = self.inttoptr(&w);
                        let len = self.emit_std_i64("@tsp_strlen", &[format!("ptr {p}")]);
                        let nz = self.fn_ctx.fresh_reg();
                        self.fn_ctx
                            .push_inst(&format!("{nz} = icmp ne i64 {len}, 0"));
                        let r = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!("{r} = zext i1 {nz} to i64"));
                        r
                    }
                    MirValueKind::Float => {
                        let d = self.bitcast_i64_to_double(&w);
                        let nz = self.fn_ctx.fresh_reg();
                        self.fn_ctx
                            .push_inst(&format!("{nz} = fcmp one double {d}, 0.0"));
                        let r = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!("{r} = zext i1 {nz} to i64"));
                        r
                    }
                    MirValueKind::Null | MirValueKind::Undefined => "0".to_owned(),
                    MirValueKind::Boolean => w,
                    _ => {
                        let nz = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!("{nz} = icmp ne i64 {w}, 0"));
                        let r = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!("{r} = zext i1 {nz} to i64"));
                        r
                    }
                };
            }
            "Symbol" => {
                let desc = if let Some(id) = args.first() {
                    let w = self.emit_expression(*id);
                    let k = self.expression_value_kind(*id);
                    let s = self.emit_to_string(&w, k);
                    let p = self.inttoptr(&s);
                    format!("ptr {p}")
                } else {
                    "ptr null".to_owned()
                };
                return self.emit_std_i64("@tsp_symbol_new", &[desc]);
            }
            "Error" => {
                let msg = if let Some(id) = args.first() {
                    let w = self.emit_expression(*id);
                    let k = self.expression_value_kind(*id);
                    if k == MirValueKind::String || k == MirValueKind::Unknown {
                        let p = self.inttoptr(&w);
                        format!("ptr {p}")
                    } else {
                        let s = self.emit_value_to_string(&w, k);
                        let p = self.inttoptr(&s);
                        format!("ptr {p}")
                    }
                } else {
                    "ptr @.tsp_empty_str".to_owned()
                };
                let cause = if args.get(1).is_some() {
                    self.std_word(args, 1, "0")
                } else {
                    "0".to_owned()
                };
                return self.emit_std_i64("@tsp_error_new", &[msg, format!("i64 {cause}")]);
            }
            "Map" | "Set" => {
                return self.emit_collection_ctor(op == "Map", args);
            }
            "Error_message" => {
                let recv = self.std_word(args, 0, "0");
                return self.emit_std_ptr("@tsp_error_message", &[format!("i64 {recv}")]);
            }
            "Map_groupBy" => {
                return self.emit_map_group_by(args);
            }
            "Iterator_from" => {
                let source = self.std_word(args, 0, "0");
                let (shape, _) = self.parse_shape(args, 1);
                let words: Vec<String> = shape.iter().map(|word| word.to_string()).collect();
                let desc = self.emit_word_ptr(&words);
                return self.emit_std_i64(
                    "@tsp_iterator_from",
                    &[format!("i64 {source}"), format!("ptr {desc}")],
                );
            }
            "Iterator_concat" => {
                let count = args
                    .first()
                    .and_then(|&arg| self.literal_int(arg))
                    .unwrap_or(0);
                let mut index = 1usize;
                let mut values: Vec<String> = Vec::new();
                let mut descs: Vec<String> = Vec::new();
                for _ in 0..count {
                    let source = self.std_word(args, index, "0");
                    index += 1;
                    values.push(source);
                    for offset in 0..6 {
                        let word = args
                            .get(index + offset)
                            .and_then(|&arg| self.literal_int(arg))
                            .unwrap_or(0);
                        descs.push(word.to_string());
                    }
                    index += 6;
                }
                let values_ptr = self.emit_word_ptr(&values);
                let descs_ptr = self.emit_word_ptr(&descs);
                return self.emit_std_i64(
                    "@tsp_iterator_concat",
                    &[
                        format!("i64 {count}"),
                        format!("ptr {values_ptr}"),
                        format!("ptr {descs_ptr}"),
                    ],
                );
            }
            "Object_is" => {
                let aw = self.std_word(args, 0, "0");
                let bw = self.std_word(args, 1, "0");
                let ak = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Unknown);
                let bk = args
                    .get(1)
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Unknown);
                if ak == MirValueKind::Float && bk == MirValueKind::Float {
                    return self.emit_std_i64(
                        "@tsp_object_is_float",
                        &[format!("i64 {aw}"), format!("i64 {bw}")],
                    );
                }
                if ak == MirValueKind::String && bk == MirValueKind::String {
                    return self.emit_string_compare("==", &aw, &bw);
                }
                let eq = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{eq} = icmp eq i64 {aw}, {bw}"));
                let r = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!("{r} = zext i1 {eq} to i64"));
                return r;
            }
            "Array_from" => {
                let (shape, _) = self.parse_shape(args, 2);
                let async_hint = args
                    .get(shape.len() + 2)
                    .and_then(|&arg| self.literal_int(arg))
                    .unwrap_or(0);
                let has_mapper = args
                    .get(1)
                    .copied()
                    .map(|arg| {
                        !matches!(
                            self.expression_value_kind(arg),
                            MirValueKind::Undefined | MirValueKind::Null
                        )
                    })
                    .unwrap_or(false);
                let mapper_word = if has_mapper {
                    self.std_word(args, 1, "0")
                } else {
                    "0".to_owned()
                };
                let has_word = if has_mapper { "1" } else { "0" };
                let async_word = if async_hint != 0 { "1" } else { "0" };
                let array_helper = |this: &mut Self, arr_ptr: &str| {
                    this.emit_std_i64(
                        "@tsp_array_from_sync_array",
                        &[
                            format!("ptr {arr_ptr}"),
                            format!("i64 {mapper_word}"),
                            format!("i64 {has_word}"),
                            format!("i64 {async_word}"),
                        ],
                    )
                };
                match shape[0] {
                    0 => {
                        let empty = self.emit_std_ptr("@tsp_array_empty", &[]);
                        if async_hint != 0 {
                            return self
                                .emit_std_i64("@tsp_promise_resolve", &[format!("i64 {empty}")]);
                        }
                        return empty;
                    }
                    2 => {
                        let src = self.emit_expression(args[0]);
                        let sp = self.inttoptr(&src);
                        let arr = self.emit_std_ptr("@tsp_string_to_array", &[format!("ptr {sp}")]);
                        let ap = self.inttoptr(&arr);
                        return array_helper(self, &ap);
                    }
                    3 => {
                        let src = self.emit_expression(args[0]);
                        let sp = self.inttoptr(&src);
                        let arr = self.emit_std_ptr("@tsp_map_entries", &[format!("ptr {sp}")]);
                        let ap = self.inttoptr(&arr);
                        return array_helper(self, &ap);
                    }
                    4 => {
                        let src = self.emit_expression(args[0]);
                        let sp = self.inttoptr(&src);
                        let arr = self.emit_std_ptr("@tsp_set_values", &[format!("ptr {sp}")]);
                        let ap = self.inttoptr(&arr);
                        return array_helper(self, &ap);
                    }
                    5 => {
                        let islot = shape.get(1).copied().unwrap_or(-1);
                        let nslot = shape.get(2).copied().unwrap_or(0);
                        let src = self.emit_expression(args[0]);
                        let iter_word = if islot >= 0 {
                            self.emit_virtual_call_with_word(&src, islot as usize, &[])
                        } else {
                            src
                        };
                        return self.emit_std_i64(
                            "@tsp_array_from_iter",
                            &[
                                format!("i64 {iter_word}"),
                                format!("i64 {nslot}"),
                                format!("i64 {mapper_word}"),
                                format!("i64 {has_word}"),
                                format!("i64 {async_hint}"),
                            ],
                        );
                    }
                    _ => {
                        let src = self.emit_expression(args[0]);
                        let class_name = self
                            .module
                            .expression_class_names
                            .get(args[0].index())
                            .cloned()
                            .flatten();
                        let indexed = class_name.and_then(|cls| {
                            let layout = self
                                .module
                                .classes
                                .iter()
                                .find(|candidate| candidate.name == cls)?;
                            let get_name = format!("{cls}$get");
                            let get_slot =
                                layout.vtable_methods.iter().position(|n| *n == get_name)?;
                            let length_get_name = format!("{cls}$get$length");
                            let length_get_slot = layout
                                .vtable_methods
                                .iter()
                                .position(|n| *n == length_get_name);
                            let length_field_slot = layout
                                .field_layout
                                .iter()
                                .find(|(name, _, _, _)| name == "length")
                                .map(|(_, slot, _, _)| 2 + *slot);
                            if length_get_slot.is_none() && length_field_slot.is_none() {
                                return None;
                            }
                            Some((cls, get_slot, length_get_slot, length_field_slot))
                        });
                        if let Some((_cls, get_slot, length_get_slot, length_field_slot)) = indexed
                        {
                            let src_ptr = self.inttoptr(&src);
                            let vt_field = self.fn_ctx.fresh_reg();
                            self.fn_ctx.push_inst(&format!(
                                "{vt_field} = getelementptr inbounds i64, ptr {src_ptr}, i64 1"
                            ));
                            let vtable = self.fn_ctx.fresh_reg();
                            self.fn_ctx
                                .push_inst(&format!("{vtable} = load ptr, ptr {vt_field}"));
                            let get_slot_ptr = self.fn_ctx.fresh_reg();
                            self.fn_ctx.push_inst(&format!(
                                "{get_slot_ptr} = getelementptr inbounds ptr, ptr {vtable}, i64 {get_slot}"
                            ));
                            let get_thunk = self.load_ptr(&get_slot_ptr);
                            let (mode, length_thunk, length_off) = if let Some(length_slot) =
                                length_get_slot
                            {
                                let length_slot_ptr = self.fn_ctx.fresh_reg();
                                self.fn_ctx.push_inst(&format!(
                                        "{length_slot_ptr} = getelementptr inbounds ptr, ptr {vtable}, i64 {length_slot}"
                                    ));
                                let thunk = self.load_ptr(&length_slot_ptr);
                                ("2", format!("ptr {thunk}"), "0".to_owned())
                            } else {
                                (
                                    "3",
                                    "ptr null".to_owned(),
                                    length_field_slot.unwrap_or(0).to_string(),
                                )
                            };
                            return self.emit_std_i64(
                                "@tsp_array_from_indexed",
                                &[
                                    format!("ptr {src_ptr}"),
                                    format!("i64 {mode}"),
                                    length_thunk,
                                    format!("i64 {length_off}"),
                                    format!("ptr {get_thunk}"),
                                    format!("i64 {mapper_word}"),
                                    format!("i64 {has_word}"),
                                    format!("i64 {async_word}"),
                                ],
                            );
                        }
                        let ap = self.inttoptr(&src);
                        return array_helper(self, &ap);
                    }
                }
            }
            "Json_parse" => {
                let text = self.std_word(args, 0, "0");
                return self.emit_std_i64("@tsp_json_parse", &[format!("i64 {text}")]);
            }
            "Json_stringify" => {
                let value = self.std_word(args, 0, "0");
                let indent = self.std_word(args, 1, "0");
                return self.emit_std_i64(
                    "@tsp_json_stringify",
                    &[format!("i64 {value}"), format!("i64 {indent}")],
                );
            }
            "Base64_encode" => {
                let bytes = self.std_word(args, 0, "0");
                let alphabet = self.std_word(args, 1, "0");
                return self.emit_std_ptr(
                    "@tsp_base64_encode",
                    &[format!("i64 {bytes}"), format!("i64 {alphabet}")],
                );
            }
            "Base64_decode" => {
                let text = self.std_word(args, 0, "0");
                let alphabet = self.std_word(args, 1, "0");
                return self.emit_std_i64(
                    "@tsp_base64_decode",
                    &[format!("i64 {text}"), format!("i64 {alphabet}")],
                );
            }
            "TextEncoding_encode" => {
                let text = self.std_word(args, 0, "0");
                let encoding = self.std_word(args, 1, "0");
                return self.emit_std_ptr(
                    "@tsp_text_utf8_encode",
                    &[format!("i64 {text}"), format!("i64 {encoding}")],
                );
            }
            "TextEncoding_decode" => {
                let bytes = self.std_word(args, 0, "0");
                let encoding = self.std_word(args, 1, "0");
                return self.emit_std_i64(
                    "@tsp_text_utf8_decode",
                    &[format!("i64 {bytes}"), format!("i64 {encoding}")],
                );
            }
            "String_fromCharCode" => {
                let values = self.emit_array_literal(args);
                let values_ptr = self.inttoptr(&values);
                return self.emit_std_ptr(
                    "@tsp_string_from_char_codes",
                    &[format!("ptr {values_ptr}")],
                );
            }
            "String_fromCodePoint" => {
                let mut acc = self.ptrtoint("@.tsp_empty_str");
                for &arg in args {
                    let value = self.emit_expression(arg);
                    let code_point =
                        self.emit_std_ptr("@tsp_string_from_code_point", &[format!("i64 {value}")]);
                    acc = self.emit_string_concat(&acc, &code_point);
                }
                return acc;
            }
            "String_raw" => {
                let Some(&template) = args.first() else {
                    return self.ptrtoint("@.tsp_empty_str");
                };
                let Some(template_class) = self
                    .module
                    .expression_class_names
                    .get(template.index())
                    .cloned()
                    .flatten()
                else {
                    self.unsupported("String.raw 的模板对象");
                    return self.ptrtoint("@.tsp_empty_str");
                };
                let Some(layout) = self
                    .module
                    .classes
                    .iter()
                    .find(|class| class.name == template_class)
                else {
                    self.unsupported("String.raw 的模板对象");
                    return self.ptrtoint("@.tsp_empty_str");
                };
                let template_word = self.emit_expression(template);
                let (raw_word, raw_kind, raw_class) =
                    if let Some((_, raw_slot, raw_kind, raw_class)) = layout
                        .field_layout
                        .iter()
                        .find(|(name, _, _, _)| name == "raw")
                    {
                        let template_ptr = self.inttoptr(&template_word);
                        let raw_slot_ptr = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                        "{raw_slot_ptr} = getelementptr inbounds i64, ptr {template_ptr}, i64 {}",
                        2 + raw_slot
                    ));
                        (self.load_i64(&raw_slot_ptr), *raw_kind, raw_class.clone())
                    } else {
                        let getter_name = format!("{template_class}$get$raw");
                        let Some(raw_slot) = layout
                            .vtable_methods
                            .iter()
                            .position(|name| name == &getter_name)
                        else {
                            self.unsupported("String.raw 的模板对象缺少 raw 字段");
                            return self.ptrtoint("@.tsp_empty_str");
                        };
                        (
                            self.emit_virtual_call_with_word(&template_word, raw_slot, &[]),
                            self.module
                                .function_return_kinds
                                .get(&getter_name)
                                .copied()
                                .unwrap_or(MirValueKind::Unknown),
                            self.module
                                .function_return_classes
                                .get(&getter_name)
                                .cloned(),
                        )
                    };
                let raw_ptr = self.inttoptr(&raw_word);
                let (raw_mode, length_thunk, get_thunk) = if raw_kind == MirValueKind::Array {
                    ("1".to_owned(), "null".to_owned(), "null".to_owned())
                } else if let Some(raw_class) = raw_class {
                    let Some(raw_layout) = self
                        .module
                        .classes
                        .iter()
                        .find(|class| class.name == raw_class)
                    else {
                        self.unsupported("String.raw 的 raw 源类型");
                        return self.ptrtoint("@.tsp_empty_str");
                    };
                    let length_name = format!("{raw_class}$get$length");
                    let Some(length_slot) = raw_layout
                        .vtable_methods
                        .iter()
                        .position(|name| name == &length_name)
                    else {
                        self.unsupported("String.raw 的 raw 源缺少 length");
                        return self.ptrtoint("@.tsp_empty_str");
                    };
                    let get_name = format!("{raw_class}$get");
                    let Some(get_slot) = raw_layout
                        .vtable_methods
                        .iter()
                        .position(|name| name == &get_name)
                    else {
                        self.unsupported("String.raw 的 raw 源缺少 get");
                        return self.ptrtoint("@.tsp_empty_str");
                    };
                    let vtable_slot = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{vtable_slot} = getelementptr inbounds i64, ptr {raw_ptr}, i64 1"
                    ));
                    let vtable = self.load_ptr(&vtable_slot);
                    let length_slot_ptr = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{length_slot_ptr} = getelementptr inbounds ptr, ptr {vtable}, i64 {length_slot}"
                    ));
                    let length_thunk = self.load_ptr(&length_slot_ptr);
                    let get_slot_ptr = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{get_slot_ptr} = getelementptr inbounds ptr, ptr {vtable}, i64 {get_slot}"
                    ));
                    let get_thunk = self.load_ptr(&get_slot_ptr);
                    ("0".to_owned(), length_thunk, get_thunk)
                } else {
                    self.unsupported("String.raw 的 raw 源类型");
                    return self.ptrtoint("@.tsp_empty_str");
                };

                let substitutions = args[1..]
                    .iter()
                    .map(|&arg| {
                        let value = self.emit_expression(arg);
                        self.emit_value_to_string(&value, self.expression_value_kind(arg))
                    })
                    .collect::<Vec<_>>();
                let substitutions_word = self.emit_word_array(&substitutions);
                let substitutions_ptr = self.inttoptr(&substitutions_word);
                return self.emit_std_ptr(
                    "@tsp_string_raw",
                    &[
                        format!("ptr {raw_ptr}"),
                        format!("i64 {raw_mode}"),
                        format!("ptr {length_thunk}"),
                        format!("ptr {get_thunk}"),
                        format!("ptr {substitutions_ptr}"),
                    ],
                );
            }
            _ => {}
        }
        match op {
            "Date_now" => return self.emit_std_i64("@tsp_date_now", &[]),
            "Date_utc" => return self.emit_std_i64("@tsp_date_utc", &[]),
            "Date_timestamp" => return self.emit_std_i64("@tsp_time_now_ms", &[]),
            "Date_fromTimestamp" => {
                let timestamp = self.std_word(args, 0, "0");
                return self
                    .emit_std_i64("@tsp_date_from_timestamp", &[format!("i64 {timestamp}")]);
            }
            "Date_parse" => {
                let text = self.std_word(args, 0, "0");
                return self.emit_std_i64("@tsp_date_parse", &[format!("i64 {text}")]);
            }
            "Date_create" => {
                let year = self.std_word(args, 0, "0");
                let month = self.std_word(args, 1, "0");
                let day = self.std_word(args, 2, "0");
                let hour = self.std_word(args, 3, "0");
                let minute = self.std_word(args, 4, "0");
                let second = self.std_word(args, 5, "0");
                let millisecond = self.std_word(args, 6, "0");
                let has_offset = args
                    .get(7)
                    .is_some_and(|id| self.expression_value_kind(*id) != MirValueKind::Undefined);
                let offset = if has_offset {
                    self.std_word(args, 7, "0")
                } else {
                    "0".to_owned()
                };
                return self.emit_std_i64(
                    "@tsp_date_create",
                    &[
                        format!("i64 {year}"),
                        format!("i64 {month}"),
                        format!("i64 {day}"),
                        format!("i64 {hour}"),
                        format!("i64 {minute}"),
                        format!("i64 {second}"),
                        format!("i64 {millisecond}"),
                        format!("i64 {}", i64::from(has_offset)),
                        format!("i64 {offset}"),
                    ],
                );
            }
            _ => {}
        }
        // Instance methods: split receiver name and method
        if let Some((recv_kind, method)) = op.split_once('_') {
            return self.emit_stdlib_instance(recv_kind, method, args);
        }
        "0".to_owned()
    }
}
