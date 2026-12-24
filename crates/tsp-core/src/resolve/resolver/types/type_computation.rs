//! Resolver types: type computation.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn static_type_contains_unresolved(&self, type_id: usize) -> bool {
        self.static_type_contains_unresolved_inner(type_id, &mut HashSet::new())
    }

    pub(in crate::resolve) fn static_type_contains_unresolved_inner(
        &self,
        type_id: usize,
        visited: &mut HashSet<usize>,
    ) -> bool {
        if !visited.insert(type_id) {
            return false;
        }
        match self.types.get(type_id) {
            Some(StaticType::Unknown | StaticType::TypeParameter { .. }) => true,
            Some(StaticType::This(bound)) => bound
                .is_some_and(|bound| self.static_type_contains_unresolved_inner(bound, visited)),
            Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                self.static_type_contains_unresolved_inner(*element, visited)
            }
            Some(StaticType::Promise { value, error }) => {
                self.static_type_contains_unresolved_inner(*value, visited)
                    || self.static_type_contains_unresolved_inner(*error, visited)
            }
            Some(StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)) => elements
                .iter()
                .any(|element| self.static_type_contains_unresolved_inner(*element, visited)),
            Some(
                StaticType::GenericClass { arguments, .. }
                | StaticType::GenericInterface { arguments, .. }
                | StaticType::GenericEnum { arguments, .. },
            ) => arguments
                .iter()
                .any(|argument| self.static_type_contains_unresolved_inner(*argument, visited)),
            Some(StaticType::Union(members) | StaticType::Intersection(members)) => members
                .iter()
                .any(|member| self.static_type_contains_unresolved_inner(*member, visited)),
            Some(_) | None => false,
        }
    }

    pub(in crate::resolve) fn evaluate_type_computation(
        &mut self,
        declaration: &TypeAliasDeclaration,
        block: &TypeComputationBlock,
        mut substitutions: HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<usize> {
        let argument_keys = declaration
            .type_parameters
            .iter()
            .filter_map(|parameter| substitutions.get(&parameter.name.name).copied())
            .map(|type_id| self.static_type_key_for_id(type_id))
            .collect::<Vec<_>>()
            .join(",");
        let cache_key = format!(
            "{}:{}<{argument_keys}>",
            declaration.name.name, declaration.span.start
        );
        if let Some(cached) = self.type_computation_cache.get(&cache_key) {
            return *cached;
        }
        if !expanding_aliases.insert(format!("type-computation:{cache_key}")) {
            self.diagnostics.push(Diagnostic::error_with_code(
                declaration.span,
                "type-computation-cycle",
                format!(
                    "type computation `{}` recursively instantiates itself without a terminating case",
                    declaration.name.name
                ),
            ));
            return None;
        }
        if self.type_computation_depth >= 64 {
            self.diagnostics.push(Diagnostic::error_with_code(
                declaration.span,
                "type-computation-budget",
                format!(
                    "type computation `{}` exceeded the instantiation budget",
                    declaration.name.name
                ),
            ));
            expanding_aliases.remove(&format!("type-computation:{cache_key}"));
            return None;
        }
        self.type_computation_depth += 1;
        let short_name = declaration
            .name
            .name
            .rsplit('.')
            .next()
            .unwrap_or(&declaration.name.name)
            .rsplit("::")
            .next()
            .unwrap_or(&declaration.name.name)
            .to_owned();
        self.local_type_aliases.push(HashMap::from([(
            short_name,
            Rc::new(LocalAlias {
                declaration: declaration.clone(),
                substitutions: HashMap::new(),
                scopes: Vec::new(),
            }),
        )]));
        let result = match self.evaluate_type_computation_block(
            block,
            &mut substitutions,
            expanding_aliases,
        ) {
            TypeEvaluationFlow::Return(type_id) | TypeEvaluationFlow::Value(type_id) => {
                Some(type_id)
            }
            TypeEvaluationFlow::FallsThrough => None,
        }
        .or_else(|| {
            declaration.return_type.as_ref().and_then(|bound_node| {
                self.static_type_for_annotation_inner(bound_node, &substitutions, expanding_aliases)
            })
        });
        self.local_type_aliases.pop();
        self.type_computation_depth -= 1;
        expanding_aliases.remove(&format!("type-computation:{cache_key}"));
        if result.is_some() {
            self.type_computation_cache.insert(cache_key, result);
        }
        result
    }

    pub(in crate::resolve) fn capture_local_type_alias(
        &mut self,
        declaration: &TypeAliasDeclaration,
        substitutions: &HashMap<String, usize>,
    ) {
        let alias = Rc::new(LocalAlias {
            declaration: declaration.clone(),
            substitutions: substitutions.clone(),
            scopes: self.local_type_aliases.clone(),
        });
        self.local_type_aliases
            .last_mut()
            .expect("local alias scope")
            .insert(declaration.name.name.clone(), alias);
    }

    pub(in crate::resolve) fn evaluate_type_computation_block(
        &mut self,
        block: &TypeComputationBlock,
        substitutions: &mut HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> TypeEvaluationFlow {
        self.local_type_aliases.push(HashMap::new());
        let mut flow = TypeEvaluationFlow::FallsThrough;
        for statement in &block.statements {
            match statement {
                TypeComputationStatement::TypeAlias(type_alias) => {
                    self.capture_local_type_alias(type_alias, substitutions);
                }
                TypeComputationStatement::Return(return_type) => {
                    flow = match self.evaluate_type_node_flow(
                        &return_type.type_node,
                        substitutions,
                        expanding_aliases,
                    ) {
                        TypeEvaluationFlow::Value(type_id) => TypeEvaluationFlow::Return(type_id),
                        TypeEvaluationFlow::Return(type_id) => TypeEvaluationFlow::Return(type_id),
                        TypeEvaluationFlow::FallsThrough => TypeEvaluationFlow::FallsThrough,
                    };
                    break;
                }
                TypeComputationStatement::If(if_statement) => {
                    let condition = self.evaluate_type_computation_condition(
                        &if_statement.condition,
                        substitutions,
                        expanding_aliases,
                    );
                    let branch = match condition {
                        Some(true) => Some(TypeComputationStatement::Block(
                            if_statement.then_branch.clone(),
                        )),
                        Some(false) => if_statement.else_branch.as_deref().cloned(),
                        None => None,
                    };
                    if let Some(branch) = branch {
                        let branch_flow = match branch {
                            TypeComputationStatement::Block(block) => self
                                .evaluate_type_computation_block(
                                    &block,
                                    substitutions,
                                    expanding_aliases,
                                ),
                            statement => self.evaluate_type_computation_statement(
                                &statement,
                                substitutions,
                                expanding_aliases,
                            ),
                        };
                        if !matches!(branch_flow, TypeEvaluationFlow::FallsThrough) {
                            flow = branch_flow;
                            break;
                        }
                    }
                }
                TypeComputationStatement::Block(nested) => {
                    let nested_flow = self.evaluate_type_computation_block(
                        nested,
                        substitutions,
                        expanding_aliases,
                    );
                    if !matches!(nested_flow, TypeEvaluationFlow::FallsThrough) {
                        flow = nested_flow;
                        break;
                    }
                }
            }
        }
        self.local_type_aliases.pop();
        flow
    }

    pub(in crate::resolve) fn evaluate_type_computation_statement(
        &mut self,
        statement: &TypeComputationStatement,
        substitutions: &mut HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> TypeEvaluationFlow {
        match statement {
            TypeComputationStatement::TypeAlias(type_alias) => {
                self.capture_local_type_alias(type_alias, substitutions);
                TypeEvaluationFlow::FallsThrough
            }
            TypeComputationStatement::Return(return_type) => {
                match self.evaluate_type_node_flow(
                    &return_type.type_node,
                    substitutions,
                    expanding_aliases,
                ) {
                    TypeEvaluationFlow::Value(type_id) => TypeEvaluationFlow::Return(type_id),
                    flow => flow,
                }
            }
            TypeComputationStatement::If(if_statement) => {
                let condition = self.evaluate_type_computation_condition(
                    &if_statement.condition,
                    substitutions,
                    expanding_aliases,
                );
                let branch = match condition {
                    Some(true) => Some(TypeComputationStatement::Block(
                        if_statement.then_branch.clone(),
                    )),
                    Some(false) => if_statement.else_branch.as_deref().cloned(),
                    None => None,
                };
                branch.map_or(TypeEvaluationFlow::FallsThrough, |branch| {
                    self.evaluate_type_computation_statement(
                        &branch,
                        substitutions,
                        expanding_aliases,
                    )
                })
            }
            TypeComputationStatement::Block(block) => {
                self.evaluate_type_computation_block(block, substitutions, expanding_aliases)
            }
        }
    }

    pub(in crate::resolve) fn evaluate_type_node_flow(
        &mut self,
        type_node: &TypeNode,
        substitutions: &mut HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> TypeEvaluationFlow {
        match &type_node.kind {
            TypeNodeKind::Parenthesized(inner) => {
                self.evaluate_type_node_flow(inner, substitutions, expanding_aliases)
            }
            TypeNodeKind::Conditional {
                check_type,
                extends_type,
                true_type,
                false_type,
            } => {
                let condition = self.evaluate_type_comparison(
                    check_type,
                    TypeComparisonOperator::InstanceOf,
                    extends_type,
                    substitutions,
                    expanding_aliases,
                );
                match condition {
                    Some(true) => {
                        self.evaluate_type_node_flow(true_type, substitutions, expanding_aliases)
                    }
                    Some(false) => {
                        self.evaluate_type_node_flow(false_type, substitutions, expanding_aliases)
                    }
                    None => TypeEvaluationFlow::FallsThrough,
                }
            }
            TypeNodeKind::Match(match_expression) => {
                self.evaluate_type_match(match_expression, substitutions, expanding_aliases)
            }
            _ => match self.static_type_for_annotation_inner(
                type_node,
                substitutions,
                expanding_aliases,
            ) {
                Some(type_id) => TypeEvaluationFlow::Value(type_id),
                None => TypeEvaluationFlow::FallsThrough,
            },
        }
    }

    pub(in crate::resolve) fn evaluate_type_computation_condition(
        &mut self,
        type_node: &TypeNode,
        substitutions: &mut HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<bool> {
        let result = self.evaluate_type_condition(type_node, substitutions, expanding_aliases);
        if result.is_none() {
            let code = "type-computation-condition";
            if self.reported_expression_errors.insert((
                type_node.span.start,
                type_node.span.end,
                code,
            )) {
                self.diagnostics.push(Diagnostic::error_with_code(
                    type_node.span,
                    code,
                    "type computation condition could not be evaluated; use a boolean literal or an `instanceof`/`==` comparison whose operand types resolve",
                ));
            }
        }
        result
    }

    pub(in crate::resolve) fn evaluate_type_condition(
        &mut self,
        type_node: &TypeNode,
        substitutions: &mut HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<bool> {
        match &type_node.kind {
            TypeNodeKind::Parenthesized(inner) => {
                self.evaluate_type_condition(inner, substitutions, expanding_aliases)
            }
            TypeNodeKind::Literal(TypeLiteral::Boolean(value)) => Some(*value),
            TypeNodeKind::Comparison {
                left,
                operator,
                right,
            } => self.evaluate_type_comparison(
                left,
                *operator,
                right,
                substitutions,
                expanding_aliases,
            ),
            _ => None,
        }
    }

    pub(in crate::resolve) fn evaluate_type_comparison(
        &mut self,
        left: &TypeNode,
        operator: TypeComparisonOperator,
        right: &TypeNode,
        substitutions: &mut HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<bool> {
        let left = self.static_type_for_annotation_inner(left, substitutions, expanding_aliases)?;
        let right =
            self.static_type_for_annotation_inner(right, substitutions, expanding_aliases)?;
        Some(match operator {
            TypeComparisonOperator::InstanceOf => self.static_types_compatible(right, left),
            TypeComparisonOperator::Equal => {
                self.static_types_compatible(left, right)
                    && self.static_types_compatible(right, left)
            }
        })
    }

    pub(in crate::resolve) fn evaluate_type_match(
        &mut self,
        match_expression: &TypeMatchExpression,
        substitutions: &mut HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> TypeEvaluationFlow {
        let Some(subject_type) = self.static_type_for_annotation_inner(
            &match_expression.subject,
            substitutions,
            expanding_aliases,
        ) else {
            return TypeEvaluationFlow::FallsThrough;
        };
        let domain = self
            .match_domain_for_static_type(subject_type, true)
            .expect("type-level match domains are always checkable");
        self.check_type_match_exhaustiveness_for_domain(match_expression, domain, subject_type);

        let subject_members = match self.types.get(subject_type).cloned() {
            Some(StaticType::Union(members)) => members,
            Some(StaticType::Never) => return TypeEvaluationFlow::Value(subject_type),
            Some(StaticType::Boolean) => {
                let true_type = self.intern_type(StaticType::Literal(StaticLiteral::Boolean(true)));
                let false_type =
                    self.intern_type(StaticType::Literal(StaticLiteral::Boolean(false)));
                vec![true_type, false_type]
            }
            _ => vec![subject_type],
        };
        let mut results = Vec::new();
        for member in subject_members {
            let mut arm_substitutions = substitutions.clone();
            if let TypeNodeKind::Named { name, arguments } = &match_expression.subject.kind {
                if arguments.is_empty() && substitutions.contains_key(&name.name) {
                    arm_substitutions.insert(name.name.clone(), member);
                }
            }
            match self.evaluate_type_match_member(
                match_expression,
                member,
                &mut arm_substitutions,
                expanding_aliases,
            ) {
                TypeEvaluationFlow::Value(type_id) => results.push(type_id),
                flow => return flow,
            }
        }
        TypeEvaluationFlow::Value(self.intern_union(results))
    }

    pub(in crate::resolve) fn evaluate_type_match_member(
        &mut self,
        match_expression: &TypeMatchExpression,
        subject_type: usize,
        substitutions: &mut HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> TypeEvaluationFlow {
        for arm in &match_expression.arms {
            let Some(infer_bindings) = self.match_type_pattern(
                &arm.pattern,
                subject_type,
                substitutions,
                expanding_aliases,
            ) else {
                continue;
            };
            let mut arm_substitutions = substitutions.clone();
            arm_substitutions.extend(infer_bindings);
            if let Some(guard) = &arm.guard {
                if self.evaluate_type_computation_condition(
                    guard,
                    &mut arm_substitutions,
                    expanding_aliases,
                ) != Some(true)
                {
                    continue;
                }
            }
            return match &arm.body {
                TypeMatchArmBody::Type(type_node) => self.evaluate_type_node_flow(
                    type_node,
                    &mut arm_substitutions,
                    expanding_aliases,
                ),
                TypeMatchArmBody::Block(block) => {
                    self.evaluate_type_match_block(block, &mut arm_substitutions, expanding_aliases)
                }
            };
        }
        TypeEvaluationFlow::Value(self.intern_type(StaticType::Never))
    }

    pub(in crate::resolve) fn evaluate_type_match_block(
        &mut self,
        block: &TypeMatchBlock,
        substitutions: &mut HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> TypeEvaluationFlow {
        let last_index = block.statements.len().saturating_sub(1);
        for (index, statement) in block.statements.iter().enumerate() {
            match statement {
                TypeMatchBlockStatement::Yield { type_node, .. } => {
                    return match self.evaluate_type_node_flow(
                        type_node,
                        substitutions,
                        expanding_aliases,
                    ) {
                        TypeEvaluationFlow::Value(type_id)
                        | TypeEvaluationFlow::Return(type_id) => TypeEvaluationFlow::Value(type_id),
                        TypeEvaluationFlow::FallsThrough => TypeEvaluationFlow::FallsThrough,
                    };
                }
                TypeMatchBlockStatement::Return { type_node, .. } => {
                    return match self.evaluate_type_node_flow(
                        type_node,
                        substitutions,
                        expanding_aliases,
                    ) {
                        TypeEvaluationFlow::Value(type_id)
                        | TypeEvaluationFlow::Return(type_id) => {
                            TypeEvaluationFlow::Return(type_id)
                        }
                        TypeEvaluationFlow::FallsThrough => TypeEvaluationFlow::FallsThrough,
                    };
                }
                TypeMatchBlockStatement::Expression {
                    type_node,
                    has_semicolon,
                    ..
                } => {
                    if index == last_index && !has_semicolon {
                        return self.evaluate_type_node_flow(
                            type_node,
                            substitutions,
                            expanding_aliases,
                        );
                    }
                }
            }
        }
        TypeEvaluationFlow::FallsThrough
    }

    pub(in crate::resolve) fn match_type_pattern(
        &mut self,
        pattern: &TypeNode,
        subject_type: usize,
        substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<HashMap<String, usize>> {
        match &pattern.kind {
            TypeNodeKind::Wildcard => Some(HashMap::new()),
            TypeNodeKind::Parenthesized(inner) => {
                self.match_type_pattern(inner, subject_type, substitutions, expanding_aliases)
            }
            TypeNodeKind::Infer { name, constraint } => {
                if let Some(constraint) = constraint {
                    let constraint_type = self.static_type_for_annotation_inner(
                        constraint,
                        substitutions,
                        expanding_aliases,
                    )?;
                    if !self.static_types_compatible(constraint_type, subject_type) {
                        return None;
                    }
                }
                let mut bindings = HashMap::new();
                bindings.insert(name.name.clone(), subject_type);
                Some(bindings)
            }
            TypeNodeKind::Named { name, arguments }
                if arguments.iter().any(type_node_contains_infer) =>
            {
                self.match_generic_type_pattern(
                    &name.name,
                    arguments,
                    subject_type,
                    substitutions,
                    expanding_aliases,
                )
            }
            TypeNodeKind::Union(members) if members.iter().any(type_node_contains_infer) => {
                for member in members {
                    if let Some(bindings) = self.match_type_pattern(
                        member,
                        subject_type,
                        substitutions,
                        expanding_aliases,
                    ) {
                        return Some(bindings);
                    }
                }
                None
            }
            TypeNodeKind::Tuple(elements) => {
                let Some(
                    StaticType::Tuple(actual_elements) | StaticType::ReadonlyTuple(actual_elements),
                ) = self.types.get(subject_type).cloned()
                else {
                    return None;
                };
                self.match_tuple_type_pattern(
                    elements,
                    &actual_elements,
                    substitutions,
                    expanding_aliases,
                )
            }
            TypeNodeKind::Array(inner) => {
                let Some(StaticType::Array(actual_element)) = self.types.get(subject_type).cloned()
                else {
                    return None;
                };
                self.match_type_pattern(inner, actual_element, substitutions, expanding_aliases)
            }
            TypeNodeKind::Readonly(inner) => {
                let actual_element = match self.types.get(subject_type).cloned() {
                    Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                        element
                    }
                    _ => return None,
                };
                self.match_type_pattern(inner, actual_element, substitutions, expanding_aliases)
            }
            _ => {
                let pattern_type = self.static_type_for_annotation_inner(
                    pattern,
                    substitutions,
                    expanding_aliases,
                )?;
                self.static_types_compatible(pattern_type, subject_type)
                    .then(HashMap::new)
            }
        }
    }

    pub(in crate::resolve) fn match_generic_type_pattern(
        &mut self,
        name: &str,
        arguments: &[TypeNode],
        subject_type: usize,
        substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<HashMap<String, usize>> {
        let canonical = self
            .lookup_type_binding(name)
            .and_then(|binding| binding.canonical)
            .unwrap_or_else(|| name.to_owned());
        let actual_arguments = match (canonical.as_str(), self.types.get(subject_type)?) {
            ("Promise", StaticType::Promise { value, error }) => vec![*value, *error],
            ("Array", StaticType::Array(element)) => vec![*element],
            ("ReadonlyArray", StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                vec![*element]
            }
            (
                _,
                StaticType::Class(_)
                | StaticType::GenericClass { .. }
                | StaticType::Interface(_)
                | StaticType::GenericInterface { .. },
            ) => self.inferred_named_type_arguments(subject_type, &canonical)?,
            _ => return None,
        };
        let mut bindings = HashMap::new();
        for (index, pattern_argument) in arguments.iter().enumerate() {
            let actual_argument = *actual_arguments.get(index)?;
            let nested = self.match_type_pattern(
                pattern_argument,
                actual_argument,
                substitutions,
                expanding_aliases,
            )?;
            merge_infer_bindings(&mut bindings, nested)?;
        }
        Some(bindings)
    }

    pub(in crate::resolve) fn match_tuple_type_pattern(
        &mut self,
        patterns: &[TypeNode],
        actual: &[usize],
        substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<HashMap<String, usize>> {
        let rest_index = patterns
            .iter()
            .position(|pattern| matches!(pattern.kind, TypeNodeKind::Rest(_)));
        let Some(rest_index) = rest_index else {
            if patterns.len() != actual.len() {
                return None;
            }
            let mut bindings = HashMap::new();
            for (pattern, actual) in patterns.iter().zip(actual) {
                let nested =
                    self.match_type_pattern(pattern, *actual, substitutions, expanding_aliases)?;
                merge_infer_bindings(&mut bindings, nested)?;
            }
            return Some(bindings);
        };

        if rest_index + 1 != patterns.len() || patterns.len() > actual.len() + 1 {
            return None;
        }
        let mut bindings = HashMap::new();
        for (pattern, actual) in patterns[..rest_index].iter().zip(actual) {
            let nested =
                self.match_type_pattern(pattern, *actual, substitutions, expanding_aliases)?;
            merge_infer_bindings(&mut bindings, nested)?;
        }
        let tail_start = rest_index;
        let tail = actual.get(tail_start..).unwrap_or_default().to_vec();
        let tail_type = self.intern_type(StaticType::Tuple(tail));
        let TypeNodeKind::Rest(inner) = &patterns[rest_index].kind else {
            return None;
        };
        let nested = self.match_type_pattern(inner, tail_type, substitutions, expanding_aliases)?;
        merge_infer_bindings(&mut bindings, nested)?;
        Some(bindings)
    }

    pub(in crate::resolve) fn static_type_key_for_id(&self, type_id: usize) -> String {
        self.types.get(type_id).map_or_else(
            || "?".to_owned(),
            |static_type| self.static_type_key(static_type),
        )
    }

    pub(in crate::resolve) fn static_type_contains_unknown(&self, type_id: usize) -> bool {
        self.static_type_contains_unknown_inner(type_id, &mut HashSet::new())
    }

    pub(in crate::resolve) fn static_type_contains_unknown_inner(
        &self,
        type_id: usize,
        visited: &mut HashSet<usize>,
    ) -> bool {
        if !visited.insert(type_id) {
            return false;
        }
        match self.types.get(type_id) {
            Some(StaticType::Unknown) => true,
            Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                self.static_type_contains_unknown_inner(*element, visited)
            }
            Some(StaticType::Promise { value, error }) => {
                self.static_type_contains_unknown_inner(*value, visited)
                    || self.static_type_contains_unknown_inner(*error, visited)
            }
            Some(StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)) => elements
                .iter()
                .any(|element| self.static_type_contains_unknown_inner(*element, visited)),
            Some(
                StaticType::GenericClass { arguments, .. }
                | StaticType::GenericInterface { arguments, .. }
                | StaticType::GenericEnum { arguments, .. },
            ) => arguments
                .iter()
                .any(|argument| self.static_type_contains_unknown_inner(*argument, visited)),
            Some(StaticType::Intersection(members) | StaticType::Union(members)) => members
                .iter()
                .any(|member| self.static_type_contains_unknown_inner(*member, visited)),
            Some(StaticType::Function { signatures }) => signatures.iter().any(|signature| {
                signature.parameters.iter().any(|parameter| {
                    self.static_type_contains_unknown_inner(parameter.type_id, visited)
                }) || self.static_type_contains_unknown_inner(signature.return_type, visited)
            }),
            Some(_) | None => false,
        }
    }
}
