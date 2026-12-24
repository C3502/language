//! MIR expression lowering: core.

use super::*;

impl MirBuilder {
    fn lower_timer_static_call(
        &mut self,
        method: &str,
        arguments: &[ast::CallArgument],
        trailing_closure: Option<&ast::ArrowFunctionExpression>,
    ) -> Option<MirExprId> {
        let op = match method {
            "sleep" => "Timer_sleep",
            "timeout" => "Timer_timeout",
            "interval" => "Timer_interval",
            _ => return None,
        };
        let mut args = Vec::new();
        for argument in arguments {
            match argument {
                ast::CallArgument::Expression(argument) => {
                    args.push(self.lower_expression(argument));
                }
                ast::CallArgument::Spread(_) => return None,
            }
        }
        if method == "timeout" {
            if let Some(closure) = trailing_closure {
                let mut nested = Vec::new();
                let clos = self.lower_arrow_function_inner(closure, true, &mut nested);
                self.module.statements.extend(nested);
                args.push(clos);
            }
        }
        let call = self.stdlib_make_call(op.to_owned(), args, MirValueKind::Unknown, None);
        match method {
            "timeout" => {
                self.expression_class_names[call.0] = Some("$Timer".to_owned());
            }
            "interval" => {
                self.expression_class_names[call.0] = Some("$TimerInterval".to_owned());
            }
            _ => {}
        }
        Some(call)
    }

