//! Macros: value types.

use super::*;

pub(super) struct MacroParameterTypes<'a> {
    pub(super) bindings: &'a CastBindings,
    pub(super) namespace: &'a str,
    pub(super) parameters: HashMap<&'a str, Option<&'a TypeNode>>,
    pub(super) defaults: &'a [TypeParameter],
    pub(super) parent: Option<&'a Self>,
    pub(super) allow_unconstrained: bool,
}

impl<'a> MacroParameterTypes<'a> {
    pub(super) fn new(bindings: &'a CastBindings, type_parameters: &'a [TypeParameter]) -> Self {
        Self {
            bindings,
            namespace: "",
            parameters: type_parameters
                .iter()
                .map(|parameter| (parameter.name.name.as_str(), parameter.constraint.as_ref()))
                .collect(),
            defaults: &[],
            parent: None,
            allow_unconstrained: true,
        }
    }

    pub(super) fn matches(&self, value: &MacroValue, ty: &TypeNode) -> bool {
        let mut union_budget = MAX_EXECUTION_STEPS;
        self.matches_type(value, ty, 0, &mut union_budget)
    }

    pub(super) fn matches_type(
        &self,
        value: &MacroValue,
        ty: &TypeNode,
        depth: usize,
        union_budget: &mut usize,
    ) -> bool {
        if depth >= MAX_MACRO_CALL_DEPTH {
            return false;
        }
        let depth = depth + 1;
        let (name, arguments) = match &ty.kind {
            TypeNodeKind::Named { name, arguments } => {
                if let Some(constraint) = self.parameters.get(name.name.as_str()) {
                    return constraint.map_or(self.allow_unconstrained, |ty| {
                        self.parent
                            .unwrap_or(self)
                            .matches_type(value, ty, depth, union_budget)
                    });
                }
                if let Some(parameter) = self.defaults.iter().find(|p| p.name.name == name.name) {
                    return parameter.default.as_ref().is_some_and(|default| {
                        self.matches_type(value, default, depth, union_budget)
                    });
                }
                (Cow::Borrowed(name.name.as_str()), arguments)
            }
            TypeNodeKind::Qualified { name, arguments } => {
                (Cow::Owned(entity_name_path(name)), arguments)
            }
            TypeNodeKind::Array(element) => {
                return self.matches_elements(value, element, depth, union_budget)
            }
            TypeNodeKind::Readonly(inner) | TypeNodeKind::Parenthesized(inner) => {
                return self.matches_type(value, inner, depth, union_budget)
            }
            TypeNodeKind::Optional(inner) => {
                return matches!(value, MacroValue::Undefined)
                    || self.matches_type(value, inner, depth, union_budget)
            }
            TypeNodeKind::Literal(literal) => {
                return crate::evaluation::CastValue::matches_literal(value, literal)
            }
            TypeNodeKind::Tuple(elements) => {
                let Some(array) = value.as_array() else {
                    return false;
                };
                let values = array.snapshot();
                for (index, element) in elements.iter().enumerate() {
                    let (element, optional) = match &element.kind {
                        TypeNodeKind::NamedTupleElement {
                            type_node,
                            optional,
                            ..
                        } => (type_node.as_ref(), *optional),
                        TypeNodeKind::Optional(inner) => (inner.as_ref(), true),
                        _ => (element, false),
                    };
                    if let TypeNodeKind::Rest(rest) = &element.kind {
                        let tail = MacroValue::Array(
                            values.get(index..).unwrap_or_default().to_vec().into(),
                        );
                        return self.matches_type(&tail, rest, depth, union_budget);
                    }
                    match values.get(index) {
                        None | Some(MacroValue::Undefined) if optional => {}
                        Some(item) if self.matches_type(item, element, depth, union_budget) => {}
                        _ => return false,
                    }
                }
                return values.len() <= elements.len();
            }
            TypeNodeKind::Union(members) => {
                if *union_budget == 0 {
                    return false;
                }
                *union_budget -= 1;
                return members
                    .iter()
                    .any(|member| self.matches_type(value, member, depth, union_budget));
            }
            TypeNodeKind::Intersection(members) => {
                return members
                    .iter()
                    .all(|member| self.matches_type(value, member, depth, union_budget));
            }
            _ => return false,
        };
        match self.bindings.lookup(&name, self.namespace) {
            Some(MacroTypeBinding::Standard("Array" | "ReadonlyArray")) => {
                matches!(arguments.as_slice(), [element] if self.matches_elements(value, element, depth, union_budget))
            }
            Some(MacroTypeBinding::Standard("Optional")) => {
                let [inner] = arguments.as_slice() else {
                    return false;
                };
                matches!(value, MacroValue::Undefined)
                    || self.matches_type(value, inner, depth, union_budget)
            }
            Some(MacroTypeBinding::Standard("Nullable")) => {
                let [inner] = arguments.as_slice() else {
                    return false;
                };
                matches!(value, MacroValue::Null)
                    || self.matches_type(value, inner, depth, union_budget)
            }
            Some(MacroTypeBinding::Standard("Nullish")) => {
                let [inner] = arguments.as_slice() else {
                    return false;
                };
                matches!(value, MacroValue::Null | MacroValue::Undefined)
                    || self.matches_type(value, inner, depth, union_budget)
            }
            Some(MacroTypeBinding::Standard(canonical)) => {
                macro_value_matches_named_type(value, canonical)
            }
            Some(MacroTypeBinding::Alias(qualified, alias)) => {
                let Some(alias_type) = alias.alias_type() else {
                    return false;
                };
                if arguments.len() > alias.type_parameters.len() {
                    return false;
                }
                let mut scope = MacroParameterTypes {
                    bindings: self.bindings,
                    namespace: qualified.rsplit_once('.').map_or("", |(ns, _)| ns),
                    parameters: HashMap::new(),
                    defaults: &alias.type_parameters,
                    parent: Some(self),
                    allow_unconstrained: self.allow_unconstrained,
                };
                for (index, parameter) in alias.type_parameters.iter().enumerate() {
                    if let Some(argument) = arguments.get(index) {
                        scope
                            .parameters
                            .insert(&parameter.name.name, Some(argument));
                    } else if parameter.default.is_none() {
                        return false;
                    }
                }
                scope.matches_type(value, alias_type, depth, union_budget)
            }
            Some(MacroTypeBinding::External(..)) => {
                macro_value_matches_named_type(value, &name)
                    || crate::evaluation::matches_cast(value, ty, self.bindings, |_| false)
                        .unwrap_or(false)
            }
            None => match name.as_ref() {
                "void" => matches!(value, MacroValue::Void | MacroValue::Undefined),
                "unknown" => self.allow_unconstrained,
                type_name => primitive_macro_value_matches(value, type_name),
            },
        }
    }

