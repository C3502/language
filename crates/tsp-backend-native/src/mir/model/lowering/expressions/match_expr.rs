//! MIR expression lowering: match expr.

use super::*;

impl MirBuilder {
    /// Lowers a `match` expression. The subject is evaluated once into a
    /// synthetic local (`$match_subject_{n}`) so every arm test and binding
    /// reads the same value and a subject with side effects runs exactly once.
    /// Each arm becomes a [`MirMatchArm`]: a boolean pattern test, an optional
    /// guard, the local names its binding pattern captures, and the lowered
    /// body. Binding patterns bind the source identifier name directly (declared
    /// as a mutable local), so the body references it by name and the emitter
    /// stores the subject word into that slot before the body runs. Patterns the
    /// native subset cannot test at runtime (type, enum, array, rest, and hole
    /// patterns) are diagnosed as unsupported; literal, wildcard, binding, and
    /// or patterns are fully supported.
    pub(in crate::mir::model::lowering) fn lower_match(
        &mut self,
        match_expr: &ast::MatchExpression,
    ) -> MirExprId {
        let subject = self.lower_expression(&match_expr.subject);
        let subject_kind = self.infer_expr_value_kind(subject);
        // Evaluate the subject once into an internal local. The `$`-prefixed
        // name cannot collide with a user identifier, and the monotonic suffix
        // keeps nested matches on distinct slots.
        let subject_name = self.fresh_match_subject();
        self.declare_local_with_kind(subject_name.clone(), LocalKind::Mutable, subject_kind);
        let mut arms = Vec::with_capacity(match_expr.arms.len());
        let mut arm_std_kinds: Vec<Option<StdKind>> = Vec::with_capacity(match_expr.arms.len());
        for arm in &match_expr.arms {
            let subject_ref = self.expression_id(MirExpression::Local {
                name: subject_name.clone(),
            });
            let (test, bindings) = self.lower_match_pattern(&arm.pattern, subject_ref);
            let arm_scope = self.locals.len();
            for (name, expr, iface) in &bindings {
                let kind = self.infer_expr_value_kind(*expr);
                let cls = self.expr_class_name(*expr);
                self.declare_local_with_kind(name.clone(), LocalKind::Mutable, kind);
                if let Some(std_kind) = self.stdlib_expr_kinds.get(&expr.0).copied() {
                    self.stdlib_var_kinds.insert(name.clone(), std_kind);
                }
                if cls.is_some() {
                    self.update_local_class_name(name, cls);
                }
                if let Some(iface_key) = iface {
                    self.update_local_interface_name(name, Some(iface_key.clone()));
                }
            }
            let guard = arm.guard.as_ref().map(|guard| self.lower_expression(guard));
            let body = self.lower_match_body(&arm.body);
            let arm_std_kind = match &body {
                MirMatchBody::Expr(expr) => self.stdlib_expr_kinds.get(&expr.0).copied(),
                MirMatchBody::Block(_) => None,
            };
            arm_std_kinds.push(arm_std_kind);
            self.locals.truncate(arm_scope);
            arms.push(MirMatchArm {
                test,
                guard,
                bindings: bindings
                    .into_iter()
                    .map(|(name, expr, _)| (name, expr))
                    .collect(),
                body,
            });
        }
        let match_id = self.expression_id(MirExpression::Match {
            subject,
            subject_name,
            arms,
        });
        if let Some(first) = arm_std_kinds.first().copied().flatten() {
            if arm_std_kinds.iter().all(|kind| *kind == Some(first)) {
                self.mark_stdlib(match_id, first);
            }
        }
        match_id
    }

    pub(in crate::mir::model::lowering) fn lower_match_body(
        &mut self,
        body: &ast::MatchArmBody,
    ) -> MirMatchBody {
        match body {
            ast::MatchArmBody::Expression(expression) => {
                if let ast::ExpressionKind::Yield(yield_expr) = &expression.kind {
                    if !yield_expr.delegate {
                        let value = match &yield_expr.argument {
                            Some(arg) => self.lower_expression(arg),
                            None => {
                                self.expression_id(MirExpression::Literal(MirLiteral::Undefined))
                            }
                        };
                        return MirMatchBody::Expr(value);
                    }
                }
                MirMatchBody::Expr(self.lower_expression(expression))
            }
            ast::MatchArmBody::Block(block) => {
                self.match_block_depth += 1;
                let mut stmts = Vec::new();
                let statements = &block.statements;
                // A trailing expression statement without an explicit semicolon
                // delivers its value to the enclosing `match`, mirroring the
                // JavaScript backend and the language rule for match blocks.
                if let Some((last, init)) = statements.split_last() {
                    if let ast::StatementKind::Expression(statement) = &last.kind {
                        if !statement.has_semicolon
                            && !matches!(statement.expression.kind, ast::ExpressionKind::Yield(_))
                        {
                            stmts.extend(self.lower_statements(init));
                            let value = self.lower_expression(&statement.expression);
                            stmts.push(MirStatement::MatchYield { value });
                            self.match_block_depth -= 1;
                            return MirMatchBody::Block(stmts);
                        }
                    }
                }
                stmts.extend(self.lower_statements(statements));
                self.match_block_depth -= 1;
                MirMatchBody::Block(stmts)
            }
        }
    }

