//! Validation: visitors.

use super::*;

pub(super) struct PlacementNestedVisitor<'a> {
    pub(super) diagnostics: &'a mut Vec<Diagnostic>,
}

impl NestedValidationVisitor for PlacementNestedVisitor<'_> {
    fn statements(&mut self, statements: &[Statement]) {
        validate_statement_placement(statements, StatementScope::Local, self.diagnostics);
    }
}

pub(super) struct MemberConflictNestedVisitor<'a> {
    pub(super) semantics: &'a AnnotationSemantics,
    pub(super) diagnostics: &'a mut Vec<Diagnostic>,
}

impl NestedValidationVisitor for MemberConflictNestedVisitor<'_> {
    fn expression(&mut self, expression: &Expression) {
        let ExpressionKind::Class(class) = &expression.kind else {
            return;
        };
        let name = class
            .name
            .as_ref()
            .map_or("", |identifier| identifier.name.as_str());
        validate_class_member_conflicts(name, &class.members, self.semantics, self.diagnostics);
    }

    fn statements(&mut self, statements: &[Statement]) {
        validate_member_conflicts(statements, self.semantics, self.diagnostics);
    }
}

pub(super) struct HeritageNestedVisitor<'a, 'b> {
    pub(super) semantics: &'a AnnotationSemantics,
    pub(super) local: &'a LocalHeritage<'b>,
    pub(super) diagnostics: &'a mut Vec<Diagnostic>,
}

impl NestedValidationVisitor for HeritageNestedVisitor<'_, '_> {
    fn expression(&mut self, expression: &Expression) {
        if let ExpressionKind::Class(class) = &expression.kind {
            validate_class_expression_heritage(class, self.local, self.diagnostics);
        }
    }

    fn statements(&mut self, statements: &[Statement]) {
        validate_heritage_declarations(statements, self.semantics, self.diagnostics);
    }
}

