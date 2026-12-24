//! Macros: quotes.

use super::*;

pub(crate) fn quoted_replacement(quote: &QuoteExpression) -> Option<&Expression> {
    let span = match (quote.category, quote.body.node.as_deref()?) {
        (
            QuoteCategory::Declaration | QuoteCategory::InterfaceMember | QuoteCategory::Parameter,
            QuoteNode::Statement(statement),
        ) => statement.span,
        (QuoteCategory::ClassMember, QuoteNode::Expression(expression)) => expression.span,
        _ => return None,
    };
    quote.body.items.iter().find_map(|item| match item {
        QuoteItem::Interpolation(part) if !part.is_spread && part.span == span => {
            Some(&part.expression)
        }
        _ => None,
    })
}

pub(crate) fn quoted_node_kind(quote: &QuoteExpression) -> Option<&'static str> {
    let node = quote.body.node.as_deref()?;
    Some(match (quote.category, node) {
        (QuoteCategory::ClassMember, QuoteNode::Expression(expression)) => {
            let ExpressionKind::Class(class) = &expression.kind else {
                return None;
            };
            class_member_kind_name(&class.members.first()?.kind)
        }
        (QuoteCategory::InterfaceMember, QuoteNode::Statement(statement)) => {
            let StatementKind::Interface(interface) = &statement.kind else {
                return None;
            };
            interface_member_kind_name(&interface.members.first()?.kind)
        }
        (QuoteCategory::Parameter, _) => "Parameter",
        (QuoteCategory::SourceFile, QuoteNode::SourceFile(_)) => "SourceFile",
        (_, QuoteNode::SourceFile(_)) => "SourceFileNode",
        (_, QuoteNode::Type(node)) => type_kind_name(&node.kind),
        (_, QuoteNode::Statement(node)) => statement_kind_name(&node.kind),
        (_, QuoteNode::Expression(node)) => expression_kind_name(&node.kind),
        (_, QuoteNode::Pattern(node)) => pattern_kind_name(&node.kind),
        (_, QuoteNode::Identifier(_)) => "Identifier",
        (_, QuoteNode::Annotation(_)) => "Annotation",
    })
}

pub(crate) fn visit_quote_references(
    source: &mut SourceFile,
    visit: &mut dyn FnMut(&mut Identifier),
) {
    let mut visit = |identifier: &mut Identifier, _| visit(identifier);
    Hygienizer::new(None, HashSet::new(), &mut visit).statement_list(&mut source.statements, true);
}

/// Value references outside a callable's lexical scopes, including defaults.
/// Keep static member paths so consumers can resolve namespace imports.
pub(crate) fn callable_value_references(
    parameters: &[Parameter],
    body: &BlockStatement,
) -> Vec<Vec<String>> {
    let mut references = Vec::new();
    let mut ignore = |_: &mut Identifier, _: bool| {};
    let mut walker = Hygienizer::new(None, HashSet::new(), &mut ignore);
    walker.free_values = Some(&mut references);
    walker.parameters(&mut parameters.to_vec(), true);
    walker.block(&mut body.clone());
    references
}

pub(super) fn value_path(expression: &Expression) -> Option<Vec<String>> {
    let mut path = Vec::new();
    let mut current = expression;
    loop {
        match &current.kind {
            ExpressionKind::Identifier(id) => {
                path.push(id.name.clone());
                path.reverse();
                return Some(path);
            }
            ExpressionKind::Parenthesized(inner) => current = inner,
            ExpressionKind::Member {
                object, property, ..
            } => {
                path.push(property.name.clone());
                current = object;
            }
            ExpressionKind::Index { object, index, .. } => {
                let ExpressionKind::StringLiteral(key) = &index.kind else {
                    return None;
                };
                path.push(key.value.clone());
                current = object;
            }
            _ => return None,
        }
    }
}

#[derive(Default)]
pub(super) struct QuoteLexicalScope {
    pub(super) values: HashMap<String, String>,
    pub(super) types: HashSet<String>,
    pub(super) annotations: HashSet<String>,
}

pub(super) struct Hygienizer<'a> {
    pub(super) visit_annotation: Option<&'a mut dyn FnMut(&Annotation)>,
    pub(super) free_values: Option<&'a mut Vec<Vec<String>>>,
    pub(super) scopes: Vec<QuoteLexicalScope>,
    pub(super) hygiene_id: Option<usize>,
    pub(super) next_binding: usize,
    pub(super) placeholders: HashSet<Span>,
    pub(super) reference: &'a mut dyn FnMut(&mut Identifier, bool),
}

