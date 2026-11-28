use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::span::Span;
use std::collections::{HashMap, HashSet};

const META_ANNOTATIONS: [&str; 4] = ["Target", "Retention", "Repeatable", "Inherited"];
const BUILTIN_ANNOTATIONS: [&str; 5] = [
    "Target",
    "Retention",
    "Repeatable",
    "Inherited",
    "Transparent",
];
const BUILTIN_CONDITIONAL_ANNOTATIONS: [&str; 3] = ["Evaluation", "Platform", "Architecture"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(clippy::enum_variant_names)]
enum AnnotationTarget {
    ClassDeclaration,
    ClassMethodDeclaration,
    ClassMethodParameterDeclaration,
    ClassGetterDeclaration,
    ClassSetterDeclaration,
    ClassFieldDeclaration,
    InterfaceDeclaration,
    InterfaceMethodDeclaration,
    InterfaceMethodParameterDeclaration,
    InterfaceGetterDeclaration,
    InterfaceSetterDeclaration,
    InterfaceFieldDeclaration,
    EnumDeclaration,
    FunctionDeclaration,
    FunctionParameterDeclaration,
}

impl AnnotationTarget {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "ClassDeclaration" => Self::ClassDeclaration,
            "ClassMethodDeclaration" => Self::ClassMethodDeclaration,
            "ClassMethodParameterDeclaration" => Self::ClassMethodParameterDeclaration,
            "ClassGetterDeclaration" => Self::ClassGetterDeclaration,
            "ClassSetterDeclaration" => Self::ClassSetterDeclaration,
            "ClassFieldDeclaration" => Self::ClassFieldDeclaration,
            "InterfaceDeclaration" => Self::InterfaceDeclaration,
            "InterfaceMethodDeclaration" => Self::InterfaceMethodDeclaration,
            "InterfaceMethodParameterDeclaration" => Self::InterfaceMethodParameterDeclaration,
            "InterfaceGetterDeclaration" => Self::InterfaceGetterDeclaration,
            "InterfaceSetterDeclaration" => Self::InterfaceSetterDeclaration,
            "InterfaceFieldDeclaration" => Self::InterfaceFieldDeclaration,
            "EnumDeclaration" => Self::EnumDeclaration,
            "FunctionDeclaration" => Self::FunctionDeclaration,
            "FunctionParameterDeclaration" => Self::FunctionParameterDeclaration,
            _ => return None,
        })
    }

    fn description(self) -> &'static str {
        match self {
            Self::ClassDeclaration => "class declaration",
            Self::ClassMethodDeclaration => "class method declaration",
            Self::ClassMethodParameterDeclaration => "class method parameter declaration",
            Self::ClassGetterDeclaration => "class getter declaration",
            Self::ClassSetterDeclaration => "class setter declaration",
            Self::ClassFieldDeclaration => "class field declaration",
            Self::InterfaceDeclaration => "interface declaration",
            Self::InterfaceMethodDeclaration => "interface method declaration",
            Self::InterfaceMethodParameterDeclaration => "interface method parameter declaration",
            Self::InterfaceGetterDeclaration => "interface getter declaration",
            Self::InterfaceSetterDeclaration => "interface setter declaration",
            Self::InterfaceFieldDeclaration => "interface field declaration",
            Self::EnumDeclaration => "enum declaration",
            Self::FunctionDeclaration => "function declaration",
            Self::FunctionParameterDeclaration => "function parameter declaration",
        }
    }
}

#[derive(Debug, Clone)]
struct UserAnnotationRule {
    targets: Option<HashSet<AnnotationTarget>>,
    repeatable: bool,
    required_parameters: usize,
    maximum_parameters: Option<usize>,
}

pub(crate) struct AnnotationValidation {
    pub diagnostics: Vec<Diagnostic>,
    pub shadowed_builtins: HashSet<String>,
}

pub(crate) fn validate(source_file: &SourceFile) -> AnnotationValidation {
    let shadowed_builtins = collect_local_annotation_names(&source_file.statements);
    let local_macro_names = collect_local_macro_names(&source_file.statements);
    let rules = collect_rules(&source_file.statements, &shadowed_builtins);
    let mut validator = AnnotationValidator {
        rules: &rules,
        shadowed_builtins: &shadowed_builtins,
        local_macro_names: &local_macro_names,
        diagnostics: Vec::new(),
    };
    validator.check_statements(&source_file.statements);
    AnnotationValidation {
        diagnostics: validator.diagnostics,
        shadowed_builtins,
    }
}

fn collect_local_macro_names(statements: &[Statement]) -> HashSet<String> {
    let mut names = HashSet::new();
    for statement in statements {
        collect_local_macro_names_from_statement(statement, &mut names);
    }
    names
}

fn collect_local_macro_names_from_statement(statement: &Statement, names: &mut HashSet<String>) {
    if let StatementKind::Macro(macro_declaration) = &statement.kind {
        names.insert(macro_declaration.name.name.clone());
    }
    for child in statement_child_statements(statement) {
        collect_local_macro_names_from_statement(child, names);
    }
}

