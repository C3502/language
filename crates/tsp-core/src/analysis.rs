use crate::annotations::AnnotationSemantics;
use crate::ast::*;
use crate::span::Span;
use crate::target::{self, CompilationTarget};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusedImportSpan {
    pub name: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InactiveCodeSpan {
    pub span: Span,
    pub reason: String,
}

/// Extracts a file-level JSDoc comment from the beginning of a source file.
///
/// A declaration JSDoc immediately above a declaration belongs to that
/// declaration. A blank line, an import, or the end of the file makes the
/// comment a module comment.
pub fn extract_module_doc_comment(source: &str) -> Option<String> {
    let mut offset = 0;
    if source.starts_with("#!") {
        offset = source.find('\n').map_or(source.len(), |end| end + 1);
    }
    offset = skip_whitespace(source, offset);
    if !source[offset..].starts_with("/**") {
        return None;
    }
    let comment_end = source[offset + 3..].find("*/")? + offset + 5;
    let comment = &source[offset + 3..comment_end - 2];
    let text = comment
        .lines()
        .map(|line| {
            let line = line.trim_start();
            line.strip_prefix('*')
                .map_or(line, |line| line.strip_prefix(' ').unwrap_or(line))
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned();

    let next = skip_whitespace(source, comment_end);
    if next == source.len() {
        return Some(text);
    }
    if has_blank_line(&source[comment_end..next]) {
        return Some(text);
    }
    let tail = &source[next..];
    if tail.starts_with("import") && is_word_boundary(tail, "import") {
        return Some(text);
    }
    let declaration = [
        "export",
        "function",
        "class",
        "interface",
        "type",
        "enum",
        "const",
        "let",
        "namespace",
        "annotation",
        "macro",
    ]
    .iter()
    .any(|keyword| tail.starts_with(keyword) && is_word_boundary(tail, keyword));
    (!declaration).then_some(text)
}

fn has_blank_line(whitespace: &str) -> bool {
    let mut line_breaks = 0;
    for character in whitespace.chars() {
        if character == '\n' {
            line_breaks += 1;
            if line_breaks >= 2 {
                return true;
            }
        } else if !character.is_whitespace() {
            return false;
        }
    }
    false
}

fn skip_whitespace(source: &str, mut offset: usize) -> usize {
    while offset < source.len() {
        let character = source[offset..]
            .chars()
            .next()
            .expect("offset is a boundary");
        if !character.is_whitespace() {
            break;
        }
        offset += character.len_utf8();
    }
    offset
}

fn is_word_boundary(source: &str, word: &str) -> bool {
    source
        .get(word.len()..)
        .and_then(|tail| tail.chars().next())
        .is_none_or(|character| !character.is_ascii_alphanumeric() && character != '_')
}

#[derive(Debug, Clone)]
struct ImportBinding {
    name: String,
    span: Span,
}

struct ReferenceCollector {
    bindings: Vec<ImportBinding>,
    references: HashSet<String>,
}

impl ReferenceCollector {
    fn new(file: &SourceFile) -> Self {
        let mut collector = Self {
            bindings: Vec::new(),
            references: HashSet::new(),
        };
        collector.collect_imports(&file.statements);
        collector.visit_statements(&file.statements);
        collector
    }

    fn collect_imports(&mut self, statements: &[Statement]) {
        for statement in statements {
            match &statement.kind {
                StatementKind::Import(import) => {
                    if let Some(identifier) = &import.default_import {
                        self.bindings.push(ImportBinding {
                            name: identifier.name.clone(),
                            span: identifier.span,
                        });
                    }
                    if let Some(identifier) = &import.namespace_import {
                        self.bindings.push(ImportBinding {
                            name: identifier.name.clone(),
                            span: identifier.span,
                        });
                    }
                    for specifier in &import.named_imports {
                        let identifier = specifier
                            .local
                            .as_ref()
                            .or_else(|| specifier.imported.as_identifier());
                        if let Some(identifier) = identifier {
                            self.bindings.push(ImportBinding {
                                name: identifier.name.clone(),
                                span: identifier.span,
                            });
                        }
                    }
                }
                StatementKind::Namespace(namespace) => self.collect_imports(&namespace.body),
                StatementKind::DeclareGlobal(global) => self.collect_imports(&global.body),
                StatementKind::Export(export) => match &export.kind {
                    ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                        self.collect_imports(std::slice::from_ref(inner));
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }

    fn mark(&mut self, identifier: &Identifier) {
        self.references.insert(identifier.name.clone());
    }

    fn visit_statements(&mut self, statements: &[Statement]) {
        for statement in statements {
            self.visit_statement(statement);
        }
    }

    fn visit_statement(&mut self, statement: &Statement) {
        match &statement.kind {
            StatementKind::Import(import) => self.visit_annotations(&import.annotations),
            StatementKind::Empty => {}
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    self.visit_statement(inner);
                }
                ExportKind::DefaultExpression(expression) => self.visit_expression(expression),
                ExportKind::Named {
                    specifiers, source, ..
                } => {
                    if source.is_none() {
                        for specifier in specifiers {
                            if let Some(identifier) = specifier.local.as_identifier() {
                                self.mark(identifier);
                            }
                        }
                    }
                }
                ExportKind::All { .. } => {}
            },
            StatementKind::Function(function) => {
                self.visit_annotations(&function.annotations);
                self.visit_type_parameters(&function.type_parameters);
                self.visit_parameters(&function.parameters);
                if let Some(return_type) = &function.return_type {
                    self.visit_type(return_type);
                }
                self.visit_statements(&function.body.statements);
            }
            StatementKind::Class(class) => {
                self.visit_annotations(&class.annotations);
                self.visit_type_parameters(&class.type_parameters);
                if let Some(extends) = &class.extends {
                    match extends {
                        ClassHeritage::Type(type_node) => self.visit_type(type_node),
                        ClassHeritage::Expression(expression) => self.visit_expression(expression),
                    }
                }
                for implemented in &class.implements {
                    self.visit_type(implemented);
                }
                for member in &class.members {
                    self.visit_class_member(member);
                }
            }
            StatementKind::Enum(declaration) => {
                self.visit_annotations(&declaration.annotations);
                self.visit_type_parameters(&declaration.type_parameters);
                for member in &declaration.members {
                    for field in member.fields.iter().flatten() {
                        self.visit_type(&field.type_node);
                    }
                    if let Some(initializer) = &member.initializer {
                        self.visit_expression(initializer);
                    }
                }
            }
            StatementKind::Interface(interface) => {
                self.visit_annotations(&interface.annotations);
                self.visit_type_parameters(&interface.type_parameters);
                for extended in &interface.extends {
                    self.visit_type(extended);
                }
                for member in &interface.members {
                    self.visit_interface_member(member);
                }
            }
            StatementKind::TypeAlias(alias) => {
                self.visit_annotations(&alias.annotations);
                self.visit_type_parameters(&alias.type_parameters);
                match &alias.body {
                    TypeAliasBody::Alias(type_node) => self.visit_type(type_node),
                    TypeAliasBody::Computation(block) => self.visit_type_computation_block(block),
                }
                if let Some(return_type) = &alias.return_type {
                    self.visit_type(return_type);
                }
            }
            StatementKind::Namespace(namespace) => {
                self.visit_annotations(&namespace.annotations);
                self.visit_statements(&namespace.body);
            }
            StatementKind::Annotation(annotation) => {
                self.visit_annotations(&annotation.annotations);
                if let Some(constructor) = &annotation.constructor {
                    self.visit_parameters(&constructor.parameters);
                    self.visit_statements(&constructor.body.statements);
                }
            }
            StatementKind::Macro(macro_declaration) => {
                self.visit_annotations(&macro_declaration.annotations);
                self.visit_type_parameters(&macro_declaration.type_parameters);
                self.visit_parameters(&macro_declaration.parameters);
                if let Some(return_type) = &macro_declaration.return_type {
                    self.visit_type(return_type);
                }
                self.visit_statements(&macro_declaration.body.statements);
            }
            StatementKind::DeclareGlobal(global) => self.visit_statements(&global.body),
            StatementKind::Variable(variable) => {
                for declaration in &variable.declarations {
                    if let Some(type_node) = &declaration.type_node {
                        self.visit_type(type_node);
                    }
                    if let Some(initializer) = &declaration.initializer {
                        self.visit_expression(initializer);
                    }
                }
            }
            StatementKind::Return(return_statement) => {
                if let Some(argument) = &return_statement.argument {
                    self.visit_expression(argument);
                }
            }
            StatementKind::If(if_statement) => {
                self.visit_expression(&if_statement.condition);
                self.visit_statement(&if_statement.then_branch);
                if let Some(else_branch) = &if_statement.else_branch {
                    self.visit_statement(else_branch);
                }
            }
            StatementKind::While(loop_statement) => {
                self.visit_expression(&loop_statement.condition);
                self.visit_statement(&loop_statement.body);
            }
            StatementKind::DoWhile(loop_statement) => {
                self.visit_statement(&loop_statement.body);
                self.visit_expression(&loop_statement.condition);
            }
            StatementKind::For(loop_statement) => {
                if let Some(initializer) = &loop_statement.initializer {
                    match initializer {
                        ForInitializer::Variable(variable) => {
                            self.visit_statement(&Statement {
                                span: variable.span,
                                kind: StatementKind::Variable(variable.clone()),
                            });
                        }
                        ForInitializer::Expression(expression) => self.visit_expression(expression),
                    }
                }
                if let Some(condition) = &loop_statement.condition {
                    self.visit_expression(condition);
                }
                if let Some(update) = &loop_statement.update {
                    self.visit_expression(update);
                }
                self.visit_statement(&loop_statement.body);
            }
            StatementKind::ForIn(loop_statement) => {
                self.visit_for_each_binding(&loop_statement.binding);
                self.visit_expression(&loop_statement.expression);
                self.visit_statement(&loop_statement.body);
            }
            StatementKind::ForOf(loop_statement) => {
                self.visit_for_each_binding(&loop_statement.binding);
                self.visit_expression(&loop_statement.expression);
                self.visit_statement(&loop_statement.body);
            }
            StatementKind::Try(try_statement) => {
                self.visit_statements(&try_statement.body.statements);
                for clause in &try_statement.catch_clauses {
                    if let Some(parameter) = &clause.parameter {
                        self.visit_type_option(&parameter.type_node);
                        if let Some(pattern) = &parameter.pattern {
                            self.visit_pattern(pattern);
                        }
                        if let Some(guard) = &parameter.guard {
                            self.visit_expression(guard);
                        }
                    }
                    self.visit_statements(&clause.body.statements);
                }
                if let Some(finally_body) = &try_statement.finally_body {
                    self.visit_statements(&finally_body.statements);
                }
            }
            StatementKind::Using(using) => {
                for declaration in &using.declarations {
                    self.visit_type_option(&declaration.type_node);
                    self.visit_expression(&declaration.initializer);
                }
            }
            StatementKind::Block(block) => self.visit_statements(&block.statements),
            StatementKind::Expression(expression) => self.visit_expression(&expression.expression),
            StatementKind::Break(_) | StatementKind::Continue(_) => {}
        }
    }

    fn visit_annotations(&mut self, annotations: &[Annotation]) {
        for annotation in annotations {
            self.visit_entity_name(&annotation.name);
            for argument in &annotation.arguments {
                match argument {
                    AnnotationArgument::Expression(expression) => self.visit_expression(expression),
                    AnnotationArgument::Type(type_node) => self.visit_type(type_node),
                    AnnotationArgument::Spread(spread) => self.visit_expression(&spread.argument),
                }
            }
        }
    }

    fn visit_type_parameters(&mut self, parameters: &[TypeParameter]) {
        for parameter in parameters {
            self.visit_type_option(&parameter.constraint);
            self.visit_type_option(&parameter.default);
        }
    }

    fn visit_parameters(&mut self, parameters: &[Parameter]) {
        for parameter in parameters {
            self.visit_annotations(&parameter.annotations);
            self.visit_pattern_binding(&parameter.pattern);
            self.visit_type_option(&parameter.type_node);
            if let Some(default_value) = &parameter.default_value {
                self.visit_expression(default_value);
            }
        }
    }

    fn visit_pattern_binding(&mut self, pattern: &BindingPattern) {
        match pattern {
            BindingPattern::Identifier(_) => {}
            BindingPattern::Array(array) => {
                for element in &array.elements {
                    match element {
                        ArrayBindingElement::Binding {
                            pattern,
                            default_value,
                            ..
                        } => {
                            self.visit_pattern_binding(pattern);
                            if let Some(default_value) = default_value {
                                self.visit_expression(default_value);
                            }
                        }
                        ArrayBindingElement::Rest(rest) => {
                            self.visit_pattern_binding(&rest.pattern)
                        }
                        ArrayBindingElement::Hole(_) => {}
                    }
                }
            }
        }
    }

    fn visit_for_each_binding(&mut self, binding: &ForEachBinding) {
        match binding {
            ForEachBinding::Variable(variable) => {
                for declaration in &variable.declarations {
                    if let Some(type_node) = &declaration.type_node {
                        self.visit_type(type_node);
                    }
                }
            }
            ForEachBinding::Expression(expression) => self.visit_expression(expression),
        }
    }

    fn visit_class_member(&mut self, member: &ClassMember) {
        self.visit_annotations(&member.annotations);
        match &member.kind {
            ClassMemberKind::Field(field) => {
                self.visit_member_name(&field.name);
                self.visit_type_option(&field.type_node);
                if let Some(initializer) = &field.initializer {
                    self.visit_expression(initializer);
                }
            }
            ClassMemberKind::Method(method) => {
                self.visit_member_name(&method.name);
                self.visit_type_parameters(&method.type_parameters);
                self.visit_parameters(&method.parameters);
                self.visit_type_option(&method.return_type);
                self.visit_statements(&method.body.statements);
            }
            ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                self.visit_member_name(&accessor.name);
                self.visit_parameters(&accessor.parameters);
                self.visit_type_option(&accessor.return_type);
                if let Some(body) = &accessor.body {
                    self.visit_statements(&body.statements);
                }
            }
            ClassMemberKind::Constructor(constructor) => {
                self.visit_type_parameters(&constructor.type_parameters);
                self.visit_parameters(&constructor.parameters);
                self.visit_statements(&constructor.body.statements);
            }
            ClassMemberKind::IndexSignature(index) => {
                self.visit_type(&index.parameter_type);
                self.visit_type(&index.type_node);
            }
            ClassMemberKind::StaticBlock(block) => self.visit_statements(&block.body.statements),
        }
    }

    fn visit_interface_member(&mut self, member: &InterfaceMember) {
        self.visit_annotations(&member.annotations);
        match &member.kind {
            InterfaceMemberKind::Field(field) => {
                self.visit_member_name(&field.name);
                self.visit_type(&field.type_node);
            }
            InterfaceMemberKind::Method(method)
            | InterfaceMemberKind::Getter(method)
            | InterfaceMemberKind::Setter(method) => {
                self.visit_member_name(&method.name);
                self.visit_type_parameters(&method.type_parameters);
                self.visit_parameters(&method.parameters);
                self.visit_type_option(&method.return_type);
            }
            InterfaceMemberKind::IndexSignature(index) => {
                self.visit_type(&index.parameter_type);
                self.visit_type(&index.type_node);
            }
            InterfaceMemberKind::CallSignature(signature)
            | InterfaceMemberKind::ConstructSignature(signature) => {
                self.visit_type_parameters(&signature.type_parameters);
                self.visit_parameters(&signature.parameters);
                self.visit_type(&signature.return_type);
            }
        }
    }

    fn visit_member_name(&mut self, name: &MemberName) {
        if let MemberName::Computed(expression) = name {
            self.visit_expression(expression);
        }
    }

    fn visit_type_option(&mut self, type_node: &Option<TypeNode>) {
        if let Some(type_node) = type_node {
            self.visit_type(type_node);
        }
    }

    fn visit_entity_name(&mut self, name: &EntityName) {
        if let Some(segment) = name.segments.first() {
            self.mark(segment);
        }
    }

    fn visit_type(&mut self, type_node: &TypeNode) {
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                self.mark(name);
                for argument in arguments {
                    self.visit_type(argument);
                }
            }
            TypeNodeKind::Qualified { name, arguments } => {
                self.visit_entity_name(name);
                for argument in arguments {
                    self.visit_type(argument);
                }
            }
            TypeNodeKind::Infer { constraint, .. } => {
                if let Some(constraint) = constraint {
                    self.visit_type(constraint);
                }
            }
            TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) => {}
            TypeNodeKind::TypeQuery(query) => match &query.operand {
                TypeQueryOperand::EntityName(name) => self.visit_entity_name(name),
                TypeQueryOperand::Import(_) => {}
            },
            TypeNodeKind::Array(inner)
            | TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => self.visit_type(inner),
            TypeNodeKind::IndexedAccess {
                object_type,
                index_type,
            } => {
                self.visit_type(object_type);
                self.visit_type(index_type);
            }
            TypeNodeKind::Tuple(elements)
            | TypeNodeKind::Union(elements)
            | TypeNodeKind::Intersection(elements) => {
                for element in elements {
                    self.visit_type(element);
                }
            }
            TypeNodeKind::NamedTupleElement { type_node, .. } => self.visit_type(type_node),
            TypeNodeKind::Function(function) => {
                self.visit_type_parameters(&function.type_parameters);
                for parameter in &function.parameters {
                    self.visit_type(&parameter.type_node);
                }
                self.visit_type(&function.type_node);
            }
            TypeNodeKind::Conditional {
                check_type,
                extends_type,
                true_type,
                false_type,
            } => {
                self.visit_type(check_type);
                self.visit_type(extends_type);
                self.visit_type(true_type);
                self.visit_type(false_type);
            }
            TypeNodeKind::Comparison { left, right, .. } => {
                self.visit_type(left);
                self.visit_type(right);
            }
            TypeNodeKind::Object(object) => {
                for member in &object.members {
                    self.visit_type_member(member);
                }
            }
            TypeNodeKind::Mapped(mapped) => {
                self.visit_type(&mapped.constraint);
                if let Some(name_type) = &mapped.name_type {
                    self.visit_type(name_type);
                }
                self.visit_type(&mapped.value_type);
            }
            TypeNodeKind::TemplateLiteral(template) => {
                for type_node in &template.types {
                    self.visit_type(type_node);
                }
            }
            TypeNodeKind::Match(expression) => {
                self.visit_type(&expression.subject);
                for arm in &expression.arms {
                    self.visit_type(&arm.pattern);
                    if let Some(guard) = &arm.guard {
                        self.visit_type(guard);
                    }
                    match &arm.body {
                        TypeMatchArmBody::Type(type_node) => self.visit_type(type_node),
                        TypeMatchArmBody::Block(block) => {
                            for statement in &block.statements {
                                match statement {
                                    TypeMatchBlockStatement::Yield { type_node, .. }
                                    | TypeMatchBlockStatement::Return { type_node, .. }
                                    | TypeMatchBlockStatement::Expression { type_node, .. } => {
                                        self.visit_type(type_node)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn visit_type_member(&mut self, member: &TypeMember) {
        match &member.kind {
            TypeMemberKind::Property(property) => self.visit_type(&property.type_node),
            TypeMemberKind::Method(method)
            | TypeMemberKind::Getter(method)
            | TypeMemberKind::Setter(method) => {
                self.visit_type_parameters(&method.type_parameters);
                for parameter in &method.parameters {
                    self.visit_type(&parameter.type_node);
                }
                self.visit_type_option(&method.return_type);
            }
            TypeMemberKind::IndexSignature(index) => {
                self.visit_type(&index.parameter_type);
                self.visit_type(&index.type_node);
            }
            TypeMemberKind::CallSignature(signature)
            | TypeMemberKind::ConstructSignature(signature) => {
                self.visit_type_parameters(&signature.type_parameters);
                for parameter in &signature.parameters {
                    self.visit_type(&parameter.type_node);
                }
                self.visit_type(&signature.type_node);
            }
        }
    }

    fn visit_type_computation_block(&mut self, block: &TypeComputationBlock) {
        for statement in &block.statements {
            match statement {
                TypeComputationStatement::TypeAlias(alias) => {
                    self.visit_type_parameters(&alias.type_parameters);
                    match &alias.body {
                        TypeAliasBody::Alias(type_node) => self.visit_type(type_node),
                        TypeAliasBody::Computation(block) => {
                            self.visit_type_computation_block(block)
                        }
                    }
                }
                TypeComputationStatement::Return(return_type) => {
                    self.visit_type(&return_type.type_node)
                }
                TypeComputationStatement::If(if_statement) => {
                    self.visit_type(&if_statement.condition);
                    self.visit_type_computation_block(&if_statement.then_branch);
                    if let Some(else_branch) = &if_statement.else_branch {
                        self.visit_type_computation_statement(else_branch);
                    }
                }
                TypeComputationStatement::Block(block) => self.visit_type_computation_block(block),
            }
        }
    }

    fn visit_type_computation_statement(&mut self, statement: &TypeComputationStatement) {
        match statement {
            TypeComputationStatement::TypeAlias(alias) => {
                self.visit_type_parameters(&alias.type_parameters);
                if let TypeAliasBody::Alias(type_node) = &alias.body {
                    self.visit_type(type_node);
                }
            }
            TypeComputationStatement::Return(return_type) => {
                self.visit_type(&return_type.type_node)
            }
            TypeComputationStatement::If(if_statement) => {
                self.visit_type(&if_statement.condition);
                self.visit_type_computation_block(&if_statement.then_branch);
            }
            TypeComputationStatement::Block(block) => self.visit_type_computation_block(block),
        }
    }

    fn visit_expression(&mut self, expression: &Expression) {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => self.mark(identifier),
            ExpressionKind::Parenthesized(inner)
            | ExpressionKind::Unary { operand: inner, .. }
            | ExpressionKind::Update { operand: inner, .. }
            | ExpressionKind::Await(inner)
            | ExpressionKind::Yield(YieldExpression {
                argument: Some(inner),
                ..
            }) => self.visit_expression(inner),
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
                        ArrayElement::Expression(expression) => self.visit_expression(expression),
                        ArrayElement::Spread(spread) => self.visit_expression(&spread.argument),
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Binary { left, right, .. }
            | ExpressionKind::Assignment {
                target: left,
                value: right,
                ..
            } => {
                self.visit_expression(left);
                self.visit_expression(right);
            }
            ExpressionKind::InstanceOf { value, type_node } => {
                self.visit_expression(value);
                self.visit_type(type_node);
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.visit_expression(condition);
                self.visit_expression(when_true);
                self.visit_expression(when_false);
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
                self.visit_expression(callee);
                for type_argument in type_arguments {
                    self.visit_type(type_argument);
                }
                for argument in arguments {
                    match argument {
                        CallArgument::Expression(expression) => self.visit_expression(expression),
                        CallArgument::Spread(spread) => self.visit_expression(&spread.argument),
                    }
                }
                if let Some(closure) = trailing_closure {
                    self.visit_parameters(&closure.parameters);
                    if let Some(return_type) = &closure.return_type {
                        self.visit_type(return_type);
                    }
                    match &closure.body {
                        ArrowFunctionBody::Block(block) => self.visit_statements(&block.statements),
                        ArrowFunctionBody::Expression(expression) => {
                            self.visit_expression(expression)
                        }
                    }
                }
            }
            ExpressionKind::Member { object, .. } => self.visit_expression(object),
            ExpressionKind::Index { object, index, .. } => {
                self.visit_expression(object);
                self.visit_expression(index);
            }
            ExpressionKind::Yield(YieldExpression { argument: None, .. }) => {}
            ExpressionKind::Arrow(arrow) => {
                self.visit_type_parameters(&arrow.type_parameters);
                self.visit_parameters(&arrow.parameters);
                self.visit_type_option(&arrow.return_type);
                match &arrow.body {
                    ArrowFunctionBody::Block(block) => self.visit_statements(&block.statements),
                    ArrowFunctionBody::Expression(expression) => self.visit_expression(expression),
                }
            }
            ExpressionKind::Function(function) => {
                self.visit_type_parameters(&function.type_parameters);
                self.visit_parameters(&function.parameters);
                self.visit_type_option(&function.return_type);
                self.visit_statements(&function.body.statements);
            }
            ExpressionKind::Class(class) => {
                self.visit_type_parameters(&class.type_parameters);
                if let Some(extends) = &class.extends {
                    match extends {
                        ClassHeritage::Type(type_node) => self.visit_type(type_node),
                        ClassHeritage::Expression(expression) => self.visit_expression(expression),
                    }
                }
                for implemented in &class.implements {
                    self.visit_type(implemented);
                }
                for member in &class.members {
                    self.visit_class_member(member);
                }
            }
            ExpressionKind::Import(import) => self.visit_expression(&import.argument),
            ExpressionKind::As {
                expression,
                type_node,
            } => {
                self.visit_expression(expression);
                self.visit_type(type_node);
            }
            ExpressionKind::Match(expression) => {
                self.visit_expression(&expression.subject);
                for arm in &expression.arms {
                    self.visit_pattern(&arm.pattern);
                    if let Some(guard) = &arm.guard {
                        self.visit_expression(guard);
                    }
                    match &arm.body {
                        MatchArmBody::Expression(expression) => self.visit_expression(expression),
                        MatchArmBody::Block(block) => self.visit_statements(&block.statements),
                    }
                }
            }
            ExpressionKind::Template(template) => {
                for expression in &template.expressions {
                    self.visit_expression(expression);
                }
            }
            ExpressionKind::Quote(quote) => {
                for item in &quote.body.items {
                    if let QuoteItem::Interpolation(interpolation) = item {
                        self.visit_expression(&interpolation.expression);
                    }
                }
                if let Some(node) = &quote.body.node {
                    self.visit_quote_node(node);
                }
            }
            ExpressionKind::Annotation(annotation) => {
                self.visit_annotations(std::slice::from_ref(annotation))
            }
        }
    }

    fn visit_quote_node(&mut self, node: &QuoteNode) {
        match node {
            QuoteNode::SourceFile(file) => self.visit_statements(&file.statements),
            QuoteNode::Type(type_node) => self.visit_type(type_node),
            QuoteNode::Statement(statement) => self.visit_statement(statement),
            QuoteNode::Expression(expression) => self.visit_expression(expression),
            QuoteNode::Pattern(pattern) => self.visit_pattern(pattern),
            QuoteNode::Identifier(_) => {}
            QuoteNode::Annotation(annotation) => {
                self.visit_annotations(std::slice::from_ref(annotation))
            }
        }
    }

    fn visit_pattern(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Type {
                binding: _,
                type_node,
            } => self.visit_type(type_node),
            PatternKind::Or(patterns)
            | PatternKind::Array(ArrayPattern {
                elements: patterns, ..
            }) => {
                for pattern in patterns {
                    self.visit_pattern(pattern);
                }
            }
            PatternKind::Enum {
                name,
                member,
                payload,
            } => {
                self.visit_entity_name(name);
                self.mark(member);
                if let Some(payload) = payload {
                    for pattern in payload {
                        self.visit_pattern(pattern);
                    }
                }
            }
            PatternKind::Rest(pattern) => self.visit_pattern(pattern),
            PatternKind::Wildcard
            | PatternKind::Hole
            | PatternKind::Binding(_)
            | PatternKind::Literal(_)
            | PatternKind::FloatConstant(_) => {}
        }
    }
}

pub fn find_unused_imports(file: &SourceFile) -> Vec<UnusedImportSpan> {
    let collector = ReferenceCollector::new(file);
    collector
        .bindings
        .into_iter()
        .filter(|binding| !collector.references.contains(&binding.name))
        .map(|binding| UnusedImportSpan {
            name: binding.name,
            span: binding.span,
        })
        .collect()
}

pub fn find_inactive_target_spans(
    file: &SourceFile,
    target: CompilationTarget,
) -> Vec<InactiveCodeSpan> {
    let semantics = AnnotationSemantics::from_source(file, None);
    let mut result = Vec::new();
    collect_inactive_statements(&file.statements, target, &semantics, &mut result);
    result.sort_by_key(|item| (item.span.start, item.span.end));
    result.dedup_by(|left, right| left.span == right.span);
    result
}

fn inactive_reason(target: CompilationTarget) -> String {
    format!(
        "code is inactive for target {}/{}",
        target.platform.as_str(),
        target.architecture.as_str()
    )
}

fn push_inactive(
    span: Span,
    annotations: &[Annotation],
    target: CompilationTarget,
    semantics: &AnnotationSemantics,
    result: &mut Vec<InactiveCodeSpan>,
) -> bool {
    if !target::conditional_is_active(annotations, target, semantics) {
        let start = annotations
            .iter()
            .map(|annotation| annotation.span.start)
            .min()
            .unwrap_or(span.start)
            .min(span.start);
        result.push(InactiveCodeSpan {
            span: Span::new(start, span.end),
            reason: inactive_reason(target),
        });
        true
    } else {
        false
    }
}

fn collect_inactive_statements(
    statements: &[Statement],
    target: CompilationTarget,
    semantics: &AnnotationSemantics,
    result: &mut Vec<InactiveCodeSpan>,
) {
    for statement in statements {
        collect_inactive_statement(statement, target, semantics, result);
    }
}

fn collect_inactive_statement(
    statement: &Statement,
    target: CompilationTarget,
    semantics: &AnnotationSemantics,
    result: &mut Vec<InactiveCodeSpan>,
) {
    match &statement.kind {
        StatementKind::Import(import) => {
            push_inactive(
                statement.span,
                &import.annotations,
                target,
                semantics,
                result,
            );
        }
        StatementKind::Export(export) => {
            if let ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) =
                &export.kind
            {
                if let Some(annotations) = statement_annotations(inner) {
                    if push_inactive(statement.span, annotations, target, semantics, result) {
                        return;
                    }
                }
                collect_inactive_statement(inner, target, semantics, result);
            }
        }
        StatementKind::Function(function) => {
            if !push_inactive(
                statement.span,
                &function.annotations,
                target,
                semantics,
                result,
            ) {
                collect_inactive_statements(&function.body.statements, target, semantics, result);
            }
        }
        StatementKind::Class(class) => {
            if !push_inactive(
                statement.span,
                &class.annotations,
                target,
                semantics,
                result,
            ) {
                for member in &class.members {
                    collect_inactive_class_member(member, target, semantics, result);
                }
            }
        }
        StatementKind::Interface(interface) => {
            if !push_inactive(
                statement.span,
                &interface.annotations,
                target,
                semantics,
                result,
            ) {
                for member in &interface.members {
                    push_inactive(member.span, &member.annotations, target, semantics, result);
                }
            }
        }
        StatementKind::Enum(declaration) => {
            push_inactive(
                statement.span,
                &declaration.annotations,
                target,
                semantics,
                result,
            );
        }
        StatementKind::TypeAlias(alias) => {
            push_inactive(
                statement.span,
                &alias.annotations,
                target,
                semantics,
                result,
            );
        }
        StatementKind::Namespace(namespace) => {
            if !push_inactive(
                statement.span,
                &namespace.annotations,
                target,
                semantics,
                result,
            ) {
                collect_inactive_statements(&namespace.body, target, semantics, result);
            }
        }
        StatementKind::Annotation(annotation) => {
            if !push_inactive(
                statement.span,
                &annotation.annotations,
                target,
                semantics,
                result,
            ) {
                if let Some(constructor) = &annotation.constructor {
                    collect_inactive_statements(
                        &constructor.body.statements,
                        target,
                        semantics,
                        result,
                    );
                }
            }
        }
        StatementKind::Macro(macro_declaration) => {
            if !push_inactive(
                statement.span,
                &macro_declaration.annotations,
                target,
                semantics,
                result,
            ) {
                collect_inactive_statements(
                    &macro_declaration.body.statements,
                    target,
                    semantics,
                    result,
                );
            }
        }
        StatementKind::DeclareGlobal(global) => {
            collect_inactive_statements(&global.body, target, semantics, result);
        }
        StatementKind::Block(block) => {
            collect_inactive_statements(&block.statements, target, semantics, result);
        }
        StatementKind::If(if_statement) => {
            collect_inactive_statement(&if_statement.then_branch, target, semantics, result);
            if let Some(else_branch) = &if_statement.else_branch {
                collect_inactive_statement(else_branch, target, semantics, result);
            }
        }
        StatementKind::While(loop_statement) => {
            collect_inactive_statement(&loop_statement.body, target, semantics, result);
        }
        StatementKind::DoWhile(loop_statement) => {
            collect_inactive_statement(&loop_statement.body, target, semantics, result);
        }
        StatementKind::For(loop_statement) => {
            collect_inactive_statement(&loop_statement.body, target, semantics, result);
        }
        StatementKind::ForIn(loop_statement) => {
            collect_inactive_statement(&loop_statement.body, target, semantics, result);
        }
        StatementKind::ForOf(loop_statement) => {
            collect_inactive_statement(&loop_statement.body, target, semantics, result);
        }
        StatementKind::Try(try_statement) => {
            collect_inactive_statements(&try_statement.body.statements, target, semantics, result);
            for clause in &try_statement.catch_clauses {
                collect_inactive_statements(&clause.body.statements, target, semantics, result);
            }
            if let Some(finally_body) = &try_statement.finally_body {
                collect_inactive_statements(&finally_body.statements, target, semantics, result);
            }
        }
        StatementKind::Variable(_)
        | StatementKind::Return(_)
        | StatementKind::Using(_)
        | StatementKind::Expression(_)
        | StatementKind::Break(_)
        | StatementKind::Continue(_)
        | StatementKind::Empty => {}
    }
}

fn statement_annotations(statement: &Statement) -> Option<&[Annotation]> {
    match &statement.kind {
        StatementKind::Import(declaration) => Some(&declaration.annotations),
        StatementKind::Function(declaration) => Some(&declaration.annotations),
        StatementKind::Class(declaration) => Some(&declaration.annotations),
        StatementKind::Enum(declaration) => Some(&declaration.annotations),
        StatementKind::Interface(declaration) => Some(&declaration.annotations),
        StatementKind::TypeAlias(declaration) => Some(&declaration.annotations),
        StatementKind::Namespace(declaration) => Some(&declaration.annotations),
        StatementKind::Annotation(declaration) => Some(&declaration.annotations),
        StatementKind::Macro(declaration) => Some(&declaration.annotations),
        _ => None,
    }
}

fn collect_inactive_class_member(
    member: &ClassMember,
    target: CompilationTarget,
    semantics: &AnnotationSemantics,
    result: &mut Vec<InactiveCodeSpan>,
) {
    if push_inactive(member.span, &member.annotations, target, semantics, result) {
        return;
    }
    match &member.kind {
        ClassMemberKind::Method(method) => {
            collect_inactive_statements(&method.body.statements, target, semantics, result);
        }
        ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
            if let Some(body) = &accessor.body {
                collect_inactive_statements(&body.statements, target, semantics, result);
            }
        }
        ClassMemberKind::Constructor(constructor) => {
            collect_inactive_statements(&constructor.body.statements, target, semantics, result);
        }
        ClassMemberKind::StaticBlock(block) => {
            collect_inactive_statements(&block.body.statements, target, semantics, result);
        }
        ClassMemberKind::Field(_) | ClassMemberKind::IndexSignature(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{extract_module_doc_comment, find_inactive_target_spans, find_unused_imports};
    use crate::ast::SourceFile;
    use crate::{parse_syntax, Architecture, CompilationTarget, EvaluationPhase, Platform};

    fn parse(source: &str) -> SourceFile {
        parse_syntax(source).unwrap_or_else(|diagnostics| {
            panic!("source should parse: {diagnostics:?}");
        })
    }

    #[test]
    fn extracts_only_module_level_jsdoc() {
        assert_eq!(
            extract_module_doc_comment(
                "#!/usr/bin/env tsp\n  /**\n * Module docs.\n */\n\nexport function run() {}"
            ),
            Some("Module docs.".to_owned())
        );
        assert_eq!(
            extract_module_doc_comment("/** Module docs. */\nimport { value } from \"./value\""),
            Some("Module docs.".to_owned())
        );
        assert_eq!(
            extract_module_doc_comment("/** Declaration docs. */\nexport function run() {}"),
            None
        );
        assert_eq!(
            extract_module_doc_comment("// ordinary comment\n/** docs */"),
            None
        );
        assert_eq!(
            extract_module_doc_comment("//! module comment\nconst value = 1"),
            None
        );
        assert_eq!(
            extract_module_doc_comment("/* ordinary block comment */\n/** docs */"),
            None
        );
    }

    #[test]
    fn finds_unused_import_bindings_and_preserves_alias_spans() {
        let source = r#"
import DefaultValue, { Used, Thing as Alias, Unused } from "./values"
import * as NS from "./namespace"
import "./side-effect"
const value: Alias = NS.Foo
export { Used }
"#;
        let file = parse(source);
        let unused = find_unused_imports(&file);
        assert_eq!(
            unused
                .iter()
                .map(|item| item.name.as_str())
                .collect::<Vec<_>>(),
            ["DefaultValue", "Unused"]
        );
        assert_eq!(
            &source[unused[0].span.start..unused[0].span.end],
            "DefaultValue"
        );
        assert_eq!(&source[unused[1].span.start..unused[1].span.end], "Unused");
    }

    #[test]
    fn reports_inactive_spans_with_condition_annotations() {
        let source = r#"import { Platform, PlatformTarget } from "std"
@Platform(PlatformTarget.Windows)
export function windowsOnly(): void {}
"#;
        let file = parse(source);
        let target = CompilationTarget {
            platform: Platform::Linux,
            architecture: Architecture::ARM64,
            evaluation: EvaluationPhase::Runtime,
        };
        let inactive = find_inactive_target_spans(&file, target);
        assert_eq!(inactive.len(), 1);
        assert_eq!(
            &source[inactive[0].span.start..inactive[0].span.end],
            "@Platform(PlatformTarget.Windows)\nexport function windowsOnly(): void {}"
        );
        assert_eq!(
            inactive[0].reason,
            "code is inactive for target linux/arm64"
        );
    }
}