    pub(super) fn matches_elements(
        &self,
        value: &MacroValue,
        element: &TypeNode,
        depth: usize,
        union_budget: &mut usize,
    ) -> bool {
        value.as_array().is_some_and(|array| {
            array
                .snapshot()
                .iter()
                .all(|item| self.matches_type(item, element, depth, union_budget))
        })
    }
}

pub(super) fn primitive_macro_value_matches(value: &MacroValue, type_name: &str) -> bool {
    if matches!(
        type_name,
        "Int"
            | "Float"
            | "String"
            | "Boolean"
            | "Object"
            | "Error"
            | "RegExp"
            | "RegExp.Match"
            | "Process"
            | "Function"
            | "Array"
            | "Date"
            | "Promise"
            | "AbortSignal"
            | "AbortController"
            | "Timer"
            | "JsonValue"
    ) {
        return macro_value_matches_named_type(value, type_name);
    }
    match value {
        MacroValue::Null => type_name == "null",
        MacroValue::Undefined => type_name == "undefined",
        MacroValue::Context => type_name == "MacroContext",
        MacroValue::SourceFile(_) => type_name == "SourceFile",
        MacroValue::TypeChecker(_) => type_name == "TypeChecker",
        _ => false,
    }
}

pub(super) fn macro_value_matches_named_type(value: &MacroValue, type_name: &str) -> bool {
    match value {
        MacroValue::Node(MacroNode::SourceFile(_)) => type_name == "SourceFile",
        MacroValue::Node(node) => node_matches_type_name(node, type_name),
        MacroValue::String(_) | MacroValue::UnpairedString(_) => type_name == "String",
        MacroValue::Float(_) => type_name == "Float" || type_name == "Float.Float32",
        MacroValue::Boolean(_) => type_name == "Boolean",
        MacroValue::Int(_) => type_name == "Int",
        MacroValue::UInt(_) => type_name == "Int" || type_name.starts_with("Int.UInt"),
        MacroValue::Null => type_name == "null",
        MacroValue::Undefined => type_name == "undefined",
        MacroValue::Context => type_name == "MacroContext",
        MacroValue::SourceFile(_) => type_name == "SourceFile",
        MacroValue::TypeChecker(_) => type_name == "TypeChecker",
        MacroValue::SemanticObject(_) => type_name == "Type",
        MacroValue::Diagnostic(_) => type_name == "Diagnostic",
        MacroValue::Closure(_) => type_name == "Function",
        MacroValue::Class(class) => class.name == type_name,
        MacroValue::Instance(instance) => instance
            .borrow()
            .class
            .is_same_or_derived_from_name(type_name),
        MacroValue::Enum(data) => data.name == type_name,
        MacroValue::EnumValue(value) => value.enum_name == type_name,
        MacroValue::Error(_) => type_name == "Error",
        MacroValue::RegExp(_) => type_name == "RegExp",
        MacroValue::RegExpMatch(_) => type_name == "RegExp.Match",
        MacroValue::Process => type_name == "Process",
        MacroValue::Date(_) => type_name == "Date",
        MacroValue::Promise(_) => type_name == "Promise",
        MacroValue::NativeObject(object) => type_name == object.type_name(),
        MacroValue::Array(_) => type_name == "Array" || type_name == "ReadonlyArray",
        MacroValue::Map(_) => type_name == "Map" || type_name == "ReadonlyMap",
        MacroValue::Set(_) => type_name == "Set" || type_name == "ReadonlySet",
        MacroValue::Iterator(_) => {
            type_name == "Iterator" || type_name == "Iterator.Object" || type_name == "Iterable"
        }
        MacroValue::Opaque(text) => type_name == "Ordering" && text.starts_with("Ordering."),
        _ => false,
    }
}

