//! Function, class, enum, macro, and type-computation resolution.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn update_function_parameters(
        &mut self,
        function: &FunctionDeclaration,
        inferred: &[ParameterContract],
    ) {
        if let Some(contracts) = self
            .scopes
            .last_mut()
            .and_then(|scope| scope.function_contracts.get_mut(&function.name.name))
        {
            if let Some(contract) = contracts
                .iter_mut()
                .find(|contract| contract.span == function.span)
            {
                contract.parameters.clone_from_slice(inferred);
            }
        }
        if let Some(block) = self.current_namespace_block() {
            let location = self
                .namespace_member_entry(&block.path, &function.name.name)
                .map(|(owner, key, _)| (owner.to_owned(), key.to_owned()));
            if let Some(member) = location
                .and_then(|(owner, key)| self.namespace_members.get_mut(&owner)?.get_mut(&key))
            {
                if let Some(NamespaceValueDeclaration::Function(contracts)) =
                    member.declaration.as_mut()
                {
                    if let Some(contract) = contracts
                        .iter_mut()
                        .find(|contract| contract.span == function.span)
                    {
                        contract.parameters.clone_from_slice(inferred);
                        member.type_id = None;
                    }
                }
            }
        }
    }

    pub(in crate::resolve) fn resolve_function(
        &mut self,
        function: &FunctionDeclaration,
        ambient: bool,
    ) -> Option<usize> {
        if function.parameters.iter().any(parameter_infers_default) {
            let inferred = self.parameter_contracts(&function.parameters);
            self.update_function_parameters(function, &inferred);
        }
        let inferred_return = self.resolve_callable(
            &function.type_parameters,
            &function.parameters,
            function.return_type.as_ref(),
            (!ambient).then_some((function.span, &function.body.statements)),
            false,
            function.is_async,
            function.is_generator.then_some(function.span),
            Some(self.function_descriptor_callable(function)),
        );
        if let Some(inferred_return) = inferred_return {
            self.set_function_inferred_return(&function.name.name, function.span, inferred_return);
            self.set_namespace_function_inferred_return(
                &function.name.name,
                function.span,
                inferred_return,
            );
        }
        inferred_return
    }

    pub(in crate::resolve) fn set_namespace_function_inferred_return(
        &mut self,
        name: &str,
        span: Span,
        inferred_return: usize,
    ) {
        let Some(block) = self.current_namespace_block() else {
            return;
        };
        let Some((container, name, _)) = self.namespace_member_entry(&block.path, name) else {
            return;
        };
        let container = container.to_owned();
        let name = name.to_owned();
        let Some(member) = self
            .namespace_members
            .get_mut(&container)
            .and_then(|members| members.get_mut(&name))
        else {
            return;
        };
        let Some(NamespaceValueDeclaration::Function(contracts)) = member.declaration.as_mut()
        else {
            return;
        };
        update_callable_return_type(contracts, span, inferred_return);
        member.type_id = None;
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::resolve) fn resolve_callable(
        &mut self,
        type_parameters: &[TypeParameter],
        parameters: &[Parameter],
        return_type: Option<&TypeNode>,
        body: Option<(Span, &[Statement])>,
        this_allowed: bool,
        await_allowed: bool,
        generator_span: Option<Span>,
        descriptor_owner: Option<DescriptorCallable>,
    ) -> Option<usize> {
        self.push_function_scope();
        if !this_allowed {
            self.scopes.last_mut().expect("callable scope").receiver = None;
        }
        self.bind_callable_type_parameters(type_parameters, descriptor_owner.as_ref());
        self.resolve_type_parameters(type_parameters);
        let is_generator = generator_span.is_some();
        let annotated_return_type =
            return_type.and_then(|type_node| self.static_type_for_annotation(type_node));
        let generator_types = match (generator_span, return_type, annotated_return_type) {
            (Some(_), Some(annotation), Some(type_id)) => {
                self.check_generator_annotation(type_id, annotation.span, await_allowed)
            }
            _ => None,
        };
        let generator_yield = generator_span.filter(|_| body.is_some()).map(|_| {
            if return_type.is_none() {
                self.inferred_generator_yields.push(Vec::new());
                GeneratorYield::Inferred
            } else {
                GeneratorYield::Annotated(generator_types.map(|(element, _)| element))
            }
        });
        let mut return_type_id = annotated_return_type;
        let mut return_promise_type = None;
        if is_generator {
            return_type_id = generator_types.map(|(_, completion)| completion);
            if let (true, Some(value)) = (await_allowed, return_type_id) {
                let error = self.intern_type(StaticType::Unknown);
                return_promise_type = Some(self.intern_type(StaticType::Promise { value, error }));
            }
        } else if await_allowed {
            if let Some(annotated) = annotated_return_type {
                if let Some(value) = self.async_return_value_type(annotated, return_type) {
                    return_type_id = Some(value);
                    return_promise_type = Some(annotated);
                }
            }
        }
        let return_value_required = return_type_id
            .map_or(return_type.is_some() && !is_generator, |id| {
                !self.is_void_type(id)
            });
        let effect_span = generator_span
            .or_else(|| return_type.map(|type_node| type_node.span))
            .or_else(|| parameters.first().map(|parameter| parameter.span))
            .unwrap_or_else(|| Span::empty(0));
        let promise_annotation = if is_generator {
            None
        } else {
            annotated_return_type
        };
        let tracks_promise_effects = self.begin_promise_effects(
            promise_annotation,
            effect_span,
            await_allowed || is_generator,
        );
        self.push_context(Context {
            returns_allowed: true,
            return_value_required,
            return_type: return_type_id,
            return_promise_type,
            generator_yield,
            await_allowed,
            this_allowed,
            super_allowed: this_allowed,
            break_allowed: false,
            continue_allowed: false,
            catch_depth: 0,
        });
        self.resolve_parameters(parameters, None, ParameterDefaults::Runtime);
        if let Some(return_type) = return_type {
            self.resolve_type_node(return_type);
        }
        let inferred_return = body.and_then(|(span, body)| {
            self.predeclare_scope_bindings(body);
            self.resolve_statement_list(body, false);
            let completion = self.callable_flow().body(body, false);
            if tracks_promise_effects {
                self.record_returned_promise_errors(&completion);
            }
            if return_value_required {
                self.check_return_paths(generator_span.unwrap_or(span), &completion, is_generator);
            }
            if let Some(span) = generator_span {
                if matches!(generator_yield, Some(GeneratorYield::Inferred)) {
                    let yields = self
                        .inferred_generator_yields
                        .pop()
                        .expect("generator yield inference frame exists");
                    let element = self.infer_generator_yield_type(span, yields)?;
                    let completion =
                        self.infer_callable_completion_type(span, completion, await_allowed)?;
                    let output = if await_allowed {
                        let value = self.generator_iterator_result_type(element, completion);
                        let error = self.intern_type(StaticType::Never);
                        Some(self.intern_type(StaticType::Promise { value, error }))
                    } else {
                        None
                    };
                    return Some(self.generator_type(element, completion, output));
                }
                return None;
            }
            if return_type.is_none() {
                self.infer_callable_return_type(effect_span, completion, await_allowed)
            } else {
                None
            }
        });
        let inferred_errors = if tracks_promise_effects {
            self.finish_promise_effects()
        } else {
            None
        };
        self.pop_scope();
        self.pop_context();
        if is_generator {
            inferred_return
        } else {
            inferred_return.map(|inferred_return| {
                self.merge_inferred_promise_errors(inferred_return, inferred_errors)
            })
        }
    }

    pub(in crate::resolve) fn valid_inferred_macro_return(
        &mut self,
        ty: usize,
        allow_sequence_or_void: bool,
        visiting: &mut HashSet<usize>,
    ) -> bool {
        if !visiting.insert(ty) {
            return false;
        }
        let valid = match self.types.get(ty).cloned() {
            Some(StaticType::Void) => allow_sequence_or_void,
            Some(StaticType::Promise { value, .. }) => {
                allow_sequence_or_void && self.valid_inferred_macro_return(value, true, visiting)
            }
            Some(StaticType::Never) => !allow_sequence_or_void,
            Some(StaticType::Interface(name) | StaticType::GenericInterface { name, .. }) => {
                is_std_ast_node(&name)
            }
            Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                allow_sequence_or_void && self.valid_inferred_macro_return(element, false, visiting)
            }
            Some(StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)) => {
                allow_sequence_or_void
                    && elements
                        .into_iter()
                        .all(|element| self.valid_inferred_macro_return(element, false, visiting))
            }
            Some(StaticType::Union(members)) => members.into_iter().all(|member| {
                self.valid_inferred_macro_return(member, allow_sequence_or_void, visiting)
            }),
            Some(StaticType::Enum(_) | StaticType::GenericEnum { .. }) => {
                let expanded = self.expand_cast_domain(ty);
                expanded != ty
                    && self.valid_inferred_macro_return(expanded, allow_sequence_or_void, visiting)
            }
            Some(StaticType::TypeParameter { .. }) => self
                .type_parameter_constraints
                .get(&ty)
                .copied()
                .is_some_and(|bound| {
                    self.valid_inferred_macro_return(bound, allow_sequence_or_void, visiting)
                }),
            _ => false,
        };
        visiting.remove(&ty);
        valid
    }

    pub(in crate::resolve) fn set_function_inferred_return(
        &mut self,
        name: &str,
        span: Span,
        inferred: usize,
    ) {
        if let Some(sites) = &mut self.editor_types {
            sites.insert(EditorTypeSite::Return(span), inferred);
        }
        for scope in self.scopes.iter_mut().rev() {
            let Some(contracts) = scope.function_contracts.get_mut(name) else {
                continue;
            };
            let mut updated = false;
            for contract in contracts {
                if contract.span == span {
                    contract.inferred_return_type = Some(inferred);
                    updated = true;
                }
            }
            if updated {
                return;
            }
        }
    }

    pub(in crate::resolve) fn set_method_inferred_return(
        &mut self,
        owner: &str,
        name: &str,
        is_static: bool,
        span: Span,
        inferred: usize,
    ) {
        let inferred = if let Some(receiver) = self.lexical_receiver() {
            let slot = self.intern_type(StaticType::This(None));
            self.resolve_static_type_parameters(
                inferred,
                &HashMap::from([(receiver, slot)]),
                &mut HashSet::new(),
            )
        } else {
            inferred
        };
        if let Some(sites) = &mut self.editor_types {
            sites.insert(EditorTypeSite::Return(span), inferred);
        }
        if let Some(info) = self.classes.get_mut(owner) {
            let methods = if is_static {
                &mut info.static_methods
            } else {
                &mut info.instance_methods
            };
            if let Some(contracts) = methods.get_mut(name) {
                update_callable_return_type(contracts, span, inferred);
            }
        }
        if !is_static {
            if let Some(contract) = self.interfaces.get_mut(owner) {
                if let Some(contracts) = contract.methods.get_mut(name) {
                    update_callable_return_type(contracts, span, inferred);
                }
                if let Some(contracts) = contract.default_methods.get_mut(name) {
                    update_callable_return_type(contracts, span, inferred);
                }
            }
        }
    }

    pub(in crate::resolve) fn infer_callable_return_type(
        &mut self,
        span: Span,
        completion: Completion<'_>,
        is_async: bool,
    ) -> Option<usize> {
        let value = self.infer_callable_completion_type(span, completion, is_async)?;
        if is_async {
            let error = self.intern_type(StaticType::Never);
            Some(self.intern_type(StaticType::Promise { value, error }))
        } else {
            Some(value)
        }
    }

    pub(in crate::resolve) fn record_returned_promise_errors(
        &mut self,
        completion: &Completion<'_>,
    ) {
        for expression in completion.returns.iter().flatten() {
            if let Some(ty) = self.flow_expression_type(expression) {
                self.record_promise_errors(ty, false);
            }
        }
    }

    pub(in crate::resolve) fn infer_callable_completion_type(
        &mut self,
        span: Span,
        completion: Completion<'_>,
        await_returns: bool,
    ) -> Option<usize> {
        let has_void_path = completion.falls_through() || completion.returns.contains(&None);
        let mut values = Vec::new();
        for expression in completion.returns.into_iter().flatten() {
            let Some(type_id) = self.flow_expression_type(expression) else {
                if self.reported_expression_errors.insert((
                    span.start,
                    span.end,
                    "return-type-inference",
                )) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "return-type-inference",
                        "cannot infer a unique function return type; add an explicit return type annotation",
                    ));
                }
                return None;
            };
            let value = if await_returns {
                self.awaited_type(type_id)?
            } else {
                type_id
            };
            if !matches!(self.types.get(value), Some(StaticType::Never)) {
                values.push(value);
            }
        }

        let success_type = if values.is_empty() {
            if has_void_path {
                self.intern_type(StaticType::Void)
            } else {
                self.intern_type(StaticType::Never)
            }
        } else if has_void_path {
            if self.reported_expression_errors.insert((
                span.start,
                span.end,
                "return-type-inference",
            )) {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "return-type-inference",
                    "some return paths produce a value while others complete without one; add an explicit return type annotation",
                ));
            }
            return None;
        } else {
            let Some(common) = self.common_type_for_values(&values) else {
                let displayed = values
                    .iter()
                    .map(|value| self.display_static_type(*value))
                    .collect::<Vec<_>>()
                    .join(", ");
                if self.reported_expression_errors.insert((
                    span.start,
                    span.end,
                    "return-type-inference",
                )) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "return-type-inference",
                        format!(
                            "return values have no unique common type ({displayed}); add an explicit return type annotation"
                        ),
                    ));
                }
                return None;
            };
            common
        };

        Some(success_type)
    }

    pub(in crate::resolve) fn infer_generator_yield_type(
        &mut self,
        span: Span,
        values: Vec<Option<usize>>,
    ) -> Option<usize> {
        let mut yielded = Vec::new();
        for type_id in values {
            let Some(type_id) = type_id else {
                if self.reported_expression_errors.insert((
                    span.start,
                    span.end,
                    "return-type-inference",
                )) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "return-type-inference",
                        "cannot infer a unique generator yield type; add an explicit return type annotation",
                    ));
                }
                return None;
            };
            if !matches!(self.types.get(type_id), Some(StaticType::Never)) {
                yielded.push(type_id);
            }
        }
        let element = if yielded.is_empty() {
            self.intern_type(StaticType::Never)
        } else {
            let Some(common) = self.common_type_for_values(&yielded) else {
                let displayed = yielded
                    .iter()
                    .map(|value| self.display_static_type(*value))
                    .collect::<Vec<_>>()
                    .join(", ");
                if self.reported_expression_errors.insert((
                    span.start,
                    span.end,
                    "return-type-inference",
                )) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "return-type-inference",
                        format!(
                            "yield values have no unique common type ({displayed}); add an explicit return type annotation"
                        ),
                    ));
                }
                return None;
            };
            common
        };
        Some(element)
    }

    pub(in crate::resolve) fn generator_type_from_annotation(
        &mut self,
        arguments: &[TypeNode],
        substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<usize> {
        let arguments = arguments
            .iter()
            .map(|argument| {
                self.static_type_for_annotation_inner(argument, substitutions, expanding_aliases)
            })
            .collect::<Option<Vec<_>>>()?;
        let element = *arguments.first()?;
        let completion = arguments
            .get(1)
            .copied()
            .unwrap_or_else(|| self.intern_type(StaticType::Void));
        Some(self.generator_type(element, completion, arguments.get(2).copied()))
    }

    pub(in crate::resolve) fn generator_type(
        &mut self,
        element: usize,
        completion: usize,
        output: Option<usize>,
    ) -> usize {
        let output =
            output.unwrap_or_else(|| self.generator_iterator_result_type(element, completion));
        self.intern_type(StaticType::GenericInterface {
            name: "Generator".to_owned(),
            arguments: vec![element, completion, output],
        })
    }

    pub(in crate::resolve) fn generator_iterator_result_type(
        &mut self,
        element: usize,
        completion: usize,
    ) -> usize {
        let export = stdlib::export_by_name("IteratorResult").expect("standard iterator result");
        self.enums.entry(export.name.to_owned()).or_insert_with(|| {
            EnumInfo::from_std(
                export.name,
                export.enum_members.expect("iterator result enum members"),
                export.type_parameter_names,
            )
        });
        self.enum_type_with_arguments(export.name, vec![element, completion])
    }

    pub(in crate::resolve) fn generator_member_view(
        &mut self,
        arguments: &[usize],
        member: &str,
    ) -> Option<ReceiverMemberView> {
        let &[element, completion, output] = arguments else {
            return None;
        };
        let return_type = match member {
            "next" => output,
            "iterator" => self.generator_type(element, completion, Some(output)),
            _ => return None,
        };
        let mut contract = self.callable_contract(
            Span::empty(0),
            MemberAccess::Public,
            &[],
            &[],
            None,
            false,
            false,
            false,
        );
        contract.inferred_return_type = Some(return_type);
        Some(ReceiverMemberView {
            owner: "Generator".to_owned(),
            is_static: false,
            contract: ClassMemberContract::Method(vec![contract]),
            substitutions: HashMap::new(),
        })
    }

    pub(in crate::resolve) fn check_generator_annotation(
        &mut self,
        return_type: usize,
        span: Span,
        is_async: bool,
    ) -> Option<(usize, usize)> {
        let StaticType::GenericInterface { name, arguments } = self.types.get(return_type)? else {
            return None;
        };
        if self.std_interface_identity(name) != Some("Generator") {
            return None;
        }
        let &[element, completion, output] = arguments.as_slice() else {
            return None;
        };
        let expected_mode = if is_async {
            IterationSemantics::Async
        } else {
            IterationSemantics::Sync
        };
        let output_mode = self
            .iteration_next_output_element(output, &mut HashSet::new())
            .map(|step| step.semantics);
        if output_mode != Some(expected_mode) {
            let message = if is_async {
                "an async generator requires promised iterator steps"
            } else {
                "a synchronous generator requires synchronous iterator steps"
            };
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "generator-output-mode",
                message,
            ));
        } else if let Some(actual) = self.awaited_type(output) {
            let expected = self.generator_iterator_result_type(element, completion);
            if !self.static_types_compatible(expected, actual) {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "generator-output-type",
                    format!(
                        "generator steps expect `{}`, but the annotation produces `{}`",
                        self.display_static_type(expected),
                        self.display_static_type(actual)
                    ),
                ));
            }
        }
        Some((element, completion))
    }

    pub(in crate::resolve) fn check_return_paths(
        &mut self,
        span: Span,
        completion: &Completion<'_>,
        is_generator: bool,
    ) {
        if completion.falls_through() {
            let message = if is_generator {
                "not all code paths return a value required by the generator's completion type"
            } else {
                "not all code paths return a value required by the declared return type"
            };
            self.diagnostics
                .push(Diagnostic::error_with_code(span, "missing-return", message));
        }
    }

    pub(in crate::resolve) fn callable_body_flow(
        &self,
        body: &[Statement],
        implicit_tail: bool,
    ) -> BlockFlow {
        if self
            .callable_flow()
            .body(body, implicit_tail)
            .falls_through()
        {
            BlockFlow::FallsThrough
        } else {
            BlockFlow::Returns
        }
    }

    pub(in crate::resolve) fn callable_flow(&self) -> CallableFlow<'_> {
        CallableFlow::new(self)
    }

    pub(in crate::resolve) fn expression_is_known_never(&self, expression: &Expression) -> bool {
        self.flow_expression_types
            .get(&std::ptr::from_ref(expression))
            .is_some_and(|type_id| matches!(self.types.get(*type_id), Some(StaticType::Never)))
    }

    pub(in crate::resolve) fn resolve_parameters(
        &mut self,
        parameters: &[Parameter],
        contextual: Option<&[StaticFunctionParameter]>,
        defaults: ParameterDefaults,
    ) {
        let mut optional_seen = false;
        let mut parameter_types = Vec::with_capacity(parameters.len());

        let parent_context = self.context();
        self.push_context(Context {
            returns_allowed: false,
            return_value_required: false,
            return_type: None,
            return_promise_type: None,
            generator_yield: None,
            await_allowed: false,
            this_allowed: parent_context.this_allowed,
            super_allowed: parent_context.super_allowed,
            break_allowed: false,
            continue_allowed: false,
            catch_depth: 0,
        });
        for (index, parameter) in parameters.iter().enumerate() {
            if parameter.is_rest && index + 1 != parameters.len() {
                self.diagnostics.push(Diagnostic::error(
                    parameter.span,
                    "a rest parameter must be the last parameter",
                ));
            }

            if optional_seen && !parameter.optional && !parameter.is_rest {
                self.diagnostics.push(Diagnostic::error(
                    parameter.span,
                    "a required parameter cannot follow an optional parameter",
                ));
            }
            optional_seen |= parameter.optional;

            self.declare_binding_pattern(&parameter.pattern, BindingKind::Parameter, false);
            let type_id = if let Some(type_node) = &parameter.type_node {
                self.resolve_type_node(type_node);
                self.static_type_for_annotation(type_node).map(|type_id| {
                    if parameter.optional {
                        let undefined = self.intern_type(StaticType::Undefined);
                        self.intern_union([type_id, undefined])
                    } else {
                        type_id
                    }
                })
            } else {
                contextual
                    .and_then(|parameters| parameters.get(index))
                    .map(|parameter| parameter.type_id)
            };
            if let Some(identifier) = parameter.pattern.as_identifier() {
                self.set_binding_type(&identifier.name, type_id);
                if type_id.is_none() && !parameter.optional {
                    if let Some(type_node) = &parameter.type_node {
                        self.record_unresolved_value_type(identifier, type_node);
                    }
                }
            } else {
                self.apply_binding_pattern_type(&parameter.pattern, type_id, false);
            }
            parameter_types.push(type_id);
        }

        for (parameter, expected) in parameters.iter().zip(parameter_types) {
            if let Some(default_value) = &parameter.default_value {
                // Annotation defaults were evaluated and type checked in their compile-time context.
                if defaults == ParameterDefaults::Runtime
                    || self.target.evaluation == crate::target::EvaluationPhase::CompileTime
                {
                    self.resolve_expression_with_expected(default_value, expected);
                }
                if defaults == ParameterDefaults::Runtime {
                    self.check_expression_assignable(
                        expected,
                        default_value,
                        default_value.span,
                        "parameter-default-type-mismatch",
                        "parameter default value",
                    );
                }
            }
            if expected.is_none() {
                if let Some(inferred) = parameter
                    .default_value
                    .as_ref()
                    .and_then(|value| self.inferred_default_type(value))
                {
                    if let Some(name) = parameter.pattern.as_identifier() {
                        self.set_binding_type(&name.name, Some(inferred));
                    } else {
                        self.apply_binding_pattern_type(&parameter.pattern, Some(inferred), false);
                    }
                }
            }
            self.resolve_binding_pattern_defaults(&parameter.pattern);
        }
        self.pop_context();
    }

    pub(in crate::resolve) fn resolve_class(&mut self, class: &ClassDeclaration, ambient: bool) {
        let canonical = self.declaration_canonical_name(&class.name.name);
        let descriptor_owner = self.descriptor_callable(
            if canonical.is_empty() {
                "default"
            } else {
                &canonical
            },
            class.span,
        );
        self.register_class(
            &canonical,
            descriptor_owner.clone(),
            class.is_abstract,
            class.extends.as_ref(),
            &class.type_parameters,
            &class.implements,
            &class.members,
        );
        if !class
            .members
            .iter()
            .any(|member| matches!(member.kind, ClassMemberKind::Constructor(_)))
        {
            let span = class
                .extends
                .as_ref()
                .map_or(class.name.span, |heritage| match heritage {
                    ClassHeritage::Type(type_node) => type_node.span,
                    ClassHeritage::Expression(expression) => expression.span,
                });
            self.check_implicit_super_constructor_access(&canonical, class.extends.as_ref(), span);
        }
        self.push_scope();
        self.bind_callable_type_parameters(&class.type_parameters, Some(&descriptor_owner));
        for index in 0..class.type_parameters.len() {
            self.runtime_descriptors.require(
                descriptor_owner.parameter(index),
                RuntimeDescriptorKind::TypeIdentity,
            );
        }
        self.resolve_type_parameters(&class.type_parameters);
        self.resolve_class_heritage(class.extends.as_ref(), &class.implements);
        self.resolve_class_members(&canonical, &class.members, ambient);
        self.check_implements_contracts(&canonical, &class.implements);
        self.pop_scope();
    }

    pub(in crate::resolve) fn resolve_class_expression(&mut self, class: &ClassExpression) {
        self.push_scope();
        if let Some(name) = &class.name {
            self.declare(name, BindingKind::Class, false);
            self.declare_type_name(
                name,
                TypeBindingKind::Class,
                Some(type_parameter_arity(&class.type_parameters)),
            );
            self.record_generic_type_parameters(&name.name, &class.type_parameters);
            self.register_class(
                &name.name,
                self.descriptor_callable(&name.name, class.span),
                class.is_abstract,
                class.extends.as_ref(),
                &class.type_parameters,
                &class.implements,
                &class.members,
            );
        }
        if !class
            .members
            .iter()
            .any(|member| matches!(member.kind, ClassMemberKind::Constructor(_)))
        {
            let class_name = class.name.as_ref().map_or("", |name| name.name.as_str());
            let span = class
                .extends
                .as_ref()
                .map_or(class.span, |heritage| match heritage {
                    ClassHeritage::Type(type_node) => type_node.span,
                    ClassHeritage::Expression(expression) => expression.span,
                });
            self.check_implicit_super_constructor_access(class_name, class.extends.as_ref(), span);
        }
        self.bind_callable_type_parameters(&class.type_parameters, None);
        self.resolve_type_parameters(&class.type_parameters);
        if let (Some(name), Some(heritage)) = (&class.name, &class.extends) {
            if let Some(heritage_name) = heritage_direct_identifier(heritage) {
                if heritage_name.name == name.name {
                    self.diagnostics.push(Diagnostic::error(
                        heritage_name.span,
                        format!(
                            "cannot access `{}` before its declaration (temporal dead zone)",
                            name.name
                        ),
                    ));
                }
            }
        }
        self.resolve_class_heritage(class.extends.as_ref(), &class.implements);
        if let Some(name) = &class.name {
            self.initialize_binding(&name.name);
        }
        let class_name = class
            .name
            .as_ref()
            .map(|name| name.name.as_str())
            .unwrap_or("");
        self.resolve_class_members(class_name, &class.members, false);
        self.check_implements_contracts(class_name, &class.implements);
        self.pop_scope();
    }

    pub(in crate::resolve) fn resolve_class_heritage(
        &mut self,
        extends: Option<&ClassHeritage>,
        implements: &[TypeNode],
    ) {
        if let Some(extends) = extends {
            match extends {
                ClassHeritage::Type(type_node) => self.resolve_type_node(type_node),
                ClassHeritage::Expression(expression) => self.resolve_expression(expression),
            }
        }
        for interface in implements {
            self.resolve_type_node(interface);
        }
    }

    pub(in crate::resolve) fn member_instance_receiver(
        &mut self,
        owner: &str,
        parameters: &[TypeParameter],
        interface: bool,
    ) -> usize {
        let arguments = parameters
            .iter()
            .map(|p| {
                self.lookup_runtime_type_parameter(&p.name.name)
                    .unwrap_or_else(|| self.intern_type(StaticType::Unknown))
            })
            .collect::<Vec<_>>();
        let bound = if let Some(primitive) = std_prelude_instance_type(owner) {
            self.intern_type(primitive)
        } else if interface {
            if arguments.is_empty() {
                self.intern_type(StaticType::Interface(owner.to_owned()))
            } else {
                self.intern_type(StaticType::GenericInterface {
                    name: owner.to_owned(),
                    arguments,
                })
            }
        } else if arguments.is_empty() {
            self.class_instance_type_id(owner)
        } else {
            self.generic_class_type(owner, arguments)
        };
        self.intern_type(StaticType::This(Some(bound)))
    }

    pub(in crate::resolve) fn resolve_class_members(
        &mut self,
        class_name: &str,
        members: &[ClassMember],
        ambient: bool,
    ) {
        for expression in members
            .iter()
            .filter_map(|member| member.kind.computed_name())
        {
            self.resolve_expression(expression);
        }
        let descriptor_owner = self
            .classes
            .get(class_name)
            .and_then(|info| info.descriptor_owner.clone());
        let mut constructor_signatures = Vec::new();
        let mut method_signatures: HashMap<(String, bool), Vec<FunctionSignature>> = HashMap::new();

        let parameters = self
            .classes
            .get(class_name)
            .map(|info| info.type_parameters.clone())
            .unwrap_or_default();
        let instance = self.member_instance_receiver(class_name, &parameters, false);
        let mut constructor = None;
        for member in members {
            let is_static = match &member.kind {
                ClassMemberKind::Field(field) => field.modifiers.is_static,
                ClassMemberKind::Method(method) => method.modifiers.is_static,
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                    accessor.modifiers.is_static
                }
                ClassMemberKind::StaticBlock(_) => true,
                _ => false,
            };
            let receiver = if is_static {
                *constructor.get_or_insert_with(|| {
                    let bound = self.constructor_static_type(class_name);
                    self.intern_type(StaticType::This(Some(bound)))
                })
            } else {
                instance
            };
            self.scopes.last_mut().expect("class scope").receiver = Some(receiver);
            match &member.kind {
                ClassMemberKind::Field(field) => {
                    if let Some(type_node) = &field.type_node {
                        self.resolve_type_node(type_node);
                    }
                    let Some(initializer) = &field.initializer else {
                        continue;
                    };
                    self.push_class_context(class_name, true, field.modifiers.is_static, false);
                    self.push_context(Context {
                        returns_allowed: false,
                        return_value_required: false,
                        return_type: None,
                        return_promise_type: None,
                        generator_yield: None,
                        await_allowed: false,
                        this_allowed: true,
                        super_allowed: true,
                        break_allowed: false,
                        continue_allowed: false,
                        catch_depth: 0,
                    });
                    let declared_type = field
                        .type_node
                        .as_ref()
                        .and_then(|ty| self.static_type_for_annotation(ty));
                    self.resolve_initializer(initializer, declared_type);
                    self.pop_context();
                    self.pop_class_context();
                }
                ClassMemberKind::Method(method) => {
                    if let Some(name) = member_name_key(&method.name) {
                        let key = (name.clone(), method.modifiers.is_static);
                        let parameters = self.parameter_contracts(&method.parameters);
                        let signature =
                            self.function_signature(&method.type_parameters, &parameters);
                        let signatures = method_signatures.entry(key).or_default();
                        if signatures.contains(&signature) {
                            self.diagnostics.push(Diagnostic::error_with_code(
                                method.name.span(),
                                "duplicate-method-overload",
                                format!(
                                    "duplicate method overload `{}` with the same parameter signature",
                                    display_member_name(class_name, &name)
                                ),
                            ));
                        } else {
                            signatures.push(signature);
                        }
                    }
                    let method_descriptor_owner = descriptor_owner.as_ref().and_then(|owner| {
                        let member = member_name_key(&method.name)?;
                        Some(owner.member(&member, method.span))
                    });
                    self.push_class_context(class_name, false, method.modifiers.is_static, false);
                    let inferred_return = self.resolve_callable(
                        &method.type_parameters,
                        &method.parameters,
                        method.return_type.as_ref(),
                        (!ambient).then_some((method.span, &method.body.statements)),
                        true,
                        method.is_async,
                        method.is_generator.then_some(method.span),
                        method_descriptor_owner,
                    );
                    if let (Some(inferred_return), Some(name)) =
                        (inferred_return, member_name_key(&method.name))
                    {
                        self.set_method_inferred_return(
                            class_name,
                            &name,
                            method.modifiers.is_static,
                            method.span,
                            inferred_return,
                        );
                    }
                    self.pop_class_context();
                }
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                    if let Some(body) = &accessor.body {
                        self.push_class_context(
                            class_name,
                            false,
                            accessor.modifiers.is_static,
                            false,
                        );
                        self.resolve_callable(
                            &[],
                            &accessor.parameters,
                            accessor.return_type.as_ref(),
                            (!ambient).then_some((accessor.span, &body.statements)),
                            true,
                            accessor.is_async,
                            None,
                            None,
                        );
                        self.pop_class_context();
                    }
                }
                ClassMemberKind::Constructor(constructor) => {
                    let parameters = self.parameter_contracts(&constructor.parameters);
                    let signature =
                        self.function_signature(&constructor.type_parameters, &parameters);
                    if constructor_signatures.contains(&signature) {
                        let class_name = if class_name.is_empty() {
                            "anonymous class"
                        } else {
                            class_name
                        };
                        self.diagnostics.push(Diagnostic::error(
                            constructor.span,
                            format!(
                                "duplicate constructor in class `{}` with the same parameter signature",
                                class_name
                            ),
                        ));
                    } else {
                        constructor_signatures.push(signature);
                    }
                    self.push_class_context(class_name, true, false, true);
                    self.resolve_callable(
                        &constructor.type_parameters,
                        &constructor.parameters,
                        None,
                        (!ambient).then_some((constructor.span, &constructor.body.statements)),
                        true,
                        false,
                        None,
                        descriptor_owner
                            .as_ref()
                            .map(|owner| owner.member("constructor", constructor.span)),
                    );
                    self.pop_class_context();
                }
                ClassMemberKind::StaticBlock(block) => {
                    self.push_class_context(class_name, false, true, false);
                    self.push_context(Context {
                        returns_allowed: false,
                        return_value_required: false,
                        return_type: None,
                        return_promise_type: None,
                        generator_yield: None,
                        await_allowed: false,
                        this_allowed: true,
                        super_allowed: true,
                        break_allowed: false,
                        continue_allowed: false,
                        catch_depth: 0,
                    });
                    self.resolve_block(&block.body);
                    self.pop_context();
                    self.pop_class_context();
                }
                ClassMemberKind::IndexSignature(signature) => {
                    self.resolve_type_node(&signature.parameter_type);
                    self.resolve_type_node(&signature.type_node);
                }
            }
        }
        self.check_member_overrides(class_name, members, instance, constructor);
        // Interface contracts are checked on the instance side after the members.
        self.scopes.last_mut().expect("class scope").receiver = Some(instance);
    }

    pub(in crate::resolve) fn resolve_enum(&mut self, enum_declaration: &EnumDeclaration) {
        let category = self.enum_category(enum_declaration, None);
        if let Some(message) = category.diagnostic() {
            self.diagnostics.push(Diagnostic::error_with_code(
                enum_declaration.span,
                "enum-category",
                message,
            ));
            return;
        }
        self.push_scope();
        self.resolve_type_parameters(&enum_declaration.type_parameters);
        for member in &enum_declaration.members {
            if let Some(fields) = &member.fields {
                for field in fields {
                    self.resolve_type_node(&field.type_node);
                }
            }
            if let Some(initializer) = &member.initializer {
                self.resolve_expression(initializer);
            }
        }
        self.pop_scope();
    }

    pub(in crate::resolve) fn resolve_arrow(
        &mut self,
        arrow: &ArrowFunctionExpression,
        contextual_function_type: Option<usize>,
    ) {
        let this_allowed = self.context().this_allowed;
        self.push_function_scope();
        self.bind_arrow_type_parameters(arrow);
        let contextual_signature = contextual_function_type.and_then(|type_id| {
            let Some(StaticType::Function { signatures }) = self.types.get(type_id) else {
                return None;
            };
            let [context] = signatures.as_slice() else {
                return None;
            };
            let mut context = context.clone();
            // Contextual parameter and result types refer to the callback's binders.
            // Check the body with those references renamed to the arrow's lexical binders.
            let renaming = context
                .type_parameters
                .iter()
                .zip(&arrow.type_parameters)
                .filter_map(|(expected, actual)| {
                    Some((
                        expected.type_id,
                        self.lookup_runtime_type_parameter(&actual.name.name)?,
                    ))
                })
                .collect::<HashMap<_, _>>();
            self.substitute_signature_value_types(&mut context, &renaming);
            Some(context)
        });
        let contextual_return_type = contextual_signature
            .as_ref()
            .filter(|sig| arrow.type_parameters.is_empty() || !sig.type_parameters.is_empty())
            .map(|signature| signature.return_type);
        self.resolve_type_parameters(&arrow.type_parameters);
        let annotated_return_type = arrow
            .return_type
            .as_ref()
            .and_then(|type_node| self.static_type_for_annotation(type_node));
        if let (Some(annotated), Some(contextual)) = (annotated_return_type, contextual_return_type)
        {
            if !matches!(
                self.types.get(contextual),
                Some(StaticType::Void | StaticType::Undefined)
            ) && !self.static_types_compatible(contextual, annotated)
            {
                self.diagnostics.push(Diagnostic::error_with_code(
                    arrow
                        .return_type
                        .as_ref()
                        .map_or(arrow.span, |type_node| type_node.span),
                    "return-type-mismatch",
                    format!(
                        "return value expects `{}`, but the callback annotation is `{}`",
                        self.display_static_type(contextual),
                        self.display_static_type(annotated)
                    ),
                ));
            }
        }
        // A contextual return type that still mentions unresolved type
        // parameters (materialized as `unknown`) must not become the arrow's
        // declared return type: inference has to see the body's real result so
        // callers can solve those parameters from it.
        let expected_return = contextual_return_type.filter(|ty| {
            !matches!(self.types.get(*ty), Some(StaticType::Unknown))
                && !self.static_type_contains_unknown(*ty)
        });
        let mut return_type_id = annotated_return_type.or(expected_return);
        let mut return_promise_type = None;
        if arrow.is_async {
            if let Some(annotated) = return_type_id {
                if let Some(value) =
                    self.async_return_value_type(annotated, arrow.return_type.as_ref())
                {
                    return_type_id = Some(value);
                    return_promise_type = Some(annotated);
                }
            }
        }
        let tracks_promise_effects = self.begin_promise_effects(
            annotated_return_type.or(expected_return),
            arrow.span,
            arrow.is_async,
        );
        let return_value_required =
            return_type_id.map_or(arrow.return_type.is_some(), |id| !self.is_void_type(id));
        self.push_context(Context {
            returns_allowed: true,
            return_value_required,
            return_type: return_type_id,
            return_promise_type,
            generator_yield: None,
            await_allowed: arrow.is_async,
            this_allowed,
            super_allowed: self.context().super_allowed,
            break_allowed: false,
            continue_allowed: false,
            catch_depth: 0,
        });
        self.resolve_parameters(
            &arrow.parameters,
            contextual_signature
                .as_ref()
                .map(|signature| signature.parameters.as_slice()),
            ParameterDefaults::Runtime,
        );
        if let Some(return_type) = &arrow.return_type {
            self.resolve_type_node(return_type);
        }

        match &arrow.body {
            ArrowFunctionBody::Block(block) => {
                self.predeclare_scope_bindings(&block.statements);
                self.resolve_statement_list(&block.statements, false);
                if let Some(Statement {
                    kind:
                        StatementKind::Expression(ExpressionStatement {
                            expression,
                            has_semicolon: false,
                            ..
                        }),
                    ..
                }) = block.statements.last()
                {
                    self.check_arrow_implicit_return(expression);
                }
            }
            ArrowFunctionBody::Expression(expression) => {
                self.resolve_expression_with_expected(expression, return_type_id);
                self.check_arrow_implicit_return(expression);
            }
        }

        let completion = match &arrow.body {
            ArrowFunctionBody::Block(block) => self.callable_flow().body(&block.statements, true),
            ArrowFunctionBody::Expression(expr) => self.callable_flow().expression_body(expr),
        };
        if return_value_required {
            self.check_return_paths(arrow.span, &completion, false);
        }
        if tracks_promise_effects {
            self.record_returned_promise_errors(&completion);
        }
        let inferred_errors = if tracks_promise_effects {
            self.finish_promise_effects()
        } else {
            None
        };
        if arrow.return_type.is_none() && expected_return.is_none() {
            let inferred_return =
                self.infer_callable_return_type(arrow.span, completion, arrow.is_async);
            if let Some(inferred_return) = inferred_return {
                let inferred_return = if arrow.is_async {
                    self.merge_inferred_promise_errors(inferred_return, inferred_errors)
                } else {
                    inferred_return
                };
                self.arrow_return_overrides
                    .insert((arrow.span.start, arrow.span.end), inferred_return);
                if let Some(sites) = &mut self.editor_types {
                    sites.insert(EditorTypeSite::Return(arrow.span), inferred_return);
                }
            }
        }
        let type_id = self.arrow_static_type_in_scope(arrow, contextual_signature.as_ref());
        self.expression_static_types
            .insert((arrow.span.start, arrow.span.end), type_id);
        self.pop_scope();
        self.pop_context();
    }

    pub(in crate::resolve) fn check_arrow_implicit_return(&mut self, expression: &Expression) {
        if self.context().return_value_required {
            self.check_return_assignable(expression);
        }
    }

    pub(in crate::resolve) fn resolve_type_alias(&mut self, type_alias: &TypeAliasDeclaration) {
        self.push_scope();
        self.resolve_type_parameters(&type_alias.type_parameters);
        match &type_alias.body {
            TypeAliasBody::Alias(type_node) => {
                self.resolve_type_node(type_node);
                if type_alias.type_parameters.is_empty()
                    && matches!(type_node.kind, TypeNodeKind::IndexedAccess { .. })
                {
                    let _ = self.static_type_for_annotation(type_node);
                }
            }
            TypeAliasBody::Computation(block) => {
                if let Some(return_type) = &type_alias.return_type {
                    self.resolve_type_node(return_type);
                }
                self.resolve_type_computation_block(block);
                if let Some(bound_node) = &type_alias.return_type {
                    self.check_type_computation_return_bound(type_alias, block, bound_node);
                }
            }
        }
        self.pop_scope();
    }

    pub(in crate::resolve) fn resolve_type_computation_block(
        &mut self,
        block: &TypeComputationBlock,
    ) {
        self.push_scope();
        for statement in &block.statements {
            if let TypeComputationStatement::TypeAlias(alias) = statement {
                let declared = self.declare_type_name(
                    &alias.name,
                    TypeBindingKind::TypeAlias,
                    Some(type_parameter_arity(&alias.type_parameters)),
                );
                if declared {
                    self.record_type_alias(alias);
                    self.record_generic_type_parameters(&alias.name.name, &alias.type_parameters);
                }
            }
        }
        for statement in &block.statements {
            self.resolve_type_computation_statement(statement);
        }
        self.pop_scope();
    }

    pub(in crate::resolve) fn resolve_type_computation_statement(
        &mut self,
        statement: &TypeComputationStatement,
    ) {
        match statement {
            TypeComputationStatement::TypeAlias(alias) => {
                self.push_scope();
                self.resolve_type_parameters(&alias.type_parameters);
                if let Some(type_node) = alias.alias_type() {
                    self.resolve_type_node(type_node);
                }
                self.pop_scope();
            }
            TypeComputationStatement::Return(return_type) => {
                self.resolve_type_node(&return_type.type_node);
            }
            TypeComputationStatement::If(if_statement) => {
                self.resolve_type_node(&if_statement.condition);
                self.resolve_type_computation_block(&if_statement.then_branch);
                if let Some(else_branch) = &if_statement.else_branch {
                    self.resolve_type_computation_statement(else_branch);
                }
            }
            TypeComputationStatement::Block(block) => {
                self.resolve_type_computation_block(block);
            }
        }
    }

    pub(in crate::resolve) fn check_type_computation_return_bound(
        &mut self,
        declaration: &TypeAliasDeclaration,
        block: &TypeComputationBlock,
        bound_node: &TypeNode,
    ) {
        let mut local_aliases: Vec<HashMap<String, TypeAliasDeclaration>> = Vec::new();
        let mut context = TypeComputationProofContext {
            bounds: HashMap::new(),
            expanding: HashSet::new(),
        };
        for parameter in &declaration.type_parameters {
            let bound = parameter
                .constraint
                .as_ref()
                .and_then(|constraint| {
                    self.proof_resolve_type(constraint, &context, &mut local_aliases, 0)
                })
                .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
            context.bounds.insert(parameter.name.name.clone(), bound);
        }
        let Some(bound_id) = self.proof_resolve_type(bound_node, &context, &mut local_aliases, 0)
        else {
            return;
        };
        self.check_type_computation_bound_block(
            block,
            &context,
            bound_id,
            &mut local_aliases,
            &declaration.name.name,
        );
    }

    pub(in crate::resolve) fn check_type_computation_bound_block(
        &mut self,
        block: &TypeComputationBlock,
        context: &TypeComputationProofContext,
        bound_id: usize,
        local_aliases: &mut Vec<HashMap<String, TypeAliasDeclaration>>,
        name: &str,
    ) {
        local_aliases.push(HashMap::new());
        for statement in &block.statements {
            self.check_type_computation_bound_statement(
                statement,
                context,
                bound_id,
                local_aliases,
                name,
            );
        }
        local_aliases.pop();
    }

    pub(in crate::resolve) fn check_type_computation_bound_statement(
        &mut self,
        statement: &TypeComputationStatement,
        context: &TypeComputationProofContext,
        bound_id: usize,
        local_aliases: &mut Vec<HashMap<String, TypeAliasDeclaration>>,
        name: &str,
    ) {
        match statement {
            TypeComputationStatement::TypeAlias(alias) => {
                if let Some(scope) = local_aliases.last_mut() {
                    scope.insert(alias.name.name.clone(), alias.clone());
                }
            }
            TypeComputationStatement::Return(return_type) => {
                let actual =
                    self.proof_resolve_type(&return_type.type_node, context, local_aliases, 0);
                let valid =
                    actual.is_some_and(|actual| self.static_types_compatible(bound_id, actual));
                if !valid {
                    let actual_text = actual
                        .map(|actual| self.display_static_type(actual))
                        .unwrap_or_else(|| "unknown".to_owned());
                    let expected_text = self.display_static_type(bound_id);
                    self.diagnostics.push(Diagnostic::error_with_code(
                        return_type.type_node.span,
                        "type-computation-return-bound",
                        format!(
                            "returned type `{actual_text}` does not satisfy the return type constraint `{expected_text}` of type computation `{name}`"
                        ),
                    ));
                }
            }
            TypeComputationStatement::If(if_statement) => {
                if let Some(then_context) = self.proof_condition_context(
                    &if_statement.condition,
                    context,
                    true,
                    local_aliases,
                ) {
                    self.check_type_computation_bound_block(
                        &if_statement.then_branch,
                        &then_context,
                        bound_id,
                        local_aliases,
                        name,
                    );
                }
                if let Some(else_branch) = &if_statement.else_branch {
                    if let Some(else_context) = self.proof_condition_context(
                        &if_statement.condition,
                        context,
                        false,
                        local_aliases,
                    ) {
                        self.check_type_computation_bound_statement(
                            else_branch,
                            &else_context,
                            bound_id,
                            local_aliases,
                            name,
                        );
                    }
                }
            }
            TypeComputationStatement::Block(block) => {
                self.check_type_computation_bound_block(
                    block,
                    context,
                    bound_id,
                    local_aliases,
                    name,
                );
            }
        }
    }

    pub(in crate::resolve) fn proof_condition_context(
        &mut self,
        condition: &TypeNode,
        context: &TypeComputationProofContext,
        truth: bool,
        local_aliases: &mut Vec<HashMap<String, TypeAliasDeclaration>>,
    ) -> Option<TypeComputationProofContext> {
        let mut narrowed = context.clone();
        if self.proof_narrow_condition(&mut narrowed, condition, truth, local_aliases) {
            Some(narrowed)
        } else {
            None
        }
    }

    pub(in crate::resolve) fn proof_narrow_condition(
        &mut self,
        context: &mut TypeComputationProofContext,
        condition: &TypeNode,
        truth: bool,
        local_aliases: &mut Vec<HashMap<String, TypeAliasDeclaration>>,
    ) -> bool {
        match &condition.kind {
            TypeNodeKind::Parenthesized(inner) => {
                self.proof_narrow_condition(context, inner, truth, local_aliases)
            }
            TypeNodeKind::Literal(TypeLiteral::Boolean(value)) => *value == truth,
            TypeNodeKind::Comparison {
                left,
                operator,
                right,
            } => {
                if !truth {
                    return true;
                }
                let base = context.clone();
                let Some(left_id) = self.proof_resolve_type(left, &base, local_aliases, 0) else {
                    return true;
                };
                let Some(right_id) = self.proof_resolve_type(right, &base, local_aliases, 0) else {
                    return true;
                };
                let left_name = proof_type_variable_name(left);
                let right_name = proof_type_variable_name(right);
                match operator {
                    TypeComparisonOperator::InstanceOf => {
                        if let Some(name) = left_name {
                            let old = context
                                .bounds
                                .get(&name)
                                .copied()
                                .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                            let narrowed = self.intern_intersection(vec![old, right_id]);
                            context.bounds.insert(name, narrowed);
                        }
                    }
                    TypeComparisonOperator::Equal => {
                        if let Some(name) = left_name.clone() {
                            let old = context
                                .bounds
                                .get(&name)
                                .copied()
                                .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                            let narrowed = self.intern_intersection(vec![old, right_id]);
                            context.bounds.insert(name, narrowed);
                        }
                        if let Some(name) = right_name {
                            let old = context
                                .bounds
                                .get(&name)
                                .copied()
                                .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                            let narrowed = self.intern_intersection(vec![old, left_id]);
                            context.bounds.insert(name, narrowed);
                        }
                    }
                }
                true
            }
            _ => true,
        }
    }

    pub(in crate::resolve) fn proof_resolve_type(
        &mut self,
        node: &TypeNode,
        context: &TypeComputationProofContext,
        local_aliases: &mut Vec<HashMap<String, TypeAliasDeclaration>>,
        depth: usize,
    ) -> Option<usize> {
        if depth > 32 {
            return None;
        }
        match &node.kind {
            TypeNodeKind::Parenthesized(inner) => {
                self.proof_resolve_type(inner, context, local_aliases, depth + 1)
            }
            TypeNodeKind::Named { name, arguments } => {
                if let Some(alias) = local_aliases
                    .iter()
                    .rev()
                    .find_map(|scope| scope.get(&name.name))
                    .cloned()
                {
                    let mut arguments_resolved = Vec::new();
                    for argument in arguments {
                        arguments_resolved.push(self.proof_resolve_type(
                            argument,
                            context,
                            local_aliases,
                            depth + 1,
                        )?);
                    }
                    let key = format!(
                        "proof-local:{}:{}:{:?}",
                        name.name, alias.span.start, arguments_resolved
                    );
                    if context.expanding.contains(&key) {
                        return None;
                    }
                    let mut inner = context.clone();
                    inner.expanding.insert(key);
                    for (index, parameter) in alias.type_parameters.iter().enumerate() {
                        let value = match arguments_resolved.get(index) {
                            Some(value) => *value,
                            None => {
                                let default = parameter.default.as_ref()?;
                                self.proof_resolve_type(default, &inner, local_aliases, depth + 1)?
                            }
                        };
                        inner.bounds.insert(parameter.name.name.clone(), value);
                    }
                    let body = alias.alias_type()?;
                    return self.proof_resolve_type(body, &inner, local_aliases, depth + 1);
                }
                if let Some(bound) = context.bounds.get(&name.name).copied() {
                    return Some(bound);
                }
                let mut resolved = Vec::new();
                for argument in arguments {
                    resolved.push(self.proof_resolve_type(
                        argument,
                        context,
                        local_aliases,
                        depth + 1,
                    )?);
                }
                if let Some(computation) = self.proof_lookup_computation_alias(node) {
                    if let Some(bound_node) = &computation.return_type {
                        if resolved
                            .iter()
                            .any(|type_id| self.static_type_contains_unresolved(*type_id))
                        {
                            let mut bound_context = context.clone();
                            for (index, parameter) in computation.type_parameters.iter().enumerate()
                            {
                                if let Some(value) = resolved.get(index) {
                                    bound_context
                                        .bounds
                                        .insert(parameter.name.name.clone(), *value);
                                }
                            }
                            let bound_node = bound_node.clone();
                            return self.proof_resolve_type(
                                &bound_node,
                                &bound_context,
                                local_aliases,
                                depth + 1,
                            );
                        }
                    }
                }
                if let Some(argument_nodes) = resolved
                    .iter()
                    .map(|type_id| self.type_node_for_static_type_argument(*type_id))
                    .collect::<Option<Vec<_>>>()
                {
                    let rewritten = TypeNode {
                        span: node.span,
                        kind: TypeNodeKind::Named {
                            name: name.clone(),
                            arguments: argument_nodes,
                        },
                    };
                    return self.static_type_for_annotation_inner(
                        &rewritten,
                        &HashMap::new(),
                        &mut HashSet::new(),
                    );
                }
                self.static_type_for_annotation_inner(node, &context.bounds, &mut HashSet::new())
            }
            TypeNodeKind::Qualified { name, arguments } => {
                let mut resolved = Vec::new();
                for argument in arguments {
                    resolved.push(self.proof_resolve_type(
                        argument,
                        context,
                        local_aliases,
                        depth + 1,
                    )?);
                }
                if let Some(computation) = self.proof_lookup_computation_alias(node) {
                    if let Some(bound_node) = &computation.return_type {
                        if resolved
                            .iter()
                            .any(|type_id| self.static_type_contains_unresolved(*type_id))
                        {
                            let mut bound_context = context.clone();
                            for (index, parameter) in computation.type_parameters.iter().enumerate()
                            {
                                if let Some(value) = resolved.get(index) {
                                    bound_context
                                        .bounds
                                        .insert(parameter.name.name.clone(), *value);
                                }
                            }
                            let bound_node = bound_node.clone();
                            return self.proof_resolve_type(
                                &bound_node,
                                &bound_context,
                                local_aliases,
                                depth + 1,
                            );
                        }
                    }
                }
                if let Some(argument_nodes) = resolved
                    .iter()
                    .map(|type_id| self.type_node_for_static_type_argument(*type_id))
                    .collect::<Option<Vec<_>>>()
                {
                    let rewritten = TypeNode {
                        span: node.span,
                        kind: TypeNodeKind::Qualified {
                            name: name.clone(),
                            arguments: argument_nodes,
                        },
                    };
                    return self.static_type_for_annotation_inner(
                        &rewritten,
                        &HashMap::new(),
                        &mut HashSet::new(),
                    );
                }
                self.static_type_for_annotation_inner(node, &context.bounds, &mut HashSet::new())
            }
            TypeNodeKind::Array(inner) => {
                let inner = self.proof_resolve_type(inner, context, local_aliases, depth + 1)?;
                Some(self.intern_type(StaticType::Array(inner)))
            }
            TypeNodeKind::Readonly(inner) => {
                let inner = self.proof_resolve_type(inner, context, local_aliases, depth + 1)?;
                match self.types.get(inner).cloned() {
                    Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                        Some(self.intern_type(StaticType::ReadonlyArray(element)))
                    }
                    _ => self.static_type_for_annotation_inner(
                        node,
                        &context.bounds,
                        &mut HashSet::new(),
                    ),
                }
            }
            TypeNodeKind::Tuple(elements) => {
                let mut resolved = Vec::new();
                for element in elements {
                    resolved.push(self.proof_resolve_type(
                        element,
                        context,
                        local_aliases,
                        depth + 1,
                    )?);
                }
                Some(self.intern_type(StaticType::Tuple(resolved)))
            }
            TypeNodeKind::Union(members) => {
                let mut resolved = Vec::new();
                for member in members {
                    resolved.push(self.proof_resolve_type(
                        member,
                        context,
                        local_aliases,
                        depth + 1,
                    )?);
                }
                Some(self.intern_union(resolved))
            }
            TypeNodeKind::Intersection(members) => {
                let mut resolved = Vec::new();
                for member in members {
                    resolved.push(self.proof_resolve_type(
                        member,
                        context,
                        local_aliases,
                        depth + 1,
                    )?);
                }
                Some(self.intern_intersection(resolved))
            }
            TypeNodeKind::Optional(inner) => {
                let inner = self.proof_resolve_type(inner, context, local_aliases, depth + 1)?;
                let undefined = self.intern_type(StaticType::Undefined);
                Some(self.intern_union(vec![inner, undefined]))
            }
            TypeNodeKind::Conditional {
                check_type,
                extends_type,
                true_type,
                false_type,
            } => {
                let mut then_context = context.clone();
                let mut condition_aliases = local_aliases.clone();
                let _ = self.proof_narrow_condition(
                    &mut then_context,
                    &TypeNode {
                        span: node.span,
                        kind: TypeNodeKind::Comparison {
                            left: check_type.clone(),
                            operator: TypeComparisonOperator::InstanceOf,
                            right: extends_type.clone(),
                        },
                    },
                    true,
                    &mut condition_aliases,
                );
                let true_id =
                    self.proof_resolve_type(true_type, &then_context, local_aliases, depth + 1)?;
                let false_id =
                    self.proof_resolve_type(false_type, context, local_aliases, depth + 1)?;
                Some(self.intern_union(vec![true_id, false_id]))
            }
            TypeNodeKind::Match(match_expression) => {
                self.proof_match_type(match_expression, context, local_aliases, depth + 1)
            }
            _ => self.static_type_for_annotation_inner(node, &context.bounds, &mut HashSet::new()),
        }
    }

    pub(in crate::resolve) fn proof_lookup_computation_alias(
        &self,
        node: &TypeNode,
    ) -> Option<TypeAliasDeclaration> {
        match &node.kind {
            TypeNodeKind::Named { name, .. } => self
                .lookup_type_alias(&name.name)
                .filter(TypeAliasDeclaration::is_computation),
            TypeNodeKind::Qualified { name, .. } => {
                let qualified = self
                    .qualified_type_path(name)
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| entity_name_key(name));
                self.qualified_type_aliases
                    .get(&qualified)
                    .filter(|alias| alias.is_computation())
                    .cloned()
            }
            _ => None,
        }
    }

    pub(in crate::resolve) fn proof_generic_type_parameters(
        &self,
        node: &TypeNode,
    ) -> Vec<TypeParameter> {
        let name = match &node.kind {
            TypeNodeKind::Named { name, .. } => name.name.clone(),
            TypeNodeKind::Qualified { name, .. } => {
                let Some(segment) = name.segments.last() else {
                    return Vec::new();
                };
                segment.name.clone()
            }
            _ => return Vec::new(),
        };
        let mut candidates = vec![name.clone()];
        if let Some(binding) = self.lookup_type_binding(&name) {
            if let Some(canonical) = binding.canonical {
                if !candidates.contains(&canonical) {
                    candidates.push(canonical);
                }
            }
        }
        for candidate in &candidates {
            if let Some(parameters) = self.lookup_generic_type_parameters(candidate) {
                return parameters;
            }
            if let Some(class) = self.classes.get(candidate) {
                if !class.type_parameters.is_empty() {
                    return class.type_parameters.clone();
                }
            }
            if let Some(interface) = self.interfaces.get(candidate) {
                if !interface.type_parameters.is_empty() {
                    return interface.type_parameters.clone();
                }
            }
            if let Some(alias) = self
                .lookup_type_alias(candidate)
                .or_else(|| self.qualified_type_aliases.get(candidate).cloned())
            {
                if !alias.type_parameters.is_empty() {
                    return alias.type_parameters;
                }
            }
        }
        for (key, class) in &self.classes {
            if (key == &name || key.ends_with(&format!("::{name}")))
                && !class.type_parameters.is_empty()
            {
                return class.type_parameters.clone();
            }
        }
        Vec::new()
    }

    pub(in crate::resolve) fn proof_collect_pattern_bindings(
        &mut self,
        pattern: &TypeNode,
        context: &TypeComputationProofContext,
        local_aliases: &mut Vec<HashMap<String, TypeAliasDeclaration>>,
        out: &mut HashMap<String, usize>,
    ) {
        match &pattern.kind {
            TypeNodeKind::Wildcard => {}
            TypeNodeKind::Parenthesized(inner) => {
                self.proof_collect_pattern_bindings(inner, context, local_aliases, out);
            }
            TypeNodeKind::Infer { name, constraint } => {
                let bound = constraint
                    .as_ref()
                    .and_then(|constraint| {
                        self.proof_resolve_type(constraint, context, local_aliases, 0)
                    })
                    .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                out.insert(name.name.clone(), bound);
            }
            TypeNodeKind::Named { arguments, .. }
                if arguments.iter().any(type_node_contains_infer) =>
            {
                let parameters = self.proof_generic_type_parameters(pattern);
                let mut parameter_context = context.clone();
                for (index, argument) in arguments.iter().enumerate() {
                    let constraint = parameters
                        .get(index)
                        .and_then(|parameter| parameter.constraint.as_ref());
                    let constraint_id = constraint.and_then(|constraint| {
                        self.proof_resolve_type(constraint, &parameter_context, local_aliases, 0)
                    });
                    match &argument.kind {
                        TypeNodeKind::Infer { name, constraint } => {
                            let explicit = constraint.as_ref().and_then(|constraint| {
                                self.proof_resolve_type(
                                    constraint,
                                    &parameter_context,
                                    local_aliases,
                                    0,
                                )
                            });
                            let bound = match (constraint_id, explicit) {
                                (Some(left), Some(right)) => {
                                    self.intern_intersection(vec![left, right])
                                }
                                (Some(left), None) => left,
                                (None, Some(right)) => right,
                                (None, None) => self.intern_type(StaticType::Unknown),
                            };
                            out.insert(name.name.clone(), bound);
                            if let Some(parameter) = parameters.get(index) {
                                parameter_context
                                    .bounds
                                    .insert(parameter.name.name.clone(), bound);
                            }
                        }
                        _ => {
                            self.proof_collect_pattern_bindings(
                                argument,
                                context,
                                local_aliases,
                                out,
                            );
                            if let Some(parameter) = parameters.get(index) {
                                if let Some(value) =
                                    self.proof_resolve_type(argument, context, local_aliases, 0)
                                {
                                    parameter_context
                                        .bounds
                                        .insert(parameter.name.name.clone(), value);
                                }
                            }
                        }
                    }
                }
            }
            TypeNodeKind::Union(members) if members.iter().any(type_node_contains_infer) => {
                let mut merged: HashMap<String, usize> = HashMap::new();
                for member in members {
                    let mut nested = HashMap::new();
                    self.proof_collect_pattern_bindings(
                        member,
                        context,
                        local_aliases,
                        &mut nested,
                    );
                    for (name, bound) in nested {
                        merged
                            .entry(name)
                            .and_modify(|existing| {
                                *existing = self.intern_union(vec![*existing, bound]);
                            })
                            .or_insert(bound);
                    }
                }
                for (name, bound) in merged {
                    match out.get(&name).copied() {
                        Some(existing) => {
                            out.insert(name, self.intern_union(vec![existing, bound]));
                        }
                        None => {
                            out.insert(name, bound);
                        }
                    }
                }
            }
            TypeNodeKind::Array(inner) | TypeNodeKind::Readonly(inner) => {
                self.proof_collect_pattern_bindings(inner, context, local_aliases, out);
            }
            TypeNodeKind::Tuple(elements) => {
                for element in elements {
                    self.proof_collect_pattern_bindings(element, context, local_aliases, out);
                }
            }
            _ => {}
        }
    }

    pub(in crate::resolve) fn proof_pattern_bound_node(
        &self,
        pattern: &TypeNode,
        bindings: &HashMap<String, usize>,
    ) -> Option<TypeNode> {
        match &pattern.kind {
            TypeNodeKind::Wildcard => None,
            TypeNodeKind::Infer { name, .. } => {
                let id = *bindings.get(&name.name)?;
                self.type_node_for_static_type_argument(id)
            }
            TypeNodeKind::Parenthesized(inner) => self.proof_pattern_bound_node(inner, bindings),
            TypeNodeKind::Named { name, arguments } => {
                let arguments = arguments
                    .iter()
                    .map(|argument| self.proof_pattern_bound_node(argument, bindings))
                    .collect::<Option<Vec<_>>>()?;
                Some(TypeNode {
                    span: pattern.span,
                    kind: TypeNodeKind::Named {
                        name: name.clone(),
                        arguments,
                    },
                })
            }
            TypeNodeKind::Qualified { name, arguments } => {
                let arguments = arguments
                    .iter()
                    .map(|argument| self.proof_pattern_bound_node(argument, bindings))
                    .collect::<Option<Vec<_>>>()?;
                Some(TypeNode {
                    span: pattern.span,
                    kind: TypeNodeKind::Qualified {
                        name: name.clone(),
                        arguments,
                    },
                })
            }
            TypeNodeKind::Array(inner) => Some(TypeNode {
                span: pattern.span,
                kind: TypeNodeKind::Array(Box::new(
                    self.proof_pattern_bound_node(inner, bindings)?,
                )),
            }),
            TypeNodeKind::Union(members) => {
                let members = members
                    .iter()
                    .map(|member| self.proof_pattern_bound_node(member, bindings))
                    .collect::<Option<Vec<_>>>()?;
                Some(TypeNode {
                    span: pattern.span,
                    kind: TypeNodeKind::Union(members),
                })
            }
            _ => Some(pattern.clone()),
        }
    }

    pub(in crate::resolve) fn proof_match_type(
        &mut self,
        match_expression: &TypeMatchExpression,
        context: &TypeComputationProofContext,
        local_aliases: &mut Vec<HashMap<String, TypeAliasDeclaration>>,
        depth: usize,
    ) -> Option<usize> {
        let subject_variable = proof_type_variable_name(&match_expression.subject);
        let mut results = Vec::new();
        for arm in &match_expression.arms {
            let mut bindings = HashMap::new();
            self.proof_collect_pattern_bindings(
                &arm.pattern,
                context,
                local_aliases,
                &mut bindings,
            );
            let mut arm_context = context.clone();
            for (name, bound) in &bindings {
                arm_context.bounds.insert(name.clone(), *bound);
            }
            if let Some(subject) = &subject_variable {
                if let Some(old) = arm_context.bounds.get(subject).copied() {
                    if let Some(pattern_node) =
                        self.proof_pattern_bound_node(&arm.pattern, &bindings)
                    {
                        let mut aliases_clone = local_aliases.clone();
                        if let Some(pattern_id) = self.proof_resolve_type(
                            &pattern_node,
                            &arm_context,
                            &mut aliases_clone,
                            0,
                        ) {
                            let narrowed = self.intern_intersection(vec![old, pattern_id]);
                            arm_context.bounds.insert(subject.clone(), narrowed);
                        }
                    }
                }
            }
            if let Some(guard) = &arm.guard {
                if let Some(guarded_context) =
                    self.proof_condition_context(guard, &arm_context, true, local_aliases)
                {
                    arm_context = guarded_context;
                } else {
                    continue;
                }
            }
            let result = match &arm.body {
                TypeMatchArmBody::Type(type_node) => {
                    self.proof_resolve_type(type_node, &arm_context, local_aliases, depth + 1)?
                }
                TypeMatchArmBody::Block(block) => {
                    self.proof_match_block_type(block, &arm_context, local_aliases, depth + 1)?
                }
            };
            results.push(result);
        }
        if results.is_empty() {
            Some(self.intern_type(StaticType::Never))
        } else {
            Some(self.intern_union(results))
        }
    }

    pub(in crate::resolve) fn proof_match_block_type(
        &mut self,
        block: &TypeMatchBlock,
        context: &TypeComputationProofContext,
        local_aliases: &mut Vec<HashMap<String, TypeAliasDeclaration>>,
        depth: usize,
    ) -> Option<usize> {
        let last_index = block.statements.len().saturating_sub(1);
        for (index, statement) in block.statements.iter().enumerate() {
            match statement {
                TypeMatchBlockStatement::Yield { type_node, .. }
                | TypeMatchBlockStatement::Return { type_node, .. } => {
                    return self.proof_resolve_type(type_node, context, local_aliases, depth + 1);
                }
                TypeMatchBlockStatement::Expression {
                    type_node,
                    has_semicolon,
                    ..
                } => {
                    if index == last_index && !has_semicolon {
                        return self.proof_resolve_type(
                            type_node,
                            context,
                            local_aliases,
                            depth + 1,
                        );
                    }
                }
            }
        }
        None
    }

    pub(in crate::resolve) fn resolve_interface_member_signature(
        &mut self,
        method: &InterfaceMethodDeclaration,
    ) {
        self.push_scope();
        self.resolve_type_parameters(&method.type_parameters);
        for parameter in &method.parameters {
            if let Some(type_node) = &parameter.type_node {
                self.resolve_type_node(type_node);
            }
            if let Some(default_value) = &parameter.default_value {
                self.resolve_expression(default_value);
            }
            self.resolve_binding_pattern_defaults(&parameter.pattern);
        }
        if let Some(return_type) = &method.return_type {
            self.resolve_type_node(return_type);
        }
        self.pop_scope();
    }

    pub(in crate::resolve) fn resolve_interface_member_types(&mut self, member: &InterfaceMember) {
        match &member.kind {
            InterfaceMemberKind::Field(field) => self.resolve_type_node(&field.type_node),
            InterfaceMemberKind::CallSignature(signature)
            | InterfaceMemberKind::ConstructSignature(signature) => {
                self.push_scope();
                self.resolve_type_parameters(&signature.type_parameters);
                for parameter in &signature.parameters {
                    if let Some(type_node) = &parameter.type_node {
                        self.resolve_type_node(type_node);
                    }
                    if let Some(default_value) = &parameter.default_value {
                        self.resolve_expression(default_value);
                    }
                    self.resolve_binding_pattern_defaults(&parameter.pattern);
                }
                self.resolve_type_node(&signature.return_type);
                self.pop_scope();
            }
            InterfaceMemberKind::IndexSignature(signature) => {
                self.resolve_type_node(&signature.parameter_type);
                self.resolve_type_node(&signature.type_node);
            }
            InterfaceMemberKind::Method(_)
            | InterfaceMemberKind::Getter(_)
            | InterfaceMemberKind::Setter(_) => {}
        }
    }
}