    pub(in crate::mir::model::lowering) fn lower_expression(
        &mut self,
        expression: &ast::Expression,
    ) -> MirExprId {
        match &expression.kind {
            ast::ExpressionKind::Identifier(identifier) => {
                if identifier.name == "NaN" {
                    return self.expression_id(MirExpression::Literal(MirLiteral::Float(f64::NAN)));
                }
                if identifier.name == "Infinity" {
                    return self
                        .expression_id(MirExpression::Literal(MirLiteral::Float(f64::INFINITY)));
                }
                if let Some(resolved) = self.resolve_scoped_name(&identifier.name) {
                    return self.expression_id(MirExpression::Local { name: resolved });
                }
                self.expression_id(MirExpression::Local {
                    name: identifier.name.clone(),
                })
            }
            ast::ExpressionKind::IntLiteral(text) => {
                let cleaned = text.replace('_', "");
                let literal = parse_int_literal(&cleaned)
                    .map(MirLiteral::Int)
                    .unwrap_or_else(|| MirLiteral::Float(cleaned.parse::<f64>().unwrap_or(0.0)));
                self.expression_id(MirExpression::Literal(literal))
            }
            ast::ExpressionKind::FloatLiteral(text) => self.expression_id(MirExpression::Literal(
                MirLiteral::Float(text.replace('_', "").parse::<f64>().unwrap_or(0.0)),
            )),
            ast::ExpressionKind::StringLiteral(literal) => self.expression_id(
                MirExpression::Literal(MirLiteral::String(literal.value.clone())),
            ),
            ast::ExpressionKind::BooleanLiteral(value) => {
                self.expression_id(MirExpression::Literal(MirLiteral::Boolean(*value)))
            }
            ast::ExpressionKind::NullLiteral => {
                self.expression_id(MirExpression::Literal(MirLiteral::Null))
            }
            ast::ExpressionKind::UndefinedLiteral => {
                self.expression_id(MirExpression::Literal(MirLiteral::Undefined))
            }
            ast::ExpressionKind::This => {
                if self.current_class.is_some() && !self.in_static_context {
                    self.expression_id(MirExpression::Local {
                        name: "$this".to_owned(),
                    })
                } else {
                    self.expression_id(MirExpression::Literal(MirLiteral::Undefined))
                }
            }
            ast::ExpressionKind::Class(cls_expr) => {
                let class_key = cls_expr
                    .name
                    .as_ref()
                    .map(|id| id.name.clone())
                    .unwrap_or_else(|| format!("$class_{}", self.class_order.len() + 1));
                let parent_name = cls_expr.extends.as_ref().and_then(|h| {
                    self.resolve_heritage_class_name(h, self.namespace_prefix.as_deref())
                });
                let mut iface_ids = Vec::new();
                for ty in &cls_expr.implements {
                    if let Some(iface_key) =
                        self.resolve_interface_key(ty, self.namespace_prefix.as_deref())
                    {
                        let mut visited = BTreeSet::new();
                        self.collect_interface_ids(&iface_key, &mut visited, &mut iface_ids);
                    }
                }
                let type_params = cls_expr
                    .type_parameters
                    .iter()
                    .map(|p| p.name.name.clone())
                    .collect();
                let hashable = cls_expr.implements.iter().any(|ty| {
                    self.type_node_mentions_hashable(ty, self.namespace_prefix.as_deref())
                });
                let iterable_element_kind =
                    Self::class_iterable_element_kind(&cls_expr.members, &cls_expr.implements);
                let has_iterator_helpers = cls_expr.implements.iter().any(|ty| {
                    self.type_node_mentions_iterator_object(ty, self.namespace_prefix.as_deref())
                });
                self.register_class_layout(
                    &class_key,
                    parent_name,
                    &cls_expr.members,
                    iface_ids,
                    type_params,
                    hashable,
                    iterable_element_kind,
                    has_iterator_helpers,
                );
                let mut static_inits = Vec::new();
                self.lower_class(
                    &class_key,
                    &cls_expr.members,
                    &cls_expr.span,
                    &mut static_inits,
                );
                self.module.statements.extend(static_inits);
                let class_id = self
                    .classes
                    .get(&class_key)
                    .map_or(0, |layout| layout.class_id);
                self.expression_id(MirExpression::Literal(MirLiteral::Int(class_id)))
            }
            ast::ExpressionKind::New {
                callee,
                arguments,
                trailing_closure,
                type_arguments,
            } => {
                if let ast::ExpressionKind::Identifier(id) = &callee.kind {
                    if self.abort_controller_aliases.contains(&id.name) {
                        return self.expression_id(MirExpression::AbortControllerNew);
                    }
                    if self.promise_aliases.contains(&id.name) {
                        let executor = if let Some(ast::CallArgument::Expression(arg)) =
                            arguments.first()
                        {
                            self.lower_expression(arg)
                        } else if let Some(closure) = trailing_closure {
                            let mut nested = Vec::new();
                            let clos = self.lower_arrow_function_inner(closure, true, &mut nested);
                            self.module.statements.extend(nested);
                            clos
                        } else {
                            self.expression_id(MirExpression::Literal(MirLiteral::Undefined))
                        };
                        return self.expression_id(MirExpression::PromiseNew { executor });
                    }
                    let canonical = self
                        .stdlib_aliases
                        .get(&id.name)
                        .cloned()
                        .unwrap_or_else(|| id.name.clone());
                    if Self::stdlib_constructor_kind(&canonical).is_some() {
                        if let Some(mut args) = self.lower_stdlib_args(arguments) {
                            let sk = Self::stdlib_constructor_kind(&canonical);
                            let op = canonical.clone();
                            if op == "Map" || op == "Set" {
                                let shape = self.iterable_shape_words(args.first().copied());
                                for word in shape {
                                    let literal = self.expression_id(MirExpression::Literal(
                                        MirLiteral::Int(word),
                                    ));
                                    args.push(literal);
                                }
                            }
                            return self.stdlib_make_call(op, args, MirValueKind::Unknown, sk);
                        }
                    }
                }
                let class_key = self
                    .resolve_qualified_name(callee)
                    .filter(|k| self.classes.contains_key(k));
                let Some(class_key) = class_key else {
                    self.diagnose(&expression.span, "`new` 未知类构造");
                    return self.expression_id(MirExpression::Missing);
                };
                self.lower_new_object_for_class(
                    &class_key,
                    arguments,
                    trailing_closure.as_deref(),
                    type_arguments,
                )
            }
            ast::ExpressionKind::InstanceOf { value, type_node } => {
                let val = self.lower_expression(value);
                if let Some(class_key) =
                    self.resolve_type_node_class_name(type_node, self.namespace_prefix.as_deref())
                {
                    let layout = self.classes[&class_key].clone();
                    let needs_desc = !layout.type_params.is_empty()
                        || matches!(&type_node.kind, ast::TypeNodeKind::Named { arguments, .. } if !arguments.is_empty());
                    if !needs_desc {
                        self.expression_id(MirExpression::InstanceOf {
                            value: val,
                            target_class_id: layout.class_id,
                        })
                    } else if let Some(target) = self.type_desc_expr_for_node(type_node) {
                        self.expression_id(MirExpression::InstanceOfDesc { value: val, target })
                    } else {
                        self.expression_id(MirExpression::InstanceOf {
                            value: val,
                            target_class_id: layout.class_id,
                        })
                    }
                } else if self
                    .resolve_type_node_interface_id(type_node, self.namespace_prefix.as_deref())
                    .is_some()
                    || matches!(
                        &type_node.kind,
                        ast::TypeNodeKind::Union(_) | ast::TypeNodeKind::Intersection(_)
                    )
                {
                    if let Some(target) = self.type_desc_expr_for_node(type_node) {
                        self.expression_id(MirExpression::InstanceOfDesc { value: val, target })
                    } else {
                        self.diagnose(&expression.span, "`instanceof` 未知目标类型");
                        self.expression_id(MirExpression::Literal(MirLiteral::Boolean(false)))
                    }
                } else if let Some(target) = self.type_desc_expr_for_node(type_node) {
                    self.expression_id(MirExpression::InstanceOfDesc { value: val, target })
                } else {
                    self.diagnose(&expression.span, "`instanceof` 未知目标类型");
                    self.expression_id(MirExpression::Literal(MirLiteral::Boolean(false)))
                }
            }
            ast::ExpressionKind::Parenthesized(inner) => self.lower_expression(inner),
            ast::ExpressionKind::As {
                expression,
                type_node,
            } => {
                let value = self.lower_expression(expression);
                if let Some(class_key) =
                    self.resolve_type_node_class_name(type_node, self.namespace_prefix.as_deref())
                {
                    let layout = self.classes[&class_key].clone();
                    let has_generic_args = matches!(&type_node.kind, ast::TypeNodeKind::Named { arguments, .. } if !arguments.is_empty());
                    if layout.type_params.is_empty() && !has_generic_args {
                        return self.expression_id(MirExpression::AsCast {
                            value,
                            target_class_id: Some(layout.class_id),
                            target_kind: None,
                            known_kind: MirValueKind::Unknown,
                        });
                    }
                    if let Some(target) = self.type_desc_expr_for_node(type_node) {
                        return self.expression_id(MirExpression::AsCastDesc { value, target });
                    }
                }
                if self
                    .resolve_type_node_interface_id(type_node, self.namespace_prefix.as_deref())
                    .is_some()
                    || matches!(
                        &type_node.kind,
                        ast::TypeNodeKind::Union(_) | ast::TypeNodeKind::Intersection(_)
                    )
                {
                    if let Some(target) = self.type_desc_expr_for_node(type_node) {
                        return self.expression_id(MirExpression::AsCastDesc { value, target });
                    }
                }
                if primitive_kind_from_type_node(type_node) != Some(MirValueKind::Unknown)
                    && primitive_kind_from_type_node(type_node).is_none()
                {
                    if let Some(target) = self.type_desc_expr_for_node(type_node) {
                        return self.expression_id(MirExpression::AsCastDesc { value, target });
                    }
                }
                let target_kind = primitive_kind_from_type_node(type_node);
                let known_kind = self.infer_expr_value_kind(value);
                self.expression_id(MirExpression::AsCast {
                    value,
                    target_class_id: None,
                    target_kind,
                    known_kind,
                })
            }
            ast::ExpressionKind::Arrow(arrow) => {
                let mut nested = Vec::new();
                let reference = self.lower_arrow_function(arrow, &mut nested);
                self.module.statements.extend(nested);
                reference
            }
            ast::ExpressionKind::Function(function) => {
                let mut nested = Vec::new();
                let reference = self.lower_function_expression(function, &mut nested);
                self.module.statements.extend(nested);
                reference
            }
            ast::ExpressionKind::Unary { operator, operand } => {
                let lowered_operand = self.lower_expression(operand);
                if let Some(cls_name) = self.expr_class_name(lowered_operand) {
                    let proto_method = match operator {
                        UnaryOperator::Negate => "negate",
                        UnaryOperator::Positive => "positive",
                        UnaryOperator::Not => "not",
                        UnaryOperator::BitwiseNot => "bitwiseNot",
                    };
                    if let Some(&(vslot, _, ret_kind, ref ret_cls)) = self
                        .classes
                        .get(&cls_name)
                        .and_then(|c| c.methods.get(proto_method))
                    {
                        let ret_cls = ret_cls.clone();
                        return self.expression_id_with_meta(
                            MirExpression::VirtualCall {
                                object: lowered_operand,
                                vtable_slot: vslot,
                                args: Vec::new(),
                            },
                            ret_kind,
                            ret_cls,
                        );
                    }
                }
                let op = match operator {
                    UnaryOperator::Negate => "-",
                    UnaryOperator::Positive => "+",
                    UnaryOperator::Not => "!",
                    UnaryOperator::BitwiseNot => "~",
                };
                self.expression_id(MirExpression::Unary {
                    op: op.to_owned(),
                    operand: lowered_operand,
                })
            }
            ast::ExpressionKind::Binary {
                left,
                operator,
                right,
            } => {
                let op = binary_operator_text(*operator);
                let left = self.lower_expression(left);
                let right = self.lower_expression(right);
                if !matches!(op, "&&" | "||" | "??") {
                    if let Some(cls_name) = self.expr_class_name(left) {
                        if let Some(proto_expr) =
                            self.try_lower_operator_overload(&cls_name, op, left, right)
                        {
                            return proto_expr;
                        }
                    }
                    if self.stdlib_expr_kinds.get(&left.0).copied() == Some(StdKind::Date) {
                        if let Some(date_expr) = self.try_lower_date_operator(op, left, right) {
                            return date_expr;
                        }
                    }
                }
                if matches!(op, "&&" | "||" | "??") {
                    self.expression_id(MirExpression::ShortCircuit {
                        op: op.to_owned(),
                        left,
                        right,
                    })
                } else {
                    self.expression_id(MirExpression::Binary {
                        op: op.to_owned(),
                        left,
                        right,
                    })
                }
            }
            ast::ExpressionKind::Update {
                operator,
                prefix,
                operand,
            } => {
                let op = match operator {
                    ast::UpdateOperator::Increment => "++",
                    ast::UpdateOperator::Decrement => "--",
                };
                if let ast::ExpressionKind::Member {
                    object,
                    property,
                    optional: false,
                } = &operand.kind
                {
                    if let Some(qual) = self.resolve_qualified_name(operand) {
                        if self.globals.contains(&qual) {
                            let local_ref = self.expression_id(MirExpression::Local { name: qual });
                            return self.expression_id(MirExpression::Update {
                                op: op.to_owned(),
                                prefix: *prefix,
                                operand: local_ref,
                            });
                        }
                    }
                    let obj = self.lower_expression(object);
                    if let Some(cls_name) = self.expr_class_name(obj) {
                        if let Some(&slot) = self
                            .classes
                            .get(&cls_name)
                            .and_then(|c| c.fields.get(&property.name))
                        {
                            return self.expression_id(MirExpression::UpdateField {
                                object: obj,
                                offset: 2 + slot,
                                op: op.to_owned(),
                                prefix: *prefix,
                            });
                        }
                    }
                }
                if let ast::ExpressionKind::Index {
                    object,
                    index,
                    optional: false,
                } = &operand.kind
                {
                    let obj = self.lower_expression(object);
                    let idx = self.lower_expression(index);
                    let kind = self.index_element_kind(obj);
                    return self.expression_id(MirExpression::UpdateIndex {
                        object: obj,
                        index: idx,
                        op: op.to_owned(),
                        prefix: *prefix,
                        kind,
                    });
                }
                if !matches!(operand.kind, ast::ExpressionKind::Identifier(_)) {
                    self.diagnose(&operand.span, "自增/自减的非标识符操作数");
                    return self.expression_id(MirExpression::Missing);
                }
                let operand = self.lower_expression(operand);
                self.expression_id(MirExpression::Update {
                    op: op.to_owned(),
                    prefix: *prefix,
                    operand,
                })
            }
            ast::ExpressionKind::Assignment {
                target,
                operator,
                value,
            } => {
                // Static setter / instance field / instance setter assignment
                if let ast::ExpressionKind::Member {
                    object,
                    property,
                    optional: false,
                } = &target.kind
                {
                    if let Some(cls_key) = self
                        .resolve_qualified_name(object)
                        .filter(|k| self.classes.contains_key(k))
                    {
                        if let Some(setter_fn) = self.classes[&cls_key]
                            .static_setters
                            .get(&property.name)
                            .cloned()
                        {
                            let rhs = self.lower_expression(value);
                            let callee =
                                self.expression_id(MirExpression::Local { name: setter_fn });
                            return self.expression_id(MirExpression::Call {
                                callee,
                                args: vec![rhs],
                            });
                        }
                        if let Some(global_sym) = self.classes[&cls_key]
                            .static_fields
                            .get(&property.name)
                            .cloned()
                        {
                            let op = match operator {
                                AssignmentOperator::Assign => None,
                                other => Some(compound_assignment_operator_text(*other).to_owned()),
                            };
                            let rhs = self.lower_expression(value);
                            return self.expression_id(MirExpression::Assign {
                                target: global_sym,
                                op,
                                value: rhs,
                            });
                        }
                    }
                    if self.resolve_qualified_name(target).is_none() {
                        let obj = self.lower_expression(object);
                        if matches!(
                            self.stdlib_expr_kinds.get(&obj.0).copied(),
                            Some(StdKind::Error)
                        ) {
                            let offset = match property.name.as_str() {
                                "message" => Some(2usize),
                                "name" => Some(3usize),
                                "cause" => Some(4usize),
                                "stack" => Some(5usize),
                                _ => None,
                            };
                            if let Some(offset) = offset {
                                let rhs = match operator {
                                    AssignmentOperator::Assign => self.lower_expression(value),
                                    other => {
                                        let cur = self.expression_id(MirExpression::HeapLoad {
                                            object: obj,
                                            offset,
                                        });
                                        let r = self.lower_expression(value);
                                        let bin_op = compound_assignment_operator_text(*other);
                                        self.expression_id(MirExpression::Binary {
                                            op: bin_op.to_owned(),
                                            left: cur,
                                            right: r,
                                        })
                                    }
                                };
                                return self.expression_id(MirExpression::HeapStore {
                                    object: obj,
                                    offset,
                                    value: rhs,
                                });
                            }
                        }
                        if let Some(cls_name) = self.expr_class_name(obj) {
                            let layout = self.classes.get(&cls_name).cloned();
                            if let Some(layout) = layout {
                                if let Some(&set_slot) = layout.setters.get(&property.name) {
                                    let rhs = match operator {
                                        AssignmentOperator::Assign => self.lower_expression(value),
                                        other => {
                                            let cur = self.lower_expression(target);
                                            let r = self.lower_expression(value);
                                            let bin_op = compound_assignment_operator_text(*other);
                                            self.expression_id(MirExpression::Binary {
                                                op: bin_op.to_owned(),
                                                left: cur,
                                                right: r,
                                            })
                                        }
                                    };
                                    return self.expression_id(MirExpression::VirtualCall {
                                        object: obj,
                                        vtable_slot: set_slot,
                                        args: vec![MirCallArg::Value(rhs)],
                                    });
                                }
                                if let Some(&slot) = layout.fields.get(&property.name) {
                                    let rhs = match operator {
                                        AssignmentOperator::Assign => self.lower_expression(value),
                                        other => {
                                            let fkind = layout
                                                .field_kinds
                                                .get(&property.name)
                                                .copied()
                                                .unwrap_or(MirValueKind::Unknown);
                                            let cur = self.expression_id_with_meta(
                                                MirExpression::HeapLoad {
                                                    object: obj,
                                                    offset: 2 + slot,
                                                },
                                                fkind,
                                                layout.field_classes.get(&property.name).cloned(),
                                            );
                                            let r = self.lower_expression(value);
                                            let bin_op = compound_assignment_operator_text(*other);
                                            self.expression_id(MirExpression::Binary {
                                                op: bin_op.to_owned(),
                                                left: cur,
                                                right: r,
                                            })
                                        }
                                    };
                                    return self.expression_id(MirExpression::HeapStore {
                                        object: obj,
                                        offset: 2 + slot,
                                        value: rhs,
                                    });
                                }
                            }
                        }
                    }
                }
                if let ast::ExpressionKind::Index {
                    object,
                    index,
                    optional: false,
                } = &target.kind
                {
                    if matches!(operator, AssignmentOperator::Assign) {
                        let lowered_obj = self.lower_expression(object);
                        let lowered_idx = self.lower_expression(index);
                        let lowered_val = self.lower_expression(value);
                        if let Some(cls_name) = self.expr_class_name(lowered_obj) {
                            if let Some(&(vslot, _, _, _)) = self
                                .classes
                                .get(&cls_name)
                                .and_then(|c| c.methods.get("set"))
                            {
                                return self.expression_id(MirExpression::VirtualCall {
                                    object: lowered_obj,
                                    vtable_slot: vslot,
                                    args: vec![
                                        MirCallArg::Value(lowered_idx),
                                        MirCallArg::Value(lowered_val),
                                    ],
                                });
                            }
                        }
                        let tuple = self.expression_id(MirExpression::ArrayLiteral {
                            element_kinds: vec![
                                self.infer_expr_value_kind(lowered_obj),
                                self.infer_expr_value_kind(lowered_idx),
                                self.infer_expr_value_kind(lowered_val),
                            ],
                            elements: vec![lowered_obj, lowered_idx, lowered_val],
                        });
                        return self.expression_id(MirExpression::Assign {
                            target: String::new(),
                            op: None,
                            value: tuple,
                        });
                    }
                }
                let name = match self.lower_assignment_target(target) {
                    Some(MirTarget::Local { name }) => name,
                    _ => {
                        self.diagnose(&target.span, "该赋值目标");
                        return self.expression_id(MirExpression::Missing);
                    }
                };
                let op = match operator {
                    AssignmentOperator::Assign => None,
                    other => Some(compound_assignment_operator_text(*other).to_owned()),
                };
                let value = self.lower_expression(value);
                self.expression_id(MirExpression::Assign {
                    target: name,
                    op,
                    value,
                })
            }
            ast::ExpressionKind::Call {
                callee,
                arguments,
                optional,
                trailing_closure,
                type_arguments,
            } => {
                if !*optional {
                    if let Some(std_id) = self.lower_stdlib_call(
                        callee,
                        arguments,
                        trailing_closure.is_some(),
                        *optional,
                    ) {
                        return std_id;
                    }
                }
                // `Timer` static scheduling helpers (`std/async` 1.15.7).
                if !*optional {
                    if let ast::ExpressionKind::Member {
                        object, property, ..
                    } = &callee.kind
                    {
                        if let ast::ExpressionKind::Identifier(id) = &object.kind {
                            if self.timer_aliases.contains(&id.name) {
                                if let Some(expr) = self.lower_timer_static_call(
                                    &property.name,
                                    arguments,
                                    trailing_closure.as_deref(),
                                ) {
                                    return expr;
                                }
                            }
                            if self.abort_signal_aliases.contains(&id.name)
                                && property.name == "abort"
                            {
                                let reason = arguments.first().and_then(|arg| match arg {
                                    ast::CallArgument::Expression(e) => {
                                        Some(self.lower_expression(e))
                                    }
                                    _ => None,
                                });
                                return self
                                    .expression_id(MirExpression::AbortSignalAbort { reason });
                            }
                            if self.abort_signal_aliases.contains(&id.name)
                                && property.name == "timeout"
                            {
                                let milliseconds = match arguments.first() {
                                    Some(ast::CallArgument::Expression(e)) => {
                                        self.lower_expression(e)
                                    }
                                    _ => self.expression_id(MirExpression::Literal(
                                        MirLiteral::Undefined,
                                    )),
                                };
                                return self.expression_id(MirExpression::AbortSignalTimeout {
                                    milliseconds,
                                });
                            }
                            if self.abort_signal_aliases.contains(&id.name)
                                && property.name == "any"
                            {
                                let values = match arguments.first() {
                                    Some(ast::CallArgument::Expression(e)) => {
                                        self.lower_expression(e)
                                    }
                                    _ => self.expression_id(MirExpression::Literal(
                                        MirLiteral::Undefined,
                                    )),
                                };
                                let iterable_plan = self.iterable_plan(values);
                                return self.expression_id(MirExpression::AbortSignalAny {
                                    values,
                                    iterable_plan,
                                });
                            }
                        }
                    }
                }
                // `super(args...)` constructor call inside derived class constructor.
                if !*optional && matches!(callee.kind, ast::ExpressionKind::Super) {
                    if let Some(parent_ctor) = self
                        .current_class
                        .as_deref()
                        .and_then(|c| self.classes.get(c))
                        .and_then(|l| l.parent_name.as_deref())
                        .and_then(|p| self.classes.get(p))
                        .map(|p| p.ctor_fn.clone())
                    {
                        let this_ref = self.expression_id(MirExpression::Local {
                            name: "$this".to_owned(),
                        });
                        let mut args = vec![MirCallArg::Value(this_ref)];
                        let mut has_spread = false;
                        for argument in arguments {
                            match argument {
                                ast::CallArgument::Expression(arg) => {
                                    args.push(MirCallArg::Value(self.lower_expression(arg)));
                                }
                                ast::CallArgument::Spread(spread) => {
                                    has_spread = true;
                                    args.push(MirCallArg::Spread(
                                        self.lower_expression(&spread.argument),
                                    ));
                                }
                            }
                        }
                        let ctor_callee =
                            self.expression_id(MirExpression::Local { name: parent_ctor });
                        if has_spread {
                            return self.expression_id(MirExpression::SpreadCall {
                                callee: ctor_callee,
                                args,
                            });
                        }
                        let args = args
                            .into_iter()
                            .map(|a| match a {
                                MirCallArg::Value(id) | MirCallArg::Spread(id) => id,
                            })
                            .collect();
                        return self.expression_id(MirExpression::Call {
                            callee: ctor_callee,
                            args,
                        });
                    }
                }

                if !*optional {
                    if let Some(class_key) = self
                        .resolve_qualified_name(callee)
                        .filter(|k| self.classes.contains_key(k))
                    {
                        return self.lower_new_object_for_class(
                            &class_key,
                            arguments,
                            trailing_closure.as_deref(),
                            type_arguments,
                        );
                    }
                    if let ast::ExpressionKind::Identifier(id) = &callee.kind {
                        let gen_key = self.qual_name(&id.name);
                        if let Some(gen_class) = self.generator_classes.get(&gen_key).cloned() {
                            let mut call_args = Vec::with_capacity(arguments.len());
                            for arg in arguments {
                                match arg {
                                    ast::CallArgument::Expression(e) => {
                                        call_args.push(MirCallArg::Value(self.lower_expression(e)));
                                    }
                                    ast::CallArgument::Spread(s) => {
                                        call_args.push(MirCallArg::Spread(
                                            self.lower_expression(&s.argument),
                                        ));
                                    }
                                }
                            }
                            if let Some(layout) = self.classes.get(&gen_class).cloned() {
                                return self.expression_id_with_meta(
                                    MirExpression::NewObject {
                                        class_id: layout.class_id,
                                        class_name: layout.name.clone(),
                                        field_count: layout.fields.len(),
                                        ctor_fn: layout.ctor_fn,
                                        args: call_args,
                                        type_descs: Vec::new(),
                                    },
                                    MirValueKind::Unknown,
                                    Some(layout.name),
                                );
                            }
                        }
                    }
                }

                // `super.method(args...)` static dispatch to parent class method.
                if !*optional {
                    if let ast::ExpressionKind::Member {
                        object,
                        property,
                        optional: false,
                    } = &callee.kind
                    {
                        if let ast::ExpressionKind::Identifier(id) = &object.kind {
                            if self.promise_aliases.contains(&id.name) {
                                if property.name == "resolve" {
                                    let val = match arguments.first() {
                                        Some(ast::CallArgument::Expression(e)) => {
                                            self.lower_expression(e)
                                        }
                                        _ => self.expression_id(MirExpression::Literal(
                                            MirLiteral::Undefined,
                                        )),
                                    };
                                    return self.expression_id(MirExpression::PromiseResolve {
                                        value: val,
                                    });
                                }
                                if property.name == "reject" {
                                    let reason = match arguments.first() {
                                        Some(ast::CallArgument::Expression(e)) => {
                                            self.lower_expression(e)
                                        }
                                        _ => self.expression_id(MirExpression::Literal(
                                            MirLiteral::Undefined,
                                        )),
                                    };
                                    return self
                                        .expression_id(MirExpression::PromiseReject { reason });
                                }
                                if property.name == "withResolvers" {
                                    return self.expression_id(MirExpression::PromiseWithResolvers);
                                }
                                if matches!(property.name.as_str(), "all" | "race" | "any") {
                                    let values = match arguments.first() {
                                        Some(ast::CallArgument::Expression(e)) => {
                                            self.lower_expression(e)
                                        }
                                        _ => self.expression_id(MirExpression::Literal(
                                            MirLiteral::Undefined,
                                        )),
                                    };
                                    let iterable_plan = self.iterable_plan(values);
                                    let kind = match property.name.as_str() {
                                        "all" => MirPromiseCombinator::All,
                                        "race" => MirPromiseCombinator::Race,
                                        _ => MirPromiseCombinator::Any,
                                    };
                                    let mode = if property.name == "all" {
                                        match arguments.get(1) {
                                            Some(ast::CallArgument::Expression(e)) => {
                                                Some(self.lower_expression(e))
                                            }
                                            _ => None,
                                        }
                                    } else {
                                        None
                                    };
                                    return self.expression_id(MirExpression::PromiseCombinator {
                                        kind,
                                        values,
                                        iterable_plan,
                                        mode,
                                    });
                                }
                            }
                        }
                        if matches!(object.kind, ast::ExpressionKind::Super) {
                            if let Some((_, parent_fn, ret_kind, ret_cls)) = self
                                .current_class
                                .as_deref()
                                .and_then(|c| self.classes.get(c))
                                .and_then(|l| l.parent_name.as_deref())
                                .and_then(|p| self.classes.get(p))
                                .and_then(|p| p.methods.get(&property.name))
                                .cloned()
                            {
                                let this_ref = self.expression_id(MirExpression::Local {
                                    name: "$this".to_owned(),
                                });
                                let mut args = vec![this_ref];
                                for argument in arguments {
                                    if let ast::CallArgument::Expression(arg) = argument {
                                        args.push(self.lower_expression(arg));
                                    }
                                }
                                let fn_callee =
                                    self.expression_id(MirExpression::Local { name: parent_fn });
                                return self.expression_id_with_meta(
                                    MirExpression::Call {
                                        callee: fn_callee,
                                        args,
                                    },
                                    ret_kind,
                                    ret_cls,
                                );
                            }
                        }

                        // Tagged enum variant construction: `EnumName.Variant(args...)`.
                        if trailing_closure.is_none() {
                            if let Some(enum_key) = self.resolve_qualified_name(object) {
                                if let Some(&(tag, _arity)) = self
                                    .tagged_enums
                                    .get(&enum_key)
                                    .and_then(|variants| variants.get(&property.name))
                                {
                                    let mut fields = Vec::with_capacity(arguments.len());
                                    let mut segments = Vec::with_capacity(arguments.len());
                                    let mut has_spread = false;
                                    for argument in arguments {
                                        match argument {
                                            ast::CallArgument::Expression(arg) => {
                                                let id = self.lower_expression(arg);
                                                fields.push(id);
                                                segments.push(MirArraySegment::Value(id));
                                            }
                                            ast::CallArgument::Spread(spread) => {
                                                has_spread = true;
                                                let id = self.lower_expression(&spread.argument);
                                                segments.push(MirArraySegment::Spread(id));
                                            }
                                        }
                                    }
                                    if has_spread {
                                        return self.expression_id(
                                            MirExpression::TaggedEnumSpread { tag, segments },
                                        );
                                    }
                                    return self
                                        .expression_id(MirExpression::TaggedEnum { tag, fields });
                                }
                                // Static class method call: `ClassName.staticMethod(args...)`.
                                if let Some(static_fn) = self
                                    .classes
                                    .get(&enum_key)
                                    .and_then(|c| c.static_methods.get(&property.name))
                                    .cloned()
                                {
                                    let ret_kind = self
                                        .function_return_kinds
                                        .get(&static_fn)
                                        .copied()
                                        .unwrap_or(MirValueKind::Unknown);
                                    let ret_cls =
                                        self.function_return_classes.get(&static_fn).cloned();
                                    let mut call_args = Vec::new();
                                    let mut has_spread = false;
                                    for arg in arguments {
                                        match arg {
                                            ast::CallArgument::Expression(e) => {
                                                call_args.push(MirCallArg::Value(
                                                    self.lower_expression(e),
                                                ));
                                            }
                                            ast::CallArgument::Spread(s) => {
                                                has_spread = true;
                                                call_args.push(MirCallArg::Spread(
                                                    self.lower_expression(&s.argument),
                                                ));
                                            }
                                        }
                                    }
                                    let fn_callee = self
                                        .expression_id(MirExpression::Local { name: static_fn });
                                    if has_spread {
                                        return self.expression_id_with_meta(
                                            MirExpression::SpreadCall {
                                                callee: fn_callee,
                                                args: call_args,
                                            },
                                            ret_kind,
                                            ret_cls,
                                        );
                                    }
                                    let args = call_args
                                        .into_iter()
                                        .map(|a| match a {
                                            MirCallArg::Value(id) | MirCallArg::Spread(id) => id,
                                        })
                                        .collect();
                                    return self.expression_id_with_meta(
                                        MirExpression::Call {
                                            callee: fn_callee,
                                            args,
                                        },
                                        ret_kind,
                                        ret_cls,
                                    );
                                }
                            }
                        }

                        // Instance virtual method call: `obj.method(args...)`.
                        if self.resolve_qualified_name(object).is_none() {
                            let obj_expr = self.lower_expression(object);
                            let cls_name = self.expr_class_name(obj_expr);
                            let method_dispatch = if let Some(ref cls_name) = cls_name {
                                self.classes
                                    .get(cls_name)
                                    .and_then(|c| c.methods.get(&property.name))
                                    .map(|&(vslot, _, ret_kind, ref ret_cls)| {
                                        (vslot, ret_kind, ret_cls.clone())
                                    })
                            } else if let Some(iface_key) = self.expr_interface_name(obj_expr) {
                                self.interface_method_slot(&iface_key, &property.name)
                            } else {
                                None
                            };
                            if let Some((vslot, ret_kind, ret_cls)) = method_dispatch {
                                let mut call_args = Vec::with_capacity(
                                    arguments.len() + usize::from(trailing_closure.is_some()),
                                );
                                for argument in arguments {
                                    match argument {
                                        ast::CallArgument::Expression(arg) => {
                                            call_args.push(MirCallArg::Value(
                                                self.lower_expression(arg),
                                            ));
                                        }
                                        ast::CallArgument::Spread(spread) => {
                                            call_args.push(MirCallArg::Spread(
                                                self.lower_expression(&spread.argument),
                                            ));
                                        }
                                    }
                                }
                                if let Some(closure) = trailing_closure {
                                    let mut nested = Vec::new();
                                    let clos_expr =
                                        self.lower_arrow_function_inner(closure, true, &mut nested);
                                    self.module.statements.extend(nested);
                                    call_args.push(MirCallArg::Value(clos_expr));
                                }
                                return self.expression_id_with_meta(
                                    MirExpression::VirtualCall {
                                        object: obj_expr,
                                        vtable_slot: vslot,
                                        args: call_args,
                                    },
                                    ret_kind,
                                    ret_cls,
                                );
                            }
                            if let Some(cls_name) = cls_name {
                                // If the member is a field holding a closure, load it and call it.
                                if let Some(&slot) = self
                                    .classes
                                    .get(&cls_name)
                                    .and_then(|c| c.fields.get(&property.name))
                                {
                                    let clos_expr = self.expression_id(MirExpression::HeapLoad {
                                        object: obj_expr,
                                        offset: 2 + slot,
                                    });
                                    let mut call_args = Vec::new();
                                    let mut has_spread = false;
                                    for argument in arguments {
                                        match argument {
                                            ast::CallArgument::Expression(arg) => {
                                                call_args.push(MirCallArg::Value(
                                                    self.lower_expression(arg),
                                                ));
                                            }
                                            ast::CallArgument::Spread(spread) => {
                                                has_spread = true;
                                                call_args.push(MirCallArg::Spread(
                                                    self.lower_expression(&spread.argument),
                                                ));
                                            }
                                        }
                                    }
                                    if has_spread {
                                        return self.expression_id(MirExpression::SpreadCall {
                                            callee: clos_expr,
                                            args: call_args,
                                        });
                                    }
                                    let args = call_args
                                        .into_iter()
                                        .map(|a| match a {
                                            MirCallArg::Value(id) | MirCallArg::Spread(id) => id,
                                        })
                                        .collect();
                                    return self.expression_id(MirExpression::Call {
                                        callee: clos_expr,
                                        args,
                                    });
                                }
                            }
                            if matches!(
                                property.name.as_str(),
                                "then"
                                    | "catch"
                                    | "finally"
                                    | "abort"
                                    | "dispose"
                                    | "reset"
                                    | "onAbort"
                                    | "waitAborted"
                                    | "resolve"
                                    | "reject"
                            ) {
                                let mut call_args = Vec::new();
                                let mut has_spread = false;
                                for argument in arguments {
                                    match argument {
                                        ast::CallArgument::Expression(arg) => {
                                            call_args.push(MirCallArg::Value(
                                                self.lower_expression(arg),
                                            ));
                                        }
                                        ast::CallArgument::Spread(spread) => {
                                            has_spread = true;
                                            call_args.push(MirCallArg::Spread(
                                                self.lower_expression(&spread.argument),
                                            ));
                                        }
                                    }
                                }
                                if let Some(closure) = trailing_closure {
                                    let mut nested = Vec::new();
                                    let clos_expr =
                                        self.lower_arrow_function_inner(closure, true, &mut nested);
                                    self.module.statements.extend(nested);
                                    call_args.push(MirCallArg::Value(clos_expr));
                                }
                                if !has_spread {
                                    let args = call_args
                                        .into_iter()
                                        .map(|a| match a {
                                            MirCallArg::Value(id) | MirCallArg::Spread(id) => id,
                                        })
                                        .collect();
                                    let member = self.expression_id(MirExpression::Member {
                                        object: obj_expr,
                                        property: property.name.clone(),
                                    });
                                    return self.expression_id_with_meta(
                                        MirExpression::Call {
                                            callee: member,
                                            args,
                                        },
                                        MirValueKind::Unknown,
                                        None,
                                    );
                                }
                            }
                        }
                    }
                }

                // Generic function call: pass hidden type descriptor arguments.
                if !*optional && trailing_closure.is_none() {
                    if let ast::ExpressionKind::Identifier(id) = &callee.kind {
                        let fn_key = self.qual_name(&id.name);
                        if self
                            .function_type_params
                            .get(&fn_key)
                            .is_some_and(|tps| !tps.is_empty())
                        {
                            let mut args = Vec::new();
                            let mut has_spread = false;
                            for argument in arguments {
                                match argument {
                                    ast::CallArgument::Expression(arg) => {
                                        args.push(self.lower_expression(arg));
                                    }
                                    ast::CallArgument::Spread(spread) => {
                                        has_spread = true;
                                        args.push(self.lower_expression(&spread.argument));
                                    }
                                }
                            }
                            if !has_spread {
                                let type_params = self
                                    .function_type_params
                                    .get(&fn_key)
                                    .cloned()
                                    .unwrap_or_default();
                                let param_types = self
                                    .function_param_types
                                    .get(&fn_key)
                                    .cloned()
                                    .unwrap_or_default();
                                let mut type_args = Vec::new();
                                for (idx, tp) in type_params.iter().enumerate() {
                                    if let Some(ty) = type_arguments.get(idx) {
                                        if let Some(expr) = self.type_desc_expr_for_node(ty) {
                                            type_args.push(expr);
                                            continue;
                                        }
                                    }
                                    let inferred = param_types
                                        .iter()
                                        .position(|pty| {
                                            pty.as_ref().is_some_and(|t| type_node_is_named(t, tp))
                                        })
                                        .and_then(|pos| args.get(pos).copied())
                                        .or_else(|| args.first().copied())
                                        .map(|arg| self.infer_type_desc_expr(arg));
                                    let expr = inferred.unwrap_or_else(|| {
                                        let index = self.push_type_desc(MirTypeDesc::Primitive(9));
                                        self.expression_id(MirExpression::TypeDesc(index))
                                    });
                                    type_args.push(expr);
                                }
                                let callee_expr = self.expression_id(MirExpression::Local {
                                    name: fn_key.clone(),
                                });
                                let ret_kind = self
                                    .function_return_kinds
                                    .get(&fn_key)
                                    .copied()
                                    .unwrap_or(MirValueKind::Unknown);
                                let ret_cls = self.function_return_classes.get(&fn_key).cloned();
                                return self.expression_id_with_meta(
                                    MirExpression::GenericCall {
                                        callee: callee_expr,
                                        args,
                                        type_args,
                                    },
                                    ret_kind,
                                    ret_cls,
                                );
                            }
                        }
                    }
                }

                let mut lowered_callee = self.lower_expression(callee);
                let mut has_spread = false;
                let mut call_args =
                    Vec::with_capacity(arguments.len() + usize::from(trailing_closure.is_some()));
                for argument in arguments {
                    match argument {
                        ast::CallArgument::Expression(arg) => {
                            call_args.push(MirCallArg::Value(self.lower_expression(arg)));
                        }
                        ast::CallArgument::Spread(spread) => {
                            has_spread = true;
                            call_args
                                .push(MirCallArg::Spread(self.lower_expression(&spread.argument)));
                        }
                    }
                }
                if let Some(closure) = trailing_closure {
                    let mut nested = Vec::new();
                    let clos_expr = self.lower_arrow_function_inner(closure, true, &mut nested);
                    self.module.statements.extend(nested);
                    call_args.push(MirCallArg::Value(clos_expr));
                }
                if !*optional && !has_spread {
                    if let ast::ExpressionKind::Identifier(id) = &callee.kind {
                        let args = call_args
                            .iter()
                            .map(|arg| match arg {
                                MirCallArg::Value(id) | MirCallArg::Spread(id) => *id,
                            })
                            .collect::<Vec<_>>();
                        if let Some(symbol) = self.select_overload_symbol(&id.name, &args) {
                            lowered_callee =
                                self.expression_id(MirExpression::Local { name: symbol });
                        }
                    }
                }
                let call_stdkind = if !*optional && !has_spread {
                    match self.expression(lowered_callee) {
                        MirExpression::Local { name } => {
                            let name = name.clone();
                            let fn_key = self
                                .module
                                .function_aliases
                                .get(&name)
                                .cloned()
                                .unwrap_or_else(|| name.clone());
                            self.function_return_stdkinds
                                .get(&fn_key)
                                .or_else(|| self.function_return_stdkinds.get(&name))
                                .copied()
                        }
                        _ => None,
                    }
                } else {
                    None
                };

                if *optional {
                    self.expression_id(MirExpression::OptionalCall {
                        callee: lowered_callee,
                        args: call_args,
                    })
                } else if has_spread {
                    self.expression_id(MirExpression::SpreadCall {
                        callee: lowered_callee,
                        args: call_args,
                    })
                } else {
                    let args = call_args
                        .into_iter()
                        .map(|arg| match arg {
                            MirCallArg::Value(id) | MirCallArg::Spread(id) => id,
                        })
                        .collect();
                    let call = self.expression_id(MirExpression::Call {
                        callee: lowered_callee,
                        args,
                    });
                    if let Some(sk) = call_stdkind {
                        self.mark_stdlib(call, sk);
                    }
                    call
                }
            }
            ast::ExpressionKind::Member {
                object,
                property,
                optional,
            } => {
                if !*optional {
                    if let Some(parent_key) = self.resolve_qualified_name(object) {
                        if let Some(lit) = self
                            .const_enums
                            .get(&parent_key)
                            .and_then(|members| members.get(&property.name))
                            .cloned()
                        {
                            return self.expression_id(MirExpression::Literal(lit));
                        }
                        if let Some(cls) = self.classes.get(&parent_key).cloned() {
                            if let Some(getter_fn) = cls.static_getters.get(&property.name) {
                                let ret_kind = self
                                    .function_return_kinds
                                    .get(getter_fn)
                                    .copied()
                                    .unwrap_or(MirValueKind::Unknown);
                                let ret_cls = self.function_return_classes.get(getter_fn).cloned();
                                let callee = self.expression_id(MirExpression::Local {
                                    name: getter_fn.clone(),
                                });
                                return self.expression_id_with_meta(
                                    MirExpression::Call {
                                        callee,
                                        args: Vec::new(),
                                    },
                                    ret_kind,
                                    ret_cls,
                                );
                            }
                            if let Some(global_sym) = cls.static_fields.get(&property.name) {
                                let kind = self
                                    .local_value_kinds
                                    .get(global_sym)
                                    .copied()
                                    .unwrap_or(MirValueKind::Unknown);
                                return self.expression_id_with_meta(
                                    MirExpression::Local {
                                        name: global_sym.clone(),
                                    },
                                    kind,
                                    None,
                                );
                            }
                        }
                        if let Some(qual_sym) = self
                            .namespaces
                            .get(&parent_key)
                            .and_then(|members| members.get(&property.name))
                            .cloned()
                        {
                            return self.expression_id(MirExpression::Local { name: qual_sym });
                        }
                    }
                }
                if !*optional {
                    if let Some(std_member) =
                        self.lower_stdlib_member(expression, object, &property.name)
                    {
                        return std_member;
                    }
                }
                let lowered_obj = self.lower_expression(object);
                if *optional {
                    if let Some(sk) = self.stdlib_expr_kinds.get(&lowered_obj.0).copied() {
                        if let Some((op, kind, res_std)) =
                            Self::std_member_op(sk, property.name.as_str())
                        {
                            let undefined =
                                self.expression_id(MirExpression::Literal(MirLiteral::Undefined));
                            let condition = self.expression_id(MirExpression::Binary {
                                op: "!=".to_owned(),
                                left: lowered_obj,
                                right: undefined,
                            });
                            let when_true = self.stdlib_make_call(
                                op.to_owned(),
                                vec![lowered_obj],
                                kind,
                                res_std,
                            );
                            return self.expression_id_with_meta(
                                MirExpression::Conditional {
                                    condition,
                                    when_true,
                                    when_false: undefined,
                                },
                                kind,
                                None,
                            );
                        }
                    }
                }
                if !*optional {
                    if let Some(cls_name) = self.expr_class_name(lowered_obj) {
                        if let Some(layout) = self.classes.get(&cls_name).cloned() {
                            if let Some(&(get_slot, ret_kind, ref ret_cls)) =
                                layout.getters.get(&property.name)
                            {
                                return self.expression_id_with_meta(
                                    MirExpression::VirtualCall {
                                        object: lowered_obj,
                                        vtable_slot: get_slot,
                                        args: Vec::new(),
                                    },
                                    ret_kind,
                                    ret_cls.clone(),
                                );
                            }
                            if let Some(&slot) = layout.fields.get(&property.name) {
                                let fkind = layout
                                    .field_kinds
                                    .get(&property.name)
                                    .copied()
                                    .unwrap_or(MirValueKind::Unknown);
                                let fcls = layout.field_classes.get(&property.name).cloned();
                                return self.expression_id_with_meta(
                                    MirExpression::HeapLoad {
                                        object: lowered_obj,
                                        offset: 2 + slot,
                                    },
                                    fkind,
                                    fcls,
                                );
                            }
                        }
                    }
                }
                let property = property.name.clone();
                if *optional {
                    self.expression_id(MirExpression::OptionalMember {
                        object: lowered_obj,
                        property,
                    })
                } else {
                    self.expression_id(MirExpression::Member {
                        object: lowered_obj,
                        property,
                    })
                }
            }
            ast::ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                let condition = self.lower_expression(condition);
                let when_true = self.lower_expression(when_true);
                let when_false = self.lower_expression(when_false);
                self.expression_id(MirExpression::Conditional {
                    condition,
                    when_true,
                    when_false,
                })
            }
            ast::ExpressionKind::Index {
                object,
                index,
                optional,
            } => {
                let lowered_obj = self.lower_expression(object);
                let lowered_idx = self.lower_expression(index);
                if !*optional {
                    if let Some(cls_name) = self.expr_class_name(lowered_obj) {
                        if let Some(&(vslot, _, ret_kind, ref ret_cls)) = self
                            .classes
                            .get(&cls_name)
                            .and_then(|c| c.methods.get("get"))
                        {
                            return self.expression_id_with_meta(
                                MirExpression::VirtualCall {
                                    object: lowered_obj,
                                    vtable_slot: vslot,
                                    args: vec![MirCallArg::Value(lowered_idx)],
                                },
                                ret_kind,
                                ret_cls.clone(),
                            );
                        }
                    }
                }
                if *optional {
                    self.expression_id(MirExpression::OptionalIndex {
                        object: lowered_obj,
                        index: lowered_idx,
                    })
                } else {
                    self.expression_id(MirExpression::Index {
                        object: lowered_obj,
                        index: lowered_idx,
                    })
                }
            }
            ast::ExpressionKind::ArrayLiteral(elements) => {
                let has_spread = elements
                    .iter()
                    .any(|e| matches!(e, ast::ArrayElement::Spread(_)));
                if has_spread {
                    let mut segments = Vec::with_capacity(elements.len());
                    for element in elements {
                        match element {
                            ast::ArrayElement::Expression(expr) => {
                                segments.push(MirArraySegment::Value(self.lower_expression(expr)));
                            }
                            ast::ArrayElement::Spread(spread) => {
                                segments.push(MirArraySegment::Spread(
                                    self.lower_expression(&spread.argument),
                                ));
                            }
                            ast::ArrayElement::Hole => {
                                let undef = self
                                    .expression_id(MirExpression::Literal(MirLiteral::Undefined));
                                segments.push(MirArraySegment::Value(undef));
                            }
                        }
                    }
                    self.expression_id(MirExpression::ArrayConcat { elements: segments })
                } else {
                    let mut lowered = Vec::with_capacity(elements.len());
                    let mut lowered_kinds = Vec::with_capacity(elements.len());
                    for element in elements {
                        match element {
                            ast::ArrayElement::Expression(expression) => {
                                let lowered_element = self.lower_expression(expression);
                                lowered_kinds.push(self.infer_expr_value_kind(lowered_element));
                                lowered.push(lowered_element);
                            }
                            ast::ArrayElement::Hole => {
                                let undef = self
                                    .expression_id(MirExpression::Literal(MirLiteral::Undefined));
                                lowered_kinds.push(MirValueKind::Undefined);
                                lowered.push(undef);
                            }
                            ast::ArrayElement::Spread(_) => unreachable!(),
                        }
                    }
                    self.expression_id(MirExpression::ArrayLiteral {
                        element_kinds: lowered_kinds,
                        elements: lowered,
                    })
                }
            }
            ast::ExpressionKind::Template(template) => {
                let mut quasis = Vec::with_capacity(template.quasis.len());
                for quasi in &template.quasis {
                    quasis.push(quasi.raw.clone());
                }
                let mut parts = Vec::with_capacity(template.expressions.len());
                for expression in &template.expressions {
                    parts.push(self.lower_expression(expression));
                }
                self.expression_id(MirExpression::TemplateConcat { quasis, parts })
            }
            ast::ExpressionKind::Await(inner) => {
                let lowered = self.lower_expression(inner);
                let awaited = self.expression_id(MirExpression::Await { operand: lowered });
                let kind = self.infer_expr_value_kind(awaited);
                self.expression_value_kinds[awaited.0] = kind;
                if let Some(std_kind) = self.stdlib_expr_kinds.get(&lowered.0).copied() {
                    self.stdlib_expr_kinds.insert(awaited.0, std_kind);
                }
                awaited
            }
            ast::ExpressionKind::Match(match_expr) => self.lower_match(match_expr),
            other => {
                let _ = other;
                self.diagnose(
                    &expression.span,
                    format!("该表达式（`{}`）", expression_kind_name(other)),
                );
                self.expression_id(MirExpression::Missing)
            }
        }
    }
}