pub(crate) fn node_matches_type_name(node: &MacroNode, expected: &str) -> bool {
    if crate::ast::is_ast_readonly_node_type_name(expected) {
        return node_matches_type_name(node, expected.trim_start_matches("Readonly"));
    }
    let actual = node.syntax_kind().as_str();
    if expected == "QualifiedName" {
        return matches!(node, MacroNode::Type(type_node) if matches!(type_node.kind, TypeNodeKind::Qualified { .. }));
    }
    if expected == "Interpolation" {
        return matches!(node, MacroNode::Expression(_));
    }
    actual == expected
        || type_name_alias_matches(actual, expected)
        || match expected {
            "Node" => true,
            "SourceFile" => actual == "SourceFile",
            "Statement" => is_statement_type_name(actual),
            "Declaration" => is_declaration_type_name(actual),
            "IterationStatement" => is_iteration_type_name(actual),
            "Expression" => is_expression_type_name(actual),
            "Literal" => is_literal_type_name(actual),
            "TypeNode" => is_type_node_type_name(actual),
            "Pattern" => is_pattern_type_name(actual),
            "BindingPattern" => matches!(actual, "IdentifierPattern" | "ArrayPattern"),
            "ClassMember" => is_class_member_type_name(actual),
            "InterfaceMember" => is_interface_member_type_name(actual),
            "Parameter" | "Identifier" | "Annotation" | "TypeParameter" => actual == expected,
            _ => false,
        }
}

pub(super) fn type_name_alias_matches(actual: &str, expected: &str) -> bool {
    matches!(
        (expected, actual),
        ("NumericLiteral" | "IntLiteral", "IntLiteral")
            | ("IdentifierExpression", "Identifier")
            | ("ArrayLiteralExpression" | "ArrayExpression", "ArrayLiteral")
            | ("TemplateExpression", "TemplateLiteral")
            | ("TypeofType", "TypeQuery")
            | ("NamedType", "TypeReference")
            | ("ArrowFunctionType", "FunctionType")
            | ("ArrayTypeNode", "ArrayType")
            | ("TupleTypeNode", "TupleType")
            | ("ArrowExpression", "ArrowFunctionExpression")
            | ("VariableDeclaration", "VariableStatement")
    )
}