impl<'a> Hygienizer<'a> {
    pub(super) fn new(
        hygiene_id: Option<usize>,
        placeholders: HashSet<Span>,
        reference: &'a mut dyn FnMut(&mut Identifier, bool),
    ) -> Self {
        Self {
            scopes: vec![QuoteLexicalScope::default()],
            free_values: None,
            visit_annotation: None,
            hygiene_id,
            next_binding: 0,
            placeholders,
            reference,
        }
    }

    pub(super) fn quote_node(&mut self, node: &mut QuoteNode, category: QuoteCategory) {
        match node {
            QuoteNode::SourceFile(source) => self.statement_list(&mut source.statements, true),
            QuoteNode::Type(type_node) => self.type_node(type_node),
            QuoteNode::Statement(statement) if category == QuoteCategory::Parameter => {
                if let StatementKind::Function(function) = &mut statement.kind {
                    self.parameters(&mut function.parameters, true);
                }
            }
            QuoteNode::Statement(statement) => {
                self.statement_list(std::slice::from_mut(statement.as_mut()), true);
            }
            QuoteNode::Expression(expression) => self.expression(expression),
            QuoteNode::Pattern(pattern) => self.pattern(pattern),
            QuoteNode::Identifier(_) => {}
            QuoteNode::Annotation(annotation) => self.annotation(annotation),
        }
    }

    pub(super) fn push_scope(&mut self) {
        self.scopes.push(QuoteLexicalScope::default());
    }

    pub(super) fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    pub(super) fn declare_value(&mut self, identifier: &Identifier, preserve: bool) {
        if self.hygiene_id.is_none() && self.free_values.is_none() {
            return;
        }
        if self.placeholders.contains(&identifier.span) {
            return;
        }
        let name = &identifier.name;
        let scope = self.scopes.last_mut().expect("quote scope");
        if scope.values.contains_key(name) {
            return;
        }
        let replacement = if let Some(hygiene_id) = self.hygiene_id.filter(|_| !preserve) {
            let replacement = format!("{name}__tsp_hygiene_{hygiene_id}_{}", self.next_binding);
            self.next_binding += 1;
            replacement
        } else {
            name.clone()
        };
        scope.values.insert(name.clone(), replacement);
    }

    pub(super) fn declare_type(&mut self, identifier: &Identifier) {
        if self.hygiene_id.is_some() && !self.placeholders.contains(&identifier.span) {
            self.scopes
                .last_mut()
                .expect("quote scope")
                .types
                .insert(identifier.name.clone());
        }
    }

    pub(super) fn declare_annotation(&mut self, identifier: &Identifier) {
        if !self.placeholders.contains(&identifier.span) {
            self.scopes
                .last_mut()
                .expect("quote scope")
                .annotations
                .insert(identifier.name.clone());
        }
    }

    pub(super) fn rename_binding(&self, identifier: &mut Identifier) {
        if self.placeholders.contains(&identifier.span) {
            return;
        }
        if let Some(name) = self
            .scopes
            .last()
            .and_then(|scope| scope.values.get(&identifier.name))
        {
            identifier.name.clone_from(name);
        }
    }

