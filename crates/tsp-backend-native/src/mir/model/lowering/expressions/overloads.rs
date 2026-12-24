//! MIR expression lowering: overloads.

use super::*;

impl MirBuilder {
    /// Best-effort static check for whether an async function or closure
    /// returns a `Promise` (used to pick the `Array.from` static result kind).
    pub(in crate::mir::model::lowering) fn closure_is_async(&self, callback: MirExprId) -> bool {
        let fn_name = match self.expression(callback) {
            MirExpression::MakeClosure { function, .. } => function.clone(),
            MirExpression::Local { name }
                if name.starts_with("$arrow_") || name.starts_with("$fnexpr_") =>
            {
                name.clone()
            }
            _ => return false,
        };
        self.module.statements.iter().rev().any(|statement| {
            matches!(
                statement,
                MirStatement::FunctionDecl(function)
                    if function.name == fn_name && function.is_async
            )
        })
    }

    /// Best-effort static result kind of a callback closure argument.
    pub(in crate::mir::model::lowering) fn closure_return_kind(
        &self,
        callback: MirExprId,
    ) -> MirValueKind {
        let fn_name = match self.expression(callback) {
            MirExpression::MakeClosure { function, .. } => function.clone(),
            MirExpression::Local { name }
                if name.starts_with("$arrow_") || name.starts_with("$fnexpr_") =>
            {
                name.clone()
            }
            _ => return MirValueKind::Unknown,
        };
        for statement in self.module.statements.iter().rev() {
            if let MirStatement::FunctionDecl(function) = statement {
                if function.name == fn_name {
                    for stmt in function.body.iter().rev() {
                        if let MirStatement::Return { value: Some(value) } = stmt {
                            return self.infer_expr_value_kind(*value);
                        }
                    }
                }
            }
        }
        MirValueKind::Unknown
    }

    /// Classifies a `ReadonlySetLike<T>` operand for the dedicated set
    /// algebra runtime helpers. `0` marks an operand whose runtime shape is
    /// not statically known (reported as unsupported by emission).
    pub(in crate::mir::model::lowering) fn set_like_operand_kind(
        &self,
        operand: Option<MirExprId>,
    ) -> i64 {
        let Some(operand) = operand else {
            return 0;
        };
        if let Some(sk) = self.stdlib_expr_kinds.get(&operand.0).copied() {
            return match sk {
                StdKind::Set => 1,
                StdKind::Map => 2,
                _ => 0,
            };
        }
        match self.infer_expr_value_kind(operand) {
            MirValueKind::Array => {
                let element = match self.array_element_kind_of(operand) {
                    MirValueKind::String => 2,
                    MirValueKind::Float => 3,
                    _ => 1,
                };
                30 + element
            }
            MirValueKind::String => 4,
            _ => {
                if let Some(cls) = self.expr_class_name(operand) {
                    if self.classes.get(&cls).is_some_and(|layout| {
                        layout.methods.contains_key("keys")
                            || layout.methods.contains_key("iterator")
                    }) {
                        return 5;
                    }
                }
                0
            }
        }
    }

    /// Static kind code of the key inside an array-of-tuples literal.
    pub(in crate::mir::model::lowering) fn map_entry_key_kind(&self, operand: MirExprId) -> i64 {
        if let MirExpression::ArrayLiteral { elements, .. } = self.expression(operand) {
            if let Some(&first) = elements.first() {
                if let MirExpression::ArrayLiteral {
                    elements: inner, ..
                } = self.expression(first)
                {
                    if let Some(&key) = inner.first() {
                        return match self.infer_expr_value_kind(key) {
                            MirValueKind::String => 2,
                            MirValueKind::Float => 3,
                            _ => 1,
                        };
                    }
                }
            }
        }
        1
    }

    /// Encodes the runtime shape of an iterable source for collection
    /// constructors and `Map.groupBy`. Shape words are appended after the
    /// call's ordinary arguments:
    /// `0` none, `1 elem key` array, `2` string, `3` map, `4` set,
    /// `5 iterator next elem` class iterable, `6` unknown (treated as array).
    pub(in crate::mir::model::lowering) fn iterable_shape_words(
        &self,
        operand: Option<MirExprId>,
    ) -> Vec<i64> {
        let Some(operand) = operand else {
            return vec![0];
        };
        match self.infer_expr_value_kind(operand) {
            MirValueKind::Undefined | MirValueKind::Null => return vec![0],
            MirValueKind::String => return vec![2],
            MirValueKind::Array => {
                let element = match self.array_element_kind_of(operand) {
                    MirValueKind::String => 2,
                    MirValueKind::Float => 3,
                    _ => 1,
                };
                return vec![1, element, self.map_entry_key_kind(operand)];
            }
            _ => {}
        }
        if let Some(sk) = self.stdlib_expr_kinds.get(&operand.0).copied() {
            match sk {
                StdKind::Map => return vec![3],
                StdKind::Set => return vec![4],
                _ => {}
            }
        }
        if let Some(cls) = self.expr_class_name(operand) {
            if let Some(layout) = self.classes.get(&cls).cloned() {
                let cursor =
                    if let Some(&(islot, _, _, ref ret_cls)) = layout.methods.get("iterator") {
                        let ret_cls = ret_cls
                            .clone()
                            .or_else(|| layout.methods.contains_key("next").then(|| cls.clone()));
                        ret_cls.and_then(|rc| {
                            self.classes
                                .get(&rc)
                                .and_then(|l| l.methods.get("next"))
                                .map(|m| (islot as i64, m.0 as i64, rc))
                        })
                    } else if let Some(&(nslot, _, _, _)) = layout.methods.get("next") {
                        Some((-1, nslot as i64, cls.clone()))
                    } else {
                        None
                    };
                if let Some((islot, nslot, cursor_cls)) = cursor {
                    let (cursor_is_io, dispose_slot) = self
                        .classes
                        .get(&cursor_cls)
                        .map(|l| {
                            (
                                l.has_iterator_helpers,
                                l.methods.get("dispose").map(|m| m.0 as i64).unwrap_or(-1),
                            )
                        })
                        .unwrap_or((false, -1));
                    let element = if cursor_cls == "$StringIterator" {
                        2
                    } else {
                        1
                    };
                    return vec![
                        5,
                        islot,
                        nslot,
                        element,
                        if cursor_is_io { 1 } else { 0 },
                        dispose_slot,
                    ];
                }
            }
        }
        vec![6]
    }

