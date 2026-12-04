//! Identifier collection for the JavaScript backend.
//!
//! The backend generates internal module-level bindings (for example the
//! `node:process` stdout alias). Those bindings are visible to every function
//! in the generated module, so the only safe way to pick one is to collect
//! every identifier that appears anywhere in the syntax tree and avoid all of
//! them.

use std::collections::BTreeSet;

use tsp::ast::*;

#[derive(Debug, Default)]
pub(crate) struct NameCollector {
    names: BTreeSet<String>,
}

impl NameCollector {
    pub(crate) fn collect(source_file: &SourceFile) -> BTreeSet<String> {
        let mut collector = Self::default();
        collector.source_file(source_file);
        collector.names
    }

    fn identifier(&mut self, identifier: &Identifier) {
        self.names.insert(identifier.name.clone());
    }

    fn identifiers(&mut self, identifiers: &[Identifier]) {
        for identifier in identifiers {
            self.identifier(identifier);
        }
    }

    fn optional_identifier(&mut self, identifier: Option<&Identifier>) {
        if let Some(identifier) = identifier {
            self.identifier(identifier);
        }
    }

    fn entity_name(&mut self, name: &EntityName) {
        self.identifiers(&name.segments);
    }

    fn module_export_name(&mut self, name: &ModuleExportName) {
        if let ModuleExportName::Identifier(identifier) = name {
            self.identifier(identifier);
        }
    }

    fn source_file(&mut self, source_file: &SourceFile) {
        self.statements(&source_file.statements);
    }

    fn statements(&mut self, statements: &[Statement]) {
        for statement in statements {
            self.statement(statement);
        }
    }

    fn statement(&mut self, statement: &Statement) {
        match &statement.kind {
            StatementKind::Import(declaration) => self.import_declaration(declaration),
            StatementKind::Export(declaration) => self.export_declaration(declaration),
            StatementKind::Function(declaration) => self.function_declaration(declaration),
            StatementKind::Class(declaration) => self.class_declaration(declaration),
            StatementKind::Enum(declaration) => self.enum_declaration(declaration),
            StatementKind::Interface(declaration) => self.interface_declaration(declaration),
            StatementKind::TypeAlias(declaration) => self.type_alias_declaration(declaration),
            StatementKind::Namespace(declaration) => self.namespace_declaration(declaration),
            StatementKind::Annotation(declaration) => self.annotation_declaration(declaration),
            StatementKind::Macro(declaration) => self.macro_declaration(declaration),
            StatementKind::DeclareGlobal(declaration) => self.declare_global(declaration),
            StatementKind::Variable(declaration) => self.variable_statement(declaration),
            StatementKind::Return(statement) => self.return_statement(statement),
            StatementKind::If(statement) => self.if_statement(statement),
            StatementKind::While(statement) => {
                self.expression(&statement.condition);
                self.statement(&statement.body);
            }
            StatementKind::DoWhile(statement) => {
                self.statement(&statement.body);
                self.expression(&statement.condition);
            }
            StatementKind::For(statement) => {
                match &statement.initializer {
                    Some(ForInitializer::Variable(variable)) => self.variable_statement(variable),
                    Some(ForInitializer::Expression(expression)) => self.expression(expression),
                    None => {}
                }
                self.optional_expression(statement.condition.as_ref());
                self.optional_expression(statement.update.as_ref());
                self.statement(&statement.body);
            }
            StatementKind::ForIn(statement) => {
                self.for_each_binding(&statement.binding);
                self.expression(&statement.expression);
                self.statement(&statement.body);
            }
            StatementKind::ForOf(statement) => {
                self.for_each_binding(&statement.binding);
                self.expression(&statement.expression);
                self.statement(&statement.body);
            }
            StatementKind::Break(_) | StatementKind::Continue(_) | StatementKind::Empty => {}
            StatementKind::Try(statement) => self.try_statement(statement),
            StatementKind::Using(statement) => self.using_statement(statement),
            StatementKind::Block(block) => self.block(block),
            StatementKind::Expression(statement) => self.expression(&statement.expression),
        }
    }

    fn block(&mut self, block: &BlockStatement) {
        self.statements(&block.statements);
    }

    fn import_declaration(&mut self, declaration: &ImportDeclaration) {
        self.annotations(&declaration.annotations);
        self.optional_identifier(declaration.default_import.as_ref());
        self.optional_identifier(declaration.namespace_import.as_ref());
        for specifier in &declaration.named_imports {
            self.module_export_name(&specifier.imported);
            self.optional_identifier(specifier.local.as_ref());
        }
    }

