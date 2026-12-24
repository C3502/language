//! MIR expression lowering: stdlib.

use super::*;

impl MirBuilder {
    /// Hands out a fresh `$match_subject_{n}` local name for a match subject.
    /// The suffix comes from the same monotonic counter that names
    /// destructuring sources, so nested matches never reuse a slot.
    pub(in crate::mir::model::lowering) fn mark_stdlib(&mut self, id: MirExprId, kind: StdKind) {
        self.stdlib_expr_kinds.insert(id.0, kind);
    }

    pub(in crate::mir::model::lowering) fn stdlib_path(
        &self,
        expr: &ast::Expression,
    ) -> Option<String> {
        match &expr.kind {
            ast::ExpressionKind::Identifier(id) => {
                if self.stdlib_namespaces.contains_key(&id.name) {
                    return Some("ns".to_owned());
                }
                if let Some(alias) = self.stdlib_aliases.get(&id.name) {
                    return Some(alias.clone());
                }
                if is_stdlib_ambient(&id.name) {
                    return Some(id.name.clone());
                }
                None
            }
            ast::ExpressionKind::Member {
                object,
                property,
                optional: false,
            } => {
                let base = self.stdlib_path(object)?;
                if base == "ns" {
                    Some(property.name.clone())
                } else {
                    Some(format!("{base}.{}", property.name))
                }
            }
            _ => None,
        }
    }

    pub(in crate::mir::model::lowering) fn lower_stdlib_args(
        &mut self,
        arguments: &[ast::CallArgument],
    ) -> Option<Vec<MirExprId>> {
        let mut out = Vec::with_capacity(arguments.len());
        for arg in arguments {
            match arg {
                ast::CallArgument::Expression(e) => out.push(self.lower_expression(e)),
                ast::CallArgument::Spread(_) => return None,
            }
        }
        Some(out)
    }

    pub(in crate::mir::model::lowering) fn stdlib_constructor_kind(name: &str) -> Option<StdKind> {
        match name {
            "Map" => Some(StdKind::Map),
            "Set" => Some(StdKind::Set),
            "Error" => Some(StdKind::Error),
            "Symbol" => Some(StdKind::Symbol),
            _ => None,
        }
    }

    /// Names exported at the top level of `std/math`.
    pub(in crate::mir::model::lowering) fn is_math_export(name: &str) -> bool {
        matches!(
            name,
            "getEulerNumber"
                | "getPi"
                | "getNaturalLogarithmOf2"
                | "getNaturalLogarithmOf10"
                | "getLogarithm2OfE"
                | "getLogarithm10OfE"
                | "getSquareRootOf2"
                | "getSquareRootOfHalf"
                | "absolute"
                | "sign"
                | "minimum"
                | "maximum"
                | "clamp"
                | "ceiling"
                | "floor"
                | "round"
                | "truncate"
                | "power"
                | "squareRoot"
                | "cubeRoot"
                | "hypotenuse"
                | "sumPrecise"
                | "exponential"
                | "exponentialMinusOne"
                | "naturalLogarithm"
                | "naturalLogarithmOnePlus"
                | "logarithm2"
                | "logarithm10"
                | "sine"
                | "cosine"
                | "tangent"
                | "arcSine"
                | "arcCosine"
                | "arcTangent"
                | "arcTangent2"
                | "hyperbolicSine"
                | "hyperbolicCosine"
                | "hyperbolicTangent"
                | "inverseHyperbolicSine"
                | "inverseHyperbolicCosine"
                | "inverseHyperbolicTangent"
                | "random"
        )
    }

    fn args_all_int(&self, args: &[MirExprId]) -> bool {
        !args.is_empty()
            && args
                .iter()
                .all(|&arg| self.infer_expr_value_kind(arg) == MirValueKind::Int)
    }

    pub(in crate::mir::model::lowering) fn stdlib_make_call(
        &mut self,
        op: String,
        args: Vec<MirExprId>,
        kind: MirValueKind,
        stdkind: Option<StdKind>,
    ) -> MirExprId {
        let callee = self.expression_id(MirExpression::Local {
            name: format!("$std:{op}"),
        });
        let id = self.expression_id_with_meta(MirExpression::Call { callee, args }, kind, None);
        if let Some(sk) = stdkind {
            self.mark_stdlib(id, sk);
        }
        id
    }