pub(super) fn visit_statement_expressions(
    statement: &Statement,
    visit: &mut impl NestedValidationVisitor,
) {
    match &statement.kind {
        StatementKind::Import(import) => {
            visit_annotations_nested(&import.annotations, visit);
        }
        StatementKind::Export(export) => {
            if let ExportKind::DefaultExpression(expression) = &export.kind {
                visit_expression_nested(expression, visit);
            }
        }
        StatementKind::Function(function) => {
            visit_annotations_nested(&function.annotations, visit);
            visit_parameters_nested(&function.parameters, visit);
        }
        StatementKind::Class(class) => {
            visit_annotations_nested(&class.annotations, visit);
            if let Some(ClassHeritage::Expression(expression)) = &class.extends {
                visit_expression_nested(expression, visit);
            }
            visit_class_members_expressions(&class.members, false, visit);
        }
        StatementKind::Enum(enum_declaration) => {
            visit_annotations_nested(&enum_declaration.annotations, visit);
            for member in &enum_declaration.members {
                if let Some(initializer) = &member.initializer {
                    visit_expression_nested(initializer, visit);
                }
            }
        }
        StatementKind::Interface(interface) => {
            visit_annotations_nested(&interface.annotations, visit);
            for member in &interface.members {
                visit_annotations_nested(&member.annotations, visit);
                match &member.kind {
                    InterfaceMemberKind::Field(field) => {
                        visit_member_name_nested(&field.name, visit);
                    }
                    InterfaceMemberKind::Method(method)
                    | InterfaceMemberKind::Getter(method)
                    | InterfaceMemberKind::Setter(method) => {
                        visit_member_name_nested(&method.name, visit);
                        visit_parameters_nested(&method.parameters, visit);
                    }
                    InterfaceMemberKind::IndexSignature(_)
                    | InterfaceMemberKind::CallSignature(_)
                    | InterfaceMemberKind::ConstructSignature(_) => {}
                }
            }
        }
        StatementKind::TypeAlias(alias) => {
            visit_annotations_nested(&alias.annotations, visit);
        }
        StatementKind::Namespace(namespace) => {
            visit_annotations_nested(&namespace.annotations, visit);
        }
        StatementKind::Annotation(annotation) => {
            visit_annotations_nested(&annotation.annotations, visit);
            if let Some(constructor) = &annotation.constructor {
                visit_parameters_nested(&constructor.parameters, visit);
            }
        }
        StatementKind::Macro(macro_declaration) => {
            visit_annotations_nested(&macro_declaration.annotations, visit);
            visit_parameters_nested(&macro_declaration.parameters, visit);
        }
        StatementKind::DeclareGlobal(_) => {}
        StatementKind::Variable(variable) => visit_variable_nested(variable, visit),
        StatementKind::Return(return_statement) => {
            if let Some(argument) = &return_statement.argument {
                visit_expression_nested(argument, visit);
            }
        }
        StatementKind::If(if_statement) => {
            visit_expression_nested(&if_statement.condition, visit);
        }
        StatementKind::While(while_statement) => {
            visit_expression_nested(&while_statement.condition, visit);
        }
        StatementKind::DoWhile(do_while_statement) => {
            visit_expression_nested(&do_while_statement.condition, visit);
        }
        StatementKind::For(for_statement) => {
            match &for_statement.initializer {
                Some(ForInitializer::Variable(variable)) => {
                    visit_variable_nested(variable, visit);
                }
                Some(ForInitializer::Expression(expression)) => {
                    visit_expression_nested(expression, visit);
                }
                None => {}
            }
            if let Some(condition) = &for_statement.condition {
                visit_expression_nested(condition, visit);
            }
            if let Some(update) = &for_statement.update {
                visit_expression_nested(update, visit);
            }
        }
        StatementKind::ForIn(for_in_statement) => {
            visit_for_each_binding_nested(&for_in_statement.binding, visit);
            visit_expression_nested(&for_in_statement.expression, visit);
        }
        StatementKind::ForOf(for_of_statement) => {
            visit_for_each_binding_nested(&for_of_statement.binding, visit);
            visit_expression_nested(&for_of_statement.expression, visit);
        }
        StatementKind::Try(try_statement) => {
            for clause in &try_statement.catch_clauses {
                if let Some(parameter) = &clause.parameter {
                    if let Some(guard) = &parameter.guard {
                        visit_expression_nested(guard, visit);
                    }
                }
            }
        }
        StatementKind::Using(using_statement) => {
            for declaration in &using_statement.declarations {
                visit_expression_nested(&declaration.initializer, visit);
            }
        }
        StatementKind::Block(_)
        | StatementKind::Break(_)
        | StatementKind::Continue(_)
        | StatementKind::Empty => {}
        StatementKind::Expression(statement) => {
            visit_expression_nested(&statement.expression, visit);
        }
    }
}