pub(super) fn is_statement_type_name(actual: &str) -> bool {
    matches!(
        actual,
        "Statement"
            | "ImportDeclaration"
            | "ExportDeclaration"
            | "ExportDefaultDeclaration"
            | "FunctionDeclaration"
            | "ClassDeclaration"
            | "EnumDeclaration"
            | "InterfaceDeclaration"
            | "TypeDeclaration"
            | "TypeStatement"
            | "NamespaceDeclaration"
            | "AnnotationDeclaration"
            | "MacroDeclaration"
            | "DeclareGlobalDeclaration"
            | "VariableStatement"
            | "BlockStatement"
            | "ReturnStatement"
            | "IfStatement"
            | "WhileStatement"
            | "DoWhileStatement"
            | "ForStatement"
            | "ForInStatement"
            | "ForOfStatement"
            | "BreakStatement"
            | "ContinueStatement"
            | "TryStatement"
            | "ExpressionStatement"
    )
}

pub(super) fn is_iteration_type_name(actual: &str) -> bool {
    matches!(
        actual,
        "WhileStatement"
            | "DoWhileStatement"
            | "ForStatement"
            | "ForInStatement"
            | "ForOfStatement"
    )
}

pub(super) fn is_declaration_type_name(actual: &str) -> bool {
    matches!(
        actual,
        "ImportDeclaration"
            | "ExportDeclaration"
            | "ExportDefaultDeclaration"
            | "FunctionDeclaration"
            | "ClassDeclaration"
            | "EnumDeclaration"
            | "InterfaceDeclaration"
            | "TypeDeclaration"
            | "NamespaceDeclaration"
            | "AnnotationDeclaration"
            | "MacroDeclaration"
            | "DeclareGlobalDeclaration"
    )
}

pub(super) fn is_expression_type_name(actual: &str) -> bool {
    matches!(
        actual,
        "Expression"
            | "Identifier"
            | "IntLiteral"
            | "RegExpLiteral"
            | "FloatLiteral"
            | "StringLiteral"
            | "BooleanLiteral"
            | "NullLiteral"
            | "UndefinedLiteral"
            | "ThisExpression"
            | "SuperExpression"
            | "ArrayLiteral"
            | "SpreadExpression"
            | "ParenthesizedExpression"
            | "UnaryExpression"
            | "UpdateExpression"
            | "BinaryExpression"
            | "InstanceOfExpression"
            | "ConditionalExpression"
            | "AssignmentExpression"
            | "CallExpression"
            | "MemberExpression"
            | "IndexExpression"
            | "AwaitExpression"
            | "YieldExpression"
            | "ArrowFunctionExpression"
            | "GeneratorFunctionExpression"
            | "ImportExpression"
            | "AsExpression"
            | "MatchExpression"
            | "TemplateLiteral"
            | "QuoteExpression"
            | "Annotation"
    )
}

pub(super) fn is_literal_type_name(actual: &str) -> bool {
    matches!(
        actual,
        "IntLiteral"
            | "RegExpLiteral"
            | "FloatLiteral"
            | "StringLiteral"
            | "BooleanLiteral"
            | "NullLiteral"
            | "UndefinedLiteral"
    )
}

pub(super) fn is_pattern_type_name(actual: &str) -> bool {
    matches!(
        actual,
        "Pattern"
            | "BindingPattern"
            | "IdentifierPattern"
            | "TypePattern"
            | "OrPattern"
            | "ArrayPattern"
            | "EnumPattern"
            | "WildcardPattern"
            | "LiteralPattern"
            | "FloatConstantPattern"
    )
}

pub(super) fn is_type_node_type_name(actual: &str) -> bool {
    matches!(
        actual,
        "TypeNode"
            | "TypeReference"
            | "UnionType"
            | "IntersectionType"
            | "ArrayType"
            | "TupleType"
            | "LiteralType"
            | "KeywordType"
            | "TypeQuery"
            | "ConditionalType"
            | "TypeMatch"
            | "InferType"
            | "ParenthesizedType"
            | "IndexedAccessType"
    )
}

pub(super) fn is_class_member_type_name(actual: &str) -> bool {
    matches!(
        actual,
        "ClassMember"
            | "ClassMethodDeclaration"
            | "ClassFieldDeclaration"
            | "ClassGetterDeclaration"
            | "ClassSetterDeclaration"
            | "ClassConstructorDeclaration"
            | "StaticBlockDeclaration"
    )
}

pub(super) fn is_interface_member_type_name(actual: &str) -> bool {
    matches!(
        actual,
        "InterfaceMember"
            | "InterfaceFieldDeclaration"
            | "InterfaceMethodDeclaration"
            | "InterfaceGetterDeclaration"
            | "InterfaceSetterDeclaration"
            | "InterfaceCallSignature"
            | "InterfaceConstructSignature"
    )
}

