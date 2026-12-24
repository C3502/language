//! Macro evaluator: context, source-file, type-checker and user-function calls.

use super::*;

impl<'a, 'b> Evaluator<'a, 'b> {
    pub(in crate::macros) fn call_context_method(
        &mut self,
        span: Span,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match name {
            "report" => {
                let Some(diagnostic) = arguments.first() else {
                    return Err(MacroError::new(
                        self.invocation_span,
                        "macro-argument-type",
                        "`MacroContext.report` requires a Diagnostic argument",
                    ));
                };
                if arguments.len() > 1 {
                    return Err(MacroError::new(
                        self.invocation_span,
                        "macro-argument-type",
                        "`MacroContext.report` accepts exactly one diagnostic",
                    ));
                }
                let MacroValue::Diagnostic(diagnostic) = diagnostic else {
                    return Err(MacroError::new(
                        self.invocation_span,
                        "macro-argument-type",
                        format!(
                            "`MacroContext.report` expects a Diagnostic, got {}",
                            diagnostic.type_description()
                        ),
                    ));
                };
                let diagnostic = diagnostic.borrow();
                let severity = macro_diagnostic_severity(diagnostic.severity);
                let message = diagnostic.message.to_utf8();
                let code = diagnostic
                    .code
                    .as_ref()
                    .map(Utf16String::to_utf8)
                    .transpose();
                let (Ok(message), Ok(code)) = (message, code) else {
                    return Err(unpaired_string_error(
                        self.invocation_span,
                        "`MacroContext.report`",
                    ));
                };
                let reported = Diagnostic::error_with_code(
                    self.invocation_span,
                    code.as_deref().unwrap_or("macro-reported"),
                    message,
                )
                .with_severity_value(severity);
                if !self.state.diagnostics.contains(&reported) {
                    self.state.diagnostics.push(reported);
                }
                Ok(MacroValue::Void)
            }
            "getTypeChecker" => {
                if !arguments.is_empty() {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "`MacroContext.getTypeChecker` does not accept arguments",
                    ));
                }
                Ok(MacroValue::TypeChecker(self.invocation_module))
            }
            "getSourceFile" => {
                if !arguments.is_empty() {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "`MacroContext.getSourceFile` does not accept arguments",
                    ));
                }
                Ok(MacroValue::SourceFile(self.invocation_module))
            }
            "getPlatformTarget" => Ok(MacroValue::Int(match self.state.target.platform {
                crate::Platform::Windows => 0,
                crate::Platform::MacOS => 1,
                crate::Platform::Linux => 2,
                crate::Platform::Android => 3,
                crate::Platform::IOS => 4,
                crate::Platform::HarmonyOS => 5,
                crate::Platform::OpenHarmony => 6,
                crate::Platform::FreeBSD => 7,
            })),
            "getArchitectureTarget" => Ok(MacroValue::Int(match self.state.target.architecture {
                crate::Architecture::X64 => 0,
                crate::Architecture::ARM64 => 1,
                crate::Architecture::X86 => 2,
                crate::Architecture::ARM => 3,
                crate::Architecture::RISCV64 => 4,
                crate::Architecture::WASM32 => 5,
                crate::Architecture::WASM64 => 6,
            })),
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown MacroContext method `{name}`"),
            )),
        }
    }

    pub(in crate::macros) fn call_source_file_method(
        &mut self,
        span: Span,
        module: usize,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        if !arguments.is_empty() {
            return Err(MacroError::new(
                span,
                "macro-execution",
                format!("SourceFile method `{name}` does not accept arguments"),
            ));
        }
        let source_file = self
            .world
            .modules
            .get(module)
            .ok_or_else(|| MacroError::new(span, "macro-execution", "unknown SourceFile"))?;
        match name {
            "getPath" | "getSourcePath" => Ok(MacroValue::String(source_file.source_path())),
            "getText" | "getSourceText" => Ok(MacroValue::String(source_file.source.clone())),
            "getStatements" => Ok(MacroValue::Array(
                source_file
                    .source_file
                    .statements
                    .iter()
                    .cloned()
                    .map(|statement| MacroValue::Node(MacroNode::Statement(Box::new(statement))))
                    .collect(),
            )),
            "getStart" | "getEnd" | "getLine" | "getColumn" => Ok(MacroValue::Int(0)),
            "getStatementCount" => Ok(MacroValue::Float(
                source_file.source_file.statements.len() as f64
            )),
            "getAstSummary" => Ok(MacroValue::String(module_ast_summary(source_file))),
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown SourceFile method `{name}`"),
            )),
        }
    }

    pub(in crate::macros) fn call_type_checker_method(
        &mut self,
        span: Span,
        module: usize,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        let require_one = |arguments: &[MacroValue]| -> MacroResult<MacroValue> {
            if arguments.len() != 1 {
                return Err(MacroError::new(
                    span,
                    "macro-execution",
                    format!("TypeChecker.{} accepts exactly one argument", name),
                ));
            }
            Ok(arguments[0].clone())
        };
        match name {
            "typeOf" => {
                let value = require_one(&arguments)?;
                let hierarchy = semantic_hierarchy_for(self.world, module);
                let result = match value {
                    MacroValue::Node(node) => match &node {
                        MacroNode::Expression(expression) => {
                            semantic_type_for_expression(self.world, module, expression, &hierarchy)
                        }
                        MacroNode::Type(type_node) => {
                            semantic_type_for_type_node(self.world, module, type_node, &hierarchy)
                        }
                        MacroNode::Statement(statement) => {
                            semantic_type_for_statement(self.world, module, statement, &hierarchy)
                        }
                        MacroNode::ClassMember(member) => match semantic_member_type_from_class(
                            self.world, module, member, &hierarchy,
                        ) {
                            Some((_, ty, ..)) => ty,
                            None => MacroValue::Undefined,
                        },
                        MacroNode::InterfaceMember(member) => {
                            match semantic_member_type_from_interface(
                                self.world, module, member, &hierarchy,
                            ) {
                                Some((_, ty, ..)) => ty,
                                None => MacroValue::Undefined,
                            }
                        }
                        MacroNode::Parameter(parameter) => {
                            parameter.type_node.as_ref().map_or_else(
                                || semantic_unknown_type(module, &hierarchy),
                                |ty| {
                                    semantic_type_for_type_node(self.world, module, ty, &hierarchy)
                                },
                            )
                        }
                        _ => MacroValue::Undefined,
                    },
                    _ => MacroValue::Undefined,
                };
                Ok(result)
            }
            "resolveDeclaration" => {
                let value = require_one(&arguments)?;
                let MacroValue::Node(node) = value else {
                    return Ok(MacroValue::Undefined);
                };
                let resolved = match &node {
                    MacroNode::Identifier(identifier) => {
                        semantic_resolve_declaration(self.world, module, &identifier.name)
                    }
                    MacroNode::Expression(expression) => match &expression.kind {
                        ExpressionKind::Identifier(identifier) => {
                            semantic_resolve_declaration(self.world, module, &identifier.name)
                        }
                        _ => None,
                    },
                    MacroNode::Type(type_node) => {
                        let target_name = semantic_type_node_name(type_node);
                        let is_named = matches!(
                            type_node.kind,
                            TypeNodeKind::Named { .. } | TypeNodeKind::Qualified { .. }
                        );
                        if !is_named {
                            None
                        } else {
                            target_name.and_then(|name| {
                                semantic_resolve_declaration(self.world, module, &name)
                            })
                        }
                    }
                    _ => None,
                };
                Ok(resolved
                    .map(|(_, statement)| {
                        MacroValue::Node(MacroNode::Statement(Box::new(statement)))
                    })
                    .unwrap_or(MacroValue::Undefined))
            }
            "getImportedSourceFile" => {
                if arguments.is_empty() || arguments.len() > 2 {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "TypeChecker.getImportedSourceFile expects a module specifier and optional relative source file",
                    ));
                }
                let MacroValue::String(from) = arguments[0].clone() else {
                    return Ok(MacroValue::Undefined);
                };
                let origin = match arguments.get(1) {
                    None | Some(MacroValue::Undefined) => module,
                    Some(MacroValue::SourceFile(index)) => *index,
                    Some(_) => return Ok(MacroValue::Undefined),
                };
                if !semantic_static_import_exists(self.world, origin, &from) {
                    return Ok(MacroValue::Undefined);
                }
                let Some(target) = semantic_module_index(self.world, origin, &from) else {
                    return Ok(MacroValue::Undefined);
                };
                Ok(MacroValue::SourceFile(target))
            }
            "getAnnotations" => {
                let value = require_one(&arguments)?;
                let MacroValue::Node(node) = value else {
                    return Ok(MacroValue::Array(Vec::new().into()));
                };
                let annotations =
                    semantic_collect_annotations(self.world, module, &node, module, false);
                Ok(MacroValue::Array(
                    annotations
                        .into_iter()
                        .map(|annotation| MacroValue::Node(MacroNode::Annotation(annotation)))
                        .collect(),
                ))
            }
            "getTypeOfName" => {
                let Some(MacroValue::String(type_name)) = arguments.first() else {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "TypeChecker.getTypeOfName requires a String name",
                    ));
                };
                if arguments.len() > 1 {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "TypeChecker.getTypeOfName accepts exactly one argument",
                    ));
                }
                let hierarchy = semantic_hierarchy_for(self.world, module);
                let canonical = semantic_std_canonical(type_name);
                Ok(make_semantic_type(
                    "Type",
                    type_name.clone(),
                    canonical,
                    module,
                    &hierarchy,
                    SemanticTypeData {
                        name: Some(type_name.clone()),
                        ..Default::default()
                    },
                ))
            }
            "getProjectModuleCount" => {
                if !arguments.is_empty() {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "TypeChecker.getProjectModuleCount does not accept arguments",
                    ));
                }
                Ok(MacroValue::Float(self.world.modules.len() as f64))
            }
            "getProjectModulePaths" => {
                if !arguments.is_empty() {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "TypeChecker.getProjectModulePaths does not accept arguments",
                    ));
                }
                Ok(MacroValue::Array(
                    self.world
                        .modules
                        .iter()
                        .map(|module| MacroValue::String(module.source_path()))
                        .collect(),
                ))
            }
            "getSourceFile" => {
                if !arguments.is_empty() {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "TypeChecker.getSourceFile does not accept arguments",
                    ));
                }
                Ok(MacroValue::SourceFile(module))
            }
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown TypeChecker method {}", name),
            )),
        }
    }

    pub(in crate::macros) fn call_user_function(
        &mut self,
        function_module: usize,
        function: &FunctionDeclaration,
        arguments: Vec<MacroValue>,
        call_span: Span,
    ) -> MacroResult<MacroValue> {
        if function.is_generator {
            return Err(MacroError::new(
                function.span,
                "macro-unsupported",
                "generator functions cannot run in the synchronous macro interpreter",
            ));
        }
        if self.call_depth >= MAX_MACRO_CALL_DEPTH {
            return Err(MacroError::new(
                function.span,
                "macro-recursion-limit",
                format!("macro function calls exceeded the depth limit of {MAX_MACRO_CALL_DEPTH}"),
            ));
        }
        let mut evaluator = Evaluator {
            world: self.world,
            module: function_module,
            invocation_module: self.invocation_module,
            type_parameters: HashSet::new(),
            scopes: vec![HashMap::new()],
            state: &mut *self.state,
            call_depth: self.call_depth + 1,
            invocation_span: self.invocation_span,
            this_value: None,
            super_value: None,
        };
        let result = (|| {
            evaluator.bind_parameters(
                &function.parameters,
                &function.type_parameters,
                arguments,
                call_span,
                false,
            )?;
            match evaluator.execute_block(&function.body)? {
                Flow::MatchYield(_) => Err(MacroError::new(
                    function.span,
                    "macro-execution",
                    "yield must belong to a match branch",
                )),
                Flow::Return(value) => Ok(value),
                Flow::Break | Flow::Continue => Err(MacroError::new(
                    function.span,
                    "macro-execution",
                    "macro helper functions cannot break or continue outside a loop",
                )),
                Flow::None => Ok(MacroValue::Undefined),
            }
        })();
        drop(evaluator);
        if function.is_async {
            self.async_result(result, call_span)
        } else {
            result
        }
    }
}