pub(super) fn visit_expression_nested(
    expression: &Expression,
    visit: &mut impl NestedValidationVisitor,
) {
    visit.expression(expression);
    match &expression.kind {
        ExpressionKind::Identifier(_)
        | ExpressionKind::IntLiteral(_)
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
                    ArrayElement::Expression(expression) => {
                        visit_expression_nested(expression, visit);
                    }
                    ArrayElement::Spread(spread) => {
                        visit_expression_nested(&spread.argument, visit);
                    }
                    ArrayElement::Hole => {}
                }
            }
        }
        ExpressionKind::Unary { operand, .. }
        | ExpressionKind::Update { operand, .. }
        | ExpressionKind::Await(operand)
        | ExpressionKind::Parenthesized(operand) => visit_expression_nested(operand, visit),
        ExpressionKind::Binary { left, right, .. } => {
            visit_expression_nested(left, visit);
            visit_expression_nested(right, visit);
        }
        ExpressionKind::InstanceOf { value, .. } => visit_expression_nested(value, visit),
        ExpressionKind::Conditional {
            condition,
            when_true,
            when_false,
        } => {
            visit_expression_nested(condition, visit);
            visit_expression_nested(when_true, visit);
            visit_expression_nested(when_false, visit);
        }
        ExpressionKind::Assignment { target, value, .. } => {
            visit_expression_nested(target, visit);
            visit_expression_nested(value, visit);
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
            visit_expression_nested(callee, visit);
            visit_call_arguments_nested(arguments, visit);
            if let Some(closure) = trailing_closure {
                visit_arrow_nested(closure, visit);
            }
        }
        ExpressionKind::Member { object, .. } => visit_expression_nested(object, visit),
        ExpressionKind::Index { object, index, .. } => {
            visit_expression_nested(object, visit);
            visit_expression_nested(index, visit);
        }
        ExpressionKind::Yield(yield_expression) => {
            if let Some(argument) = &yield_expression.argument {
                visit_expression_nested(argument, visit);
            }
        }
        ExpressionKind::Arrow(arrow) => visit_arrow_nested(arrow, visit),
        ExpressionKind::Function(function) => visit_function_expression_nested(function, visit),
        ExpressionKind::Class(class) => visit_class_expression_nested(class, visit),
        ExpressionKind::Import(import) => visit_expression_nested(&import.argument, visit),
        ExpressionKind::As { expression, .. } => visit_expression_nested(expression, visit),
        ExpressionKind::Match(match_expression) => {
            visit_expression_nested(&match_expression.subject, visit);
            for arm in &match_expression.arms {
                if let Some(guard) = &arm.guard {
                    visit_expression_nested(guard, visit);
                }
                match &arm.body {
                    MatchArmBody::Expression(expression) => {
                        visit_expression_nested(expression, visit);
                    }
                    MatchArmBody::Block(block) => {
                        visit.statements(&block.statements);
                    }
                }
            }
        }
        ExpressionKind::Template(template) => {
            for expression in &template.expressions {
                visit_expression_nested(expression, visit);
            }
        }
        ExpressionKind::Quote(quote) => {
            for item in &quote.body.items {
                if let QuoteItem::Interpolation(interpolation) = item {
                    visit_expression_nested(&interpolation.expression, visit);
                }
            }
        }
        ExpressionKind::Annotation(annotation) => {
            visit_annotation_nested(annotation, visit);
        }
    }
}

pub(super) fn visit_annotations_nested(
    annotations: &[Annotation],
    visit: &mut impl NestedValidationVisitor,
) {
    for annotation in annotations {
        visit_annotation_nested(annotation, visit);
    }
}

pub(super) fn visit_annotation_nested(
    annotation: &Annotation,
    visit: &mut impl NestedValidationVisitor,
) {
    for argument in &annotation.arguments {
        match argument {
            AnnotationArgument::Expression(expression) => {
                visit_expression_nested(expression, visit);
            }
            AnnotationArgument::Spread(spread) => {
                visit_expression_nested(&spread.argument, visit);
            }
            AnnotationArgument::Type(_) => {}
        }
    }
}

pub(super) fn visit_parameters_nested(
    parameters: &[Parameter],
    visit: &mut impl NestedValidationVisitor,
) {
    for parameter in parameters {
        visit_annotations_nested(&parameter.annotations, visit);
        visit_binding_pattern_nested(&parameter.pattern, visit);
        if let Some(default_value) = &parameter.default_value {
            visit_expression_nested(default_value, visit);
        }
    }
}

pub(super) fn visit_binding_pattern_nested(
    pattern: &BindingPattern,
    visit: &mut impl NestedValidationVisitor,
) {
    let BindingPattern::Array(array) = pattern else {
        return;
    };
    for element in &array.elements {
        match element {
            ArrayBindingElement::Binding {
                pattern,
                default_value,
                ..
            } => {
                visit_binding_pattern_nested(pattern, visit);
                if let Some(default_value) = default_value {
                    visit_expression_nested(default_value, visit);
                }
            }
            ArrayBindingElement::Rest(rest) => {
                visit_binding_pattern_nested(&rest.pattern, visit);
            }
            ArrayBindingElement::Hole(_) => {}
        }
    }
}