    pub(in crate::mir::model::lowering) fn lower_stdlib_member(
        &mut self,
        expression: &ast::Expression,
        object: &ast::Expression,
        property: &str,
    ) -> Option<MirExprId> {
        if matches!(object.kind, ast::ExpressionKind::Super) {
            return None;
        }
        if let Some(path) = self.stdlib_path(expression) {
            let const_value = match path.as_str() {
                "Base64.Alphabet.Standard" | "TextEncoding.Utf8" => Some(0),
                "Base64.Alphabet.UrlSafe" => Some(1),
                _ => None,
            };
            if let Some(value) = const_value {
                return Some(self.expression_id(MirExpression::Literal(MirLiteral::Int(value))));
            }
            let op = match path.as_str() {
                "Float.getEpsilon"
                | "Float.getMinValue"
                | "Float.getMaxValue"
                | "Float.getNaN"
                | "Float.getPositiveInfinity"
                | "Float.getNegativeInfinity" => {
                    Some((path.replace('.', "_"), MirValueKind::Float, None))
                }
                _ => None,
            };
            if let Some((op, kind, sk)) = op {
                return Some(self.stdlib_make_call(op, Vec::new(), kind, sk));
            }
            if path.starts_with("Symbol.") {
                let op = format!("Symbol_{}", property);
                return Some(self.stdlib_make_call(
                    op,
                    Vec::new(),
                    MirValueKind::Unknown,
                    Some(StdKind::Symbol),
                ));
            }
        }
        let obj = self.lower_expression(object);
        if self.expr_class_name(obj).is_some() {
            return None;
        }
        if property == "message"
            && matches!(
                self.infer_expr_value_kind(obj),
                MirValueKind::Unknown | MirValueKind::Null | MirValueKind::Undefined
            )
        {
            let id = self.stdlib_make_call(
                "Error_message".to_owned(),
                vec![obj],
                MirValueKind::String,
                None,
            );
            return Some(id);
        }
        if let Some(sk) = self.stdlib_expr_kinds.get(&obj.0).copied() {
            if let Some((op, kind, res_std)) = Self::std_member_op(sk, property) {
                return Some(self.stdlib_make_call(op.to_owned(), vec![obj], kind, res_std));
            }
        }
        None
    }

    pub(in crate::mir::model::lowering) fn std_member_op(
        sk: StdKind,
        property: &str,
    ) -> Option<(&'static str, MirValueKind, Option<StdKind>)> {
        let op = match (sk, property) {
            (StdKind::Map, "size") => ("Map_size", MirValueKind::Int, None),
            (StdKind::Set, "size") => ("Set_size", MirValueKind::Int, None),
            (StdKind::Error, "message") => ("Error_message", MirValueKind::String, None),
            (StdKind::Error, "name") => ("Error_name", MirValueKind::String, None),
            (StdKind::Error, "cause") => {
                ("Error_cause", MirValueKind::Unknown, Some(StdKind::Error))
            }
            (StdKind::Error, "stack") => ("Error_stack", MirValueKind::Unknown, None),
            (StdKind::Symbol, "description") => ("Symbol_description", MirValueKind::String, None),
            _ => return None,
        };
        Some(op)
    }