pub(super) fn annotation_type_name(type_node: &TypeNode) -> Option<&str> {
    match &type_node.kind {
        TypeNodeKind::Named { name, .. } => Some(name.name.as_str()),
        TypeNodeKind::Qualified { name, .. } => name.segments.last().map(|name| name.name.as_str()),
        _ => None,
    }
}

pub(super) fn type_node_display_name(type_node: &TypeNode) -> String {
    annotation_type_name(type_node).unwrap_or("AST").to_owned()
}

pub(super) fn macro_value_to_statements(
    value: MacroValue,
    span: Span,
) -> MacroResult<Vec<Statement>> {
    match value {
        MacroValue::Void | MacroValue::Undefined => Ok(Vec::new()),
        MacroValue::Node(MacroNode::Statement(statement)) => Ok(vec![*statement]),
        MacroValue::Node(MacroNode::Import(import)) => Ok(vec![Statement {
            span: import.span,
            kind: StatementKind::Import(*import),
        }]),
        MacroValue::Array(values) => {
            let mut statements = Vec::with_capacity(values.len());
            for value in values {
                match value {
                    MacroValue::Node(MacroNode::Statement(statement)) => {
                        statements.push(*statement);
                    }
                    MacroValue::Node(MacroNode::Import(import)) => {
                        statements.push(Statement {
                            span: import.span,
                            kind: StatementKind::Import(*import),
                        });
                    }
                    other => {
                        return Err(MacroError::new(
                            span,
                            "macro-return-type",
                            format!(
                                "a macro statement sequence cannot contain {}",
                                other.type_description()
                            ),
                        ));
                    }
                }
            }
            Ok(statements)
        }
        other => Err(MacroError::new(
            span,
            "macro-return-type",
            format!(
                "a macro targeting a declaration cannot return {}",
                other.type_description()
            ),
        )),
    }
}

pub(super) fn macro_value_to_class_members(
    value: MacroValue,
    span: Span,
) -> MacroResult<Vec<ClassMember>> {
    match value {
        MacroValue::Void | MacroValue::Undefined => Ok(Vec::new()),
        MacroValue::Node(MacroNode::ClassMember(member)) => Ok(vec![member]),
        MacroValue::Array(values) => {
            let mut members = Vec::with_capacity(values.len());
            for value in values {
                match value {
                    MacroValue::Node(MacroNode::ClassMember(member)) => members.push(member),
                    other => {
                        return Err(MacroError::new(
                            span,
                            "macro-return-type",
                            format!(
                                "a macro class-member sequence cannot contain {}",
                                other.type_description()
                            ),
                        ));
                    }
                }
            }
            Ok(members)
        }
        other => Err(MacroError::new(
            span,
            "macro-return-type",
            format!(
                "a macro targeting a class member cannot return {}",
                other.type_description()
            ),
        )),
    }
}

pub(super) fn macro_value_to_interface_members(
    value: MacroValue,
    span: Span,
) -> MacroResult<Vec<InterfaceMember>> {
    match value {
        MacroValue::Void | MacroValue::Undefined => Ok(Vec::new()),
        MacroValue::Node(MacroNode::InterfaceMember(member)) => Ok(vec![member]),
        MacroValue::Array(values) => {
            let mut members = Vec::with_capacity(values.len());
            for value in values {
                match value {
                    MacroValue::Node(MacroNode::InterfaceMember(member)) => members.push(member),
                    other => {
                        return Err(MacroError::new(
                            span,
                            "macro-return-type",
                            format!(
                                "a macro interface-member sequence cannot contain {}",
                                other.type_description()
                            ),
                        ));
                    }
                }
            }
            Ok(members)
        }
        other => Err(MacroError::new(
            span,
            "macro-return-type",
            format!(
                "a macro targeting an interface member cannot return {}",
                other.type_description()
            ),
        )),
    }
}

pub(super) fn macro_value_to_parameters(
    value: MacroValue,
    span: Span,
) -> MacroResult<Vec<Parameter>> {
    match value {
        MacroValue::Void | MacroValue::Undefined => Ok(Vec::new()),
        MacroValue::Node(MacroNode::Parameter(parameter)) => Ok(vec![parameter]),
        MacroValue::Array(values) => {
            let mut parameters = Vec::with_capacity(values.len());
            for value in values {
                match value {
                    MacroValue::Node(MacroNode::Parameter(parameter)) => parameters.push(parameter),
                    other => {
                        return Err(MacroError::new(
                            span,
                            "macro-return-type",
                            format!(
                                "a macro parameter sequence cannot contain {}",
                                other.type_description()
                            ),
                        ));
                    }
                }
            }
            Ok(parameters)
        }
        other => Err(MacroError::new(
            span,
            "macro-return-type",
            format!(
                "a macro targeting a parameter cannot return {}",
                other.type_description()
            ),
        )),
    }
}

