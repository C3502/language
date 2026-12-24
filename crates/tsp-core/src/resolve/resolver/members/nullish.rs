//! Resolver members: nullish.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn is_tuple_receiver(&mut self, expression: &Expression) -> bool {
        self.present_chain_operand_type(expression)
            .is_some_and(|type_id| {
                matches!(
                    self.types.get(type_id),
                    Some(StaticType::Tuple(_) | StaticType::ReadonlyTuple(_))
                )
            })
    }

    pub(in crate::resolve) fn joined_nullish_refinements(
        &mut self,
        mut first: NullishRefinements,
        second: &NullishRefinements,
    ) -> NullishRefinements {
        first.retain(|key, current| {
            let Some(&other) = second.get(key) else {
                return false;
            };
            if *current != other {
                *current = self.intern_union([*current, other]);
            }
            true
        });
        first
    }

    pub(in crate::resolve) fn join_nullish_refinements(&mut self, other: NullishRefinements) {
        let current = std::mem::take(&mut self.nullish_refinements);
        self.nullish_refinements = self.joined_nullish_refinements(current, &other);
    }

    pub(in crate::resolve) fn resolve_nullish_condition(
        &mut self,
        condition: &Expression,
    ) -> (NullishRefinements, NullishRefinements) {
        match &condition.kind {
            ExpressionKind::Parenthesized(inner) => return self.resolve_nullish_condition(inner),
            ExpressionKind::Unary {
                operator: UnaryOperator::Not,
                operand,
            } => {
                let (positive, negative) = self.resolve_nullish_condition(operand);
                self.check_unary_operator(operand, UnaryOperator::Not, condition.span);
                return (negative, positive);
            }
            ExpressionKind::Binary {
                left,
                right,
                operator: operator @ (BinaryOperator::LogicalAnd | BinaryOperator::LogicalOr),
            } => {
                let (positive, negative) = self.resolve_nullish_condition(left);
                let and = *operator == BinaryOperator::LogicalAnd;
                let (evaluate_right, skipped) = if and {
                    (positive, negative)
                } else {
                    (negative, positive)
                };
                self.nullish_refinements = evaluate_right;
                let evaluate = expression_boolean_literal(left) != Some(!and);
                let (positive, negative) = self.with_reachable_effects(evaluate, |resolver| {
                    resolver.resolve_nullish_condition(right)
                });
                self.check_binary_operator(left, right, *operator, condition.span);
                return if and {
                    let negative = self.joined_nullish_refinements(negative, &skipped);
                    (positive, negative)
                } else {
                    let positive = self.joined_nullish_refinements(positive, &skipped);
                    (positive, negative)
                };
            }
            _ => {}
        }
        self.resolve_expression(condition);
        let mut positive = self.nullish_refinements.clone();
        let mut negative = positive.clone();
        if let Some(identifier) = direct_identifier(condition) {
            if let Some(Binding {
                scope_id,
                type_id: Some(current),
                ..
            }) = self.lookup(&identifier.name)
            {
                if let Some((present, absent)) = self.boolean_condition_refinement(current) {
                    let key = (
                        scope_id,
                        self.quote_lookup_scope(&identifier.name).0.to_owned(),
                    );
                    positive.insert(key.clone(), present);
                    negative.insert(key, absent);
                } else if let Some(present) = self.non_nullish_type(current) {
                    if present != current {
                        let key = (
                            scope_id,
                            self.quote_lookup_scope(&identifier.name).0.to_owned(),
                        );
                        positive.insert(key, present);
                    }
                }
            }
        }
        if let ExpressionKind::InstanceOf { value, type_node } = &condition.kind {
            if let Some(identifier) = direct_identifier(value) {
                if let (Some(binding), Some(target)) = (
                    self.lookup(&identifier.name),
                    self.static_type_for_annotation(type_node),
                ) {
                    let name = self.quote_lookup_scope(&identifier.name).0.to_owned();
                    let narrowed = binding.type_id.filter(|&current| {
                        !matches!(self.types.get(current), Some(StaticType::Unknown))
                            && self.static_types_compatible(target, current)
                    });
                    positive.insert((binding.scope_id, name), narrowed.unwrap_or(target));
                }
            }
            return (positive, negative);
        }
        let Some((name, literal, equal)) = comparison_literal(condition) else {
            return (positive, negative);
        };
        let Some(Binding {
            scope_id,
            type_id: Some(current),
            ..
        }) = self.lookup(name)
        else {
            return (positive, negative);
        };
        let literal_type = literal;
        let literal = self.intern_type(literal_type.clone());
        let current_type = self.types.get(current).cloned();
        let (matched, remaining) = match current_type {
            Some(StaticType::Union(members)) if members.contains(&literal) => {
                let rest = members
                    .iter()
                    .copied()
                    .filter(|member| *member != literal)
                    .collect::<Vec<_>>();
                (literal, self.intern_union(rest))
            }
            Some(StaticType::Union(members)) => match &literal_type {
                StaticType::Literal(StaticLiteral::Boolean(value)) => {
                    let value = *value;
                    let boolean_member = members.iter().copied().find(|member| {
                        matches!(self.types.get(*member), Some(StaticType::Boolean))
                    });
                    let Some(boolean_member) = boolean_member else {
                        return (positive, negative);
                    };
                    let opposite =
                        self.intern_type(StaticType::Literal(StaticLiteral::Boolean(!value)));
                    let replace = |resolver: &mut Self, replacement| {
                        resolver.intern_union(members.iter().map(|member| {
                            if *member == boolean_member {
                                replacement
                            } else {
                                *member
                            }
                        }))
                    };
                    let matched = replace(self, literal);
                    let remaining = replace(self, opposite);
                    (matched, remaining)
                }
                StaticType::Literal(
                    StaticLiteral::String(_) | StaticLiteral::Int(_) | StaticLiteral::Float(_),
                ) => (literal, current),
                _ => return (positive, negative),
            },
            Some(StaticType::Unknown) => (current, current),
            Some(StaticType::Literal(existing)) => {
                let never = self.intern_type(StaticType::Never);
                if matches!(&literal_type, StaticType::Literal(literal) if *literal == existing) {
                    (current, never)
                } else {
                    (never, current)
                }
            }
            Some(StaticType::Boolean) => {
                let StaticType::Literal(StaticLiteral::Boolean(value)) = literal_type else {
                    return (positive, negative);
                };
                let opposite =
                    self.intern_type(StaticType::Literal(StaticLiteral::Boolean(!value)));
                (literal, opposite)
            }
            Some(StaticType::String)
                if matches!(literal_type, StaticType::Literal(StaticLiteral::String(_))) =>
            {
                (literal, current)
            }
            Some(StaticType::Int)
                if matches!(literal_type, StaticType::Literal(StaticLiteral::Int(_))) =>
            {
                (literal, current)
            }
            Some(StaticType::Float)
                if matches!(literal_type, StaticType::Literal(StaticLiteral::Float(_))) =>
            {
                (literal, current)
            }
            _ => return (positive, negative),
        };
        let key = (scope_id, self.quote_lookup_scope(name).0.to_owned());
        let (matched, other) = if equal {
            (matched, remaining)
        } else {
            (remaining, matched)
        };
        positive.insert(key.clone(), matched);
        negative.insert(key, other);
        (positive, negative)
    }

    pub(in crate::resolve) fn boolean_condition_refinement(
        &mut self,
        current: usize,
    ) -> Option<(usize, usize)> {
        let current_type = self.types.get(current).cloned()?;
        match current_type {
            StaticType::Boolean => {
                let present = self.intern_type(StaticType::Literal(StaticLiteral::Boolean(true)));
                let absent = self.intern_type(StaticType::Literal(StaticLiteral::Boolean(false)));
                Some((present, absent))
            }
            StaticType::Literal(StaticLiteral::Boolean(value)) => {
                let opposite =
                    self.intern_type(StaticType::Literal(StaticLiteral::Boolean(!value)));
                let never = self.intern_type(StaticType::Never);
                Some(if value {
                    (current, never)
                } else {
                    (never, opposite)
                })
            }
            StaticType::Union(members)
                if !members.is_empty()
                    && members.iter().all(|member| {
                        matches!(
                            self.types.get(*member),
                            Some(StaticType::Literal(StaticLiteral::Boolean(_)))
                        )
                    }) =>
            {
                let present = self.intern_type(StaticType::Literal(StaticLiteral::Boolean(true)));
                let absent = self.intern_type(StaticType::Literal(StaticLiteral::Boolean(false)));
                Some((present, absent))
            }
            _ => None,
        }
    }

    pub(in crate::resolve) fn invalidate_nullish_target(&mut self, target: &Expression) {
        if self.nullish_refinements.is_empty() && self.immediate_closure_writes.is_empty() {
            return;
        }
        match &target.kind {
            ExpressionKind::Identifier(identifier) => {
                if let Some(binding) = self.declared_binding(&identifier.name) {
                    let name = self.quote_lookup_scope(&identifier.name).0.to_owned();
                    self.invalidate_refinement((binding.scope_id, name));
                }
            }
            ExpressionKind::Parenthesized(inner) => self.invalidate_nullish_target(inner),
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(element) => {
                            self.invalidate_nullish_target(element)
                        }
                        ArrayElement::Spread(spread) => {
                            self.invalidate_nullish_target(&spread.argument)
                        }
                        ArrayElement::Hole => {}
                    }
                }
            }
            _ => {}
        }
    }

    pub(in crate::resolve) fn invalidate_refinement(&mut self, key: (usize, String)) {
        self.nullish_refinements.remove(&key);
        if let Some((depth, writes)) = self.immediate_closure_writes.last_mut() {
            if self
                .scopes
                .iter()
                .rposition(|scope| scope.is_function_boundary)
                == Some(*depth)
                && key.0 < self.scopes[*depth].id
            {
                writes.insert(key);
            }
        }
    }

    pub(in crate::resolve) fn assigned_binding_refinement(
        &mut self,
        target: &Expression,
        value: &Expression,
    ) -> Option<((usize, String), usize)> {
        let identifier = direct_identifier(target)?;
        let binding = self.declared_binding(&identifier.name)?;
        let declared = binding.type_id?;
        if self.static_type_may_be_nullish(declared) {
            let actual = self.static_type_for_expression(value)?;
            if matches!(self.types.get(actual), Some(StaticType::Unknown))
                || !self.static_types_compatible(declared, actual)
            {
                return None;
            }
            let name = self.quote_lookup_scope(&identifier.name).0.to_owned();
            return Some(((binding.scope_id, name), actual));
        }
        None
    }

    pub(in crate::resolve) fn nullish_assignment_refinement(
        &mut self,
        target: &Expression,
        value: &Expression,
    ) -> Option<((usize, String), usize)> {
        let identifier = direct_identifier(target)?;
        let binding = self.declared_binding(&identifier.name)?;
        let declared = binding.type_id?;
        let present = self.non_nullish_type(declared)?;
        if present == declared {
            return None;
        }
        let actual = self.static_type_for_expression(value)?;
        if matches!(self.types.get(actual), Some(StaticType::Unknown))
            || !self.static_types_compatible(present, actual)
        {
            return None;
        }
        let refined = self.intern_union([present, actual]);
        let name = self.quote_lookup_scope(&identifier.name).0.to_owned();
        Some(((binding.scope_id, name), refined))
    }
}