    pub(in crate::mir::model::lowering) fn lower_stdlib_call(
        &mut self,
        callee: &ast::Expression,
        arguments: &[ast::CallArgument],
        trailing_present: bool,
        optional: bool,
    ) -> Option<MirExprId> {
        if optional || trailing_present {
            return None;
        }
        let path = self.stdlib_path(callee).unwrap_or_default();
        if path == "ns" {
            return None;
        }
        // Constructors and global conversions.
        if matches!(
            path.as_str(),
            "String" | "Int" | "Float" | "Boolean" | "Symbol" | "Error" | "Map" | "Set"
        ) || Self::stdlib_constructor_kind(&path).is_some()
        {
            let args = self.lower_stdlib_args(arguments)?;
            let kind = match path.as_str() {
                "String" => MirValueKind::String,
                "Boolean" => MirValueKind::Boolean,
                _ => MirValueKind::Unknown,
            };
            let stdkind = Self::stdlib_constructor_kind(&path);
            return Some(self.stdlib_make_call(path, args, kind, stdkind));
        }
        // `std/math` top-level exports (direct and namespace imports both
        // resolve to a single unqualified function name).
        if !path.contains('.') && Self::is_math_export(&path) {
            let mut args = self.lower_stdlib_args(arguments)?;
            let all_int = self.args_all_int(&args);
            let first_int = args
                .first()
                .is_some_and(|&arg| self.infer_expr_value_kind(arg) == MirValueKind::Int);
            let (op, kind) = match path.as_str() {
                "absolute" | "sign" => (
                    format!("Math_{path}_{}", if first_int { "int" } else { "float" }),
                    if first_int {
                        MirValueKind::Int
                    } else {
                        MirValueKind::Float
                    },
                ),
                "minimum" | "maximum" => (
                    format!("Math_{path}_{}", if all_int { "int" } else { "float" }),
                    if all_int {
                        MirValueKind::Int
                    } else {
                        MirValueKind::Float
                    },
                ),
                "clamp" => {
                    let is_int = args.len() >= 3 && all_int;
                    (
                        format!("Math_clamp_{}", if is_int { "int" } else { "float" }),
                        if is_int {
                            MirValueKind::Int
                        } else {
                            MirValueKind::Float
                        },
                    )
                }
                "random" => {
                    let is_int = !args.is_empty();
                    (
                        format!("Math_random_{}", if is_int { "int" } else { "float" }),
                        if is_int {
                            MirValueKind::Int
                        } else {
                            MirValueKind::Float
                        },
                    )
                }
                other => (format!("Math_{other}"), MirValueKind::Float),
            };
            if path == "sumPrecise" {
                let shape = self.iterable_shape_words(args.first().copied());
                for word in shape {
                    let literal = self.expression_id(MirExpression::Literal(MirLiteral::Int(word)));
                    args.push(literal);
                }
            }
            return Some(self.stdlib_make_call(op, args, kind, None));
        }
        // Static namespace calls.
        if let Some((root, _rest)) = path.split_once('.') {
            let is_static = matches!(
                root,
                "Json"
                    | "Console"
                    | "Base64"
                    | "TextEncoding"
                    | "Int"
                    | "Float"
                    | "RegExp"
                    | "Object"
                    | "Array"
                    | "Map"
                    | "Set"
                    | "Iterator"
                    | "String"
                    | "Symbol"
                    | "Boolean"
                    | "Process"
                    | "Date"
            );
            if is_static {
                let mut args = self.lower_stdlib_args(arguments)?;
                let op = path.replace('.', "_");
                if op == "Iterator_from" {
                    let shape = self.iterable_shape_words(args.first().copied());
                    for word in shape {
                        let literal =
                            self.expression_id(MirExpression::Literal(MirLiteral::Int(word)));
                        args.push(literal);
                    }
                }
                if op == "Iterator_concat" {
                    // Layout: `[count, source0, shape0(6), source1, shape1(6), ...]`
                    // so emission can recover the source boundaries unambiguously.
                    let sources = std::mem::take(&mut args);
                    let count = sources.len() as i64;
                    let count_literal =
                        self.expression_id(MirExpression::Literal(MirLiteral::Int(count)));
                    args.push(count_literal);
                    for source in sources {
                        args.push(source);
                        let mut shape = self.iterable_shape_words(Some(source));
                        shape.resize(6, 0);
                        for word in shape {
                            let literal =
                                self.expression_id(MirExpression::Literal(MirLiteral::Int(word)));
                            args.push(literal);
                        }
                    }
                }
                if op == "Array_from" {
                    // Normalize to `[items, mapper]` so the shape words always
                    // start at index two for emission.
                    if args.len() < 2 {
                        let undefined =
                            self.expression_id(MirExpression::Literal(MirLiteral::Undefined));
                        args.push(undefined);
                    }
                    let mapper = args.get(1).copied();
                    let shape = self.iterable_shape_words(args.first().copied());
                    for word in shape {
                        let literal =
                            self.expression_id(MirExpression::Literal(MirLiteral::Int(word)));
                        args.push(literal);
                    }
                    let async_hint = self.array_from_is_async(args.first().copied(), mapper);
                    let hint = self.expression_id(MirExpression::Literal(MirLiteral::Int(
                        if async_hint { 1 } else { 0 },
                    )));
                    args.push(hint);
                }
                if op == "Map_groupBy" {
                    let shape = self.iterable_shape_words(args.first().copied());
                    for word in shape {
                        let literal =
                            self.expression_id(MirExpression::Literal(MirLiteral::Int(word)));
                        args.push(literal);
                    }
                    // The group keys are produced by the callback, so the
                    // stored key kind is inferred from the callback result
                    // when it is statically known.
                    let key_kind = args
                        .get(1)
                        .copied()
                        .map(|callback| self.closure_return_kind(callback))
                        .unwrap_or(MirValueKind::Unknown);
                    let code = match key_kind {
                        MirValueKind::String => 2,
                        MirValueKind::Float => 3,
                        _ => 1,
                    };
                    let literal = self.expression_id(MirExpression::Literal(MirLiteral::Int(code)));
                    args.push(literal);
                }
                let (kind, stdkind) = match op.as_str() {
                    "Process_getCurrentProcess" => (MirValueKind::Unknown, Some(StdKind::Process)),
                    "Base64_encode" => (MirValueKind::String, None),
                    "TextEncoding_encode" => (MirValueKind::Array, None),
                    "Date_now" | "Date_utc" | "Date_fromTimestamp" | "Date_parse"
                    | "Date_create" => (MirValueKind::Unknown, Some(StdKind::Date)),
                    "Date_timestamp" => (MirValueKind::Int, None),
                    "Object_is" => (MirValueKind::Boolean, None),
                    "String_fromCharCode" | "String_fromCodePoint" | "String_raw" => {
                        (MirValueKind::String, None)
                    }
                    "Json_parse" => (MirValueKind::Unknown, None),
                    "Json_stringify" => (MirValueKind::String, None),
                    "Array_from" => (MirValueKind::Array, None),
                    "Iterator_from" | "Iterator_concat" => {
                        (MirValueKind::Unknown, Some(StdKind::IteratorObject))
                    }
                    "Map_groupBy" => (MirValueKind::Unknown, Some(StdKind::Map)),
                    "Int_getMinValue" | "Int_getMaxValue" => (MirValueKind::Int, None),
                    "Int_Int8_getMinValue"
                    | "Int_Int8_getMaxValue"
                    | "Int_Int16_getMinValue"
                    | "Int_Int16_getMaxValue"
                    | "Int_Int32_getMinValue"
                    | "Int_Int32_getMaxValue"
                    | "Int_UInt8_getMinValue"
                    | "Int_UInt8_getMaxValue"
                    | "Int_UInt16_getMinValue"
                    | "Int_UInt16_getMaxValue"
                    | "Int_UInt32_getMinValue"
                    | "Int_UInt32_getMaxValue"
                    | "Int_UInt64_getMinValue"
                    | "Int_UInt64_getMaxValue" => (MirValueKind::Int, None),
                    "Int_parse" => (MirValueKind::Unknown, None),
                    "Int_Int8_parse" | "Int_Int16_parse" | "Int_Int32_parse"
                    | "Int_UInt8_parse" | "Int_UInt16_parse" | "Int_UInt32_parse"
                    | "Int_UInt64_parse" => (MirValueKind::Unknown, None),
                    "Float_getEpsilon"
                    | "Float_getMinValue"
                    | "Float_getMaxValue"
                    | "Float_getNaN"
                    | "Float_getPositiveInfinity"
                    | "Float_getNegativeInfinity" => (MirValueKind::Float, None),
                    "Float_parse" => (MirValueKind::Unknown, None),
                    "Float_Float32_parse" => (MirValueKind::Unknown, None),
                    "RegExp_parse" => (MirValueKind::Unknown, Some(StdKind::RegExp)),
                    "RegExp_escape" => (MirValueKind::String, None),
                    _ => (MirValueKind::Unknown, None),
                };
                let kind = if op == "String_fromCharCode" || op == "String_fromCodePoint" {
                    MirValueKind::String
                } else {
                    kind
                };
                let is_iterator_ctor = matches!(op.as_str(), "Iterator_from" | "Iterator_concat");
                let call = self.stdlib_make_call(op, args, kind, stdkind);
                if is_iterator_ctor {
                    self.expression_class_names[call.0] = Some("$IteratorObject".to_owned());
                }
                return Some(call);
            }
        }
        // Instance method on a standard-library / primitive receiver.
        let ast::ExpressionKind::Member {
            object, property, ..
        } = &callee.kind
        else {
            return None;
        };
        if matches!(object.kind, ast::ExpressionKind::Super)
            || self.resolve_qualified_name(object).is_some()
        {
            return None;
        }
        let obj = self.lower_expression(object);
        if self.expr_class_name(obj).is_some() {
            return None;
        }
        let (receiver_name, _result_kind) =
            if let Some(sk) = self.stdlib_expr_kinds.get(&obj.0).copied() {
                let rn = match sk {
                    StdKind::Map => "Map",
                    StdKind::Set => "Set",
                    StdKind::IteratorObject => "IteratorObject",
                    StdKind::Error => "Error",
                    StdKind::Symbol => "Symbol",
                    StdKind::RegExp => "RegExp",
                    StdKind::Process => "Process",
                    StdKind::Date => "Date",
                };
                (rn, MirValueKind::Unknown)
            } else {
                match self.infer_expr_value_kind(obj) {
                    MirValueKind::String => ("String", MirValueKind::Unknown),
                    MirValueKind::Array => ("Array", MirValueKind::Unknown),
                    MirValueKind::Int => ("Int", MirValueKind::Unknown),
                    MirValueKind::Float => ("Float", MirValueKind::Unknown),
                    MirValueKind::Boolean => ("Boolean", MirValueKind::Unknown),
                    _ => return None,
                }
            };
        let method = property.name.as_str();
        let receiver_kind = self.infer_expr_value_kind(obj);
        if let Some(op) = primitive_binary_protocol_operator(receiver_kind, method) {
            let [ast::CallArgument::Expression(operand)] = arguments else {
                return None;
            };
            let right = self.lower_expression(operand);
            self.adapt_numeric_literal(right, receiver_kind);
            return Some(self.expression_id(MirExpression::Binary {
                op: op.to_owned(),
                left: obj,
                right,
            }));
        }
        if let Some(op) = primitive_unary_protocol_operator(receiver_kind, method) {
            if arguments.is_empty() {
                return Some(self.expression_id(MirExpression::Unary {
                    op: op.to_owned(),
                    operand: obj,
                }));
            }
            return None;
        }
        let result_kind = match receiver_name {
            "String" => match method {
                "length" | "indexOf" | "lastIndexOf" | "compareTo" | "hashCode" => {
                    MirValueKind::Int
                }
                "iterator" => MirValueKind::Unknown,
                "charCodeAt" | "codePointAt" => MirValueKind::Unknown,
                "includes" | "startsWith" | "endsWith" => MirValueKind::Boolean,
                "isWellFormed" | "equals" => MirValueKind::Boolean,
                "get" | "charAt" | "at" | "slice" | "substring" | "toLowerCase" | "toUpperCase"
                | "trim" | "trimStart" | "trimEnd" | "repeat" | "padStart" | "padEnd"
                | "replace" | "replaceAll" | "concat" | "toString" | "toWellFormed"
                | "normalize" => MirValueKind::String,
                "split" => MirValueKind::Array,
                _ => return None,
            },
            "Array" => match method {
                "push" | "unshift" | "firstIndexOf" | "lastIndexOf" | "findFirstIndex"
                | "findLastIndex" => MirValueKind::Int,
                "includes" | "some" | "every" => MirValueKind::Boolean,
                "join" | "toString" => MirValueKind::String,
                "clone" | "slice" | "concat" | "map" | "filter" | "reverse" | "fill" | "splice"
                | "flat" | "flatMap" | "sort" | "toReversed" | "toSorted" | "toSpliced"
                | "copyWithin" | "with" => MirValueKind::Array,
                "pop" | "shift" | "at" | "reduce" | "reduceRight" | "findFirst" | "findLast"
                | "forEach" | "get" | "set" | "keys" | "values" | "entries" | "iterator" => {
                    MirValueKind::Unknown
                }
                _ => return None,
            },
            "Int" => match method {
                "toString" => MirValueKind::String,
                "toInt" | "compareTo" | "hashCode" => MirValueKind::Int,
                "toFloat" => MirValueKind::Float,
                "toInt8" | "toInt16" | "toInt32" | "toUInt8" | "toUInt16" | "toUInt32"
                | "toUInt64" => MirValueKind::Int,
                _ => return None,
            },
            "Float" => match method {
                "isFinite" | "isNaN" | "isInteger" => MirValueKind::Boolean,
                "compareTo" | "hashCode" => MirValueKind::Int,
                "toExponential" | "toFixed" | "toPrecision" | "toString" => MirValueKind::String,
                "toInt" => MirValueKind::Int,
                "toFloat" | "toFloat32" => MirValueKind::Float,
                _ => return None,
            },
            "Boolean" => match method {
                "hashCode" => MirValueKind::Int,
                "toString" => MirValueKind::String,
                _ => return None,
            },
            "Symbol" => match method {
                "toString" => MirValueKind::String,
                "description" => MirValueKind::Unknown,
                _ => return None,
            },
            "Error" => match method {
                "toString" => MirValueKind::String,
                _ => return None,
            },
            "Map" => match method {
                "set" => MirValueKind::Unknown,
                "get" => MirValueKind::Unknown,
                "has" | "delete" => MirValueKind::Boolean,
                "clear" | "forEach" => MirValueKind::Unknown,
                "clone" => MirValueKind::Unknown,
                "keys" | "values" | "entries" | "iterator" => MirValueKind::Unknown,
                "getOrInsert" | "getOrInsertComputed" => MirValueKind::Unknown,
                _ => return None,
            },
            "Set" => match method {
                "add" => MirValueKind::Unknown,
                "has" | "delete" => MirValueKind::Boolean,
                "clear" | "forEach" => MirValueKind::Unknown,
                "clone" => MirValueKind::Unknown,
                "values" | "keys" | "entries" | "iterator" => MirValueKind::Unknown,
                "difference" | "intersection" | "symmetricDifference" | "union" => {
                    MirValueKind::Unknown
                }
                "isDisjointFrom" | "isSubsetOf" | "isSupersetOf" => MirValueKind::Boolean,
                _ => return None,
            },
            "Process" => match method {
                "getArguments" => MirValueKind::Array,
                "getEnvironmentVariable" | "getCurrentWorkingDirectory" => MirValueKind::String,
                "exit" => MirValueKind::Unknown,
                _ => return None,
            },
            "Date" => match method {
                "getTimestamp"
                | "getYear"
                | "getMonth"
                | "getDay"
                | "getWeekday"
                | "getHour"
                | "getMinute"
                | "getSecond"
                | "getMillisecond"
                | "getTimezoneOffsetMinutes"
                | "compareTo"
                | "hashCode" => MirValueKind::Int,
                "toIsoString" | "toString" => MirValueKind::String,
                "equals" => MirValueKind::Boolean,
                "toUtc" | "toLocal" | "addMilliseconds" | "withYear" | "withMonth" | "withDay"
                | "withHour" | "withMinute" | "withSecond" | "withMillisecond" => {
                    MirValueKind::Unknown
                }
                _ => return None,
            },
            _ => return None,
        };
        let mut args = vec![obj];
        args.extend(self.lower_stdlib_args(arguments)?);
        let op = format!("{receiver_name}_{method}");
        let result_kind = if result_kind == MirValueKind::Unknown {
            match receiver_name {
                "Map" if method == "set" => MirValueKind::Unknown,
                "Set" if method == "add" => MirValueKind::Unknown,
                _ => result_kind,
            }
        } else {
            result_kind
        };
        let stdkind = match (receiver_name, method) {
            ("Map", "set" | "clone" | "getOrInsert" | "getOrInsertComputed") => Some(StdKind::Map),
            (
                "Set",
                "add" | "clone" | "difference" | "intersection" | "symmetricDifference" | "union",
            ) => Some(StdKind::Set),
            (
                "Date",
                "toUtc" | "toLocal" | "addMilliseconds" | "withYear" | "withMonth" | "withDay"
                | "withHour" | "withMinute" | "withSecond" | "withMillisecond",
            ) => Some(StdKind::Date),
            _ => None,
        };
        let is_set_algebra = receiver_name == "Set"
            && matches!(
                method,
                "difference"
                    | "intersection"
                    | "isDisjointFrom"
                    | "isSubsetOf"
                    | "isSupersetOf"
                    | "symmetricDifference"
                    | "union"
            );
        if is_set_algebra {
            let operand = args.get(1).copied();
            let code = self.set_like_operand_kind(operand);
            let literal = self.expression_id(MirExpression::Literal(MirLiteral::Int(code)));
            args.push(literal);
            if code == 5 {
                let operand = operand.expect("set-like operand");
                let cls = self.expr_class_name(operand).unwrap_or_default();
                let layout = self.classes.get(&cls).cloned();
                let mut has_slot = -1i64;
                let mut size_expr = None;
                let mut keys_call = None;
                let mut next_slot = -1i64;
                let mut elem_kind = 1i64;
                if let Some(layout) = layout {
                    has_slot = layout
                        .methods
                        .get("has")
                        .map(|method| method.0 as i64)
                        .unwrap_or(-1);
                    if let Some(&(getter_slot, _, _)) = layout.getters.get("size") {
                        size_expr = Some(self.expression_id_with_meta(
                            MirExpression::VirtualCall {
                                object: operand,
                                vtable_slot: getter_slot,
                                args: Vec::new(),
                            },
                            MirValueKind::Int,
                            None,
                        ));
                    } else if let Some(&field_slot) = layout.fields.get("size") {
                        size_expr = Some(self.expression_id_with_meta(
                            MirExpression::HeapLoad {
                                object: operand,
                                offset: 2 + field_slot,
                            },
                            MirValueKind::Int,
                            None,
                        ));
                    }
                    let keys_method = layout
                        .methods
                        .get("keys")
                        .or_else(|| layout.methods.get("iterator"));
                    if let Some(&(slot, _, ret_kind, ref ret_cls)) = keys_method {
                        let ret_cls = ret_cls
                            .clone()
                            .or_else(|| layout.methods.contains_key("next").then(|| cls.clone()));
                        if let Some(rc) = ret_cls.as_ref() {
                            if let Some(next) = self
                                .classes
                                .get(rc)
                                .and_then(|l| l.methods.get("next"))
                                .map(|m| m.0 as i64)
                            {
                                next_slot = next;
                            }
                        }
                        let call = self.expression_id_with_meta(
                            MirExpression::VirtualCall {
                                object: operand,
                                vtable_slot: slot,
                                args: Vec::new(),
                            },
                            ret_kind,
                            ret_cls.clone(),
                        );
                        if let Some(rc) = ret_cls {
                            self.expression_class_names[call.0] = Some(rc);
                        }
                        keys_call = Some(call);
                    }
                    elem_kind = match layout.iterable_element_kind {
                        MirValueKind::String => 2,
                        MirValueKind::Float => 3,
                        _ => 1,
                    };
                }
                let has_literal =
                    self.expression_id(MirExpression::Literal(MirLiteral::Int(has_slot)));
                args.push(has_literal);
                let size_id = size_expr.unwrap_or_else(|| {
                    self.expression_id(MirExpression::Literal(MirLiteral::Int(-1)))
                });
                args.push(size_id);
                let keys_id = keys_call.unwrap_or_else(|| {
                    self.expression_id(MirExpression::Literal(MirLiteral::Int(0)))
                });
                args.push(keys_id);
                let slot_literal =
                    self.expression_id(MirExpression::Literal(MirLiteral::Int(next_slot)));
                args.push(slot_literal);
                let elem_literal =
                    self.expression_id(MirExpression::Literal(MirLiteral::Int(elem_kind)));
                args.push(elem_literal);
            }
        }
        if receiver_name == "Array" && matches!(method, "sort" | "toSorted") {
            let elem_kind = self.array_sort_element_kind(Some(obj));
            let elem = self.expression_id(MirExpression::Literal(MirLiteral::Int(elem_kind)));
            args.push(elem);
        }
        let call = self.stdlib_make_call(op, args, result_kind, stdkind);
        match (receiver_name, method) {
            ("String", "iterator") => {
                self.expression_class_names[call.0] = Some("$StringIterator".to_owned());
            }
            ("Array", "keys" | "values" | "entries" | "iterator") => {
                self.expression_class_names[call.0] = Some("$ArrayIterator".to_owned());
            }
            ("Array", "fill" | "copyWithin" | "reverse" | "sort") => {
                self.expression_value_kinds[call.0] = MirValueKind::Array;
            }
            ("Map", "keys" | "values" | "entries" | "iterator") => {
                self.expression_class_names[call.0] = Some("$MapIterator".to_owned());
            }
            ("Set", "keys" | "values" | "entries" | "iterator") => {
                self.expression_class_names[call.0] = Some("$SetIterator".to_owned());
            }
            _ => {}
        }
        Some(call)
    }