    pub(in crate::mir::model::lowering) fn lower_match_pattern(
        &mut self,
        pattern: &ast::Pattern,
        subject: MirExprId,
    ) -> MatchPatternResult {
        match &pattern.kind {
            ast::PatternKind::Wildcard | ast::PatternKind::Hole => (None, Vec::new()),
            ast::PatternKind::Binding(identifier) => {
                (None, vec![(identifier.name.clone(), subject, None)])
            }
            ast::PatternKind::Literal(literal) => {
                let value = self.lower_pattern_literal(literal);
                let test = self.expression_id(MirExpression::Binary {
                    op: "==".to_owned(),
                    left: subject,
                    right: value,
                });
                (Some(test), Vec::new())
            }
            ast::PatternKind::FloatConstant(identifier) => match identifier.name.as_str() {
                "null" | "undefined" => {
                    let zero = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
                    let test = self.expression_id(MirExpression::Binary {
                        op: "==".to_owned(),
                        left: subject,
                        right: zero,
                    });
                    (Some(test), Vec::new())
                }
                "NaN" => {
                    let test = self.expression_id(MirExpression::SpecialTest {
                        kind: MirSpecialTest::IsNaN,
                        operand: subject,
                    });
                    (Some(test), Vec::new())
                }
                "Infinity" => {
                    let test = self.expression_id(MirExpression::SpecialTest {
                        kind: MirSpecialTest::IsPositiveInfinity,
                        operand: subject,
                    });
                    (Some(test), Vec::new())
                }
                "-Infinity" => {
                    let test = self.expression_id(MirExpression::SpecialTest {
                        kind: MirSpecialTest::IsNegativeInfinity,
                        operand: subject,
                    });
                    (Some(test), Vec::new())
                }
                other => {
                    self.diagnose(&pattern.span, format!("特殊常量 `{other}` 模式"));
                    (None, Vec::new())
                }
            },
            ast::PatternKind::Or(alternatives) => {
                let mut tests: Vec<MirExprId> = Vec::new();
                let mut bindings = Vec::new();
                for alternative in alternatives {
                    let (test, alternative_bindings) =
                        self.lower_match_pattern(alternative, subject);
                    bindings.extend(alternative_bindings);
                    match test {
                        None => return (None, bindings),
                        Some(test) => tests.push(test),
                    }
                }
                let combined = tests.into_iter().reduce(|left, right| {
                    self.expression_id(MirExpression::ShortCircuit {
                        op: "||".to_owned(),
                        left,
                        right,
                    })
                });
                (combined, bindings)
            }
            ast::PatternKind::Enum {
                name,
                member,
                payload,
            } => {
                let enum_key = self.resolve_entity_name(name);
                if let Some(lit) = self
                    .const_enums
                    .get(&enum_key)
                    .and_then(|members| members.get(&member.name))
                    .cloned()
                {
                    let val = self.expression_id(MirExpression::Literal(lit));
                    let test = self.expression_id(MirExpression::Binary {
                        op: "==".to_owned(),
                        left: subject,
                        right: val,
                    });
                    return (Some(test), Vec::new());
                }
                if let Some(&(tag, _arity)) = self
                    .tagged_enums
                    .get(&enum_key)
                    .and_then(|variants| variants.get(&member.name))
                {
                    let zero = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
                    let non_null = self.expression_id(MirExpression::Binary {
                        op: "!=".to_owned(),
                        left: subject,
                        right: zero,
                    });
                    let tag_load = self.expression_id(MirExpression::HeapLoad {
                        object: subject,
                        offset: 0,
                    });
                    let expected_tag =
                        self.expression_id(MirExpression::Literal(MirLiteral::Int(tag)));
                    let tag_eq = self.expression_id(MirExpression::Binary {
                        op: "==".to_owned(),
                        left: tag_load,
                        right: expected_tag,
                    });
                    let mut combined = self.expression_id(MirExpression::ShortCircuit {
                        op: "&&".to_owned(),
                        left: non_null,
                        right: tag_eq,
                    });
                    let mut bindings = Vec::new();
                    if let Some(payload_pats) = payload {
                        let payload_kinds = self
                            .tagged_enum_payloads
                            .get(&enum_key)
                            .and_then(|variants| variants.get(&member.name))
                            .cloned()
                            .unwrap_or_default();
                        for (idx, sub_pat) in payload_pats.iter().enumerate() {
                            let (payload_kind, payload_std_kind) = payload_kinds
                                .get(idx)
                                .copied()
                                .unwrap_or((MirValueKind::Unknown, None));
                            let field_expr = self.expression_id_with_meta(
                                MirExpression::HeapLoad {
                                    object: subject,
                                    offset: 1 + idx,
                                },
                                payload_kind,
                                None,
                            );
                            if let Some(std_kind) = payload_std_kind {
                                self.stdlib_expr_kinds.insert(field_expr.0, std_kind);
                            }
                            let (sub_test, sub_bindings) =
                                self.lower_match_pattern(sub_pat, field_expr);
                            if let Some(sub_test) = sub_test {
                                combined = self.expression_id(MirExpression::ShortCircuit {
                                    op: "&&".to_owned(),
                                    left: combined,
                                    right: sub_test,
                                });
                            }
                            bindings.extend(sub_bindings);
                        }
                    }
                    return (Some(combined), bindings);
                }
                self.diagnose(
                    &pattern.span,
                    format!("未知枚举 `{enum_key}.{}` 模式", member.name),
                );
                (None, Vec::new())
            }
            ast::PatternKind::Array(array_pattern) => {
                let mut rest_pat: Option<&ast::Pattern> = None;
                let mut fixed_pats: Vec<&ast::Pattern> = Vec::new();
                for elem in &array_pattern.elements {
                    if let ast::PatternKind::Rest(inner) = &elem.kind {
                        rest_pat = Some(inner);
                    } else {
                        fixed_pats.push(elem);
                    }
                }
                let zero = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
                let non_null = self.expression_id(MirExpression::Binary {
                    op: "!=".to_owned(),
                    left: subject,
                    right: zero,
                });
                let len_expr = self.expression_id(MirExpression::Member {
                    object: subject,
                    property: "length".to_owned(),
                });
                let expected_len = self.expression_id(MirExpression::Literal(MirLiteral::Int(
                    fixed_pats.len() as i64,
                )));
                let len_op = if rest_pat.is_some() { ">=" } else { "==" };
                let len_check = self.expression_id(MirExpression::Binary {
                    op: len_op.to_owned(),
                    left: len_expr,
                    right: expected_len,
                });
                let mut combined = self.expression_id(MirExpression::ShortCircuit {
                    op: "&&".to_owned(),
                    left: non_null,
                    right: len_check,
                });
                let mut bindings = Vec::new();
                for (idx, sub_pat) in fixed_pats.iter().enumerate() {
                    let idx_expr =
                        self.expression_id(MirExpression::Literal(MirLiteral::Int(idx as i64)));
                    let elem_expr = self.expression_id(MirExpression::Index {
                        object: subject,
                        index: idx_expr,
                    });
                    let (sub_test, sub_bindings) = self.lower_match_pattern(sub_pat, elem_expr);
                    if let Some(sub_test) = sub_test {
                        combined = self.expression_id(MirExpression::ShortCircuit {
                            op: "&&".to_owned(),
                            left: combined,
                            right: sub_test,
                        });
                    }
                    bindings.extend(sub_bindings);
                }
                if let Some(rest_inner) = rest_pat {
                    let start = self.expression_id(MirExpression::Literal(MirLiteral::Int(
                        fixed_pats.len() as i64,
                    )));
                    let len_for_slice = self.expression_id(MirExpression::Member {
                        object: subject,
                        property: "length".to_owned(),
                    });
                    let count = self.expression_id(MirExpression::Binary {
                        op: "-".to_owned(),
                        left: len_for_slice,
                        right: start,
                    });
                    let callee = self.expression_id(MirExpression::Member {
                        object: subject,
                        property: "__slice__".to_owned(),
                    });
                    let slice = self.expression_id(MirExpression::Call {
                        callee,
                        args: vec![start, count],
                    });
                    let (rest_test, rest_bindings) = self.lower_match_pattern(rest_inner, slice);
                    if let Some(rest_test) = rest_test {
                        combined = self.expression_id(MirExpression::ShortCircuit {
                            op: "&&".to_owned(),
                            left: combined,
                            right: rest_test,
                        });
                    }
                    bindings.extend(rest_bindings);
                }
                (Some(combined), bindings)
            }
            ast::PatternKind::Type { binding, type_node } => {
                if let Some(target_kind) = primitive_type_pattern_kind(type_node) {
                    let subject_kind = self.infer_expr_value_kind(subject);
                    let test =
                        if matches!(target_kind, MirValueKind::Null | MirValueKind::Undefined) {
                            let zero =
                                self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
                            Some(self.expression_id(MirExpression::Binary {
                                op: "==".to_owned(),
                                left: subject,
                                right: zero,
                            }))
                        } else if subject_kind != MirValueKind::Unknown {
                            let matches = kind_matches_pattern(subject_kind, target_kind);
                            if matches {
                                None
                            } else {
                                Some(self.expression_id(MirExpression::Literal(
                                    MirLiteral::Boolean(false),
                                )))
                            }
                        } else {
                            None
                        };
                    let mut bindings = Vec::new();
                    if let Some(id) = binding {
                        bindings.push((id.name.clone(), subject, None));
                    }
                    return (test, bindings);
                }
                if let Some(class_key) =
                    self.resolve_type_node_class_name(type_node, self.namespace_prefix.as_deref())
                {
                    let target_class_id = self.classes[&class_key].class_id;
                    let test = self.expression_id(MirExpression::InstanceOf {
                        value: subject,
                        target_class_id,
                    });
                    let mut bindings = Vec::new();
                    if let Some(id) = binding {
                        // Record the narrowed class name on the bound expression so
                        // arm bodies can dispatch virtual methods on `id`.
                        let narrowed = self.expression_id_with_meta(
                            self.expression(subject).clone(),
                            MirValueKind::Unknown,
                            Some(class_key),
                        );
                        bindings.push((id.name.clone(), narrowed, None));
                    }
                    return (Some(test), bindings);
                }
                if let Some(iface_key) =
                    self.resolve_interface_key(type_node, self.namespace_prefix.as_deref())
                {
                    if let Some(target) = self.type_desc_expr_for_node(type_node) {
                        let test = self.expression_id(MirExpression::InstanceOfDesc {
                            value: subject,
                            target,
                        });
                        let mut bindings = Vec::new();
                        if let Some(id) = binding {
                            bindings.push((id.name.clone(), subject, Some(iface_key)));
                        }
                        return (Some(test), bindings);
                    }
                }
                if let Some(target) = self.type_desc_expr_for_node(type_node) {
                    let test = self.expression_id(MirExpression::InstanceOfDesc {
                        value: subject,
                        target,
                    });
                    let mut bindings = Vec::new();
                    if let Some(id) = binding {
                        bindings.push((id.name.clone(), subject, None));
                    }
                    return (Some(test), bindings);
                }
                self.diagnose(&pattern.span, "非类目标的类型模式");
                (None, Vec::new())
            }
            other => {
                self.diagnose(
                    &pattern.span,
                    format!("该模式（`{}`）", match_pattern_kind_name(other)),
                );
                (None, Vec::new())
            }
        }
    }

    /// Lowers a pattern literal into a MIR literal expression.
    pub(in crate::mir::model::lowering) fn lower_pattern_literal(
        &mut self,
        literal: &ast::PatternLiteral,
    ) -> MirExprId {
        match literal {
            ast::PatternLiteral::Int(text) => {
                let cleaned = text.replace('_', "");
                let value = parse_int_literal(&cleaned).unwrap_or(0);
                self.expression_id(MirExpression::Literal(MirLiteral::Int(value)))
            }
            ast::PatternLiteral::Float(text) => self.expression_id(MirExpression::Literal(
                MirLiteral::Float(text.replace('_', "").parse::<f64>().unwrap_or(0.0)),
            )),
            ast::PatternLiteral::String(literal) => self.expression_id(MirExpression::Literal(
                MirLiteral::String(literal.value.clone()),
            )),
            ast::PatternLiteral::Boolean(value) => {
                self.expression_id(MirExpression::Literal(MirLiteral::Boolean(*value)))
            }
            ast::PatternLiteral::Null => {
                self.expression_id(MirExpression::Literal(MirLiteral::Null))
            }
            ast::PatternLiteral::Undefined => {
                self.expression_id(MirExpression::Literal(MirLiteral::Undefined))
            }
        }
    }
}