fn collect_local_annotation_names(statements: &[Statement]) -> HashSet<String> {
    let mut names = HashSet::new();
    for statement in statements {
        collect_local_names_from_statement(statement, &mut names);
    }
    names
}

fn collect_local_names_from_statement(statement: &Statement, names: &mut HashSet<String>) {
    match &statement.kind {
        StatementKind::Annotation(annotation) => {
            names.insert(annotation.name.name.clone());
        }
        StatementKind::Macro(macro_declaration) => {
            names.insert(macro_declaration.name.name.clone());
        }
        _ => {}
    }
    for child in statement_child_statements(statement) {
        collect_local_names_from_statement(child, names);
    }
}

fn collect_rules(
    statements: &[Statement],
    shadowed_builtins: &HashSet<String>,
) -> HashMap<String, UserAnnotationRule> {
    let mut rules = HashMap::new();
    for statement in statements {
        collect_rules_from_statement(statement, shadowed_builtins, &mut rules);
    }
    rules
}

fn collect_rules_from_statement(
    statement: &Statement,
    shadowed_builtins: &HashSet<String>,
    rules: &mut HashMap<String, UserAnnotationRule>,
) {
    if let StatementKind::Annotation(annotation) = &statement.kind {
        let mut targets = None;
        let mut repeatable = false;
        for meta in &annotation.annotations {
            let Some(name) = simple_annotation_name(meta) else {
                continue;
            };
            if shadowed_builtins.contains(name) {
                continue;
            }
            match name {
                "Target" => {
                    let mut union = HashSet::new();
                    let mut valid = !meta.arguments.is_empty();
                    for argument in &meta.arguments {
                        let AnnotationArgument::Expression(expression) = argument else {
                            valid = false;
                            continue;
                        };
                        let Some(target_name) = annotation_target_value(expression) else {
                            valid = false;
                            continue;
                        };
                        let Some(target) = AnnotationTarget::from_name(target_name) else {
                            valid = false;
                            continue;
                        };
                        union.insert(target);
                    }
                    if valid {
                        targets.get_or_insert_with(HashSet::new).extend(union);
                    }
                }
                "Repeatable" => repeatable = true,
                _ => {}
            }
        }

        rules.insert(
            annotation.name.name.clone(),
            UserAnnotationRule {
                targets,
                repeatable,
                required_parameters: annotation.constructor.as_ref().map_or(0, |constructor| {
                    constructor
                        .parameters
                        .iter()
                        .filter(|parameter| {
                            !parameter.optional
                                && !parameter.is_rest
                                && parameter.default_value.is_none()
                        })
                        .count()
                }),
                maximum_parameters: match &annotation.constructor {
                    Some(constructor)
                        if constructor
                            .parameters
                            .iter()
                            .any(|parameter| parameter.is_rest) =>
                    {
                        None
                    }
                    Some(constructor) => Some(constructor.parameters.len()),
                    None => Some(0),
                },
            },
        );
    }
    for child in statement_child_statements(statement) {
        collect_rules_from_statement(child, shadowed_builtins, rules);
    }
}

struct AnnotationValidator<'a> {
    rules: &'a HashMap<String, UserAnnotationRule>,
    shadowed_builtins: &'a HashSet<String>,
    local_macro_names: &'a HashSet<String>,
    diagnostics: Vec<Diagnostic>,
}

