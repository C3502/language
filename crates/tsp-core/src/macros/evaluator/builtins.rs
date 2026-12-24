//! Macro evaluator: built-in array, primitive, node and semantic methods.

use super::*;

impl<'a, 'b> Evaluator<'a, 'b> {
    pub(in crate::macros) fn call_primitive_method(
        &mut self,
        span: Span,
        receiver: MacroValue,
        name: &str,
        arguments: &[MacroValue],
    ) -> MacroResult<MacroValue> {
        self.call_value_method(span, receiver, name, arguments.to_vec())
    }

    pub(in crate::macros) fn bind_callback_parameters(
        &mut self,
        parameters: &[Parameter],
        values: Vec<MacroValue>,
    ) -> MacroResult<()> {
        self.scopes.push(HashMap::new());
        let mut values = values.into_iter();
        for parameter in parameters {
            if parameter.is_rest {
                let rest: Vec<MacroValue> = values.by_ref().collect();
                self.bind_parameter_pattern(&parameter.pattern, MacroValue::Array(rest.into()))?;
            } else {
                let value = self.binding_value(values.next(), parameter.default_value.as_ref())?;
                self.bind_parameter_pattern(&parameter.pattern, value)?;
            }
        }
        Ok(())
    }

    pub(in crate::macros) fn call_node_method(
        &mut self,
        span: Span,
        node: MacroNode,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match name {
            "getSourcePosition" => {
                let s = node_span(&node);
                let line = 1 + self.world.modules.get(self.module).map_or(0, |m| {
                    m.source[..s.start.min(m.source.len())]
                        .matches('\n')
                        .count()
                });
                let column = 1 + self.world.modules.get(self.module).map_or(0, |m| {
                    m.source[..s.start.min(m.source.len())]
                        .rsplit('\n')
                        .next()
                        .unwrap_or("")
                        .len()
                });
                let data = SemanticTypeData {
                    value: Some(MacroValue::String(format!("{},{},{}", line, column, s.end))),
                    ..Default::default()
                };
                Ok(MacroValue::SemanticObject(std::rc::Rc::new(
                    SemanticTypeValue {
                        kind: "SourcePosition",
                        display: "SourcePosition".to_owned(),
                        data: std::rc::Rc::new(std::cell::RefCell::new(data)),
                    },
                )))
            }
            "clone" => Ok(MacroValue::Node(node)),
            "toString" => Ok(MacroValue::String(node_to_source(&node))),
            "getIdentifier" => Ok(node_identifier(&node)
                .map(|id| MacroValue::Node(MacroNode::Identifier(id)))
                .unwrap_or(MacroValue::Undefined)),
            "getExpression" | "getCondition" | "getCallee" | "getTarget" | "getBody"
            | "getValue" | "getReturnType" | "getType" | "getInitializer" | "getPattern"
            | "getMessage" | "getSeverity" | "getCode" | "getNode" | "getDeclaration"
            | "getMembers" | "getParameters" | "getArguments" | "getStatements"
            | "getAnnotations" | "getLeft" | "getRight" | "getFrom" | "getDefaultImport"
            | "getNamespaceImport" | "getLocal" | "getExported" | "getImported" | "getLabel"
            | "getFinally" | "getGuard" | "getThenBranch" | "getElseBranch" | "getConstraint"
            | "getDefault" | "getElementType" | "getTag" | "getQuasis" | "getInterpolations"
            | "getTypeArguments" | "getVariableKind" | "getAccessModifier" | "getBound"
            | "getSourcePath" | "getSourceText" | "getInterface" | "getBaseType"
            | "getBaseInterfaces" | "getInterfaces" | "getMember" => {
                read_node_method_value(&node, name, &arguments, span)
            }
            "setName" | "setMessage" | "setSeverity" | "setCode" | "setNode" | "setValue"
            | "setType" | "setTarget" | "setCallee" | "setFrom" | "setBody" | "setIdentifier"
            | "setVariableKind" | "setTypeArguments" | "setParameters" | "setArguments"
            | "setCondition" | "setThenBranch" | "setElseBranch" | "setInitializer"
            | "setExpression" | "setDefaultValue" | "setPattern" | "setReturnType"
            | "setAnnotations" | "setStatements" | "setMembers" => {
                mutate_node(&node, name, &arguments, span).map(MacroValue::Node)
            }
            "getName" => Ok(MacroValue::String(match &node {
                MacroNode::Identifier(id) => id.name.clone(),
                MacroNode::Statement(statement) => {
                    declaration_name(statement).unwrap_or_default().to_owned()
                }
                _ => String::new(),
            })),
            "getStart" | "getEnd" | "getLine" | "getColumn" => {
                let span = node_span(&node);
                let source = self
                    .world
                    .modules
                    .get(self.module)
                    .map_or("", |module| module.source.as_str());
                let start = span.start.min(source.len());
                match name {
                    "getStart" => Ok(MacroValue::Int(span.start as i64)),
                    "getEnd" => Ok(MacroValue::Int(span.end as i64)),
                    "getLine" => Ok(MacroValue::Int(
                        (1 + source[..start].matches('\n').count()) as i64,
                    )),
                    _ => Ok(MacroValue::Int(
                        (1 + source[..start].rsplit('\n').next().unwrap_or("").len()) as i64,
                    )),
                }
            }
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown AST node method `{name}`"),
            )),
        }
    }

    pub(in crate::macros) fn call_diagnostic_method(
        &mut self,
        span: Span,
        diagnostic: std::rc::Rc<std::cell::RefCell<MacroDiagnostic>>,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match name {
            "getMessage" => {
                let text = diagnostic.borrow().message.clone();
                Ok(MacroValue::from_utf16_string(text))
            }
            "setMessage" => {
                let Some(MacroValue::String(text)) = arguments.first() else {
                    return Err(MacroError::new(
                        span,
                        "macro-argument-type",
                        "setMessage expects a String",
                    ));
                };
                diagnostic.borrow_mut().message = Utf16String::from(text.as_str());
                Ok(MacroValue::Diagnostic(diagnostic))
            }
            "getSeverity" => Ok(MacroValue::Int(diagnostic.borrow().severity as i64)),
            "setSeverity" => {
                diagnostic.borrow_mut().severity =
                    arguments.first().map(enum_variant_number).unwrap_or(1);
                Ok(MacroValue::Diagnostic(diagnostic))
            }
            "getCode" => Ok(diagnostic
                .borrow()
                .code
                .clone()
                .map(MacroValue::from_utf16_string)
                .unwrap_or(MacroValue::Undefined)),
            "setCode" => {
                let code = match arguments.first() {
                    Some(MacroValue::String(text)) => Some(Utf16String::from(text.as_str())),
                    _ => None,
                };
                diagnostic.borrow_mut().code = code;
                Ok(MacroValue::Diagnostic(diagnostic))
            }
            "getNode" => Ok(diagnostic
                .borrow()
                .node
                .clone()
                .map(MacroValue::Node)
                .unwrap_or(MacroValue::Undefined)),
            "setNode" => {
                let node = match arguments.first() {
                    Some(MacroValue::Node(node)) => Some(node.clone()),
                    _ => None,
                };
                diagnostic.borrow_mut().node = node;
                Ok(MacroValue::Diagnostic(diagnostic))
            }
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown Diagnostic method `{name}`"),
            )),
        }
    }

    pub(in crate::macros) fn call_semantic_method(
        &mut self,
        span: Span,
        value: MacroValue,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        let MacroValue::SemanticObject(object) = value else {
            return Err(MacroError::new(
                span,
                "macro-execution",
                "expected a semantic Type",
            ));
        };
        let data = object.data.borrow().clone();
        match name {
            "toString" => Ok(MacroValue::String(object.display.clone())),
            "equals" => {
                let other = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
                Ok(MacroValue::Boolean(semantic_values_equal_values(
                    &MacroValue::SemanticObject(object.clone()),
                    &other,
                )))
            }
            "compareTo" => {
                let other = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
                let ordering = semantic_type_values_compare(
                    &MacroValue::SemanticObject(object.clone()),
                    &other,
                )
                .unwrap_or("Ordering.Unordered");
                Ok(MacroValue::Opaque(ordering.to_owned()))
            }
            "getName" => Ok(MacroValue::String(data.name.unwrap_or_default())),
            "getValue" => Ok(data.value.unwrap_or(MacroValue::Undefined)),
            "getDeclaration" => Ok(data
                .declaration
                .map(MacroValue::Node)
                .unwrap_or(MacroValue::Undefined)),
            "getMembers" => Ok(MacroValue::Array(
                data.members
                    .iter()
                    .map(|member| {
                        MacroValue::SemanticObject(std::rc::Rc::new(SemanticTypeValue {
                            kind: "Member",
                            display: member.name.clone(),
                            data: std::rc::Rc::new(std::cell::RefCell::new(SemanticTypeData {
                                name: Some(member.name.clone()),
                                value: Some(MacroValue::SemanticObject(member.ty.clone())),
                                is_static: member.is_static,
                                is_readonly_member: member.is_readonly,
                                is_optional: member.is_optional,
                                is_method: member.is_method,
                                access: member.access,
                                declaration: member.declaration.clone(),
                                ..Default::default()
                            })),
                        }))
                    })
                    .collect(),
            )),
            "getMember" => {
                let wanted = match arguments.first() {
                    Some(MacroValue::String(text)) => text.as_str(),
                    _ => "",
                };
                Ok(data
                    .members
                    .iter()
                    .find(|member| member.name == wanted)
                    .map(|member| {
                        MacroValue::SemanticObject(std::rc::Rc::new(SemanticTypeValue {
                            kind: "Member",
                            display: member.name.clone(),
                            data: std::rc::Rc::new(std::cell::RefCell::new(SemanticTypeData {
                                name: Some(member.name.clone()),
                                value: Some(MacroValue::SemanticObject(member.ty.clone())),
                                is_static: member.is_static,
                                is_readonly_member: member.is_readonly,
                                is_optional: member.is_optional,
                                is_method: member.is_method,
                                access: member.access,
                                declaration: member.declaration.clone(),
                                ..Default::default()
                            })),
                        }))
                    })
                    .unwrap_or(MacroValue::Undefined))
            }
            "getBaseType" | "getReturnType" | "getConstraint" => {
                let inner = if name == "getBaseType" {
                    data.base
                } else if name == "getReturnType" {
                    data.return_type
                } else {
                    data.constraint
                };
                Ok(inner
                    .map(MacroValue::SemanticObject)
                    .unwrap_or(MacroValue::Undefined))
            }
            "getInterfaces" | "getBaseInterfaces" => Ok(MacroValue::Array(
                data.interfaces
                    .into_iter()
                    .map(MacroValue::SemanticObject)
                    .collect(),
            )),
            "getType" => Ok(data.value.unwrap_or_else(|| {
                MacroValue::SemanticObject(std::rc::Rc::new(empty_semantic_type("unknown")))
            })),
            "getAccessModifier" => Ok(MacroValue::Int(data.access as i64)),
            "getStart" => Ok(MacroValue::Int(0)),
            "getLine" => match data.value {
                Some(MacroValue::String(text)) => Ok(MacroValue::Int(
                    text.split(',')
                        .next()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1),
                )),
                _ => Ok(MacroValue::Int(1)),
            },
            "getColumn" => match data.value {
                Some(MacroValue::String(text)) => Ok(MacroValue::Int(
                    text.split(',')
                        .nth(1)
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1),
                )),
                _ => Ok(MacroValue::Int(1)),
            },
            "getEnd" => match data.value {
                Some(MacroValue::String(text)) => Ok(MacroValue::Int(
                    text.split(',')
                        .nth(2)
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0),
                )),
                _ => Ok(MacroValue::Int(0)),
            },
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown Type method `{name}`"),
            )),
        }
    }
}