    /// Static hint for whether `Array.from` must return a `Promise`.
    /// The emitter additionally decides dynamically from step/mapper values.
    pub(in crate::mir::model::lowering) fn array_from_is_async(
        &self,
        _items: Option<MirExprId>,
        mapper: Option<MirExprId>,
    ) -> bool {
        let Some(mapper) = mapper else {
            return false;
        };
        if matches!(
            self.infer_expr_value_kind(mapper),
            MirValueKind::Undefined | MirValueKind::Null
        ) {
            return false;
        }
        if self.closure_is_async(mapper) {
            return true;
        }
        let Some(fn_name) = self.callback_function_name(mapper) else {
            return false;
        };
        self.module.statements.iter().rev().any(|statement| {
            matches!(
                statement,
                MirStatement::FunctionDecl(function)
                    if function.name == fn_name && function.is_async
            )
        })
    }

    /// Static element kind used by comparator-less `Array.sort` /
    /// `Array.toSorted`. `1` = Int/generic object, `2` = String, `3` = Float,
    /// `0` = unknown.
    pub(in crate::mir::model::lowering) fn array_sort_element_kind(
        &self,
        object: Option<MirExprId>,
    ) -> i64 {
        let Some(object) = object else {
            return 0;
        };
        match self.array_element_kind_of(object) {
            MirValueKind::String => 2,
            MirValueKind::Float => 3,
            MirValueKind::Int => 1,
            _ => 0,
        }
    }

    /// Resolves the declared function name behind a callback expression.
    pub(in crate::mir::model::lowering) fn callback_function_name(
        &self,
        callback: MirExprId,
    ) -> Option<String> {
        match self.expression(callback) {
            MirExpression::MakeClosure { function, .. } => Some(function.clone()),
            MirExpression::Local { name } => Some(
                self.module
                    .function_aliases
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| name.clone()),
            ),
            _ => None,
        }
    }

    pub(in crate::mir::model::lowering) fn try_lower_operator_overload(
        &mut self,
        cls_name: &str,
        op: &str,
        left: MirExprId,
        right: MirExprId,
    ) -> Option<MirExprId> {
        let layout = self.classes.get(cls_name).cloned()?;
        match op {
            "==" | "===" | "!=" | "!==" => {
                let &(vslot, _, _, _) = layout.methods.get("equals")?;
                let eq_call = self.expression_id_with_meta(
                    MirExpression::VirtualCall {
                        object: left,
                        vtable_slot: vslot,
                        args: vec![MirCallArg::Value(right)],
                    },
                    MirValueKind::Boolean,
                    None,
                );
                if matches!(op, "!=" | "!==") {
                    Some(self.expression_id(MirExpression::Unary {
                        op: "!".to_owned(),
                        operand: eq_call,
                    }))
                } else {
                    Some(eq_call)
                }
            }
            "<" | "<=" | ">" | ">=" => {
                let &(vslot, _, _, _) = layout.methods.get("compareTo")?;
                let ord = self.expression_id_with_meta(
                    MirExpression::VirtualCall {
                        object: left,
                        vtable_slot: vslot,
                        args: vec![MirCallArg::Value(right)],
                    },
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
            _ => {
                let method_name = match op {
                    "+" => "add",
                    "-" => "subtract",
                    "*" => "multiply",
                    "/" => "divide",
                    "%" => "remainder",
                    "**" => "exponentiate",
                    "&" => "bitwiseAnd",
                    "|" => "bitwiseOr",
                    "^" => "bitwiseXor",
                    "<<" => "leftShift",
                    ">>" => "rightShift",
                    ">>>" => "unsignedRightShift",
                    _ => return None,
                };
                let found = layout.methods.get(method_name).or_else(|| {
                    if op == "+" {
                        layout.methods.get("concat")
                    } else {
                        None
                    }
                });
                let &(vslot, _, ret_kind, ref ret_cls) = found?;
                Some(self.expression_id_with_meta(
                    MirExpression::VirtualCall {
                        object: left,
                        vtable_slot: vslot,
                        args: vec![MirCallArg::Value(right)],
                    },
                    ret_kind,
                    ret_cls.clone(),
                ))
            }
        }
    }

    pub(in crate::mir::model::lowering) fn fresh_match_subject(&mut self) -> String {
        let index = self.destructure_counter;
        self.destructure_counter += 1;
        format!("$match_subject_{index}")
    }
}