impl AnnotationValidator<'_> {
    fn error(&mut self, span: Span, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error(span, message));
    }

    fn check_statements(&mut self, statements: &[Statement]) {
        for statement in statements {
            self.check_statement(statement);
        }
    }

    fn check_statement(&mut self, statement: &Statement) {
        match &statement.kind {
            StatementKind::Import(import) => {
                self.check_import_annotations(&import.annotations);
            }
            StatementKind::Export(export) => {
                if let ExportKind::DefaultExpression(expression) = &export.kind {
                    self.check_expression(expression);
                }
            }
            StatementKind::Function(function) => {
                self.check_annotations(
                    Some(AnnotationTarget::FunctionDeclaration),
                    true,
                    &function.annotations,
                );
                self.check_parameters(
                    &function.parameters,
                    Some(AnnotationTarget::FunctionParameterDeclaration),
                );
            }
            StatementKind::Class(class) => {
                self.check_annotations(
                    Some(AnnotationTarget::ClassDeclaration),
                    false,
                    &class.annotations,
                );
                self.check_class_members(&class.members);
                if let Some(ClassHeritage::Expression(expression)) = &class.extends {
                    self.check_expression(expression);
                }
            }
            StatementKind::Enum(enum_declaration) => {
                self.check_annotations(
                    Some(AnnotationTarget::EnumDeclaration),
                    false,
                    &enum_declaration.annotations,
                );
                for member in &enum_declaration.members {
                    if let Some(initializer) = &member.initializer {
                        self.check_expression(initializer);
                    }
                }
            }
            StatementKind::Interface(interface) => {
                self.check_annotations(
                    Some(AnnotationTarget::InterfaceDeclaration),
                    false,
                    &interface.annotations,
                );
                self.check_interface_members(&interface.members);
            }
            StatementKind::TypeAlias(type_alias) => {
                self.check_annotations(None, false, &type_alias.annotations);
            }
            StatementKind::Namespace(namespace) => {
                self.check_annotations(None, false, &namespace.annotations);
            }
            StatementKind::Annotation(annotation) => {
                self.check_annotation_declaration(annotation);
            }
            StatementKind::Macro(macro_declaration) => {
                self.check_macro_annotations(&macro_declaration.annotations);
                self.check_parameters(&macro_declaration.parameters, None);
            }
            StatementKind::DeclareGlobal(_)
            | StatementKind::Break(_)
            | StatementKind::Continue(_)
            | StatementKind::Empty => {}
            StatementKind::Variable(variable) => {
                for declaration in &variable.declarations {
                    if let Some(initializer) = &declaration.initializer {
                        self.check_expression(initializer);
                    }
                }
            }
            StatementKind::Return(return_statement) => {
                if let Some(argument) = &return_statement.argument {
                    self.check_expression(argument);
                }
            }
            StatementKind::If(if_statement) => {
                self.check_expression(&if_statement.condition);
            }
            StatementKind::While(while_statement) => {
                self.check_expression(&while_statement.condition);
            }
            StatementKind::DoWhile(do_while_statement) => {
                self.check_expression(&do_while_statement.condition);
            }
            StatementKind::For(for_statement) => {
                if let Some(initializer) = &for_statement.initializer {
                    match initializer {
                        ForInitializer::Variable(variable) => {
                            for declaration in &variable.declarations {
                                if let Some(initializer) = &declaration.initializer {
                                    self.check_expression(initializer);
                                }
                            }
                        }
                        ForInitializer::Expression(expression) => {
                            self.check_expression(expression);
                        }
                    }
                }
                if let Some(condition) = &for_statement.condition {
                    self.check_expression(condition);
                }
                if let Some(update) = &for_statement.update {
                    self.check_expression(update);
                }
            }
            StatementKind::ForIn(for_in_statement) => {
                self.check_for_each_binding(&for_in_statement.binding);
                self.check_expression(&for_in_statement.expression);
            }
            StatementKind::ForOf(for_of_statement) => {
                self.check_for_each_binding(&for_of_statement.binding);
                self.check_expression(&for_of_statement.expression);
            }
            StatementKind::Try(try_statement) => {
                for clause in &try_statement.catch_clauses {
                    if let Some(parameter) = &clause.parameter {
                        if let Some(guard) = &parameter.guard {
                            self.check_expression(guard);
                        }
                    }
                }
            }
            StatementKind::Using(using_statement) => {
                for declaration in &using_statement.declarations {
                    self.check_expression(&declaration.initializer);
                }
            }
            StatementKind::Block(_) => {}
            StatementKind::Expression(expression_statement) => {
                self.check_expression(&expression_statement.expression);
            }
        }

        for child in statement_child_statements(statement) {
            self.check_statement(child);
        }
    }

    fn check_for_each_binding(&mut self, binding: &ForEachBinding) {
        match binding {
            ForEachBinding::Variable(variable) => {
                for declaration in &variable.declarations {
                    if let Some(initializer) = &declaration.initializer {
                        self.check_expression(initializer);
                    }
                }
            }
            ForEachBinding::Expression(expression) => self.check_expression(expression),
        }
    }

    fn check_expression(&mut self, expression: &Expression) {
        match &expression.kind {
            ExpressionKind::Identifier(_)
            | ExpressionKind::NumberLiteral(_)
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
                        ArrayElement::Expression(expression) => self.check_expression(expression),
                        ArrayElement::Spread(spread) => self.check_expression(&spread.argument),
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner)
            | ExpressionKind::Unary { operand: inner, .. }
            | ExpressionKind::Update { operand: inner, .. }
            | ExpressionKind::Await(inner) => self.check_expression(inner),
            ExpressionKind::Binary { left, right, .. } => {
                self.check_expression(left);
                self.check_expression(right);
            }
            ExpressionKind::InstanceOf { value, .. } => self.check_expression(value),
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.check_expression(condition);
                self.check_expression(when_true);
                self.check_expression(when_false);
            }
            ExpressionKind::Assignment { target, value, .. } => {
                self.check_expression(target);
                self.check_expression(value);
            }
            ExpressionKind::Call {
                callee,
                arguments,
                trailing_closure,
                ..
            }
            | ExpressionKind::New {
                callee,
                arguments,
                trailing_closure,
                ..
            } => {
                self.check_expression(callee);
                for argument in arguments {
                    match argument {
                        CallArgument::Expression(expression) => self.check_expression(expression),
                        CallArgument::Spread(spread) => self.check_expression(&spread.argument),
                    }
                }
                if let Some(closure) = trailing_closure {
                    self.check_arrow_function(closure);
                }
            }
            ExpressionKind::Member { object, .. } => self.check_expression(object),
            ExpressionKind::Index { object, index, .. } => {
                self.check_expression(object);
                self.check_expression(index);
            }
            ExpressionKind::Yield(yield_expression) => {
                if let Some(argument) = &yield_expression.argument {
                    self.check_expression(argument);
                }
            }
            ExpressionKind::Arrow(arrow) => self.check_arrow_function(arrow),
            ExpressionKind::Function(function) => {
                self.check_parameters(&function.parameters, None);
                self.check_statements(&function.body.statements);
            }
            ExpressionKind::Class(class) => {
                if let Some(ClassHeritage::Expression(expression)) = &class.extends {
                    self.check_expression(expression);
                }
                self.check_class_members(&class.members);
                self.check_class_expression_bodies(&class.members);
            }
            ExpressionKind::Import(import) => self.check_expression(&import.argument),
            ExpressionKind::As {
                expression: inner, ..
            } => self.check_expression(inner),
            ExpressionKind::Match(match_expression) => {
                self.check_expression(&match_expression.subject);
                for arm in &match_expression.arms {
                    if let Some(guard) = &arm.guard {
                        self.check_expression(guard);
                    }
                    match &arm.body {
                        MatchArmBody::Expression(expression) => self.check_expression(expression),
                        MatchArmBody::Block(block) => self.check_statements(&block.statements),
                    }
                }
            }
            ExpressionKind::Template(template) => {
                for expression in &template.expressions {
                    self.check_expression(expression);
                }
            }
            ExpressionKind::Quote(quote) => {
                for item in &quote.body.items {
                    if let QuoteItem::Interpolation(interpolation) = item {
                        self.check_expression(&interpolation.expression);
                    }
                }
            }
            ExpressionKind::Annotation(annotation) => {
                for argument in &annotation.arguments {
                    match argument {
                        AnnotationArgument::Expression(expression) => {
                            self.check_expression(expression)
                        }
                        AnnotationArgument::Spread(spread) => {
                            self.check_expression(&spread.argument)
                        }
                        AnnotationArgument::Type(_) => {}
                    }
                }
            }
        }
    }

    fn check_arrow_function(&mut self, arrow: &ArrowFunctionExpression) {
        self.check_parameters(&arrow.parameters, None);
        match &arrow.body {
            ArrowFunctionBody::Expression(expression) => self.check_expression(expression),
            ArrowFunctionBody::Block(block) => self.check_statements(&block.statements),
        }
    }

    fn check_class_expression_bodies(&mut self, members: &[ClassMember]) {
        for member in members {
            match &member.kind {
                ClassMemberKind::Method(method) => {
                    self.check_statements(&method.body.statements);
                }
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                    if let Some(body) = &accessor.body {
                        self.check_statements(&body.statements);
                    }
                }
                ClassMemberKind::Constructor(constructor) => {
                    self.check_statements(&constructor.body.statements);
                }
                ClassMemberKind::StaticBlock(block) => {
                    self.check_statements(&block.body.statements);
                }
                ClassMemberKind::Field(_) | ClassMemberKind::IndexSignature(_) => {}
            }
        }
    }

    fn check_class_members(&mut self, members: &[ClassMember]) {
        for member in members {
            match &member.kind {
                ClassMemberKind::Field(field) => {
                    self.check_annotations(
                        Some(AnnotationTarget::ClassFieldDeclaration),
                        false,
                        &member.annotations,
                    );
                    if let Some(initializer) = &field.initializer {
                        self.check_expression(initializer);
                    }
                }
                ClassMemberKind::Method(method) => {
                    self.check_annotations(
                        Some(AnnotationTarget::ClassMethodDeclaration),
                        true,
                        &member.annotations,
                    );
                    self.check_parameters(
                        &method.parameters,
                        Some(AnnotationTarget::ClassMethodParameterDeclaration),
                    );
                }
                ClassMemberKind::Getter(accessor) => {
                    self.check_annotations(
                        Some(AnnotationTarget::ClassGetterDeclaration),
                        true,
                        &member.annotations,
                    );
                    self.check_parameters(&accessor.parameters, None);
                }
                ClassMemberKind::Setter(accessor) => {
                    self.check_annotations(
                        Some(AnnotationTarget::ClassSetterDeclaration),
                        true,
                        &member.annotations,
                    );
                    self.check_parameters(&accessor.parameters, None);
                }
                ClassMemberKind::Constructor(constructor) => {
                    self.check_annotations(None, true, &member.annotations);
                    self.check_parameters(&constructor.parameters, None);
                }
                ClassMemberKind::IndexSignature(_) | ClassMemberKind::StaticBlock(_) => {
                    self.check_annotations(None, false, &member.annotations);
                }
            }
        }
    }

    fn check_interface_members(&mut self, members: &[InterfaceMember]) {
        for member in members {
            match &member.kind {
                InterfaceMemberKind::Field(_) => {
                    self.check_annotations(
                        Some(AnnotationTarget::InterfaceFieldDeclaration),
                        false,
                        &member.annotations,
                    );
                }
                InterfaceMemberKind::Method(method) => {
                    self.check_annotations(
                        Some(AnnotationTarget::InterfaceMethodDeclaration),
                        true,
                        &member.annotations,
                    );
                    self.check_parameters(
                        &method.parameters,
                        Some(AnnotationTarget::InterfaceMethodParameterDeclaration),
                    );
                }
                InterfaceMemberKind::Getter(method) => {
                    self.check_annotations(
                        Some(AnnotationTarget::InterfaceGetterDeclaration),
                        true,
                        &member.annotations,
                    );
                    self.check_parameters(&method.parameters, None);
                }
                InterfaceMemberKind::Setter(method) => {
                    self.check_annotations(
                        Some(AnnotationTarget::InterfaceSetterDeclaration),
                        true,
                        &member.annotations,
                    );
                    self.check_parameters(&method.parameters, None);
                }
                InterfaceMemberKind::CallSignature(signature)
                | InterfaceMemberKind::ConstructSignature(signature) => {
                    self.check_annotations(None, true, &member.annotations);
                    self.check_parameters(&signature.parameters, None);
                }
                InterfaceMemberKind::Return(_) => {
                    self.check_annotations(None, false, &member.annotations);
                }
                InterfaceMemberKind::TypeAlias(type_alias) => {
                    self.check_annotations(None, false, &type_alias.annotations);
                }
                InterfaceMemberKind::IndexSignature(_) => {
                    self.check_annotations(None, false, &member.annotations);
                }
            }
        }
    }

    fn check_parameters(&mut self, parameters: &[Parameter], target: Option<AnnotationTarget>) {
        for parameter in parameters {
            self.check_annotations(target, false, &parameter.annotations);
            if let Some(default_value) = &parameter.default_value {
                self.check_expression(default_value);
            }
        }
    }

    fn check_annotation_declaration(&mut self, declaration: &AnnotationDeclaration) {
        let mut meta_counts: HashMap<&str, usize> = HashMap::new();
        for annotation in &declaration.annotations {
            let Some(name) = simple_annotation_name(annotation) else {
                self.error(
                    annotation.span,
                    "annotation declarations may only use unqualified built-in meta-annotations",
                );
                continue;
            };
            if self.shadowed_builtins.contains(name) || self.rules.contains_key(name) {
                self.error(
                    annotation.span,
                    "ordinary user annotations cannot decorate annotation declarations",
                );
                continue;
            }
            if !META_ANNOTATIONS.contains(&name) {
                self.error(
                    annotation.span,
                    "annotation declarations may only use built-in meta-annotations",
                );
                continue;
            }
            if name == "Target" {
                self.validate_target_meta_arguments(annotation);
            } else {
                let count = meta_counts.entry(name).or_insert(0);
                *count += 1;
                if *count > 1 {
                    self.error(
                        annotation.span,
                        format!("built-in meta-annotation `@{name}` is not repeatable"),
                    );
                }
            }
            match name {
                "Retention" => self.validate_retention_meta_arguments(annotation),
                "Repeatable" | "Inherited" if !annotation.arguments.is_empty() => {
                    self.error(
                        annotation.span,
                        format!("`@{name}` does not accept arguments"),
                    );
                }
                _ => {}
            }
        }
        if let Some(constructor) = &declaration.constructor {
            self.check_parameters(&constructor.parameters, None);
        }
    }

    fn validate_retention_meta_arguments(&mut self, annotation: &Annotation) {
        if annotation.arguments.len() != 1 {
            self.error(
                annotation.span,
                "`@Retention` requires exactly one retention policy",
            );
            return;
        }
        let expression = match &annotation.arguments[0] {
            AnnotationArgument::Expression(expression) => expression,
            AnnotationArgument::Type(type_node) => {
                self.error(
                    type_node.span,
                    "`@Retention` requires a retention-policy enum value",
                );
                return;
            }
            AnnotationArgument::Spread(spread) => {
                self.error(
                    spread.span,
                    "`@Retention` requires a retention-policy enum value",
                );
                return;
            }
        };
        let valid = matches!(
            &expression.kind,
            ExpressionKind::Member { object, property, .. }
                if matches!(
                    &object.kind,
                    ExpressionKind::Identifier(identifier)
                        if identifier.name == "RetentionPolicy"
                ) && matches!(property.name.as_str(), "Source" | "Binary" | "Runtime")
        );
        if !valid {
            self.error(
                expression.span,
                "`@Retention` requires RetentionPolicy.Source, RetentionPolicy.Binary, or RetentionPolicy.Runtime",
            );
        }
    }

    fn validate_target_meta_arguments(&mut self, annotation: &Annotation) {
        if annotation.arguments.is_empty() {
            self.error(
                annotation.span,
                "`@Target` requires at least one annotation target",
            );
            return;
        }
        for argument in &annotation.arguments {
            let AnnotationArgument::Expression(expression) = argument else {
                self.error(
                    annotation.span,
                    "`@Target` arguments must be annotation-target enum values",
                );
                continue;
            };
            let Some(target) = annotation_target_value(expression) else {
                self.error(
                    expression.span,
                    "`@Target` arguments must be annotation-target enum values",
                );
                continue;
            };
            if AnnotationTarget::from_name(target).is_none() {
                self.error(
                    expression.span,
                    format!("unknown annotation target `{target}`"),
                );
            }
        }
    }

    fn check_annotations(
        &mut self,
        target: Option<AnnotationTarget>,
        _throws_allowed: bool,
        annotations: &[Annotation],
    ) {
        self.check_annotations_impl(target, annotations);
    }

    fn check_import_annotations(&mut self, annotations: &[Annotation]) {
        for annotation in annotations {
            let Some(name) = simple_annotation_name(annotation) else {
                continue;
            };
            if self.local_macro_names.contains(name) {
                continue;
            }
            if self.rules.contains_key(name) {
                self.error(
                    annotation.span,
                    format!(
                        "ordinary annotation `@{name}` cannot modify an import; only macros may do so"
                    ),
                );
                continue;
            }
            if is_removed_builtin_annotation(name) {
                let message = if name == "MacroPhase" {
                    "`@MacroPhase` is removed; macros use one unified scheduling model"
                } else if name == "Throws" {
                    "`@Throws` is removed; express recoverable errors with `Promise<T, E>`"
                } else {
                    "operator annotations are removed; import macros are the only supported import modifiers"
                };
                self.diagnostics.push(Diagnostic::error_with_code(
                    annotation.span,
                    "removed-annotation",
                    message,
                ));
                continue;
            }
            if matches!(name, "Target" | "Retention" | "Repeatable" | "Inherited") {
                self.error(
                    annotation.span,
                    format!("built-in meta-annotation `@{name}` cannot modify an import"),
                );
                continue;
            }
            if name == "Transparent" {
                self.error(
                    annotation.span,
                    "`@Transparent` is only allowed on interface declarations",
                );
                continue;
            }
            if matches!(name, "Evaluation" | "Platform" | "Architecture") {
                self.validate_conditional_macro_arguments(annotation, name);
            }
        }
    }

    fn check_macro_annotations(&mut self, annotations: &[Annotation]) {
        self.check_annotations_impl(None, annotations);
    }

    fn check_annotations_impl(
        &mut self,
        target: Option<AnnotationTarget>,
        annotations: &[Annotation],
    ) {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for annotation in annotations {
            let Some(name) = simple_annotation_name(annotation) else {
                continue;
            };

            if let Some(rule) = self.rules.get(name) {
                if let Some(target) = target {
                    if rule
                        .targets
                        .as_ref()
                        .is_some_and(|targets| !targets.contains(&target))
                    {
                        self.error(
                            annotation.span,
                            format!(
                                "annotation `@{name}` is not allowed on a {}",
                                target.description()
                            ),
                        );
                    }
                } else {
                    self.error(
                        annotation.span,
                        format!("annotation `@{name}` is not allowed in this position"),
                    );
                }

                let count = counts.entry(name).or_insert(0);
                *count += 1;
                if *count > 1 && !rule.repeatable {
                    self.error(
                        annotation.span,
                        format!("annotation `@{name}` is not repeatable"),
                    );
                }
                let parameter_count = annotation.arguments.len();
                let has_spread = annotation
                    .arguments
                    .iter()
                    .any(|argument| matches!(argument, AnnotationArgument::Spread(_)));
                if !has_spread
                    && (parameter_count < rule.required_parameters
                        || rule
                            .maximum_parameters
                            .is_some_and(|maximum| parameter_count > maximum))
                {
                    self.error(
                        annotation.span,
                        format!(
                            "annotation `@{name}` received {parameter_count} argument(s), which does not match its constructor parameters"
                        ),
                    );
                }
                self.validate_ordinary_annotation_arguments(annotation);
                continue;
            }

            if self.shadowed_builtins.contains(name) {
                continue;
            }
            if is_removed_builtin_annotation(name) {
                let message = match name {
                    "Throws" => "`@Throws` is removed; express recoverable errors with `Promise<T, E>` and automatic rejection propagation"
                        .to_owned(),
                    "MacroPhase" => {
                        "`@MacroPhase` is removed; macros use one unified scheduling model".to_owned()
                    }
                    _ => format!(
                        "`@{name}` is removed; use the standard operator interfaces without operator macros or custom precedence"
                    ),
                };
                self.diagnostics.push(Diagnostic::error_with_code(
                    annotation.span,
                    "removed-annotation",
                    message,
                ));
                continue;
            }
            if !is_builtin_annotation(name) || name == "Transparent" {
                continue;
            }
            if META_ANNOTATIONS.contains(&name) {
                self.error(
                    annotation.span,
                    format!("built-in meta-annotation `@{name}` is only allowed on annotation declarations"),
                );
            } else if matches!(name, "Evaluation" | "Platform" | "Architecture") {
                self.validate_conditional_macro_arguments(annotation, name);
            }
        }
    }

    fn validate_conditional_macro_arguments(&mut self, annotation: &Annotation, name: &str) {
        if annotation.arguments.is_empty() {
            self.error(
                annotation.span,
                format!("`@{name}` requires at least one target value"),
            );
            return;
        }

        let (enum_name, allowed) = match name {
            "Evaluation" => ("EvaluationTarget", &["CompileTime", "Runtime"][..]),
            "Platform" => (
                "PlatformTarget",
                &[
                    "Windows",
                    "MacOS",
                    "Linux",
                    "Android",
                    "IOS",
                    "HarmonyOS",
                    "OpenHarmony",
                    "FreeBSD",
                ][..],
            ),
            _ => (
                "ArchitectureTarget",
                &["X64", "ARM64", "X86", "ARM", "RISCV64", "WASM32", "WASM64"][..],
            ),
        };

        for argument in &annotation.arguments {
            let expression = match argument {
                AnnotationArgument::Expression(expression) => expression,
                AnnotationArgument::Type(type_node) => {
                    self.error(
                        type_node.span,
                        format!("`@{name}` arguments must be `{enum_name}` enum values"),
                    );
                    continue;
                }
                AnnotationArgument::Spread(spread) => {
                    self.error(
                        spread.span,
                        format!("`@{name}` arguments must be `{enum_name}` enum values"),
                    );
                    continue;
                }
            };
            let valid = matches!(
                &expression.kind,
                ExpressionKind::Member { object, property, .. }
                    if matches!(
                        &object.kind,
                        ExpressionKind::Identifier(identifier)
                            if identifier.name == enum_name
                    ) && allowed.contains(&property.name.as_str())
            );
            if !valid {
                self.error(
                    expression.span,
                    format!("`@{name}` arguments must be `{enum_name}` enum values"),
                );
            }
        }
    }

    fn validate_ordinary_annotation_arguments(&mut self, annotation: &Annotation) {
        for argument in &annotation.arguments {
            match argument {
                AnnotationArgument::Type(type_node) => {
                    self.error(
                        type_node.span,
                        "ordinary annotations cannot accept type-syntax arguments",
                    );
                }
                AnnotationArgument::Expression(expression) => {
                    self.validate_annotation_value(expression);
                }
                AnnotationArgument::Spread(spread) => {
                    self.validate_annotation_value(&spread.argument);
                }
            }
        }
    }

    fn validate_annotation_value(&mut self, expression: &Expression) {
        match &expression.kind {
            ExpressionKind::Arrow(_)
            | ExpressionKind::Function(_)
            | ExpressionKind::Class(_)
            | ExpressionKind::New { .. }
            | ExpressionKind::Await(_)
            | ExpressionKind::Yield(_)
            | ExpressionKind::Import(_) => {
                self.error(
                    expression.span,
                    "annotation values must be compile-time constants; closures, instances, Promises, and runtime operations are not allowed",
                );
            }
            ExpressionKind::Member { object, .. } => {
                if matches!(&object.kind, ExpressionKind::Identifier(identifier) if identifier.name == "Promise")
                {
                    self.error(
                        expression.span,
                        "annotation values cannot contain Promise values",
                    );
                } else {
                    self.validate_annotation_value(object);
                }
            }
            ExpressionKind::Call { callee, .. } => {
                if matches!(
                    &callee.kind,
                    ExpressionKind::Member { object, .. }
                        if matches!(&object.kind, ExpressionKind::Identifier(identifier) if identifier.name == "Promise")
                ) {
                    self.error(
                        expression.span,
                        "annotation values cannot contain Promise values",
                    );
                }
                if let ExpressionKind::Call {
                    arguments,
                    trailing_closure,
                    ..
                } = &expression.kind
                {
                    for argument in arguments {
                        match argument {
                            CallArgument::Expression(expression) => {
                                self.validate_annotation_value(expression);
                            }
                            CallArgument::Spread(spread) => {
                                self.validate_annotation_value(&spread.argument);
                            }
                        }
                    }
                    if trailing_closure.is_some() {
                        self.error(expression.span, "annotation values cannot contain closures");
                    }
                }
            }
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            self.validate_annotation_value(expression);
                        }
                        ArrayElement::Spread(spread) => {
                            self.validate_annotation_value(&spread.argument);
                        }
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner) => self.validate_annotation_value(inner),
            ExpressionKind::Unary { operand, .. } => self.validate_annotation_value(operand),
            ExpressionKind::Index { object, index, .. } => {
                self.validate_annotation_value(object);
                self.validate_annotation_value(index);
            }
            ExpressionKind::As { expression, .. } => {
                self.validate_annotation_value(expression);
            }
            ExpressionKind::Update { .. } => {
                self.error(
                    expression.span,
                    "annotation values cannot contain update expressions",
                );
            }
            ExpressionKind::Assignment { .. } => {
                self.error(
                    expression.span,
                    "annotation arguments are positional; assignment is not allowed",
                );
            }
            ExpressionKind::Binary { left, right, .. } => {
                self.validate_annotation_value(left);
                self.validate_annotation_value(right);
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.validate_annotation_value(condition);
                self.validate_annotation_value(when_true);
                self.validate_annotation_value(when_false);
            }
            ExpressionKind::Template(template) => {
                for expression in &template.expressions {
                    self.validate_annotation_value(expression);
                }
            }
            ExpressionKind::Annotation(annotation) => {
                if let Some(name) = simple_annotation_name(annotation) {
                    if let Some(rule) = self.rules.get(name) {
                        let parameter_count = annotation.arguments.len();
                        let has_spread = annotation
                            .arguments
                            .iter()
                            .any(|argument| matches!(argument, AnnotationArgument::Spread(_)));
                        if !has_spread
                            && (parameter_count < rule.required_parameters
                                || rule
                                    .maximum_parameters
                                    .is_some_and(|maximum| parameter_count > maximum))
                        {
                            self.error(
                                annotation.span,
                                format!(
                                    "annotation `@{name}` received {parameter_count} argument(s), which does not match its constructor parameters"
                                ),
                            );
                        }
                    }
                }
                self.validate_ordinary_annotation_arguments(annotation);
            }
            ExpressionKind::Identifier(_)
            | ExpressionKind::NumberLiteral(_)
            | ExpressionKind::BigIntLiteral(_)
            | ExpressionKind::StringLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::NullLiteral
            | ExpressionKind::UndefinedLiteral
            | ExpressionKind::InstanceOf { .. }
            | ExpressionKind::Match(_)
            | ExpressionKind::Quote(_) => {}
            ExpressionKind::This | ExpressionKind::Super => {
                self.error(
                    expression.span,
                    "annotation values cannot use `this` or `super`",
                );
            }
        }
    }
}