pub(super) fn execute_macro(
    world: &World,
    calling_module: usize,
    reference: MacroReference,
    declaration: &MacroDeclaration,
    annotation: &Annotation,
    target: MacroNode,
    state: &mut ExpansionState,
) -> MacroResult<(MacroValue, Option<MacroNode>)> {
    state.array_writes.release_cycles();
    if declaration.body.span.is_empty()
        && world.modules[reference.module]
            .source_file
            .is_ambient_span(declaration.span)
    {
        return Err(MacroError::new(
            annotation.span,
            "macro-implementation-missing",
            format!(
                "macro `{}` has no implementation and cannot be invoked",
                declaration.name.name
            ),
        ));
    }
    let target = MacroValue::Node(target);
    validate_macro_target(
        world,
        reference.module,
        declaration,
        &target,
        annotation.span,
    )?;
    let mutation_start = state.array_mutations.borrow().len();
    let mut evaluator = Evaluator::new(
        world,
        calling_module,
        calling_module,
        annotation.span,
        state,
    );
    evaluator.bind_macro_parameters(reference.module, declaration, annotation, target)?;
    let first_binding = declaration
        .parameters
        .first()
        .and_then(|parameter| parameter.pattern.as_identifier())
        .map(|identifier| identifier.name.clone());
    let flow = evaluator.execute_block(&declaration.body)?;
    let mut value = match flow {
        Flow::MatchYield(_) => {
            return Err(MacroError::new(
                declaration.span,
                "macro-execution",
                "yield must belong to a match branch",
            ))
        }
        Flow::Return(value) => value,
        Flow::Break | Flow::Continue => {
            return Err(MacroError::new(
                declaration.span,
                "macro-execution",
                "macro bodies cannot break or continue outside a loop",
            ))
        }
        Flow::None => MacroValue::Void,
    };
    if declaration.is_async {
        value = evaluator.await_value(annotation.span, value)?;
    }
    let mut retained = if matches!(value, MacroValue::Void | MacroValue::Undefined) {
        first_binding.and_then(|name| match evaluator.lookup(&name) {
            Some(Some(MacroValue::Node(updated))) => Some(updated.clone()),
            _ => None,
        })
    } else {
        None
    };
    let mut mutations = evaluator
        .state
        .array_mutations
        .borrow_mut()
        .split_off(mutation_start);
    if let MacroValue::Node(node) = &mut value {
        apply_array_mutations_to_node(node, &mut mutations);
    }
    if let Some(node) = &mut retained {
        apply_array_mutations_to_node(node, &mut mutations);
    }
    Ok((value, retained))
}

pub(super) fn macro_rejection_message(value: &MacroValue) -> String {
    match value {
        MacroValue::String(text) => text.clone(),
        MacroValue::UnpairedString(text) => text
            .to_utf8()
            .unwrap_or_else(|_| "unpaired string".to_owned()),
        MacroValue::Error(error) => error_to_display(&error.borrow()),
        MacroValue::Opaque(text) => text.clone(),
        other => other.type_description().to_owned(),
    }
}

pub(super) fn settle_promise_value(value: MacroValue, span: Span) -> MacroResult<MacroValue> {
    match value {
        MacroValue::Promise(handle) => {
            let outcome = handle.borrow().outcome.clone();
            match outcome {
                Some(MacroPromiseOutcome::Fulfilled(inner)) => Ok(inner),
                Some(MacroPromiseOutcome::Rejected(reason)) => {
                    let mut error = MacroError::new(
                        span,
                        "macro-execution",
                        format!(
                            "macro Promise rejected: {}",
                            macro_rejection_message(&reason)
                        ),
                    );
                    error.throw_value = Some(Box::new(reason));
                    Err(error)
                }
                None => Err(MacroError::new(
                    span,
                    "macro-execution",
                    "macro Promise is still pending during synchronous evaluation",
                )),
            }
        }
        other => Ok(other),
    }
}