    /// Lowers protocol operators (`==`, `!=`, `<`, `<=`, `>`, `>=`) for
    /// `std/time` `Date` operands. Dates compare by instant (timestamp).
    pub(in crate::mir::model::lowering) fn try_lower_date_operator(
        &mut self,
        op: &str,
        left: MirExprId,
        right: MirExprId,
    ) -> Option<MirExprId> {
        match op {
            "==" | "===" | "!=" | "!==" => {
                let eq = self.stdlib_make_call(
                    "Date_equals".to_owned(),
                    vec![left, right],
                    MirValueKind::Boolean,
                    None,
                );
                if matches!(op, "!=" | "!==") {
                    Some(self.expression_id(MirExpression::Unary {
                        op: "!".to_owned(),
                        operand: eq,
                    }))
                } else {
                    Some(eq)
                }
            }
            "<" | "<=" | ">" | ">=" => {
                let ord = self.stdlib_make_call(
                    "Date_compareTo".to_owned(),
                    vec![left, right],
                    MirValueKind::Int,
                    None,
                );
                // Ordering: Less = 0, Equal = 1, Greater = 2, Unordered = 3.
                let lit = |builder: &mut Self, n: i64| {
                    builder.expression_id(MirExpression::Literal(MirLiteral::Int(n)))
                };
                match op {
                    "<" => {
                        let z = lit(self, 0);
                        Some(self.expression_id(MirExpression::Binary {
                            op: "==".to_owned(),
                            left: ord,
                            right: z,
                        }))
                    }
                    ">" => {
                        let two = lit(self, 2);
                        Some(self.expression_id(MirExpression::Binary {
                            op: "==".to_owned(),
                            left: ord,
                            right: two,
                        }))
                    }
                    "<=" => {
                        let z = lit(self, 0);
                        let one = lit(self, 1);
                        let is_lt = self.expression_id(MirExpression::Binary {
                            op: "==".to_owned(),
                            left: ord,
                            right: z,
                        });
                        let is_eq = self.expression_id(MirExpression::Binary {
                            op: "==".to_owned(),
                            left: ord,
                            right: one,
                        });
                        Some(self.expression_id(MirExpression::ShortCircuit {
                            op: "||".to_owned(),
                            left: is_lt,
                            right: is_eq,
                        }))
                    }
                    ">=" => {
                        let one = lit(self, 1);
                        let two = lit(self, 2);
                        let is_eq = self.expression_id(MirExpression::Binary {
                            op: "==".to_owned(),
                            left: ord,
                            right: one,
                        });
                        let is_gt = self.expression_id(MirExpression::Binary {
                            op: "==".to_owned(),
                            left: ord,
                            right: two,
                        });
                        Some(self.expression_id(MirExpression::ShortCircuit {
                            op: "||".to_owned(),
                            left: is_eq,
                            right: is_gt,
                        }))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
}