fn simple_annotation_name(annotation: &Annotation) -> Option<&str> {
    if annotation.name.segments.len() == 1 {
        Some(&annotation.name.segments[0].name)
    } else {
        None
    }
}

fn statement_child_statements(statement: &Statement) -> Vec<&Statement> {
    let mut children = Vec::new();
    match &statement.kind {
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                children.push(inner.as_ref());
            }
            ExportKind::DefaultExpression(_)
            | ExportKind::Named { .. }
            | ExportKind::All { .. } => {}
        },
        StatementKind::Function(function) => {
            children.extend(function.body.statements.iter());
        }
        StatementKind::Class(class) => {
            for member in &class.members {
                match &member.kind {
                    ClassMemberKind::Method(method) => {
                        children.extend(method.body.statements.iter());
                    }
                    ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                        if let Some(body) = &accessor.body {
                            children.extend(body.statements.iter());
                        }
                    }
                    ClassMemberKind::Constructor(constructor) => {
                        children.extend(constructor.body.statements.iter());
                    }
                    ClassMemberKind::StaticBlock(block) => {
                        children.extend(block.body.statements.iter());
                    }
                    ClassMemberKind::Field(_) | ClassMemberKind::IndexSignature(_) => {}
                }
            }
        }
        StatementKind::Interface(interface) => {
            for member in &interface.members {
                if let InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) = &member.kind
                {
                    if let Some(body) = &method.body {
                        children.extend(body.statements.iter());
                    }
                }
            }
        }
        StatementKind::TypeAlias(_) => {}
        StatementKind::Namespace(namespace) => {
            children.extend(namespace.body.iter());
        }
        StatementKind::Macro(macro_declaration) => {
            children.extend(macro_declaration.body.statements.iter());
        }
        StatementKind::DeclareGlobal(declare_global) => {
            children.extend(declare_global.body.iter());
        }
        StatementKind::If(if_statement) => {
            children.push(&if_statement.then_branch);
            if let Some(else_branch) = &if_statement.else_branch {
                children.push(else_branch);
            }
        }
        StatementKind::While(while_statement) => {
            children.push(&while_statement.body);
        }
        StatementKind::DoWhile(do_while_statement) => {
            children.push(&do_while_statement.body);
        }
        StatementKind::For(for_statement) => {
            children.push(&for_statement.body);
        }
        StatementKind::ForIn(for_in_statement) => {
            children.push(&for_in_statement.body);
        }
        StatementKind::ForOf(for_of_statement) => {
            children.push(&for_of_statement.body);
        }
        StatementKind::Try(try_statement) => {
            children.extend(try_statement.body.statements.iter());
            for clause in &try_statement.catch_clauses {
                children.extend(clause.body.statements.iter());
            }
            if let Some(finally_body) = &try_statement.finally_body {
                children.extend(finally_body.statements.iter());
            }
        }
        StatementKind::Block(block) => {
            children.extend(block.statements.iter());
        }
        StatementKind::Import(_)
        | StatementKind::Enum(_)
        | StatementKind::Annotation(_)
        | StatementKind::Variable(_)
        | StatementKind::Return(_)
        | StatementKind::Break(_)
        | StatementKind::Continue(_)
        | StatementKind::Using(_)
        | StatementKind::Expression(_)
        | StatementKind::Empty => {}
    }
    children
}

fn annotation_target_value(expression: &Expression) -> Option<&str> {
    match &expression.kind {
        ExpressionKind::Member {
            object, property, ..
        } if matches!(
            &object.kind,
            ExpressionKind::Identifier(identifier) if identifier.name == "AnnotationTarget"
        ) =>
        {
            Some(&property.name)
        }
        ExpressionKind::Parenthesized(inner) => annotation_target_value(inner),
        _ => None,
    }
}

fn is_builtin_annotation(name: &str) -> bool {
    BUILTIN_ANNOTATIONS.contains(&name) || BUILTIN_CONDITIONAL_ANNOTATIONS.contains(&name)
}

fn is_removed_builtin_annotation(name: &str) -> bool {
    matches!(
        name,
        "Throws"
            | "MacroPhase"
            | "Fixity"
            | "Operator"
            | "OperatorPosition"
            | "OperatorFixity"
            | "OperatorReceiver"
            | "OperatorEvaluation"
    )
}

pub(crate) fn checks_builtin(name: &str, shadowed: &HashSet<String>) -> bool {
    is_builtin_annotation(name) && !shadowed.contains(name)
}