    pub(super) fn lookup(&self, name: &str) -> Option<&str> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.values.get(name).map(String::as_str))
    }

    pub(super) fn identifier(&mut self, identifier: &mut Identifier) {
        if self.placeholders.contains(&identifier.span) {
            return;
        }
        if let Some(replacement) = self.lookup(&identifier.name) {
            identifier.name = replacement.to_owned();
        } else {
            (self.reference)(identifier, true);
        }
    }

    pub(super) fn type_identifier(&mut self, identifier: &mut Identifier) {
        if identifier.name == "this" || self.placeholders.contains(&identifier.span) {
            return;
        }
        if !self
            .scopes
            .iter()
            .rev()
            .any(|scope| scope.types.contains(&identifier.name))
        {
            (self.reference)(identifier, false);
        }
    }

    pub(super) fn declare_pattern(&mut self, pattern: &BindingPattern, preserve: bool) {
        match pattern {
            BindingPattern::Identifier(identifier) => self.declare_value(identifier, preserve),
            BindingPattern::Array(array) => {
                for element in &array.elements {
                    match element {
                        ArrayBindingElement::Binding { pattern, .. } => {
                            self.declare_pattern(pattern, preserve);
                        }
                        ArrayBindingElement::Rest(rest) => {
                            self.declare_pattern(&rest.pattern, preserve);
                        }
                        ArrayBindingElement::Hole(_) => {}
                    }
                }
            }
        }
    }

    pub(super) fn binding_pattern(&mut self, pattern: &mut BindingPattern) {
        match pattern {
            BindingPattern::Identifier(identifier) => self.rename_binding(identifier),
            BindingPattern::Array(array) => {
                for element in &mut array.elements {
                    match element {
                        ArrayBindingElement::Binding {
                            pattern,
                            default_value,
                            ..
                        } => {
                            if let Some(default_value) = default_value {
                                self.expression(default_value);
                            }
                            self.binding_pattern(pattern);
                        }
                        ArrayBindingElement::Hole(_) => {}
                        ArrayBindingElement::Rest(rest) => {
                            self.binding_pattern(&mut rest.pattern);
                        }
                    }
                }
            }
        }
    }

    pub(super) fn parameters(&mut self, parameters: &mut [Parameter], preserve: bool) {
        for parameter in parameters.iter() {
            self.declare_pattern(
                &parameter.pattern,
                preserve || !parameter.modifiers.is_empty(),
            );
        }
        for parameter in parameters {
            self.annotations(&mut parameter.annotations);
            self.optional_type(&mut parameter.type_node);
            if let Some(default_value) = &mut parameter.default_value {
                self.expression(default_value);
            }
            self.binding_pattern(&mut parameter.pattern);
        }
    }

    pub(super) fn block(&mut self, block: &mut BlockStatement) {
        self.push_scope();
        self.statement_list(&mut block.statements, false);
        self.pop_scope();
    }

    pub(super) fn statement_list(&mut self, statements: &mut [Statement], preserve: bool) {
        if self.hygiene_id.is_some() || self.free_values.is_some() {
            for statement in statements.iter() {
                self.declare_statement(statement, preserve);
            }
        }
        for statement in statements {
            self.statement(statement);
        }
    }

    pub(super) fn declare_statement(&mut self, statement: &Statement, preserve: bool) {
        match &statement.kind {
            StatementKind::Import(import) => {
                for name in import.default_import.iter().chain(&import.namespace_import) {
                    self.declare_type(name);
                    if !import.is_type_only {
                        self.declare_value(name, true);
                        self.declare_annotation(name);
                    }
                }
                for specifier in &import.named_imports {
                    if let Some(name) = specifier
                        .local
                        .as_ref()
                        .or_else(|| specifier.imported.as_identifier())
                    {
                        self.declare_type(name);
                        if !import.is_type_only && !specifier.is_type_only {
                            self.declare_value(name, true);
                            self.declare_annotation(name);
                        }
                    }
                }
            }
            StatementKind::Export(export) => {
                if let ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) =
                    &export.kind
                {
                    self.declare_statement(inner, true);
                }
            }
            StatementKind::Function(function) => self.declare_value(&function.name, preserve),
            StatementKind::Class(class) => {
                self.declare_value(&class.name, true);
                self.declare_type(&class.name);
            }
            StatementKind::Enum(enum_declaration) => {
                self.declare_value(&enum_declaration.name, true);
                self.declare_type(&enum_declaration.name);
            }
            StatementKind::Interface(interface) => self.declare_type(&interface.name),
            StatementKind::TypeAlias(alias) => self.declare_type(&alias.name),
            StatementKind::Annotation(annotation) => {
                self.declare_value(&annotation.name, true);
                self.declare_annotation(&annotation.name);
            }
            StatementKind::Macro(macro_declaration) => {
                self.declare_value(&macro_declaration.name, true);
                self.declare_annotation(&macro_declaration.name);
            }
            StatementKind::Namespace(namespace) => {
                if let Some(root) = namespace.name.segments.first() {
                    self.declare_type(root);
                    self.declare_value(root, true);
                    self.declare_annotation(root);
                }
            }
            StatementKind::Variable(variable) => self.declare_variables(variable, preserve),
            StatementKind::Using(using) => {
                for declaration in &using.declarations {
                    self.declare_value(&declaration.name, preserve);
                }
            }
            _ => {}
        }
    }

    pub(super) fn declare_variables(&mut self, variable: &VariableStatement, preserve: bool) {
        for declaration in &variable.declarations {
            self.declare_pattern(&declaration.pattern, preserve);
        }
    }

    pub(super) fn variable(&mut self, variable: &mut VariableStatement) {
        for declaration in &mut variable.declarations {
            self.optional_type(&mut declaration.type_node);
            if let Some(initializer) = &mut declaration.initializer {
                self.expression(initializer);
            }
            self.binding_pattern(&mut declaration.pattern);
        }
    }

    pub(super) fn statement(&mut self, statement: &mut Statement) {
        match &mut statement.kind {
            StatementKind::Import(import) => self.annotations(&mut import.annotations),
            StatementKind::Export(export) => match &mut export.kind {
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => self.statement(declaration),
                ExportKind::DefaultExpression(expression) => self.expression(expression),
                ExportKind::Named { .. } | ExportKind::All { .. } => {}
            },
            StatementKind::Function(function) => {
                self.annotations(&mut function.annotations);
                self.rename_binding(&mut function.name);
                self.push_scope();
                self.type_parameters(&mut function.type_parameters);
                self.parameters(&mut function.parameters, false);
                self.optional_type(&mut function.return_type);
                self.block(&mut function.body);
                self.pop_scope();
            }
            StatementKind::Class(class) => {
                self.annotations(&mut class.annotations);
                self.push_scope();
                self.type_parameters(&mut class.type_parameters);
                self.class_heritage(&mut class.extends, &mut class.implements);
                for member in &mut class.members {
                    self.class_member(member);
                }
                self.pop_scope();
            }
            StatementKind::Enum(enum_declaration) => {
                self.annotations(&mut enum_declaration.annotations);
                self.push_scope();
                self.type_parameters(&mut enum_declaration.type_parameters);
                for member in &mut enum_declaration.members {
                    if let Some(fields) = &mut member.fields {
                        for field in fields {
                            self.type_node(&mut field.type_node);
                        }
                    }
                    if let Some(initializer) = &mut member.initializer {
                        self.expression(initializer);
                    }
                }
                self.pop_scope();
            }
            StatementKind::Interface(interface) => {
                self.annotations(&mut interface.annotations);
                self.push_scope();
                self.type_parameters(&mut interface.type_parameters);
                self.types(&mut interface.extends);
                for member in &mut interface.members {
                    self.interface_member(member);
                }
                self.pop_scope();
            }
            StatementKind::TypeAlias(alias) => self.type_alias(alias),
            StatementKind::Annotation(annotation) => {
                self.annotations(&mut annotation.annotations);
                if let Some(constructor) = &mut annotation.constructor {
                    self.push_scope();
                    self.parameters(&mut constructor.parameters, true);
                    self.pop_scope();
                }
            }
            StatementKind::Macro(macro_declaration) => {
                self.annotations(&mut macro_declaration.annotations);
                self.push_scope();
                self.type_parameters(&mut macro_declaration.type_parameters);
                self.parameters(&mut macro_declaration.parameters, false);
                self.optional_type(&mut macro_declaration.return_type);
                self.block(&mut macro_declaration.body);
                self.pop_scope();
            }
            StatementKind::Namespace(namespace) => {
                self.annotations(&mut namespace.annotations);
                self.push_scope();
                self.statement_list(&mut namespace.body, true);
                self.pop_scope();
            }
            StatementKind::DeclareGlobal(global) => {
                self.push_scope();
                self.statement_list(&mut global.body, true);
                self.pop_scope();
            }
            StatementKind::Variable(variable) => self.variable(variable),
            StatementKind::Return(return_statement) => {
                if let Some(argument) = &mut return_statement.argument {
                    self.expression(argument);
                }
            }
            StatementKind::If(if_statement) => {
                self.expression(&mut if_statement.condition);
                self.statement(&mut if_statement.then_branch);
                if let Some(else_branch) = &mut if_statement.else_branch {
                    self.statement(else_branch);
                }
            }
            StatementKind::While(while_statement) => {
                self.expression(&mut while_statement.condition);
                self.statement(&mut while_statement.body);
            }
            StatementKind::DoWhile(do_while) => {
                self.statement(&mut do_while.body);
                self.expression(&mut do_while.condition);
            }
            StatementKind::For(for_statement) => {
                self.push_scope();
                if let Some(initializer) = &mut for_statement.initializer {
                    match initializer {
                        ForInitializer::Variable(variable) => {
                            self.declare_variables(variable, false);
                            self.variable(variable);
                        }
                        ForInitializer::Expression(expression) => self.expression(expression),
                    }
                }
                if let Some(condition) = &mut for_statement.condition {
                    self.expression(condition);
                }
                if let Some(update) = &mut for_statement.update {
                    self.expression(update);
                }
                self.statement(&mut for_statement.body);
                self.pop_scope();
            }
            StatementKind::ForIn(for_in) => {
                self.expression(&mut for_in.expression);
                self.push_scope();
                self.for_each_binding(&mut for_in.binding);
                self.statement(&mut for_in.body);
                self.pop_scope();
            }
            StatementKind::ForOf(for_of) => {
                self.expression(&mut for_of.expression);
                self.push_scope();
                self.for_each_binding(&mut for_of.binding);
                self.statement(&mut for_of.body);
                self.pop_scope();
            }
            StatementKind::Break(_) | StatementKind::Continue(_) | StatementKind::Empty => {}
            StatementKind::Try(try_statement) => {
                self.block(&mut try_statement.body);
                for clause in &mut try_statement.catch_clauses {
                    self.push_scope();
                    if let Some(parameter) = &mut clause.parameter {
                        self.declare_value(&parameter.name, false);
                        self.rename_binding(&mut parameter.name);
                        self.optional_type(&mut parameter.type_node);
                        if let Some(pattern) = &mut parameter.pattern {
                            self.pattern(pattern);
                        }
                        if let Some(guard) = &mut parameter.guard {
                            self.expression(guard);
                        }
                    }
                    self.block(&mut clause.body);
                    self.pop_scope();
                }
                if let Some(finally_body) = &mut try_statement.finally_body {
                    self.block(finally_body);
                }
            }
            StatementKind::Using(using) => {
                for declaration in &mut using.declarations {
                    self.optional_type(&mut declaration.type_node);
                    self.expression(&mut declaration.initializer);
                    self.rename_binding(&mut declaration.name);
                }
            }
            StatementKind::Block(block) => self.block(block),
            StatementKind::Expression(expression) => self.expression(&mut expression.expression),
        }
    }

    pub(super) fn for_each_binding(&mut self, binding: &mut ForEachBinding) {
        match binding {
            ForEachBinding::Variable(variable) => {
                self.declare_variables(variable, false);
                self.variable(variable);
            }
            ForEachBinding::Expression(expression) => self.expression(expression),
        }
    }

    pub(super) fn class_member(&mut self, member: &mut ClassMember) {
        self.annotations(&mut member.annotations);
        match &mut member.kind {
            ClassMemberKind::Field(field) => {
                self.member_name(&mut field.name);
                self.optional_type(&mut field.type_node);
                if let Some(initializer) = &mut field.initializer {
                    self.expression(initializer);
                }
            }
            ClassMemberKind::Method(method) => {
                self.member_name(&mut method.name);
                self.push_scope();
                self.type_parameters(&mut method.type_parameters);
                self.parameters(&mut method.parameters, false);
                self.optional_type(&mut method.return_type);
                self.block(&mut method.body);
                self.pop_scope();
            }
            ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                self.member_name(&mut accessor.name);
                self.push_scope();
                self.parameters(&mut accessor.parameters, false);
                self.optional_type(&mut accessor.return_type);
                if let Some(body) = &mut accessor.body {
                    self.block(body);
                }
                self.pop_scope();
            }
            ClassMemberKind::Constructor(constructor) => {
                self.push_scope();
                self.type_parameters(&mut constructor.type_parameters);
                self.parameters(&mut constructor.parameters, false);
                self.block(&mut constructor.body);
                self.pop_scope();
            }
            ClassMemberKind::IndexSignature(index) => self.index_signature(index),
            ClassMemberKind::StaticBlock(block) => self.block(&mut block.body),
        }
    }

    pub(super) fn class_heritage(
        &mut self,
        extends: &mut Option<ClassHeritage>,
        implements: &mut [TypeNode],
    ) {
        match extends {
            Some(ClassHeritage::Type(type_node)) => self.type_node(type_node),
            Some(ClassHeritage::Expression(expression)) => self.expression(expression),
            None => {}
        }
        self.types(implements);
    }

    pub(super) fn interface_member(&mut self, member: &mut InterfaceMember) {
        self.annotations(&mut member.annotations);
        match &mut member.kind {
            InterfaceMemberKind::Field(field) => {
                self.member_name(&mut field.name);
                self.type_node(&mut field.type_node);
            }
            InterfaceMemberKind::Method(method)
            | InterfaceMemberKind::Getter(method)
            | InterfaceMemberKind::Setter(method) => {
                self.member_name(&mut method.name);
                self.push_scope();
                self.type_parameters(&mut method.type_parameters);
                self.parameters(&mut method.parameters, false);
                self.optional_type(&mut method.return_type);
                if let Some(body) = &mut method.body {
                    self.block(body);
                }
                self.pop_scope();
            }
            InterfaceMemberKind::CallSignature(signature)
            | InterfaceMemberKind::ConstructSignature(signature) => {
                self.push_scope();
                self.type_parameters(&mut signature.type_parameters);
                self.parameters(&mut signature.parameters, true);
                self.type_node(&mut signature.return_type);
                self.pop_scope();
            }
            InterfaceMemberKind::IndexSignature(index) => self.index_signature(index),
        }
    }

    pub(super) fn index_signature(&mut self, index: &mut IndexSignatureDeclaration) {
        self.type_node(&mut index.parameter_type);
        self.type_node(&mut index.type_node);
    }

    pub(super) fn member_name(&mut self, name: &mut MemberName) {
        if let MemberName::Computed(expression) = name {
            self.expression(expression);
        }
    }

    pub(super) fn expression(&mut self, expression: &mut Expression) {
        if let Some(free) = &mut self.free_values {
            if let Some(path) = value_path(expression) {
                if !self
                    .scopes
                    .iter()
                    .any(|scope| scope.values.contains_key(&path[0]))
                {
                    free.push(path);
                }
                return;
            }
        }
        match &mut expression.kind {
            ExpressionKind::Identifier(identifier) => self.identifier(identifier),
            ExpressionKind::IntLiteral(_)
            | ExpressionKind::FloatLiteral(_)
            | ExpressionKind::StringLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::NullLiteral
            | ExpressionKind::UndefinedLiteral
            | ExpressionKind::This
            | ExpressionKind::Super => {}
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => self.expression(expression),
                        ArrayElement::Spread(spread) => self.expression(&mut spread.argument),
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner) => self.expression(inner),
            ExpressionKind::Unary { operand, .. }
            | ExpressionKind::Update { operand, .. }
            | ExpressionKind::Await(operand) => self.expression(operand),
            ExpressionKind::Binary { left, right, .. } => {
                self.expression(left);
                self.expression(right);
            }
            ExpressionKind::InstanceOf { value, type_node } => {
                self.expression(value);
                self.type_node(type_node);
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.expression(condition);
                self.expression(when_true);
                self.expression(when_false);
            }
            ExpressionKind::Assignment { target, value, .. } => {
                self.expression(target);
                self.expression(value);
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                ..
            }
            | ExpressionKind::New {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
            } => {
                self.expression(callee);
                self.types(type_arguments);
                for argument in arguments {
                    match argument {
                        CallArgument::Expression(expression) => self.expression(expression),
                        CallArgument::Spread(spread) => self.expression(&mut spread.argument),
                    }
                }
                if let Some(closure) = trailing_closure {
                    self.arrow(closure);
                }
            }
            ExpressionKind::Member { object, .. } => self.expression(object),
            ExpressionKind::Index { object, index, .. } => {
                self.expression(object);
                self.expression(index);
            }
            ExpressionKind::Yield(yield_expression) => {
                if let Some(argument) = &mut yield_expression.argument {
                    self.expression(argument);
                }
            }
            ExpressionKind::Arrow(arrow) => self.arrow(arrow),
            ExpressionKind::Function(function) => {
                self.push_scope();
                self.type_parameters(&mut function.type_parameters);
                self.parameters(&mut function.parameters, false);
                self.optional_type(&mut function.return_type);
                self.block(&mut function.body);
                self.pop_scope();
            }
            ExpressionKind::Class(class) => {
                self.push_scope();
                if let Some(name) = &class.name {
                    self.declare_value(name, true);
                    self.declare_type(name);
                }
                self.type_parameters(&mut class.type_parameters);
                self.class_heritage(&mut class.extends, &mut class.implements);
                for member in &mut class.members {
                    self.class_member(member);
                }
                self.pop_scope();
            }
            ExpressionKind::Import(import) => self.expression(&mut import.argument),
            ExpressionKind::As {
                expression,
                type_node,
            } => {
                self.expression(expression);
                self.type_node(type_node);
            }
            ExpressionKind::Match(match_expression) => {
                self.expression(&mut match_expression.subject);
                for arm in &mut match_expression.arms {
                    self.push_scope();
                    self.pattern(&mut arm.pattern);
                    if let Some(guard) = &mut arm.guard {
                        self.expression(guard);
                    }
                    match &mut arm.body {
                        MatchArmBody::Expression(expression) => self.expression(expression),
                        MatchArmBody::Block(block) => self.block(block),
                    }
                    self.pop_scope();
                }
            }
            ExpressionKind::Template(template) => {
                for expression in &mut template.expressions {
                    self.expression(expression);
                }
            }
            ExpressionKind::Quote(quote) => {
                for item in &mut quote.body.items {
                    if let QuoteItem::Interpolation(interpolation) = item {
                        self.expression(&mut interpolation.expression);
                    }
                }
            }
            ExpressionKind::Annotation(annotation) => self.annotation(annotation),
        }
    }

    pub(super) fn arrow(&mut self, arrow: &mut ArrowFunctionExpression) {
        self.push_scope();
        self.type_parameters(&mut arrow.type_parameters);
        self.parameters(&mut arrow.parameters, false);
        self.optional_type(&mut arrow.return_type);
        match &mut arrow.body {
            ArrowFunctionBody::Block(block) => self.block(block),
            ArrowFunctionBody::Expression(expression) => self.expression(expression),
        }
        self.pop_scope();
    }

    pub(super) fn pattern(&mut self, pattern: &mut Pattern) {
        match &mut pattern.kind {
            PatternKind::Wildcard
            | PatternKind::Hole
            | PatternKind::Literal(_)
            | PatternKind::FloatConstant(_) => {}
            PatternKind::Binding(identifier) => {
                self.declare_value(identifier, false);
                self.rename_binding(identifier);
            }
            PatternKind::Type { binding, type_node } => {
                self.type_node(type_node);
                if let Some(binding) = binding {
                    self.declare_value(binding, false);
                    self.rename_binding(binding);
                }
            }
            PatternKind::Or(patterns) => {
                for pattern in patterns {
                    self.pattern(pattern);
                }
            }
            PatternKind::Array(array) => {
                for element in &mut array.elements {
                    self.pattern(element);
                }
            }
            PatternKind::Enum { name, payload, .. } => {
                if let Some(root) = name.segments.first_mut() {
                    self.type_identifier(root);
                }
                if let Some(payload) = payload {
                    for pattern in payload {
                        self.pattern(pattern);
                    }
                }
            }
            PatternKind::Rest(pattern) => self.pattern(pattern),
        }
    }

    pub(super) fn annotations(&mut self, annotations: &mut [Annotation]) {
        for annotation in annotations {
            self.annotation(annotation);
        }
    }

    pub(super) fn annotation(&mut self, annotation: &mut Annotation) {
        if let Some(visit) = &mut self.visit_annotation {
            visit(annotation);
        }
        if self.free_values.is_some() {
            return;
        }
        if self.hygiene_id.is_some() {
            if let Some(root) = annotation.name.segments.first_mut() {
                if !self.placeholders.contains(&root.span)
                    && !self
                        .scopes
                        .iter()
                        .rev()
                        .any(|scope| scope.annotations.contains(&root.name))
                {
                    (self.reference)(root, false);
                }
            }
        }
        for argument in &mut annotation.arguments {
            match argument {
                AnnotationArgument::Expression(expression) => self.expression(expression),
                AnnotationArgument::Spread(spread) => self.expression(&mut spread.argument),
                AnnotationArgument::Type(type_node) => self.type_node(type_node),
            }
        }
    }

    pub(super) fn type_parameters(&mut self, parameters: &mut [TypeParameter]) {
        for parameter in parameters.iter() {
            self.declare_type(&parameter.name);
        }
        for parameter in parameters {
            self.optional_type(&mut parameter.constraint);
            self.optional_type(&mut parameter.default);
        }
    }

    pub(super) fn type_alias(&mut self, alias: &mut TypeAliasDeclaration) {
        self.annotations(&mut alias.annotations);
        self.push_scope();
        self.type_parameters(&mut alias.type_parameters);
        self.optional_type(&mut alias.return_type);
        match &mut alias.body {
            TypeAliasBody::Alias(type_node) => self.type_node(type_node),
            TypeAliasBody::Computation(block) => self.type_computation_block(block),
        }
        self.pop_scope();
    }

    pub(super) fn types(&mut self, types: &mut [TypeNode]) {
        for type_node in types {
            self.type_node(type_node);
        }
    }

    pub(super) fn optional_type(&mut self, type_node: &mut Option<TypeNode>) {
        if let Some(type_node) = type_node {
            self.type_node(type_node);
        }
    }

    pub(super) fn type_function(&mut self, function: &mut TypeFunction) {
        self.push_scope();
        self.type_parameters(&mut function.type_parameters);
        for parameter in &mut function.parameters {
            self.type_node(&mut parameter.type_node);
        }
        self.type_node(&mut function.type_node);
        self.pop_scope();
    }

    pub(super) fn type_node(&mut self, type_node: &mut TypeNode) {
        if self.free_values.is_some() {
            return;
        }
        match &mut type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                self.type_identifier(name);
                self.types(arguments);
            }
            TypeNodeKind::Qualified { name, arguments } => {
                if let Some(root) = name.segments.first_mut() {
                    self.type_identifier(root);
                }
                self.types(arguments);
            }
            TypeNodeKind::TypeQuery(query) => {
                if let TypeQueryOperand::EntityName(name) = &mut query.operand {
                    if let Some(root) = name.segments.first_mut() {
                        self.identifier(root);
                    }
                }
            }
            TypeNodeKind::Infer { constraint, .. } => {
                if let Some(constraint) = constraint {
                    self.type_node(constraint);
                }
            }
            TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) => {}
            TypeNodeKind::Array(inner)
            | TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner)
            | TypeNodeKind::NamedTupleElement {
                type_node: inner, ..
            } => self.type_node(inner),
            TypeNodeKind::Tuple(types)
            | TypeNodeKind::Union(types)
            | TypeNodeKind::Intersection(types) => self.types(types),
            TypeNodeKind::IndexedAccess {
                object_type,
                index_type,
            } => {
                self.type_node(object_type);
                self.type_node(index_type);
            }
            TypeNodeKind::Function(function) => self.type_function(function),
            TypeNodeKind::Conditional {
                check_type,
                extends_type,
                true_type,
                false_type,
            } => {
                self.type_node(check_type);
                self.type_node(extends_type);
                self.push_inferred_types(extends_type);
                self.type_node(true_type);
                self.pop_scope();
                self.type_node(false_type);
            }
            TypeNodeKind::Comparison { left, right, .. } => {
                self.type_node(left);
                self.type_node(right);
            }
            TypeNodeKind::Object(object) => {
                for member in &mut object.members {
                    match &mut member.kind {
                        TypeMemberKind::Property(property) => {
                            self.type_node(&mut property.type_node)
                        }
                        TypeMemberKind::Method(method)
                        | TypeMemberKind::Getter(method)
                        | TypeMemberKind::Setter(method) => {
                            self.push_scope();
                            self.type_parameters(&mut method.type_parameters);
                            for parameter in &mut method.parameters {
                                self.type_node(&mut parameter.type_node);
                            }
                            self.optional_type(&mut method.return_type);
                            self.pop_scope();
                        }
                        TypeMemberKind::IndexSignature(index) => self.index_signature(index),
                        TypeMemberKind::CallSignature(function)
                        | TypeMemberKind::ConstructSignature(function) => {
                            self.type_function(function)
                        }
                    }
                }
            }
            TypeNodeKind::Mapped(mapped) => {
                self.type_node(&mut mapped.constraint);
                self.push_scope();
                self.declare_type(&mapped.type_parameter);
                if let Some(name_type) = &mut mapped.name_type {
                    self.type_node(name_type);
                }
                self.type_node(&mut mapped.value_type);
                self.pop_scope();
            }
            TypeNodeKind::TemplateLiteral(template) => self.types(&mut template.types),
            TypeNodeKind::Match(type_match) => {
                self.type_node(&mut type_match.subject);
                for arm in &mut type_match.arms {
                    self.type_node(&mut arm.pattern);
                    self.push_inferred_types(&arm.pattern);
                    self.optional_type(&mut arm.guard);
                    match &mut arm.body {
                        TypeMatchArmBody::Type(type_node) => self.type_node(type_node),
                        TypeMatchArmBody::Block(block) => {
                            for statement in &mut block.statements {
                                match statement {
                                    TypeMatchBlockStatement::Yield { type_node, .. }
                                    | TypeMatchBlockStatement::Return { type_node, .. }
                                    | TypeMatchBlockStatement::Expression { type_node, .. } => {
                                        self.type_node(type_node);
                                    }
                                }
                            }
                        }
                    }
                    self.pop_scope();
                }
            }
        }
    }

    pub(super) fn push_inferred_types(&mut self, type_node: &TypeNode) {
        self.push_scope();
        if self.hygiene_id.is_some() {
            self.scopes.last_mut().expect("quote scope").types =
                crate::resolve::inferred_type_names(type_node);
        }
    }

    pub(super) fn type_computation_block(&mut self, block: &mut TypeComputationBlock) {
        self.push_scope();
        for statement in &block.statements {
            if let TypeComputationStatement::TypeAlias(alias) = statement {
                self.declare_type(&alias.name);
            }
        }
        for statement in &mut block.statements {
            self.type_computation_statement(statement);
        }
        self.pop_scope();
    }

    pub(super) fn type_computation_statement(&mut self, statement: &mut TypeComputationStatement) {
        match statement {
            TypeComputationStatement::TypeAlias(alias) => self.type_alias(alias),
            TypeComputationStatement::Return(return_type) => {
                self.type_node(&mut return_type.type_node)
            }
            TypeComputationStatement::If(branch) => {
                self.type_node(&mut branch.condition);
                self.type_computation_block(&mut branch.then_branch);
                if let Some(branch) = &mut branch.else_branch {
                    self.type_computation_statement(branch);
                }
            }
            TypeComputationStatement::Block(block) => self.type_computation_block(block),
        }
    }
}
