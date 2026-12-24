//! Promise, async, and common expression result types.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn common_type_for_values(&mut self, values: &[usize]) -> Option<usize> {
        let mut candidates = Vec::new();
        let mut saw_value = false;
        for value in values {
            if matches!(self.types.get(*value), Some(StaticType::Never)) {
                continue;
            }
            saw_value = true;
            let value = self.widen_literal_type(*value);
            if !candidates.contains(&value) {
                candidates.push(value);
            }
        }
        if candidates.is_empty() {
            return saw_value.then(|| self.intern_type(StaticType::Never));
        }
        if candidates.len() == 1 {
            return candidates.first().copied();
        }
        if self.in_macro_declaration {
            for candidate in &mut candidates {
                let mut seen = HashSet::new();
                while matches!(
                    self.types.get(*candidate),
                    Some(StaticType::TypeParameter { .. })
                ) {
                    if !seen.insert(*candidate) {
                        return None;
                    }
                    *candidate = *self.type_parameter_constraints.get(candidate)?;
                }
            }
            candidates.sort_unstable();
            candidates.dedup();
            if let [only] = candidates.as_slice() {
                return Some(*only);
            }
            if let Some(node) = self.common_ast_node_type(&candidates) {
                return Some(node);
            }
        }
        if candidates.iter().any(|candidate| {
            matches!(
                self.types.get(*candidate),
                Some(StaticType::Unknown | StaticType::Object)
            )
        }) {
            return None;
        }
        let common = candidates
            .iter()
            .copied()
            .filter(|candidate| {
                candidates
                    .iter()
                    .all(|value| self.static_types_compatible(*candidate, *value))
            })
            .collect::<Vec<_>>();
        let minimal = common
            .iter()
            .copied()
            .filter(|candidate| {
                !common.iter().any(|other| {
                    other != candidate
                        && self.static_types_compatible(*other, *candidate)
                        && !self.static_types_compatible(*candidate, *other)
                })
            })
            .collect::<Vec<_>>();
        (minimal.len() == 1).then(|| minimal[0])
    }

    pub(in crate::resolve) fn common_ast_node_type(&mut self, types: &[usize]) -> Option<usize> {
        let nodes = types
            .iter()
            .map(|ty| match self.types.get(*ty)? {
                StaticType::Interface(name) if is_std_ast_node(name) => Some(name.as_str()),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        let mut pending = vec![*nodes.first()?];
        let mut visited = HashSet::new();
        let mut common = Vec::new();
        while let Some(name) = pending.pop() {
            if !visited.insert(name) {
                continue;
            }
            if nodes
                .iter()
                .all(|node| self.interface_derives_from(node, name))
            {
                common.push(name);
            } else if let Some(contract) = self.interfaces.get(name) {
                pending.extend(contract.bases.iter().map(String::as_str));
            }
        }
        let nearest = common.iter().find(|node| {
            common
                .iter()
                .all(|base| self.interface_derives_from(node, base))
        })?;
        Some(self.intern_type(StaticType::Interface((*nearest).to_owned())))
    }

    pub(in crate::resolve) fn match_value_info(
        &mut self,
        expression: &MatchExpression,
    ) -> MatchValueInfo {
        let mut info = MatchValueInfo::default();
        let mut yields = Vec::new();
        self.callable_flow()
            .visit_match(expression, false, |arm, completion| {
                if completion.falls_through() {
                    info.missing_span.get_or_insert(arm.span);
                }
                yields.extend_from_slice(&completion.yields);
            });
        for value in yields {
            let ty = match value {
                Some(expression) => self.flow_expression_type(expression),
                None => Some(self.intern_type(StaticType::Undefined)),
            };
            match ty {
                Some(ty) if matches!(self.types.get(ty), Some(StaticType::Never)) => {}
                Some(ty) => info.values.push(ty),
                None => info.unknown = true,
            }
        }
        info
    }

    pub(in crate::resolve) fn method_contracts(
        &self,
        class_name: &str,
        member: &str,
        is_static: bool,
        visited: &mut HashSet<String>,
    ) -> Option<Vec<CallableContract>> {
        if !visited.insert(class_name.to_owned()) {
            return Some(Vec::new());
        }
        let info = self.classes.get(class_name)?;
        let methods = if is_static {
            &info.static_methods
        } else {
            &info.instance_methods
        };
        if let Some(contracts) = methods.get(member) {
            return Some(contracts.clone());
        }
        let mut contracts = Vec::new();
        for base in &info.bases {
            let base_contracts = self.method_contracts(base, member, is_static, visited)?;
            contracts.extend(base_contracts);
        }
        Some(contracts)
    }

    pub(in crate::resolve) fn promise_components_for_type(
        &self,
        type_id: usize,
    ) -> Option<(usize, usize)> {
        match self.types.get(type_id)? {
            StaticType::Promise { value, error } => Some((*value, *error)),
            _ => None,
        }
    }

    pub(in crate::resolve) fn async_return_value_type(
        &mut self,
        result: usize,
        annotation: Option<&TypeNode>,
    ) -> Option<usize> {
        if let Some((value, _)) = self.promise_components_for_type(result) {
            return Some(value);
        }
        if let Some(annotation) = annotation {
            self.diagnostics.push(Diagnostic::error_with_code(
                annotation.span,
                "async-return-type",
                format!(
                    "an async function must return a Promise, but its annotation is `{}`",
                    self.display_static_type(result)
                ),
            ));
        }
        None
    }

    pub(in crate::resolve) fn promise_receiver(
        &mut self,
        expression: &Expression,
    ) -> Option<(usize, usize)> {
        let type_id = self.static_type_for_expression(expression)?;
        self.promise_components_for_type(type_id)
    }

    pub(in crate::resolve) fn is_promise_static_expression(&self, expression: &Expression) -> bool {
        if let Some(identifier) = direct_identifier(expression) {
            if self
                .lookup_type_binding(&identifier.name)
                .is_some_and(|binding| binding.canonical.as_deref() == Some("Promise"))
            {
                return true;
            }
        }
        let Some(path) = self.std_object_path(expression) else {
            return false;
        };
        let Some((namespace, member)) = path.rsplit_once('.') else {
            return false;
        };
        member == "Promise"
            && self.std_namespaces.get(namespace).is_some_and(|namespace| {
                namespace
                    .exports
                    .iter()
                    .any(|export| export.name == "Promise")
            })
    }

    pub(in crate::resolve) fn promise_awaitable_components(
        &mut self,
        type_id: usize,
    ) -> (usize, usize) {
        let value = self.awaited_type(type_id).unwrap_or(type_id);
        let error = self
            .compute_awaited_standard_type(type_id, true, &mut HashSet::new())
            .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
        (value, error)
    }

    pub(in crate::resolve) fn promise_callback_is_absent(
        &mut self,
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        index: usize,
    ) -> bool {
        if index < arguments.len() {
            let CallArgument::Expression(expression) = &arguments[index] else {
                return false;
            };
            let Some(type_id) = self.static_type_for_expression(expression) else {
                return false;
            };
            return matches!(self.types.get(type_id), Some(StaticType::Undefined));
        }
        index >= arguments.len() + usize::from(trailing_closure.is_some())
    }

    pub(in crate::resolve) fn promise_callback_static_type(
        &mut self,
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        index: usize,
    ) -> Option<usize> {
        if index < arguments.len() {
            let CallArgument::Expression(expression) = &arguments[index] else {
                return None;
            };
            return self.static_type_for_expression(expression);
        }
        if index != arguments.len() {
            return None;
        }
        let closure = trailing_closure?;
        self.expression_static_types
            .get(&(closure.span.start, closure.span.end))
            .copied()
            .or_else(|| self.arrow_function_static_type(closure, None))
    }

    pub(in crate::resolve) fn promise_callback_components(
        &mut self,
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        index: usize,
    ) -> Option<(usize, usize)> {
        let type_id = self.promise_callback_static_type(arguments, trailing_closure, index)?;
        let StaticType::Function { signatures } = self.types.get(type_id).cloned()? else {
            return None;
        };
        if signatures.is_empty() {
            return None;
        }
        let mut values = Vec::new();
        let mut errors = Vec::new();
        for signature in signatures {
            let (value, error) = self.promise_awaitable_components(signature.return_type);
            values.push(value);
            errors.push(error);
        }
        let value = self.intern_union(values);
        let error = self
            .union_non_never_types(errors)
            .unwrap_or_else(|| self.intern_type(StaticType::Never));
        Some((value, error))
    }

    pub(in crate::resolve) fn promise_method_return_type(
        &mut self,
        method: &str,
        value: usize,
        error: usize,
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
    ) -> Option<usize> {
        let never = self.intern_type(StaticType::Never);
        let unknown = self.intern_type(StaticType::Unknown);
        let (value, error) = match method {
            "then" => {
                let fulfilled_absent =
                    self.promise_callback_is_absent(arguments, trailing_closure, 0);
                let rejected_absent =
                    self.promise_callback_is_absent(arguments, trailing_closure, 1);
                let mut values = Vec::new();
                let mut errors = Vec::new();
                if fulfilled_absent {
                    values.push(value);
                } else if let Some((callback_value, callback_error)) =
                    self.promise_callback_components(arguments, trailing_closure, 0)
                {
                    values.push(callback_value);
                    errors.push(callback_error);
                } else {
                    values.push(unknown);
                    errors.push(unknown);
                }
                if rejected_absent {
                    errors.push(error);
                } else if let Some((callback_value, callback_error)) =
                    self.promise_callback_components(arguments, trailing_closure, 1)
                {
                    values.push(callback_value);
                    errors.push(callback_error);
                } else {
                    values.push(unknown);
                    errors.push(unknown);
                }
                (
                    self.intern_union(values),
                    self.union_non_never_types(errors).unwrap_or(never),
                )
            }
            "catch" => {
                let mut values = vec![value];
                let mut errors = Vec::new();
                if self.promise_callback_is_absent(arguments, trailing_closure, 0) {
                    errors.push(error);
                } else if let Some((callback_value, callback_error)) =
                    self.promise_callback_components(arguments, trailing_closure, 0)
                {
                    values.push(callback_value);
                    errors.push(callback_error);
                } else {
                    values.push(unknown);
                    errors.push(error);
                }
                (
                    self.intern_union(values),
                    self.union_non_never_types(errors).unwrap_or(never),
                )
            }
            "finally" => {
                let mut errors = vec![error];
                if !self.promise_callback_is_absent(arguments, trailing_closure, 0) {
                    if let Some((_, callback_error)) =
                        self.promise_callback_components(arguments, trailing_closure, 0)
                    {
                        errors.push(callback_error);
                    } else {
                        errors.push(unknown);
                    }
                }
                (value, self.union_non_never_types(errors).unwrap_or(never))
            }
            _ => return None,
        };
        Some(self.intern_type(StaticType::Promise { value, error }))
    }

    pub(in crate::resolve) fn promise_iterable_components(
        &mut self,
        type_id: usize,
    ) -> Option<(usize, usize)> {
        let element = self.iteration_source_element(type_id, &mut HashSet::new())?;
        let (value, error) = self.promise_awaitable_components(element.element_type);
        let error = element.error_type.map_or(error, |source_error| {
            self.intern_union([error, source_error])
        });
        Some((value, error))
    }

    pub(in crate::resolve) fn promise_static_call_type(
        &mut self,
        method: &str,
        arguments: &[CallArgument],
    ) -> Option<usize> {
        let argument = arguments.first().and_then(|argument| match argument {
            CallArgument::Expression(expression) => self.static_type_for_expression(expression),
            CallArgument::Spread(_) => None,
        });
        let never = self.intern_type(StaticType::Never);
        let void = self.intern_type(StaticType::Void);
        let unknown = self.intern_type(StaticType::Unknown);
        let result = match method {
            "resolve" => {
                let (value, error) = argument
                    .map(|argument| self.promise_awaitable_components(argument))
                    .unwrap_or((void, never));
                (value, error)
            }
            "reject" => (never, argument.unwrap_or(unknown)),
            "all" => {
                let (value, error) = argument
                    .and_then(|argument| self.promise_iterable_components(argument))
                    .unwrap_or((unknown, unknown));
                let all_settled = arguments.get(1).is_some_and(|argument| {
                    let CallArgument::Expression(expression) = argument else {
                        return false;
                    };
                    self.static_type_for_expression(expression).is_some_and(|type_id| {
                        matches!(
                            self.types.get(type_id),
                            Some(StaticType::EnumMember { enum_name, member })
                                if member == "AllSettled"
                                    && (enum_name.as_str() == "SettleMode"
                                        || self.same_std_nominal_identity(enum_name, "SettleMode"))
                        )
                    })
                });
                if all_settled {
                    let settled = self.intern_type(StaticType::GenericEnum {
                        name: self.promise_settled_result_enum_name(),
                        arguments: vec![value, error],
                    });
                    let array = self.intern_type(StaticType::Array(settled));
                    (array, never)
                } else {
                    let array = self.intern_type(StaticType::Array(value));
                    (array, error)
                }
            }
            "race" => {
                let (value, error) = argument
                    .and_then(|argument| self.promise_iterable_components(argument))
                    .unwrap_or((unknown, unknown));
                (value, error)
            }
            "any" => {
                let (value, _) = argument
                    .and_then(|argument| self.promise_iterable_components(argument))
                    .unwrap_or((unknown, unknown));
                (value, self.error_base_type())
            }
            _ => return None,
        };
        Some(self.intern_type(StaticType::Promise {
            value: result.0,
            error: result.1,
        }))
    }

    pub(in crate::resolve) fn promise_settled_result_enum_name(&self) -> String {
        self.enums
            .keys()
            .find(|name| {
                *name == "Promise.SettledResult" || name.ends_with("::Promise.SettledResult")
            })
            .cloned()
            .unwrap_or_else(|| "Promise.SettledResult".to_owned())
    }

    pub(in crate::resolve) fn call_expression_type(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        contextual_return_type: Option<usize>,
    ) -> Option<usize> {
        if let Some(identifier) = direct_identifier(callee) {
            if let Some(class_name) = self.value_class_name(&identifier.name) {
                return self
                    .constructor_call_type(
                        callee,
                        type_arguments,
                        arguments,
                        trailing_closure,
                        contextual_return_type,
                    )
                    .or_else(|| Some(self.intern_type(StaticType::Class(class_name))));
            }
            if let Some(contracts) = self.lookup_function_contracts(&identifier.name) {
                return self.generic_call_return(
                    &contracts,
                    type_arguments,
                    arguments,
                    trailing_closure.is_some(),
                    &HashMap::new(),
                    contextual_return_type,
                );
            }
            if let Some(type_id) = self.static_type_for_expression(callee) {
                if matches!(self.types.get(type_id), Some(StaticType::Intersection(_))) {
                    if let Some(return_type) = self.intersection_call_return_type(
                        type_id,
                        type_arguments,
                        arguments,
                        trailing_closure.is_some(),
                        contextual_return_type,
                    ) {
                        return Some(return_type);
                    }
                }
                if matches!(
                    self.types.get(type_id),
                    Some(StaticType::Interface(_) | StaticType::GenericInterface { .. })
                ) {
                    if let Some(return_type) = self.interface_call_return_type(
                        type_id,
                        type_arguments,
                        arguments,
                        trailing_closure.is_some(),
                        contextual_return_type,
                    ) {
                        return Some(return_type);
                    }
                }
            }
            if let Some(result) = self.constructor_value_call_type(
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                contextual_return_type,
            ) {
                return Some(result);
            }
            return self.static_function_call_return(
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                contextual_return_type,
            );
        }

        let Some((object, member, _)) = member_access_callee(callee) else {
            return self.static_function_call_return(
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                contextual_return_type,
            );
        };
        if matches!(callee.kind, ExpressionKind::Member { .. }) {
            if let Some(enum_name) = self.enum_key_for_expression(object) {
                if self
                    .enums
                    .get(&enum_name)
                    .is_some_and(|info| info.members.contains(member))
                {
                    return self.enum_member_call_type(
                        &enum_name,
                        member,
                        type_arguments,
                        arguments,
                    );
                }
            }
            if let Some(module) = self
                .static_type_for_expression(object)
                .and_then(|object_type| self.module_namespace_types.get(&object_type).cloned())
            {
                let member_path = [member.to_owned()];
                let member_type = self.module_value_path_static_type(&module, &member_path);
                if member_type.is_some_and(|member_type| {
                    matches!(
                        self.types.get(member_type),
                        Some(StaticType::Function { .. })
                            | Some(StaticType::Interface(_))
                            | Some(StaticType::GenericInterface { .. })
                    )
                }) {
                    return self.static_function_call_return(
                        callee,
                        type_arguments,
                        arguments,
                        trailing_closure,
                        contextual_return_type,
                    );
                }
                return None;
            }
            if let Some((_, contracts)) = self.namespace_member_function_contracts(callee) {
                return self.generic_call_return(
                    &contracts,
                    type_arguments,
                    arguments,
                    trailing_closure.is_some(),
                    &HashMap::new(),
                    contextual_return_type,
                );
            }
            if self.namespace_member_expression_type(callee).is_some() {
                return self.static_function_call_return(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure,
                    contextual_return_type,
                );
            }
            if self.is_promise_static_expression(object) {
                if let Some(return_type) = self.promise_static_call_type(member, arguments) {
                    return Some(return_type);
                }
            }
            if let Some((value, error)) = self.promise_receiver(object) {
                return self.promise_method_return_type(
                    member,
                    value,
                    error,
                    arguments,
                    trailing_closure,
                );
            }
        }

        if let Some((_label, property_type, _)) = self.property_callee_type(callee) {
            return self.callable_static_type_call_return(
                property_type,
                type_arguments,
                arguments,
                trailing_closure,
                contextual_return_type,
            );
        }
        let ExpressionKind::Member { .. } = &callee.kind else {
            return None;
        };
        let receiver = self.known_receiver(object)?;
        self.receiver_method_call_return(
            &receiver,
            member,
            type_arguments,
            arguments,
            trailing_closure.is_some(),
            contextual_return_type,
        )
    }

    pub(in crate::resolve) fn static_literal_type_for_expression(
        &mut self,
        expression: &Expression,
    ) -> Option<usize> {
        match &expression.kind {
            ExpressionKind::Parenthesized(inner) => {
                return self.static_literal_type_for_expression(inner);
            }
            ExpressionKind::IntLiteral(value) => {
                return Some(self.intern_type(StaticType::Literal(StaticLiteral::Int(
                    normalized_number_literal(value),
                ))));
            }
            ExpressionKind::StringLiteral(value) => {
                return Some(self.intern_type(StaticType::Literal(StaticLiteral::String(
                    value.value.clone(),
                ))));
            }
            ExpressionKind::FloatLiteral(value) => {
                return Some(self.intern_type(StaticType::Literal(StaticLiteral::Float(
                    canonical_float(value),
                ))));
            }
            ExpressionKind::BooleanLiteral(value) => {
                return Some(self.intern_type(StaticType::Literal(StaticLiteral::Boolean(*value))));
            }
            ExpressionKind::NullLiteral => return Some(self.intern_type(StaticType::Null)),
            ExpressionKind::UndefinedLiteral => {
                return Some(self.intern_type(StaticType::Undefined));
            }
            ExpressionKind::Unary {
                operator: UnaryOperator::Positive,
                operand,
            } => return self.static_literal_type_for_expression(operand),
            ExpressionKind::Unary {
                operator: UnaryOperator::Negate,
                operand,
            } => {
                return match &operand.kind {
                    ExpressionKind::IntLiteral(value) => {
                        Some(self.intern_type(StaticType::Literal(StaticLiteral::Int(
                            normalized_number_literal(&format!("-{value}")),
                        ))))
                    }
                    ExpressionKind::FloatLiteral(value) => {
                        Some(self.intern_type(StaticType::Literal(StaticLiteral::Float(
                            canonical_float(&format!("-{value}")),
                        ))))
                    }
                    ExpressionKind::Parenthesized(inner) => self
                        .static_literal_type_for_expression(inner)
                        .and_then(|type_id| match self.types.get(type_id).cloned() {
                            Some(StaticType::Literal(StaticLiteral::Int(value))) => {
                                Some(self.intern_type(StaticType::Literal(StaticLiteral::Int(
                                    normalized_number_literal(&format!("-{value}")),
                                ))))
                            }
                            Some(StaticType::Literal(StaticLiteral::Float(value))) => {
                                Some(self.intern_type(StaticType::Literal(StaticLiteral::Float(
                                    value.strip_prefix('-').map_or_else(
                                        || canonical_float(&format!("-{value}")),
                                        str::to_owned,
                                    ),
                                ))))
                            }
                            _ => None,
                        }),
                    _ => None,
                };
            }
            _ => {}
        }
        None
    }

    pub(in crate::resolve) fn static_type_for_expression(
        &mut self,
        expression: &Expression,
    ) -> Option<usize> {
        let type_id = self.static_type_during_chain(expression);
        let Some(guarded_type) = self.optional_chain_nullish_operand_type(expression) else {
            return type_id;
        };
        let undefined = self.intern_type(StaticType::Undefined);
        if let Some(type_id) = type_id {
            return Some(self.intern_union([type_id, undefined]));
        }
        let present_type = self.non_nullish_type(guarded_type)?;
        matches!(self.types.get(present_type), Some(StaticType::Never)).then_some(undefined)
    }

    pub(in crate::resolve) fn optional_chain_nullish_operand_type(
        &mut self,
        mut expression: &Expression,
    ) -> Option<usize> {
        loop {
            let (operand, optional) = match &expression.kind {
                ExpressionKind::Member {
                    object, optional, ..
                }
                | ExpressionKind::Index {
                    object, optional, ..
                } => (object.as_ref(), *optional),
                ExpressionKind::Call {
                    callee, optional, ..
                } => (callee.as_ref(), *optional),
                _ => return None,
            };
            if optional {
                if let Some(type_id) = self
                    .static_type_during_chain(operand)
                    .filter(|type_id| self.static_type_may_be_nullish(*type_id))
                {
                    return Some(type_id);
                }
            }
            expression = operand;
        }
    }

    pub(in crate::resolve) fn present_chain_operand_type(
        &mut self,
        expression: &Expression,
    ) -> Option<usize> {
        let type_id = self.static_type_during_chain(expression)?;
        let ty = self.non_nullish_type(type_id)?;
        // Within a member chain an inferred method signature may keep its
        // receiver as the unbound `this` slot. Expose the concrete bound
        // receiver to editor consumers instead of the literal `this` name.
        let ty = match self.types.get(ty).cloned() {
            Some(StaticType::This(Some(bound))) => bound,
            _ => ty,
        };
        if let Some(sites) = &mut self.editor_types {
            sites.insert(EditorTypeSite::Receiver(expression.span), ty);
        }
        Some(ty)
    }

    pub(in crate::resolve) fn static_type_during_chain(
        &mut self,
        expression: &Expression,
    ) -> Option<usize> {
        if let Some(type_id) = self
            .expression_static_types
            .get(&(expression.span.start, expression.span.end))
            .copied()
        {
            return Some(type_id);
        }
        let key = (expression.span.start, expression.span.end);
        if let Some(cached) = self.chain_static_types.get(&key).copied() {
            return cached;
        }
        if self.chain_static_type_depth == 0 {
            self.chain_static_types.clear();
            self.chain_static_types_in_progress.clear();
        }
        if !self.chain_static_types_in_progress.insert(key) {
            return None;
        }
        self.chain_static_type_depth += 1;
        let result = self.static_type_during_chain_inner(expression);
        self.chain_static_type_depth -= 1;
        self.chain_static_types_in_progress.remove(&key);
        self.chain_static_types.insert(key, result);
        if self.chain_static_type_depth == 0 {
            self.chain_static_types.clear();
            self.chain_static_types_in_progress.clear();
        }
        result
    }

    fn static_type_during_chain_inner(&mut self, expression: &Expression) -> Option<usize> {
        match &expression.kind {
            ExpressionKind::This => return self.lexical_receiver(),
            ExpressionKind::Quote(quote) => {
                if let Some(interpolated) = crate::macros::quoted_replacement(quote) {
                    return self.static_type_for_expression(interpolated);
                }
                return self.std_ast_node_type(crate::macros::quoted_node_kind(quote)?);
            }
            ExpressionKind::Parenthesized(inner) => return self.static_type_for_expression(inner),
            ExpressionKind::Import(import) => {
                let module = self
                    .linked_imports
                    .as_ref()
                    .and_then(|environment| environment.resolve_dynamic_import(import));
                let value = match &module {
                    Some(module) => self.module_namespace_type(module),
                    None => self.intern_type(StaticType::Unknown),
                };
                let error = match module {
                    Some(module) => self.module_initialization_error_type(&module),
                    None => self.error_base_type(),
                };
                return Some(self.intern_type(StaticType::Promise { value, error }));
            }
            ExpressionKind::Identifier(identifier) => {
                let binding = self.lookup(&identifier.name)?;
                if let Some(type_id) = binding
                    .type_id
                    .filter(|_| self.binding_static_type(binding).is_some())
                {
                    return Some(type_id);
                }
                if let Some(import) = self.linked_namespace_import(&identifier.name) {
                    if !import.type_only {
                        return Some(self.module_namespace_type(&import.module));
                    }
                }
                if matches!(identifier.name.as_str(), "Int" | "Float" | "RegExp") {
                    return Some(self.constructor_static_type(&core_std_origin(&identifier.name)));
                }
                if binding.kind == BindingKind::Namespace
                    && self.namespace_identifier_path(&identifier.name).is_some()
                {
                    let path = self.namespace_identifier_path(&identifier.name)?;
                    return Some(self.namespace_static_type(&path));
                }
                if binding.kind == BindingKind::Function {
                    return self.function_value_static_type(&identifier.name);
                }
                if binding.kind == BindingKind::Class {
                    let class_name = self.value_class_name(&identifier.name)?;
                    return Some(self.constructor_static_type(&class_name));
                }
                return None;
            }
            ExpressionKind::IntLiteral(value) => {
                return Some(self.intern_type(StaticType::Literal(StaticLiteral::Int(
                    normalized_number_literal(value),
                ))));
            }
            ExpressionKind::StringLiteral(value) => {
                return Some(self.intern_type(StaticType::Literal(StaticLiteral::String(
                    value.value.clone(),
                ))));
            }
            ExpressionKind::Template(_) => {
                return Some(self.intern_type(StaticType::String));
            }
            ExpressionKind::FloatLiteral(value) => {
                return Some(self.intern_type(StaticType::Literal(StaticLiteral::Float(
                    canonical_float(value),
                ))));
            }
            ExpressionKind::BooleanLiteral(value) => {
                return Some(self.intern_type(StaticType::Literal(StaticLiteral::Boolean(*value))));
            }
            ExpressionKind::ArrayLiteral(elements) => {
                self.ensure_standard_collection_types();
                let tuple_expectation = self
                    .expected_type_for_expression(expression)
                    .and_then(|expected| self.array_literal_tuple_expectation(expected))
                    .filter(|types| {
                        types.len() == elements.len()
                            && elements
                                .iter()
                                .all(|element| matches!(element, ArrayElement::Expression(_)))
                    });
                let mut element_types = Vec::new();
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            let element_type = self.static_type_for_expression(expression)?;
                            element_types.push(self.widen_literal_type(element_type));
                        }
                        ArrayElement::Spread(spread) => match self.spread_expansion(spread) {
                            SpreadExpansion::Exact(elements) => {
                                element_types.extend(
                                    elements
                                        .into_iter()
                                        .map(|element| self.widen_literal_type(element)),
                                );
                            }
                            SpreadExpansion::Sequence(element) => {
                                element_types.push(self.widen_literal_type(element));
                            }
                            SpreadExpansion::Unknown | SpreadExpansion::Invalid(_) => {
                                return Some(self.intern_type(StaticType::Unknown));
                            }
                        },
                        ArrayElement::Hole => return None,
                    }
                }
                if tuple_expectation.is_some() {
                    return Some(self.intern_type(StaticType::Tuple(element_types)));
                }
                let element = if element_types.is_empty() {
                    self.intern_type(StaticType::Never)
                } else {
                    self.intern_union(element_types)
                };
                return Some(self.intern_type(StaticType::Array(element)));
            }
            ExpressionKind::NullLiteral => return Some(self.intern_type(StaticType::Null)),
            ExpressionKind::UndefinedLiteral => {
                return Some(self.intern_type(StaticType::Undefined));
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                optional,
            } => {
                let contextual_return_type = self.expected_type_for_expression(expression);
                let result = self.call_expression_type(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.as_deref(),
                    contextual_return_type,
                );
                if result.is_some() {
                    return result;
                }
                if *optional || self.optional_chain_nullish_operand_type(callee).is_some() {
                    let type_id = self.static_type_during_chain(callee)?;
                    let type_id = if *optional {
                        self.non_nullish_type(type_id)?
                    } else {
                        type_id
                    };
                    return self.callable_static_type_call_return(
                        type_id,
                        type_arguments,
                        arguments,
                        trailing_closure.as_deref(),
                        contextual_return_type,
                    );
                }
                return None;
            }
            ExpressionKind::New {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
            } => {
                let contextual_type = self.expected_type_for_expression(expression);
                return self.constructor_call_type(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.as_deref(),
                    contextual_type,
                );
            }
            ExpressionKind::Member {
                object,
                property,
                optional: _,
            } => {
                if property.name == "length" && self.is_tuple_receiver(object) {
                    return Some(self.intern_type(StaticType::Int));
                }
                if let Some(module) = self
                    .static_type_for_expression(object)
                    .and_then(|object_type| self.module_namespace_types.get(&object_type).cloned())
                {
                    return self.module_value_path_static_type(
                        &module,
                        std::slice::from_ref(&property.name),
                    );
                }
                if let Some(type_id) = self.namespace_member_expression_type(expression) {
                    return Some(type_id);
                }
                if let Some(path) = self.namespace_path_key(expression) {
                    if self.is_local_namespace_path(&path) {
                        return Some(self.namespace_static_type(&path));
                    }
                }
                if let Some(receiver) = self.known_receiver(object) {
                    if let Some(type_id) = self.receiver_property_type(&receiver, &property.name) {
                        return Some(type_id);
                    }
                    if let Some(type_id) =
                        self.receiver_method_static_type(&receiver, &property.name)
                    {
                        return Some(type_id);
                    }
                }
                let enum_name = self.enum_key_for_expression(object)?;
                let category = self.enums.get(&enum_name)?.category;
                match category {
                    EnumCategory::Tagged
                        if !self.enum_constructor_callees.contains(&property.span) =>
                    {
                        self.report_enum_member_value(
                            property.span,
                            &enum_name,
                            &property.name,
                            "tagged enum members construct values only when called",
                        );
                        return None;
                    }
                    _ => {}
                }
                if category != EnumCategory::Tagged
                    && self
                        .enums
                        .get(&enum_name)
                        .is_some_and(|info| info.members.contains(&property.name))
                {
                    return Some(self.intern_type(StaticType::EnumMember {
                        enum_name,
                        member: property.name.clone(),
                    }));
                }
                return Some(self.intern_type(StaticType::Enum(enum_name)));
            }
            ExpressionKind::Index { object, index, .. } => {
                if let ExpressionKind::StringLiteral(property) = &index.kind {
                    if property.value == "length" && self.is_tuple_receiver(object) {
                        return Some(self.intern_type(StaticType::Int));
                    }
                    if let Some(module) =
                        self.static_type_for_expression(object)
                            .and_then(|object_type| {
                                self.module_namespace_types.get(&object_type).cloned()
                            })
                    {
                        return self.module_value_path_static_type(
                            &module,
                            std::slice::from_ref(&property.value),
                        );
                    }
                    if let Some(type_id) = self.namespace_member_expression_type(expression) {
                        return Some(type_id);
                    }
                    if let Some(receiver) = self.known_receiver(object) {
                        if let Some(type_id) =
                            self.receiver_property_type(&receiver, &property.value)
                        {
                            return Some(type_id);
                        }
                    }
                    if let Some(path) = self.namespace_path_key(expression) {
                        if self.is_local_namespace_path(&path) {
                            return Some(self.namespace_static_type(&path));
                        }
                    }
                }
                let object_type = self.present_chain_operand_type(object)?;
                return match self.index_read_resolution(object_type, index) {
                    OperatorTypeResolution::Known(type_id) => Some(type_id),
                    OperatorTypeResolution::Unsupported | OperatorTypeResolution::Unknown => None,
                };
            }
            ExpressionKind::Await(inner) => {
                let inner = self.static_type_for_expression(inner)?;
                return self.awaited_type(inner);
            }
            ExpressionKind::Conditional {
                when_true,
                when_false,
                ..
            } => {
                let when_true = self.flow_expression_type(when_true)?;
                let when_false = self.flow_expression_type(when_false)?;
                if let Some(common) = self.common_type_for_values(&[when_true, when_false]) {
                    return Some(common);
                }
                let key = (
                    expression.span.start,
                    expression.span.end,
                    "conditional-type",
                );
                if self.reported_expression_errors.insert(key) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        expression.span,
                        "conditional-type",
                        format!(
                            "conditional branches have no unique common type (`{}` and `{}`); add an explicit type annotation",
                            self.display_static_type(when_true),
                            self.display_static_type(when_false)
                        ),
                    ));
                }
                return None;
            }
            ExpressionKind::Match(match_expression) => {
                return self.match_expression_type(match_expression, true);
            }
            ExpressionKind::As { type_node, .. } => {
                return self.static_type_for_annotation(type_node);
            }
            ExpressionKind::InstanceOf { .. } => {
                return Some(self.intern_type(StaticType::Boolean));
            }
            ExpressionKind::Assignment {
                target,
                operator,
                value,
            } => {
                if *operator == AssignmentOperator::Assign {
                    return self.static_type_for_expression(value);
                }
                let binary = compound_assignment_binary_operator(*operator)?;
                return match self.binary_operator_resolution(target, value, binary) {
                    OperatorTypeResolution::Known(type_id) => Some(type_id),
                    OperatorTypeResolution::Unsupported | OperatorTypeResolution::Unknown => None,
                };
            }
            ExpressionKind::Unary { operator, operand } => {
                return self.unary_expression_type(operand, *operator);
            }
            ExpressionKind::Update {
                operator,
                prefix,
                operand,
            } => {
                return match self.update_operation_resolution(operand, *operator) {
                    OperatorTypeResolution::Known(type_id) if *prefix => Some(type_id),
                    OperatorTypeResolution::Known(_) => self.static_type_for_expression(operand),
                    OperatorTypeResolution::Unsupported | OperatorTypeResolution::Unknown => None,
                };
            }
            ExpressionKind::Binary {
                left,
                right,
                operator,
            } => return self.binary_expression_type(left, right, *operator),
            ExpressionKind::Arrow(arrow) => return self.arrow_function_static_type(arrow, None),
            ExpressionKind::Function(function) => {
                return Some(self.callable_static_type(
                    &function.type_parameters,
                    &function.parameters,
                    function.return_type.as_ref(),
                    None,
                    false,
                ));
            }
            _ => {}
        }
        None
    }
}