    fn export_declaration(&mut self, declaration: &ExportDeclaration) {
        match &declaration.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                self.statement(inner);
            }
            ExportKind::DefaultExpression(expression) => self.expression(expression),
            ExportKind::Named {
                specifiers,
                source: _,
                ..
            } => {
                for specifier in specifiers {
                    self.module_export_name(&specifier.local);
                    if let Some(exported) = &specifier.exported {
                        self.module_export_name(exported);
                    }
                }
            }
            ExportKind::All { namespace, .. } => {
                if let Some(namespace) = namespace {
                    self.module_export_name(namespace);
                }
            }
        }
    }

    fn function_declaration(&mut self, declaration: &FunctionDeclaration) {
        self.annotations(&declaration.annotations);
        self.identifier(&declaration.name);
        self.type_parameters(&declaration.type_parameters);
        self.parameters(&declaration.parameters);
        self.optional_type_node(declaration.return_type.as_ref());
        self.block(&declaration.body);
    }

    fn class_declaration(&mut self, declaration: &ClassDeclaration) {
        self.annotations(&declaration.annotations);
        self.identifier(&declaration.name);
        self.type_parameters(&declaration.type_parameters);
        self.optional_class_heritage(declaration.extends.as_ref());
        for implemented in &declaration.implements {
            self.type_node(implemented);
        }
        self.class_members(&declaration.members);
    }

    fn class_expression(&mut self, expression: &ClassExpression) {
        self.optional_identifier(expression.name.as_ref());
        self.type_parameters(&expression.type_parameters);
        self.optional_class_heritage(expression.extends.as_ref());
        for implemented in &expression.implements {
            self.type_node(implemented);
        }
        self.class_members(&expression.members);
    }

    fn optional_class_heritage(&mut self, heritage: Option<&ClassHeritage>) {
        match heritage {
            Some(ClassHeritage::Type(type_node)) => self.type_node(type_node),
            Some(ClassHeritage::Expression(expression)) => self.expression(expression),
            None => {}
        }
    }

    fn class_members(&mut self, members: &[ClassMember]) {
        for member in members {
            self.annotations(&member.annotations);
            match &member.kind {
                ClassMemberKind::Field(field) => {
                    self.member_name(&field.name);
                    self.optional_type_node(field.type_node.as_ref());
                    self.optional_expression(field.initializer.as_ref());
                }
                ClassMemberKind::Method(method) => {
                    self.member_name(&method.name);
                    self.type_parameters(&method.type_parameters);
                    self.parameters(&method.parameters);
                    self.optional_type_node(method.return_type.as_ref());
                    self.block(&method.body);
                }
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                    self.member_name(&accessor.name);
                    self.parameters(&accessor.parameters);
                    self.optional_type_node(accessor.return_type.as_ref());
                    if let Some(body) = &accessor.body {
                        self.block(body);
                    }
                }
                ClassMemberKind::Constructor(constructor) => {
                    self.type_parameters(&constructor.type_parameters);
                    self.parameters(&constructor.parameters);
                    self.block(&constructor.body);
                }
                ClassMemberKind::IndexSignature(signature) => {
                    self.index_signature(signature);
                }
                ClassMemberKind::StaticBlock(block) => self.block(&block.body),
            }
        }
    }

    fn index_signature(&mut self, signature: &IndexSignatureDeclaration) {
        self.identifier(&signature.parameter_name);
        self.type_node(&signature.parameter_type);
        self.type_node(&signature.type_node);
    }

    fn member_name(&mut self, name: &MemberName) {
        match name {
            MemberName::Identifier(identifier) => self.identifier(identifier),
            MemberName::String(_) | MemberName::Number { .. } => {}
            MemberName::Computed(expression) => self.expression(expression),
        }
    }

    fn enum_declaration(&mut self, declaration: &EnumDeclaration) {
        self.annotations(&declaration.annotations);
        self.identifier(&declaration.name);
        self.type_parameters(&declaration.type_parameters);
        for member in &declaration.members {
            self.identifier(&member.name);
            self.optional_type_node(member.member_type.as_ref());
            if let Some(fields) = &member.fields {
                for field in fields {
                    self.identifier(&field.name);
                    self.type_node(&field.type_node);
                }
            }
            self.optional_expression(member.initializer.as_ref());
        }
    }

    fn interface_declaration(&mut self, declaration: &InterfaceDeclaration) {
        self.annotations(&declaration.annotations);
        self.identifier(&declaration.name);
        self.type_parameters(&declaration.type_parameters);
        for extended in &declaration.extends {
            self.type_node(extended);
        }
        for member in &declaration.members {
            self.annotations(&member.annotations);
            match &member.kind {
                InterfaceMemberKind::Field(field) => {
                    self.member_name(&field.name);
                    self.type_node(&field.type_node);
                }
                InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) => {
                    self.interface_method(method);
                }
                InterfaceMemberKind::IndexSignature(signature) => {
                    self.index_signature(signature);
                }
                InterfaceMemberKind::CallSignature(signature)
                | InterfaceMemberKind::ConstructSignature(signature) => {
                    self.interface_call_signature(signature);
                }
                InterfaceMemberKind::Return(return_type) => {
                    self.type_node(&return_type.type_node);
                }
                InterfaceMemberKind::TypeAlias(type_alias) => {
                    self.type_alias_declaration(type_alias);
                }
            }
        }
        if let Some(computation) = &declaration.type_computation {
            self.type_computation_block(computation);
        }
    }

    fn interface_method(&mut self, method: &InterfaceMethodDeclaration) {
        self.member_name(&method.name);
        self.type_parameters(&method.type_parameters);
        self.parameters(&method.parameters);
        self.optional_type_node(method.return_type.as_ref());
        if let Some(body) = &method.body {
            self.block(body);
        }
    }

    fn interface_call_signature(&mut self, signature: &InterfaceCallSignature) {
        self.type_parameters(&signature.type_parameters);
        self.parameters(&signature.parameters);
        self.type_node(&signature.return_type);
    }

    fn type_computation_block(&mut self, block: &TypeComputationBlock) {
        for statement in &block.statements {
            match statement {
                TypeComputationStatement::TypeAlias(type_alias) => {
                    self.type_alias_declaration(type_alias);
                }
                TypeComputationStatement::Return(return_type) => {
                    self.type_node(&return_type.type_node);
                }
                TypeComputationStatement::If(if_statement) => {
                    self.type_node(&if_statement.condition);
                    self.type_computation_block(&if_statement.then_branch);
                    if let Some(else_branch) = &if_statement.else_branch {
                        match else_branch.as_ref() {
                            TypeComputationStatement::Block(block) => {
                                self.type_computation_block(block);
                            }
                            other => {
                                self.type_computation_statement(other);
                            }
                        }
                    }
                }
                TypeComputationStatement::Block(block) => self.type_computation_block(block),
            }
        }
    }

    fn type_computation_statement(&mut self, statement: &TypeComputationStatement) {
        match statement {
            TypeComputationStatement::TypeAlias(type_alias) => {
                self.type_alias_declaration(type_alias);
            }
            TypeComputationStatement::Return(return_type) => {
                self.type_node(&return_type.type_node);
            }
            TypeComputationStatement::If(if_statement) => {
                self.type_node(&if_statement.condition);
                self.type_computation_block(&if_statement.then_branch);
                if let Some(else_branch) = &if_statement.else_branch {
                    self.type_computation_statement(else_branch);
                }
            }
            TypeComputationStatement::Block(block) => self.type_computation_block(block),
        }
    }

    fn type_alias_declaration(&mut self, declaration: &TypeAliasDeclaration) {
        self.annotations(&declaration.annotations);
        self.identifier(&declaration.name);
        self.type_parameters(&declaration.type_parameters);
        self.type_node(&declaration.type_node);
    }

    fn namespace_declaration(&mut self, declaration: &NamespaceDeclaration) {
        self.annotations(&declaration.annotations);
        self.entity_name(&declaration.name);
        self.statements(&declaration.body);
    }

    fn annotation_declaration(&mut self, declaration: &AnnotationDeclaration) {
        self.annotations(&declaration.annotations);
        self.identifier(&declaration.name);
        if let Some(constructor) = &declaration.constructor {
            self.annotation_constructor(constructor);
        }
    }

    fn annotation_constructor(&mut self, constructor: &AnnotationConstructorDeclaration) {
        self.parameters(&constructor.parameters);
        self.block(&constructor.body);
    }

    fn macro_declaration(&mut self, declaration: &MacroDeclaration) {
        self.annotations(&declaration.annotations);
        self.identifier(&declaration.name);
        self.type_parameters(&declaration.type_parameters);
        self.parameters(&declaration.parameters);
        self.optional_type_node(declaration.return_type.as_ref());
        self.block(&declaration.body);
    }

    fn declare_global(&mut self, declaration: &DeclareGlobalDeclaration) {
        self.statements(&declaration.body);
    }

    fn variable_statement(&mut self, statement: &VariableStatement) {
        for declarator in &statement.declarations {
            self.binding_pattern(&declarator.pattern);
            self.optional_type_node(declarator.type_node.as_ref());
            self.optional_expression(declarator.initializer.as_ref());
        }
    }

    fn return_statement(&mut self, statement: &ReturnStatement) {
        self.optional_expression(statement.argument.as_ref());
    }

    fn if_statement(&mut self, statement: &IfStatement) {
        self.expression(&statement.condition);
        self.statement(&statement.then_branch);
        if let Some(else_branch) = &statement.else_branch {
            self.statement(else_branch);
        }
    }

    fn for_each_binding(&mut self, binding: &ForEachBinding) {
        match binding {
            ForEachBinding::Variable(variable) => self.variable_statement(variable),
            ForEachBinding::Expression(expression) => self.expression(expression),
        }
    }

    fn try_statement(&mut self, statement: &TryStatement) {
        self.block(&statement.body);
        for clause in &statement.catch_clauses {
            self.catch_clause(clause);
        }
        if let Some(finally_body) = &statement.finally_body {
            self.block(finally_body);
        }
    }

    fn catch_clause(&mut self, clause: &CatchClause) {
        if let Some(parameter) = &clause.parameter {
            self.identifier(&parameter.name);
            self.optional_type_node(parameter.type_node.as_ref());
            if let Some(pattern) = &parameter.pattern {
                self.pattern(pattern);
            }
            self.optional_expression(parameter.guard.as_ref());
        }
        self.block(&clause.body);
    }

    fn using_statement(&mut self, statement: &UsingStatement) {
        for declarator in &statement.declarations {
            self.identifier(&declarator.name);
            self.optional_type_node(declarator.type_node.as_ref());
            self.expression(&declarator.initializer);
        }
    }

    fn parameters(&mut self, parameters: &[Parameter]) {
        for parameter in parameters {
            self.annotations(&parameter.annotations);
            self.binding_pattern(&parameter.pattern);
            self.optional_type_node(parameter.type_node.as_ref());
            self.optional_expression(parameter.default_value.as_ref());
        }
    }

    fn binding_pattern(&mut self, pattern: &BindingPattern) {
        match pattern {
            BindingPattern::Identifier(identifier) => self.identifier(identifier),
            BindingPattern::Array(array) => self.array_binding_pattern(array),
        }
    }

    fn array_binding_pattern(&mut self, pattern: &ArrayBindingPattern) {
        for element in &pattern.elements {
            match element {
                ArrayBindingElement::Binding {
                    pattern,
                    default_value,
                    ..
                } => {
                    self.binding_pattern(pattern);
                    self.optional_expression(default_value.as_ref());
                }
                ArrayBindingElement::Hole(_) => {}
                ArrayBindingElement::Rest(rest) => self.binding_pattern(&rest.pattern),
            }
        }
    }

    fn type_parameters(&mut self, parameters: &[TypeParameter]) {
        for parameter in parameters {
            self.identifier(&parameter.name);
            self.optional_type_node(parameter.constraint.as_ref());
            self.optional_type_node(parameter.default.as_ref());
        }
    }

    fn annotations(&mut self, annotations: &[Annotation]) {
        for annotation in annotations {
            self.annotation(annotation);
        }
    }

    fn annotation(&mut self, annotation: &Annotation) {
        self.entity_name(&annotation.name);
        for argument in &annotation.arguments {
            match argument {
                AnnotationArgument::Expression(expression) => self.expression(expression),
                AnnotationArgument::Type(type_node) => self.type_node(type_node),
                AnnotationArgument::Spread(spread) => self.spread_element(spread),
            }
        }
    }

    fn spread_element(&mut self, spread: &SpreadElement) {
        self.expression(&spread.argument);
    }

    fn optional_expression(&mut self, expression: Option<&Expression>) {
        if let Some(expression) = expression {
            self.expression(expression);
        }
    }

    fn expression(&mut self, expression: &Expression) {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => self.identifier(identifier),
            ExpressionKind::NumberLiteral(_)
            | ExpressionKind::BigIntLiteral(_)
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
                        ArrayElement::Spread(spread) => self.spread_element(spread),
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner) => self.expression(inner),
            ExpressionKind::Unary { operand, .. } => self.expression(operand),
            ExpressionKind::Update { operand, .. } => self.expression(operand),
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
            } => {
                self.expression(callee);
                for type_argument in type_arguments {
                    self.type_node(type_argument);
                }
                self.call_arguments(arguments);
                if let Some(closure) = trailing_closure {
                    self.arrow_function(closure);
                }
            }
            ExpressionKind::Member {
                object, property, ..
            } => {
                self.expression(object);
                self.identifier(property);
            }
            ExpressionKind::Index { object, index, .. } => {
                self.expression(object);
                self.expression(index);
            }
            ExpressionKind::New {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
            } => {
                self.expression(callee);
                for type_argument in type_arguments {
                    self.type_node(type_argument);
                }
                self.call_arguments(arguments);
                if let Some(closure) = trailing_closure {
                    self.arrow_function(closure);
                }
            }
            ExpressionKind::Await(inner) => self.expression(inner),
            ExpressionKind::Yield(yield_expression) => {
                self.optional_expression(yield_expression.argument.as_deref());
            }
            ExpressionKind::Arrow(arrow) => self.arrow_function(arrow),
            ExpressionKind::Function(function) => {
                self.type_parameters(&function.type_parameters);
                self.parameters(&function.parameters);
                self.optional_type_node(function.return_type.as_ref());
                self.block(&function.body);
            }
            ExpressionKind::Class(class) => self.class_expression(class),
            ExpressionKind::Import(import) => self.expression(&import.argument),
            ExpressionKind::As {
                expression,
                type_node,
            } => {
                self.expression(expression);
                self.type_node(type_node);
            }
            ExpressionKind::Match(match_expression) => self.match_expression(match_expression),
            ExpressionKind::Template(template) => self.template_literal(template),
            ExpressionKind::Quote(quote) => self.quote_expression(quote),
            ExpressionKind::Annotation(annotation) => self.annotation(annotation),
        }
    }

    fn call_arguments(&mut self, arguments: &[CallArgument]) {
        for argument in arguments {
            match argument {
                CallArgument::Expression(expression) => self.expression(expression),
                CallArgument::Spread(spread) => self.spread_element(spread),
            }
        }
    }

    fn arrow_function(&mut self, arrow: &ArrowFunctionExpression) {
        self.type_parameters(&arrow.type_parameters);
        self.parameters(&arrow.parameters);
        self.optional_type_node(arrow.return_type.as_ref());
        match &arrow.body {
            ArrowFunctionBody::Block(block) => self.block(block),
            ArrowFunctionBody::Expression(expression) => self.expression(expression),
        }
    }

    fn match_expression(&mut self, expression: &MatchExpression) {
        self.expression(&expression.subject);
        for arm in &expression.arms {
            self.pattern(&arm.pattern);
            self.optional_expression(arm.guard.as_ref());
            match &arm.body {
                MatchArmBody::Expression(expression) => self.expression(expression),
                MatchArmBody::Block(block) => self.block(block),
            }
        }
    }

    fn template_literal(&mut self, template: &TemplateLiteral) {
        for expression in &template.expressions {
            self.expression(expression);
        }
    }

    fn quote_expression(&mut self, quote: &QuoteExpression) {
        self.quote_body(&quote.body);
    }

    fn quote_body(&mut self, body: &QuoteBody) {
        for item in &body.items {
            if let QuoteItem::Interpolation(interpolation) = item {
                self.expression(&interpolation.expression);
            }
        }
        if let Some(node) = &body.node {
            self.quote_node(node);
        }
    }

    fn quote_node(&mut self, node: &QuoteNode) {
        match node {
            QuoteNode::SourceFile(source_file) => self.source_file(source_file),
            QuoteNode::Type(type_node) => self.type_node(type_node),
            QuoteNode::Statement(statement) => self.statement(statement),
            QuoteNode::Expression(expression) => self.expression(expression),
            QuoteNode::Pattern(pattern) => self.pattern(pattern),
            QuoteNode::Identifier(identifier) => self.identifier(identifier),
            QuoteNode::Annotation(annotation) => self.annotation(annotation),
        }
    }

    fn pattern(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Wildcard | PatternKind::Hole | PatternKind::Literal(_) => {}
            PatternKind::Binding(identifier) | PatternKind::SpecialConstant(identifier) => {
                self.identifier(identifier);
            }
            PatternKind::Type { binding, type_node } => {
                self.optional_identifier(binding.as_ref());
                self.type_node(type_node);
            }
            PatternKind::Or(patterns) => {
                for nested in patterns {
                    self.pattern(nested);
                }
            }
            PatternKind::Array(array) => {
                for element in &array.elements {
                    self.pattern(element);
                }
            }
            PatternKind::Enum {
                name,
                member,
                payload,
            } => {
                self.entity_name(name);
                self.identifier(member);
                if let Some(payload) = payload {
                    for nested in payload {
                        self.pattern(nested);
                    }
                }
            }
            PatternKind::Rest(inner) => self.pattern(inner),
        }
    }

    fn optional_type_node(&mut self, type_node: Option<&TypeNode>) {
        if let Some(type_node) = type_node {
            self.type_node(type_node);
        }
    }

    fn type_node(&mut self, type_node: &TypeNode) {
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                self.identifier(name);
                for argument in arguments {
                    self.type_node(argument);
                }
            }
            TypeNodeKind::Qualified { name, arguments } => {
                self.entity_name(name);
                for argument in arguments {
                    self.type_node(argument);
                }
            }
            TypeNodeKind::Infer { name, constraint } => {
                self.identifier(name);
                self.optional_type_node(constraint.as_deref());
            }
            TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) => {}
            TypeNodeKind::TypeQuery(query) => self.type_query(query),
            TypeNodeKind::Array(inner)
            | TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => self.type_node(inner),
            TypeNodeKind::IndexedAccess {
                object_type,
                index_type,
            } => {
                self.type_node(object_type);
                self.type_node(index_type);
            }
            TypeNodeKind::Tuple(elements) => {
                for element in elements {
                    self.type_node(element);
                }
            }
            TypeNodeKind::NamedTupleElement {
                name, type_node, ..
            } => {
                self.identifier(name);
                self.type_node(type_node);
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
                self.type_node(true_type);
                self.type_node(false_type);
            }
            TypeNodeKind::Comparison { left, right, .. } => {
                self.type_node(left);
                self.type_node(right);
            }
            TypeNodeKind::Object(object) => {
                for member in &object.members {
                    self.type_member(member);
                }
            }
            TypeNodeKind::Mapped(mapped) => self.type_mapped(mapped),
            TypeNodeKind::TemplateLiteral(template) => {
                for type_node in &template.types {
                    self.type_node(type_node);
                }
            }
            TypeNodeKind::Match(match_expression) => {
                self.type_node(&match_expression.subject);
                for arm in &match_expression.arms {
                    self.type_node(&arm.pattern);
                    self.optional_type_node(arm.guard.as_ref());
                    match &arm.body {
                        TypeMatchArmBody::Type(type_node) => self.type_node(type_node),
                        TypeMatchArmBody::Block(block) => {
                            for statement in &block.statements {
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
                }
            }
        }
    }

    fn type_query(&mut self, query: &TypeQuery) {
        if let TypeQueryOperand::EntityName(name) = &query.operand {
            self.entity_name(name);
        }
    }

    fn type_function(&mut self, function: &TypeFunction) {
        self.type_parameters(&function.type_parameters);
        for parameter in &function.parameters {
            self.optional_identifier(parameter.name.as_ref());
            self.type_node(&parameter.type_node);
        }
        self.type_node(&function.type_node);
    }

    fn type_mapped(&mut self, mapped: &TypeMapped) {
        self.identifier(&mapped.type_parameter);
        self.type_node(&mapped.constraint);
        self.optional_type_node(mapped.name_type.as_deref());
        self.type_node(&mapped.value_type);
    }

    fn type_member(&mut self, member: &TypeMember) {
        match &member.kind {
            TypeMemberKind::Property(property) => {
                self.type_member_name(&property.name);
                self.type_node(&property.type_node);
            }
            TypeMemberKind::Method(method)
            | TypeMemberKind::Getter(method)
            | TypeMemberKind::Setter(method) => self.type_method_signature(method),
            TypeMemberKind::IndexSignature(signature) => self.index_signature(signature),
            TypeMemberKind::CallSignature(function)
            | TypeMemberKind::ConstructSignature(function) => self.type_function(function),
        }
    }

    fn type_member_name(&mut self, name: &TypeMemberName) {
        if let TypeMemberName::Identifier(identifier) = name {
            self.identifier(identifier);
        }
    }

    fn type_method_signature(&mut self, method: &TypeMethodSignature) {
        self.type_member_name(&method.name);
        self.type_parameters(&method.type_parameters);
        for parameter in &method.parameters {
            self.optional_identifier(parameter.name.as_ref());
            self.type_node(&parameter.type_node);
        }
        self.optional_type_node(method.return_type.as_ref());
    }
}