pub(super) fn visit_variable_nested(
    variable: &VariableStatement,
    visit: &mut impl NestedValidationVisitor,
) {
    for declaration in &variable.declarations {
        visit_binding_pattern_nested(&declaration.pattern, visit);
        if let Some(initializer) = &declaration.initializer {
            visit_expression_nested(initializer, visit);
        }
    }
}

pub(super) fn visit_for_each_binding_nested(
    binding: &ForEachBinding,
    visit: &mut impl NestedValidationVisitor,
) {
    match binding {
        ForEachBinding::Variable(variable) => visit_variable_nested(variable, visit),
        ForEachBinding::Expression(expression) => visit_expression_nested(expression, visit),
    }
}

pub(super) fn visit_call_arguments_nested(
    arguments: &[CallArgument],
    visit: &mut impl NestedValidationVisitor,
) {
    for argument in arguments {
        match argument {
            CallArgument::Expression(expression) => visit_expression_nested(expression, visit),
            CallArgument::Spread(spread) => visit_expression_nested(&spread.argument, visit),
        }
    }
}

pub(super) fn visit_member_name_nested(
    name: &MemberName,
    visit: &mut impl NestedValidationVisitor,
) {
    if let MemberName::Computed(expression) = name {
        visit_expression_nested(expression, visit);
    }
}

pub(super) fn visit_class_members_expressions(
    members: &[ClassMember],
    include_bodies: bool,
    visit: &mut impl NestedValidationVisitor,
) {
    for member in members {
        visit_annotations_nested(&member.annotations, visit);
        match &member.kind {
            ClassMemberKind::Field(field) => {
                visit_member_name_nested(&field.name, visit);
                if let Some(initializer) = &field.initializer {
                    visit_expression_nested(initializer, visit);
                }
            }
            ClassMemberKind::Method(method) => {
                visit_member_name_nested(&method.name, visit);
                visit_parameters_nested(&method.parameters, visit);
                if include_bodies {
                    visit.statements(&method.body.statements);
                }
            }
            ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                visit_member_name_nested(&accessor.name, visit);
                visit_parameters_nested(&accessor.parameters, visit);
                if include_bodies {
                    if let Some(body) = &accessor.body {
                        visit.statements(&body.statements);
                    }
                }
            }
            ClassMemberKind::Constructor(constructor) => {
                visit_parameters_nested(&constructor.parameters, visit);
                if include_bodies {
                    visit.statements(&constructor.body.statements);
                }
            }
            ClassMemberKind::IndexSignature(_) => {}
            ClassMemberKind::StaticBlock(block) => {
                if include_bodies {
                    visit.statements(&block.body.statements);
                }
            }
        }
    }
}

pub(super) fn visit_arrow_nested(
    arrow: &ArrowFunctionExpression,
    visit: &mut impl NestedValidationVisitor,
) {
    visit_parameters_nested(&arrow.parameters, visit);
    match &arrow.body {
        ArrowFunctionBody::Expression(expression) => visit_expression_nested(expression, visit),
        ArrowFunctionBody::Block(block) => {
            visit.statements(&block.statements);
        }
    }
}

pub(super) fn visit_function_expression_nested(
    function: &FunctionExpression,
    visit: &mut impl NestedValidationVisitor,
) {
    visit_parameters_nested(&function.parameters, visit);
    visit.statements(&function.body.statements);
}

pub(super) fn visit_class_expression_nested(
    class: &ClassExpression,
    visit: &mut impl NestedValidationVisitor,
) {
    if let Some(ClassHeritage::Expression(expression)) = &class.extends {
        visit_expression_nested(expression, visit);
    }
    visit_class_members_expressions(&class.members, true, visit);
}

pub(super) fn validation_child_statements(statement: &Statement) -> Vec<&Statement> {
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
        StatementKind::Annotation(annotation) => {
            if let Some(constructor) = &annotation.constructor {
                children.extend(constructor.body.statements.iter());
            }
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
