//! Macros: substitute.

use super::*;

pub(super) fn substitute_statement(
    statement: Statement,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<Statement> {
    if let Some(value) = take_single_interpolation(interpolations, statement.span)? {
        return value_to_statement(value, statement.span);
    }
    let span = statement.span;
    let kind = match statement.kind {
        StatementKind::Import(mut import) => {
            import.annotations = substitute_annotations(import.annotations, interpolations)?;
            if let Some(identifier) = import.default_import.take() {
                import.default_import = Some(substitute_identifier(identifier, interpolations)?);
            }
            if let Some(identifier) = import.namespace_import.take() {
                import.namespace_import = Some(substitute_identifier(identifier, interpolations)?);
            }
            for specifier in &mut import.named_imports {
                specifier.imported =
                    substitute_module_export_name(specifier.imported.clone(), interpolations)?;
                if let Some(local) = specifier.local.take() {
                    specifier.local = Some(substitute_identifier(local, interpolations)?);
                }
            }
            StatementKind::Import(import)
        }
        StatementKind::Export(export) => StatementKind::Export(ExportDeclaration {
            span: export.span,
            kind: match export.kind {
                ExportKind::Declaration(declaration) => ExportKind::Declaration(Box::new(
                    substitute_statement(*declaration, interpolations)?,
                )),
                ExportKind::DefaultDeclaration(declaration) => ExportKind::DefaultDeclaration(
                    Box::new(substitute_statement(*declaration, interpolations)?),
                ),
                ExportKind::DefaultExpression(expression) => ExportKind::DefaultExpression(
                    substitute_expression(expression, interpolations)?,
                ),
                ExportKind::Named {
                    is_type_only,
                    mut specifiers,
                    source,
                } => {
                    for specifier in &mut specifiers {
                        specifier.local =
                            substitute_module_export_name(specifier.local.clone(), interpolations)?;
                        if let Some(exported) = specifier.exported.take() {
                            specifier.exported =
                                Some(substitute_module_export_name(exported, interpolations)?);
                        }
                    }
                    ExportKind::Named {
                        is_type_only,
                        specifiers,
                        source,
                    }
                }
                ExportKind::All {
                    is_type_only,
                    namespace,
                    source,
                } => ExportKind::All {
                    is_type_only,
                    namespace: namespace
                        .map(|namespace| substitute_module_export_name(namespace, interpolations))
                        .transpose()?,
                    source,
                },
            },
        }),
        StatementKind::Function(mut function) => {
            function.annotations = substitute_annotations(function.annotations, interpolations)?;
            function.name = substitute_identifier(function.name, interpolations)?;
            function.type_parameters = function
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            function.parameters = substitute_parameter_list(function.parameters, interpolations)?;
            if let Some(return_type) = function.return_type.take() {
                function.return_type = Some(substitute_type_node(return_type, interpolations)?);
            }
            function.body = substitute_block(function.body, interpolations)?;
            StatementKind::Function(function)
        }
        StatementKind::Class(mut class) => {
            class.annotations = substitute_annotations(class.annotations, interpolations)?;
            class.name = substitute_identifier(class.name, interpolations)?;
            class.type_parameters = class
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            class.extends = match class.extends {
                Some(ClassHeritage::Type(type_node)) => Some(ClassHeritage::Type(
                    substitute_type_node(type_node, interpolations)?,
                )),
                Some(ClassHeritage::Expression(expression)) => Some(ClassHeritage::Expression(
                    substitute_expression(expression, interpolations)?,
                )),
                None => None,
            };
            class.implements = substitute_type_list(class.implements, interpolations)?;
            class.members = substitute_class_member_list(class.members, interpolations)?;
            StatementKind::Class(class)
        }
        StatementKind::Enum(mut enum_declaration) => {
            enum_declaration.annotations =
                substitute_annotations(enum_declaration.annotations, interpolations)?;
            enum_declaration.name = substitute_identifier(enum_declaration.name, interpolations)?;
            enum_declaration.type_parameters = enum_declaration
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            for member in &mut enum_declaration.members {
                member.name = substitute_identifier(member.name.clone(), interpolations)?;
                if let Some(fields) = &mut member.fields {
                    for field in fields {
                        field.name = substitute_identifier(field.name.clone(), interpolations)?;
                        field.type_node =
                            substitute_type_node(field.type_node.clone(), interpolations)?;
                    }
                }
                if let Some(initializer) = member.initializer.take() {
                    member.initializer = Some(substitute_expression(initializer, interpolations)?);
                }
            }
            StatementKind::Enum(enum_declaration)
        }
        StatementKind::Interface(mut interface) => {
            interface.annotations = substitute_annotations(interface.annotations, interpolations)?;
            interface.name = substitute_identifier(interface.name, interpolations)?;
            interface.type_parameters = interface
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            interface.extends = substitute_type_list(interface.extends, interpolations)?;
            substitute_interface_body(&mut interface, interpolations)?;
            StatementKind::Interface(interface)
        }
        StatementKind::TypeAlias(alias) => {
            StatementKind::TypeAlias(substitute_type_alias_declaration(alias, interpolations)?)
        }
        StatementKind::Namespace(mut namespace) => {
            namespace.annotations = substitute_annotations(namespace.annotations, interpolations)?;
            namespace.name = substitute_entity_name(namespace.name, interpolations)?;
            namespace.body = substitute_statement_list(namespace.body, interpolations)?;
            StatementKind::Namespace(namespace)
        }
        StatementKind::Annotation(mut annotation) => {
            annotation.annotations =
                substitute_annotations(annotation.annotations, interpolations)?;
            annotation.name = substitute_identifier(annotation.name, interpolations)?;
            if let Some(constructor) = &mut annotation.constructor {
                constructor.parameters =
                    substitute_parameter_list(constructor.parameters.clone(), interpolations)?;
                constructor.body = substitute_block(constructor.body.clone(), interpolations)?;
            }
            StatementKind::Annotation(annotation)
        }
        StatementKind::Macro(mut declaration) => {
            declaration.annotations =
                substitute_annotations(declaration.annotations, interpolations)?;
            declaration.name = substitute_identifier(declaration.name, interpolations)?;
            declaration.type_parameters = declaration
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            declaration.parameters =
                substitute_parameter_list(declaration.parameters, interpolations)?;
            if let Some(return_type) = declaration.return_type.take() {
                declaration.return_type = Some(substitute_type_node(return_type, interpolations)?);
            }
            declaration.body = substitute_block(declaration.body, interpolations)?;
            StatementKind::Macro(declaration)
        }
        StatementKind::DeclareGlobal(mut global) => {
            global.body = substitute_statement_list(global.body, interpolations)?;
            StatementKind::DeclareGlobal(global)
        }
        StatementKind::Variable(mut variable) => {
            for declaration in &mut variable.declarations {
                declaration.pattern =
                    substitute_binding_pattern(declaration.pattern.clone(), interpolations)?;
                if let Some(type_node) = declaration.type_node.take() {
                    declaration.type_node = Some(substitute_type_node(type_node, interpolations)?);
                }
                if let Some(initializer) = declaration.initializer.take() {
                    declaration.initializer =
                        Some(substitute_expression(initializer, interpolations)?);
                }
            }
            StatementKind::Variable(variable)
        }
        StatementKind::Return(mut return_statement) => {
            if let Some(argument) = return_statement.argument.take() {
                return_statement.argument = Some(substitute_expression(argument, interpolations)?);
            }
            StatementKind::Return(return_statement)
        }
        StatementKind::If(mut if_statement) => {
            if_statement.condition = substitute_expression(if_statement.condition, interpolations)?;
            if_statement.then_branch = Box::new(substitute_statement(
                *if_statement.then_branch,
                interpolations,
            )?);
            if let Some(else_branch) = if_statement.else_branch.take() {
                if_statement.else_branch = Some(Box::new(substitute_statement(
                    *else_branch,
                    interpolations,
                )?));
            }
            StatementKind::If(if_statement)
        }
        StatementKind::While(mut while_statement) => {
            while_statement.condition =
                substitute_expression(while_statement.condition, interpolations)?;
            while_statement.body =
                Box::new(substitute_statement(*while_statement.body, interpolations)?);
            StatementKind::While(while_statement)
        }
        StatementKind::DoWhile(mut do_while) => {
            do_while.body = Box::new(substitute_statement(*do_while.body, interpolations)?);
            do_while.condition = substitute_expression(do_while.condition, interpolations)?;
            StatementKind::DoWhile(do_while)
        }
        StatementKind::For(mut for_statement) => {
            for_statement.initializer = match for_statement.initializer {
                Some(ForInitializer::Variable(mut variable)) => {
                    variable = substitute_variable_statement(variable, interpolations)?;
                    Some(ForInitializer::Variable(variable))
                }
                Some(ForInitializer::Expression(expression)) => Some(ForInitializer::Expression(
                    substitute_expression(expression, interpolations)?,
                )),
                None => None,
            };
            for_statement.condition = for_statement
                .condition
                .map(|condition| substitute_expression(condition, interpolations))
                .transpose()?;
            for_statement.update = for_statement
                .update
                .map(|update| substitute_expression(update, interpolations))
                .transpose()?;
            for_statement.body =
                Box::new(substitute_statement(*for_statement.body, interpolations)?);
            StatementKind::For(for_statement)
        }
        StatementKind::ForIn(mut for_in) => {
            for_in.binding = substitute_for_each_binding(for_in.binding, interpolations)?;
            for_in.expression = substitute_expression(for_in.expression, interpolations)?;
            for_in.body = Box::new(substitute_statement(*for_in.body, interpolations)?);
            StatementKind::ForIn(for_in)
        }
        StatementKind::ForOf(mut for_of) => {
            for_of.binding = substitute_for_each_binding(for_of.binding, interpolations)?;
            for_of.expression = substitute_expression(for_of.expression, interpolations)?;
            for_of.body = Box::new(substitute_statement(*for_of.body, interpolations)?);
            StatementKind::ForOf(for_of)
        }
        StatementKind::Break(branch) => StatementKind::Break(branch),
        StatementKind::Continue(continue_statement) => StatementKind::Continue(continue_statement),
        StatementKind::Try(mut try_statement) => {
            try_statement.body = substitute_block(try_statement.body, interpolations)?;
            for clause in &mut try_statement.catch_clauses {
                if let Some(parameter) = &mut clause.parameter {
                    parameter.name = substitute_identifier(parameter.name.clone(), interpolations)?;
                    if let Some(type_node) = parameter.type_node.take() {
                        parameter.type_node =
                            Some(substitute_type_node(type_node, interpolations)?);
                    }
                    if let Some(pattern) = parameter.pattern.take() {
                        parameter.pattern = Some(substitute_pattern(pattern, interpolations)?);
                    }
                    if let Some(guard) = parameter.guard.take() {
                        parameter.guard = Some(substitute_expression(guard, interpolations)?);
                    }
                }
                clause.body = substitute_block(clause.body.clone(), interpolations)?;
            }
            if let Some(finally_body) = try_statement.finally_body.take() {
                try_statement.finally_body = Some(substitute_block(finally_body, interpolations)?);
            }
            StatementKind::Try(try_statement)
        }
        StatementKind::Using(mut using_statement) => {
            for declaration in &mut using_statement.declarations {
                declaration.name = substitute_identifier(declaration.name.clone(), interpolations)?;
                if let Some(type_node) = declaration.type_node.take() {
                    declaration.type_node = Some(substitute_type_node(type_node, interpolations)?);
                }
                declaration.initializer =
                    substitute_expression(declaration.initializer.clone(), interpolations)?;
            }
            StatementKind::Using(using_statement)
        }
        StatementKind::Block(block) => {
            StatementKind::Block(substitute_block(block, interpolations)?)
        }
        StatementKind::Expression(mut expression) => {
            expression.expression = substitute_expression(expression.expression, interpolations)?;
            StatementKind::Expression(expression)
        }
        StatementKind::Empty => StatementKind::Empty,
    };
    Ok(Statement { span, kind })
}

pub(super) fn substitute_variable_statement(
    mut variable: VariableStatement,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<VariableStatement> {
    for declaration in &mut variable.declarations {
        declaration.pattern =
            substitute_binding_pattern(declaration.pattern.clone(), interpolations)?;
        if let Some(type_node) = declaration.type_node.take() {
            declaration.type_node = Some(substitute_type_node(type_node, interpolations)?);
        }
        if let Some(initializer) = declaration.initializer.take() {
            declaration.initializer = Some(substitute_expression(initializer, interpolations)?);
        }
    }
    Ok(variable)
}

pub(super) fn substitute_for_each_binding(
    binding: ForEachBinding,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<ForEachBinding> {
    Ok(match binding {
        ForEachBinding::Variable(variable) => {
            ForEachBinding::Variable(substitute_variable_statement(variable, interpolations)?)
        }
        ForEachBinding::Expression(expression) => {
            ForEachBinding::Expression(substitute_expression(expression, interpolations)?)
        }
    })
}

pub(super) fn substitute_binding_pattern(
    pattern: BindingPattern,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<BindingPattern> {
    Ok(match pattern {
        BindingPattern::Identifier(identifier) => {
            BindingPattern::Identifier(substitute_identifier(identifier, interpolations)?)
        }
        BindingPattern::Array(array) => BindingPattern::Array(ArrayBindingPattern {
            span: array.span,
            elements: array
                .elements
                .into_iter()
                .map(|element| match element {
                    ArrayBindingElement::Binding {
                        span,
                        pattern,
                        default_value,
                    } => Ok(ArrayBindingElement::Binding {
                        span,
                        pattern: substitute_binding_pattern(pattern, interpolations)?,
                        default_value: default_value
                            .map(|value| substitute_expression(value, interpolations))
                            .transpose()?,
                    }),
                    ArrayBindingElement::Hole(span) => Ok(ArrayBindingElement::Hole(span)),
                    ArrayBindingElement::Rest(rest) => {
                        Ok(ArrayBindingElement::Rest(BindingRestElement {
                            span: rest.span,
                            pattern: Box::new(substitute_binding_pattern(
                                *rest.pattern,
                                interpolations,
                            )?),
                        }))
                    }
                })
                .collect::<MacroResult<Vec<_>>>()?,
        }),
    })
}

pub(super) fn substitute_class_member(
    member: ClassMember,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<ClassMember> {
    let span = member.span;
    if let Some(value) = take_single_interpolation(interpolations, span)? {
        let mut annotations = substitute_annotations(member.annotations, interpolations)?;
        let mut member = value_to_class_member(value, span)?;
        annotations.append(&mut member.annotations);
        member.annotations = annotations;
        return Ok(member);
    }
    let annotations = substitute_annotations(member.annotations, interpolations)?;
    let kind = match member.kind {
        ClassMemberKind::Field(mut field) => {
            field.name = substitute_member_name(field.name, interpolations)?;
            if let Some(type_node) = field.type_node.take() {
                field.type_node = Some(substitute_type_node(type_node, interpolations)?);
            }
            if let Some(initializer) = field.initializer.take() {
                field.initializer = Some(substitute_expression(initializer, interpolations)?);
            }
            ClassMemberKind::Field(field)
        }
        ClassMemberKind::Method(mut method) => {
            method.name = substitute_member_name(method.name, interpolations)?;
            method.type_parameters = method
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            method.parameters = substitute_parameter_list(method.parameters, interpolations)?;
            if let Some(return_type) = method.return_type.take() {
                method.return_type = Some(substitute_type_node(return_type, interpolations)?);
            }
            method.body = substitute_block(method.body, interpolations)?;
            ClassMemberKind::Method(method)
        }
        ClassMemberKind::Getter(mut accessor) => {
            accessor.name = substitute_member_name(accessor.name, interpolations)?;
            accessor.parameters = substitute_parameter_list(accessor.parameters, interpolations)?;
            if let Some(return_type) = accessor.return_type.take() {
                accessor.return_type = Some(substitute_type_node(return_type, interpolations)?);
            }
            if let Some(body) = accessor.body.take() {
                accessor.body = Some(substitute_block(body, interpolations)?);
            }
            ClassMemberKind::Getter(accessor)
        }
        ClassMemberKind::Setter(mut accessor) => {
            accessor.name = substitute_member_name(accessor.name, interpolations)?;
            accessor.parameters = substitute_parameter_list(accessor.parameters, interpolations)?;
            if let Some(return_type) = accessor.return_type.take() {
                accessor.return_type = Some(substitute_type_node(return_type, interpolations)?);
            }
            if let Some(body) = accessor.body.take() {
                accessor.body = Some(substitute_block(body, interpolations)?);
            }
            ClassMemberKind::Setter(accessor)
        }
        ClassMemberKind::Constructor(mut constructor) => {
            constructor.type_parameters = constructor
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            constructor.parameters =
                substitute_parameter_list(constructor.parameters, interpolations)?;
            constructor.body = substitute_block(constructor.body, interpolations)?;
            ClassMemberKind::Constructor(constructor)
        }
        ClassMemberKind::IndexSignature(mut signature) => {
            signature.parameter_name =
                substitute_identifier(signature.parameter_name, interpolations)?;
            signature.parameter_type =
                substitute_type_node(signature.parameter_type, interpolations)?;
            signature.type_node = substitute_type_node(signature.type_node, interpolations)?;
            ClassMemberKind::IndexSignature(signature)
        }
        ClassMemberKind::StaticBlock(mut block) => {
            block.body = substitute_block(block.body, interpolations)?;
            ClassMemberKind::StaticBlock(block)
        }
    };
    Ok(ClassMember {
        span,
        annotations,
        kind,
    })
}

pub(super) fn substitute_interface_member_kind(
    kind: &mut InterfaceMemberKind,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<()> {
    match kind {
        InterfaceMemberKind::Field(field) => {
            field.name = substitute_member_name(field.name.clone(), interpolations)?;
            field.type_node = substitute_type_node(field.type_node.clone(), interpolations)?;
        }
        InterfaceMemberKind::Method(method)
        | InterfaceMemberKind::Getter(method)
        | InterfaceMemberKind::Setter(method) => {
            method.name = substitute_member_name(method.name.clone(), interpolations)?;
            method.type_parameters = method
                .type_parameters
                .clone()
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            method.parameters =
                substitute_parameter_list(method.parameters.clone(), interpolations)?;
            if let Some(return_type) = method.return_type.take() {
                method.return_type = Some(substitute_type_node(return_type, interpolations)?);
            }
            if let Some(body) = method.body.take() {
                method.body = Some(substitute_block(body, interpolations)?);
            }
        }
        InterfaceMemberKind::IndexSignature(signature) => {
            signature.parameter_name =
                substitute_identifier(signature.parameter_name.clone(), interpolations)?;
            signature.parameter_type =
                substitute_type_node(signature.parameter_type.clone(), interpolations)?;
            signature.type_node =
                substitute_type_node(signature.type_node.clone(), interpolations)?;
        }
        InterfaceMemberKind::CallSignature(signature)
        | InterfaceMemberKind::ConstructSignature(signature) => {
            signature.type_parameters = signature
                .type_parameters
                .clone()
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            signature.parameters =
                substitute_parameter_list(signature.parameters.clone(), interpolations)?;
            signature.return_type =
                substitute_type_node(signature.return_type.clone(), interpolations)?;
        }
    }
    Ok(())
}

pub(super) fn substitute_type_alias_declaration(
    mut alias: TypeAliasDeclaration,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<TypeAliasDeclaration> {
    alias.annotations = substitute_annotations(alias.annotations, interpolations)?;
    alias.name = substitute_identifier(alias.name, interpolations)?;
    alias.type_parameters = alias
        .type_parameters
        .into_iter()
        .map(|parameter| substitute_type_parameter(parameter, interpolations))
        .collect::<MacroResult<Vec<_>>>()?;
    if let Some(return_type) = alias.return_type.take() {
        alias.return_type = Some(substitute_type_node(return_type, interpolations)?);
    }
    alias.body = match alias.body {
        TypeAliasBody::Alias(type_node) => {
            TypeAliasBody::Alias(substitute_type_node(type_node, interpolations)?)
        }
        TypeAliasBody::Computation(block) => {
            TypeAliasBody::Computation(substitute_type_computation_block(block, interpolations)?)
        }
    };
    Ok(alias)
}

pub(super) fn substitute_type_computation_block(
    block: TypeComputationBlock,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<TypeComputationBlock> {
    let statements = block
        .statements
        .into_iter()
        .map(|statement| substitute_type_computation_statement(statement, interpolations))
        .collect::<MacroResult<Vec<_>>>()?;
    Ok(TypeComputationBlock {
        span: block.span,
        statements,
    })
}

pub(super) fn substitute_type_computation_statement(
    statement: TypeComputationStatement,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<TypeComputationStatement> {
    match statement {
        TypeComputationStatement::TypeAlias(alias) => Ok(TypeComputationStatement::TypeAlias(
            substitute_type_alias_declaration(alias, interpolations)?,
        )),
        TypeComputationStatement::Return(mut return_type) => {
            return_type.type_node = substitute_type_node(return_type.type_node, interpolations)?;
            Ok(TypeComputationStatement::Return(return_type))
        }
        TypeComputationStatement::If(if_statement) => {
            Ok(TypeComputationStatement::If(TypeComputationIfStatement {
                span: if_statement.span,
                condition: substitute_type_node(if_statement.condition, interpolations)?,
                then_branch: substitute_type_computation_block(
                    if_statement.then_branch,
                    interpolations,
                )?,
                else_branch: match if_statement.else_branch {
                    Some(else_branch) => Some(Box::new(substitute_type_computation_statement(
                        *else_branch,
                        interpolations,
                    )?)),
                    None => None,
                },
            }))
        }
        TypeComputationStatement::Block(block) => Ok(TypeComputationStatement::Block(
            substitute_type_computation_block(block, interpolations)?,
        )),
    }
}

pub(super) fn substitute_interface_member(
    member: InterfaceMember,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<InterfaceMember> {
    let span = member.span;
    if let Some(value) = take_single_interpolation(interpolations, span)? {
        let mut annotations = substitute_annotations(member.annotations, interpolations)?;
        let mut member = value_to_interface_member(value, span)?;
        annotations.append(&mut member.annotations);
        member.annotations = annotations;
        return Ok(member);
    }
    let annotations = substitute_annotations(member.annotations, interpolations)?;
    let mut kind = member.kind;
    substitute_interface_member_kind(&mut kind, interpolations)?;
    Ok(InterfaceMember {
        span,
        annotations,
        kind,
    })
}

pub(super) fn substitute_identifier(
    identifier: Identifier,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<Identifier> {
    if let Some(value) = take_single_interpolation(interpolations, identifier.span)? {
        return value_to_identifier(value, identifier.span);
    }
    Ok(identifier)
}

pub(super) fn substitute_entity_name(
    entity_name: EntityName,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<EntityName> {
    Ok(EntityName {
        span: entity_name.span,
        segments: entity_name
            .segments
            .into_iter()
            .map(|segment| substitute_identifier(segment, interpolations))
            .collect::<MacroResult<Vec<_>>>()?,
    })
}

pub(super) fn substitute_annotations(
    annotations: Vec<Annotation>,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<Vec<Annotation>> {
    annotations
        .into_iter()
        .map(|annotation| substitute_annotation(annotation, interpolations))
        .collect()
}

pub(super) fn substitute_annotation(
    annotation: Annotation,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<Annotation> {
    if let Some(value) = take_single_interpolation(interpolations, annotation.span)? {
        return value_to_annotation(value, annotation.span);
    }
    Ok(Annotation {
        span: annotation.span,
        name: substitute_entity_name(annotation.name, interpolations)?,
        arguments: annotation
            .arguments
            .into_iter()
            .map(|argument| match argument {
                AnnotationArgument::Expression(expression) => Ok(AnnotationArgument::Expression(
                    substitute_expression(expression, interpolations)?,
                )),
                AnnotationArgument::Type(type_node) => Ok(AnnotationArgument::Type(
                    substitute_type_node(type_node, interpolations)?,
                )),
                AnnotationArgument::Spread(spread) => {
                    Ok(AnnotationArgument::Spread(SpreadElement {
                        span: spread.span,
                        argument: Box::new(substitute_expression(
                            *spread.argument,
                            interpolations,
                        )?),
                    }))
                }
            })
            .collect::<MacroResult<Vec<_>>>()?,
    })
}

pub(super) fn substitute_module_export_name(
    name: ModuleExportName,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<ModuleExportName> {
    Ok(match name {
        ModuleExportName::Identifier(identifier) => {
            ModuleExportName::Identifier(substitute_identifier(identifier, interpolations)?)
        }
        ModuleExportName::String(string) => ModuleExportName::String(string),
    })
}

pub(super) fn substitute_type_parameter(
    parameter: TypeParameter,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<TypeParameter> {
    Ok(TypeParameter {
        span: parameter.span,
        name: substitute_identifier(parameter.name, interpolations)?,
        constraint: parameter
            .constraint
            .map(|constraint| substitute_type_node(constraint, interpolations))
            .transpose()?,
        default: parameter
            .default
            .map(|default| substitute_type_node(default, interpolations))
            .transpose()?,
    })
}

pub(super) fn substitute_parameter(
    parameter: Parameter,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<Parameter> {
    if let Some(value) = take_single_interpolation(interpolations, parameter.span)? {
        return value_to_parameter(value, parameter.span);
    }
    Ok(Parameter {
        span: parameter.span,
        annotations: substitute_annotations(parameter.annotations, interpolations)?,
        pattern: substitute_binding_pattern(parameter.pattern, interpolations)?,
        type_node: parameter
            .type_node
            .map(|type_node| substitute_type_node(type_node, interpolations))
            .transpose()?,
        default_value: parameter
            .default_value
            .map(|value| substitute_expression(value, interpolations))
            .transpose()?,
        is_rest: parameter.is_rest,
        optional: parameter.optional,
        modifiers: parameter.modifiers,
    })
}

pub(super) fn substitute_member_name(
    name: MemberName,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<MemberName> {
    Ok(match name {
        MemberName::Identifier(identifier) => {
            MemberName::Identifier(substitute_identifier(identifier, interpolations)?)
        }
        MemberName::String(string) => MemberName::String(string),
        MemberName::Number { span, text } => MemberName::Number { span, text },
        MemberName::Computed(expression) => MemberName::Computed(Box::new(substitute_expression(
            *expression,
            interpolations,
        )?)),
    })
}

pub(super) fn substitute_block(
    block: BlockStatement,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<BlockStatement> {
    Ok(BlockStatement {
        span: block.span,
        statements: substitute_statement_list(block.statements, interpolations)?,
    })
}

pub(super) fn substitute_expression(
    expression: Expression,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<Expression> {
    if let Some(value) = take_single_interpolation(interpolations, expression.span)? {
        return value_to_expression(value, expression.span);
    }
    let span = expression.span;
    let kind = match expression.kind {
        ExpressionKind::Identifier(identifier) => {
            ExpressionKind::Identifier(substitute_identifier(identifier, interpolations)?)
        }
        ExpressionKind::IntLiteral(value) => ExpressionKind::IntLiteral(value),
        ExpressionKind::FloatLiteral(value) => ExpressionKind::FloatLiteral(value),
        ExpressionKind::StringLiteral(value) => ExpressionKind::StringLiteral(value),
        ExpressionKind::BooleanLiteral(value) => ExpressionKind::BooleanLiteral(value),
        ExpressionKind::NullLiteral => ExpressionKind::NullLiteral,
        ExpressionKind::UndefinedLiteral => ExpressionKind::UndefinedLiteral,
        ExpressionKind::This => ExpressionKind::This,
        ExpressionKind::Super => ExpressionKind::Super,
        ExpressionKind::ArrayLiteral(elements) => {
            ExpressionKind::ArrayLiteral(substitute_array_elements(elements, interpolations)?)
        }
        ExpressionKind::Parenthesized(inner) => {
            ExpressionKind::Parenthesized(Box::new(substitute_expression(*inner, interpolations)?))
        }
        ExpressionKind::Unary { operator, operand } => ExpressionKind::Unary {
            operator,
            operand: Box::new(substitute_expression(*operand, interpolations)?),
        },
        ExpressionKind::Update {
            operator,
            prefix,
            operand,
        } => ExpressionKind::Update {
            operator,
            prefix,
            operand: Box::new(substitute_expression(*operand, interpolations)?),
        },
        ExpressionKind::Binary {
            left,
            operator,
            right,
        } => ExpressionKind::Binary {
            left: Box::new(substitute_expression(*left, interpolations)?),
            operator,
            right: Box::new(substitute_expression(*right, interpolations)?),
        },
        ExpressionKind::InstanceOf { value, type_node } => ExpressionKind::InstanceOf {
            value: Box::new(substitute_expression(*value, interpolations)?),
            type_node: substitute_type_node(type_node, interpolations)?,
        },
        ExpressionKind::Conditional {
            condition,
            when_true,
            when_false,
        } => ExpressionKind::Conditional {
            condition: Box::new(substitute_expression(*condition, interpolations)?),
            when_true: Box::new(substitute_expression(*when_true, interpolations)?),
            when_false: Box::new(substitute_expression(*when_false, interpolations)?),
        },
        ExpressionKind::Assignment {
            target,
            operator,
            value,
        } => ExpressionKind::Assignment {
            target: Box::new(substitute_expression(*target, interpolations)?),
            operator,
            value: Box::new(substitute_expression(*value, interpolations)?),
        },
        ExpressionKind::Call {
            callee,
            type_arguments,
            arguments,
            trailing_closure,
            optional,
        } => ExpressionKind::Call {
            callee: Box::new(substitute_expression(*callee, interpolations)?),
            type_arguments: substitute_type_list(type_arguments, interpolations)?,
            arguments: substitute_call_arguments(arguments, interpolations)?,
            trailing_closure: trailing_closure
                .map(|closure| substitute_arrow_function(*closure, interpolations))
                .transpose()?
                .map(Box::new),
            optional,
        },
        ExpressionKind::Member {
            object,
            property,
            optional,
        } => ExpressionKind::Member {
            object: Box::new(substitute_expression(*object, interpolations)?),
            property: substitute_identifier(property, interpolations)?,
            optional,
        },
        ExpressionKind::Index {
            object,
            index,
            optional,
        } => ExpressionKind::Index {
            object: Box::new(substitute_expression(*object, interpolations)?),
            index: Box::new(substitute_expression(*index, interpolations)?),
            optional,
        },
        ExpressionKind::New {
            callee,
            type_arguments,
            arguments,
            trailing_closure,
        } => ExpressionKind::New {
            callee: Box::new(substitute_expression(*callee, interpolations)?),
            type_arguments: substitute_type_list(type_arguments, interpolations)?,
            arguments: substitute_call_arguments(arguments, interpolations)?,
            trailing_closure: trailing_closure
                .map(|closure| substitute_arrow_function(*closure, interpolations))
                .transpose()?
                .map(Box::new),
        },
        ExpressionKind::Await(inner) => {
            ExpressionKind::Await(Box::new(substitute_expression(*inner, interpolations)?))
        }
        ExpressionKind::Yield(yield_expression) => ExpressionKind::Yield(YieldExpression {
            span: yield_expression.span,
            delegate: yield_expression.delegate,
            argument: yield_expression
                .argument
                .map(|argument| substitute_expression(*argument, interpolations))
                .transpose()?
                .map(Box::new),
        }),
        ExpressionKind::Arrow(arrow) => {
            ExpressionKind::Arrow(Box::new(substitute_arrow_function(*arrow, interpolations)?))
        }
        ExpressionKind::Function(function) => ExpressionKind::Function(Box::new(
            substitute_function_expression(*function, interpolations)?,
        )),
        ExpressionKind::Class(class) => ExpressionKind::Class(Box::new(
            substitute_class_expression(*class, interpolations)?,
        )),
        ExpressionKind::Import(import) => ExpressionKind::Import(Box::new(ImportExpression {
            span: import.span,
            argument: Box::new(substitute_expression(*import.argument, interpolations)?),
        })),
        ExpressionKind::As {
            expression: inner,
            type_node,
        } => ExpressionKind::As {
            expression: Box::new(substitute_expression(*inner, interpolations)?),
            type_node: substitute_type_node(type_node, interpolations)?,
        },
        ExpressionKind::Match(match_expression) => ExpressionKind::Match(Box::new(
            substitute_match_expression(*match_expression, interpolations)?,
        )),
        ExpressionKind::Template(template) => ExpressionKind::Template(TemplateLiteral {
            span: template.span,
            quasis: template.quasis,
            expressions: template
                .expressions
                .into_iter()
                .map(|expression| substitute_expression(expression, interpolations))
                .collect::<MacroResult<Vec<_>>>()?,
        }),
        ExpressionKind::Quote(_) => {
            return Err(MacroError::new(
                span,
                "macro-unsupported",
                "nested quote expressions are not supported by macro V1",
            ));
        }
        ExpressionKind::Annotation(annotation) => ExpressionKind::Annotation(Box::new(
            substitute_annotation(*annotation, interpolations)?,
        )),
    };
    Ok(Expression { span, kind })
}

pub(super) fn substitute_call_arguments(
    arguments: Vec<CallArgument>,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<Vec<CallArgument>> {
    let mut result = Vec::with_capacity(arguments.len());
    for argument in arguments {
        match argument {
            CallArgument::Expression(expression) => {
                if let Some(value) = take_spread_interpolation(interpolations, expression.span)? {
                    let MacroValue::Array(values) = value else {
                        return Err(MacroError::new(
                            expression.span,
                            "macro-quote-interpolation",
                            "a spread quote interpolation requires an array of AST expressions",
                        ));
                    };
                    for value in values {
                        result.push(CallArgument::Expression(value_to_expression(
                            value,
                            expression.span,
                        )?));
                    }
                } else {
                    result.push(CallArgument::Expression(substitute_expression(
                        expression,
                        interpolations,
                    )?));
                }
            }
            CallArgument::Spread(spread) => result.push(CallArgument::Spread(SpreadElement {
                span: spread.span,
                argument: Box::new(substitute_expression(*spread.argument, interpolations)?),
            })),
        }
    }
    Ok(result)
}

pub(super) fn substitute_array_elements(
    elements: Vec<ArrayElement>,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<Vec<ArrayElement>> {
    let mut result = Vec::with_capacity(elements.len());
    for element in elements {
        match element {
            ArrayElement::Expression(expression) => {
                if let Some(value) = take_spread_interpolation(interpolations, expression.span)? {
                    let MacroValue::Array(values) = value else {
                        return Err(MacroError::new(
                            expression.span,
                            "macro-quote-interpolation",
                            "a spread quote interpolation requires an array of AST expressions",
                        ));
                    };
                    for value in values {
                        result.push(ArrayElement::Expression(value_to_expression(
                            value,
                            expression.span,
                        )?));
                    }
                } else {
                    result.push(ArrayElement::Expression(substitute_expression(
                        expression,
                        interpolations,
                    )?));
                }
            }
            ArrayElement::Spread(spread) => result.push(ArrayElement::Spread(SpreadElement {
                span: spread.span,
                argument: Box::new(substitute_expression(*spread.argument, interpolations)?),
            })),
            ArrayElement::Hole => result.push(ArrayElement::Hole),
        }
    }
    Ok(result)
}

pub(super) fn substitute_arrow_function(
    arrow: ArrowFunctionExpression,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<ArrowFunctionExpression> {
    Ok(ArrowFunctionExpression {
        span: arrow.span,
        parameter_list_end: arrow.parameter_list_end,
        type_parameters: arrow
            .type_parameters
            .into_iter()
            .map(|parameter| substitute_type_parameter(parameter, interpolations))
            .collect::<MacroResult<Vec<_>>>()?,
        parameters: substitute_parameter_list(arrow.parameters, interpolations)?,
        return_type: arrow
            .return_type
            .map(|type_node| substitute_type_node(type_node, interpolations))
            .transpose()?,
        body: match arrow.body {
            ArrowFunctionBody::Block(block) => {
                ArrowFunctionBody::Block(substitute_block(block, interpolations)?)
            }
            ArrowFunctionBody::Expression(expression) => ArrowFunctionBody::Expression(Box::new(
                substitute_expression(*expression, interpolations)?,
            )),
        },
        is_async: arrow.is_async,
    })
}

pub(super) fn substitute_function_expression(
    function: FunctionExpression,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<FunctionExpression> {
    Ok(FunctionExpression {
        span: function.span,
        type_parameters: function
            .type_parameters
            .into_iter()
            .map(|parameter| substitute_type_parameter(parameter, interpolations))
            .collect::<MacroResult<Vec<_>>>()?,
        parameters: substitute_parameter_list(function.parameters, interpolations)?,
        return_type: function
            .return_type
            .map(|type_node| substitute_type_node(type_node, interpolations))
            .transpose()?,
        body: substitute_block(function.body, interpolations)?,
        is_async: function.is_async,
    })
}

pub(super) fn substitute_class_expression(
    class: ClassExpression,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<ClassExpression> {
    Ok(ClassExpression {
        span: class.span,
        name: class
            .name
            .map(|name| substitute_identifier(name, interpolations))
            .transpose()?,
        is_abstract: class.is_abstract,
        type_parameters: class
            .type_parameters
            .into_iter()
            .map(|parameter| substitute_type_parameter(parameter, interpolations))
            .collect::<MacroResult<Vec<_>>>()?,
        extends: match class.extends {
            Some(ClassHeritage::Type(type_node)) => Some(ClassHeritage::Type(
                substitute_type_node(type_node, interpolations)?,
            )),
            Some(ClassHeritage::Expression(expression)) => Some(ClassHeritage::Expression(
                substitute_expression(expression, interpolations)?,
            )),
            None => None,
        },
        implements: substitute_type_list(class.implements, interpolations)?,
        members: substitute_class_member_list(class.members, interpolations)?,
    })
}

pub(super) fn substitute_match_expression(
    match_expression: MatchExpression,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<MatchExpression> {
    Ok(MatchExpression {
        span: match_expression.span,
        subject: Box::new(substitute_expression(
            *match_expression.subject,
            interpolations,
        )?),
        arms: match_expression
            .arms
            .into_iter()
            .map(|arm| {
                Ok(MatchArm {
                    span: arm.span,
                    pattern: substitute_pattern(arm.pattern, interpolations)?,
                    guard: arm
                        .guard
                        .map(|guard| substitute_expression(guard, interpolations))
                        .transpose()?,
                    body: match arm.body {
                        MatchArmBody::Expression(expression) => MatchArmBody::Expression(Box::new(
                            substitute_expression(*expression, interpolations)?,
                        )),
                        MatchArmBody::Block(block) => {
                            MatchArmBody::Block(substitute_block(block, interpolations)?)
                        }
                    },
                })
            })
            .collect::<MacroResult<Vec<_>>>()?,
    })
}

pub(super) fn substitute_type_node(
    type_node: TypeNode,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<TypeNode> {
    if let Some(value) = take_single_interpolation(interpolations, type_node.span)? {
        return value_to_type_node(value, type_node.span);
    }
    let span = type_node.span;
    let kind = match type_node.kind {
        TypeNodeKind::Named { name, arguments } => TypeNodeKind::Named {
            name: substitute_identifier(name, interpolations)?,
            arguments: substitute_type_list(arguments, interpolations)?,
        },
        TypeNodeKind::Qualified { name, arguments } => TypeNodeKind::Qualified {
            name: substitute_entity_name(name, interpolations)?,
            arguments: substitute_type_list(arguments, interpolations)?,
        },
        TypeNodeKind::Infer { name, constraint } => TypeNodeKind::Infer {
            name: substitute_identifier(name, interpolations)?,
            constraint: constraint
                .map(|constraint| substitute_type_node(*constraint, interpolations))
                .transpose()?
                .map(Box::new),
        },
        TypeNodeKind::Wildcard => TypeNodeKind::Wildcard,
        TypeNodeKind::Literal(literal) => TypeNodeKind::Literal(literal),
        TypeNodeKind::TypeQuery(query) => TypeNodeKind::TypeQuery(TypeQuery {
            span: query.span,
            operand: match query.operand {
                TypeQueryOperand::EntityName(name) => {
                    TypeQueryOperand::EntityName(substitute_entity_name(name, interpolations)?)
                }
                TypeQueryOperand::Import(import) => TypeQueryOperand::Import(import),
            },
        }),
        TypeNodeKind::Array(inner) => {
            TypeNodeKind::Array(Box::new(substitute_type_node(*inner, interpolations)?))
        }
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => TypeNodeKind::IndexedAccess {
            object_type: Box::new(substitute_type_node(*object_type, interpolations)?),
            index_type: Box::new(substitute_type_node(*index_type, interpolations)?),
        },
        TypeNodeKind::Readonly(inner) => {
            TypeNodeKind::Readonly(Box::new(substitute_type_node(*inner, interpolations)?))
        }
        TypeNodeKind::Tuple(elements) => {
            TypeNodeKind::Tuple(substitute_type_list(elements, interpolations)?)
        }
        TypeNodeKind::Union(members) => {
            TypeNodeKind::Union(substitute_type_list(members, interpolations)?)
        }
        TypeNodeKind::Intersection(members) => {
            TypeNodeKind::Intersection(substitute_type_list(members, interpolations)?)
        }
        TypeNodeKind::Optional(inner) => {
            TypeNodeKind::Optional(Box::new(substitute_type_node(*inner, interpolations)?))
        }
        TypeNodeKind::Rest(inner) => {
            TypeNodeKind::Rest(Box::new(substitute_type_node(*inner, interpolations)?))
        }
        TypeNodeKind::NamedTupleElement {
            name,
            optional,
            type_node,
        } => TypeNodeKind::NamedTupleElement {
            name: substitute_identifier(name, interpolations)?,
            optional,
            type_node: Box::new(substitute_type_node(*type_node, interpolations)?),
        },
        TypeNodeKind::Parenthesized(inner) => {
            TypeNodeKind::Parenthesized(Box::new(substitute_type_node(*inner, interpolations)?))
        }
        TypeNodeKind::Function(function) => {
            TypeNodeKind::Function(substitute_type_function(function, interpolations)?)
        }
        TypeNodeKind::Conditional {
            check_type,
            extends_type,
            true_type,
            false_type,
        } => TypeNodeKind::Conditional {
            check_type: Box::new(substitute_type_node(*check_type, interpolations)?),
            extends_type: Box::new(substitute_type_node(*extends_type, interpolations)?),
            true_type: Box::new(substitute_type_node(*true_type, interpolations)?),
            false_type: Box::new(substitute_type_node(*false_type, interpolations)?),
        },
        TypeNodeKind::Comparison {
            left,
            operator,
            right,
        } => TypeNodeKind::Comparison {
            left: Box::new(substitute_type_node(*left, interpolations)?),
            operator,
            right: Box::new(substitute_type_node(*right, interpolations)?),
        },
        TypeNodeKind::Object(object) => TypeNodeKind::Object(TypeObject {
            members: object
                .members
                .into_iter()
                .map(|member| substitute_type_member(member, interpolations))
                .collect::<MacroResult<Vec<_>>>()?,
        }),
        TypeNodeKind::Mapped(mapped) => TypeNodeKind::Mapped(TypeMapped {
            type_parameter: substitute_identifier(mapped.type_parameter, interpolations)?,
            constraint: Box::new(substitute_type_node(*mapped.constraint, interpolations)?),
            name_type: mapped
                .name_type
                .map(|name_type| substitute_type_node(*name_type, interpolations))
                .transpose()?
                .map(Box::new),
            value_type: Box::new(substitute_type_node(*mapped.value_type, interpolations)?),
            optional: mapped.optional,
            readonly: mapped.readonly,
        }),
        TypeNodeKind::TemplateLiteral(template) => {
            TypeNodeKind::TemplateLiteral(TemplateLiteralType {
                quasis: template.quasis,
                types: substitute_type_list(template.types, interpolations)?,
            })
        }
        TypeNodeKind::Match(type_match) => TypeNodeKind::Match(substitute_type_match_expression(
            type_match,
            interpolations,
        )?),
    };
    Ok(TypeNode { span, kind })
}

pub(super) fn substitute_type_function(
    function: TypeFunction,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<TypeFunction> {
    Ok(TypeFunction {
        type_parameters: function
            .type_parameters
            .into_iter()
            .map(|parameter| substitute_type_parameter(parameter, interpolations))
            .collect::<MacroResult<Vec<_>>>()?,
        parameters: function
            .parameters
            .into_iter()
            .map(|parameter| {
                Ok(TypeFunctionParameter {
                    span: parameter.span,
                    name: parameter
                        .name
                        .map(|name| substitute_identifier(name, interpolations))
                        .transpose()?,
                    type_node: substitute_type_node(parameter.type_node, interpolations)?,
                    optional: parameter.optional,
                    is_rest: parameter.is_rest,
                })
            })
            .collect::<MacroResult<Vec<_>>>()?,
        type_node: Box::new(substitute_type_node(*function.type_node, interpolations)?),
        is_construct: function.is_construct,
    })
}

pub(super) fn substitute_type_member(
    member: TypeMember,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<TypeMember> {
    let kind = match member.kind {
        TypeMemberKind::Property(property) => TypeMemberKind::Property(TypePropertySignature {
            span: property.span,
            readonly: property.readonly,
            name: substitute_type_member_name(property.name, interpolations)?,
            optional: property.optional,
            type_node: substitute_type_node(property.type_node, interpolations)?,
        }),
        TypeMemberKind::Method(method) => {
            TypeMemberKind::Method(substitute_type_method_signature(method, interpolations)?)
        }
        TypeMemberKind::Getter(method) => {
            TypeMemberKind::Getter(substitute_type_method_signature(method, interpolations)?)
        }
        TypeMemberKind::Setter(method) => {
            TypeMemberKind::Setter(substitute_type_method_signature(method, interpolations)?)
        }
        TypeMemberKind::IndexSignature(signature) => {
            TypeMemberKind::IndexSignature(IndexSignatureDeclaration {
                span: signature.span,
                readonly: signature.readonly,
                parameter_name: substitute_identifier(signature.parameter_name, interpolations)?,
                parameter_type: substitute_type_node(signature.parameter_type, interpolations)?,
                type_node: substitute_type_node(signature.type_node, interpolations)?,
            })
        }
        TypeMemberKind::CallSignature(function) => {
            TypeMemberKind::CallSignature(substitute_type_function(function, interpolations)?)
        }
        TypeMemberKind::ConstructSignature(function) => {
            TypeMemberKind::ConstructSignature(substitute_type_function(function, interpolations)?)
        }
    };
    Ok(TypeMember {
        span: member.span,
        kind,
    })
}

pub(super) fn substitute_type_method_signature(
    method: TypeMethodSignature,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<TypeMethodSignature> {
    Ok(TypeMethodSignature {
        span: method.span,
        name: substitute_type_member_name(method.name, interpolations)?,
        optional: method.optional,
        type_parameters: method
            .type_parameters
            .into_iter()
            .map(|parameter| substitute_type_parameter(parameter, interpolations))
            .collect::<MacroResult<Vec<_>>>()?,
        parameters: method
            .parameters
            .into_iter()
            .map(|parameter| {
                Ok(TypeFunctionParameter {
                    span: parameter.span,
                    name: parameter
                        .name
                        .map(|name| substitute_identifier(name, interpolations))
                        .transpose()?,
                    type_node: substitute_type_node(parameter.type_node, interpolations)?,
                    optional: parameter.optional,
                    is_rest: parameter.is_rest,
                })
            })
            .collect::<MacroResult<Vec<_>>>()?,
        return_type: method
            .return_type
            .map(|type_node| substitute_type_node(type_node, interpolations))
            .transpose()?,
    })
}

pub(super) fn substitute_type_member_name(
    name: TypeMemberName,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<TypeMemberName> {
    Ok(match name {
        TypeMemberName::Identifier(identifier) => {
            TypeMemberName::Identifier(substitute_identifier(identifier, interpolations)?)
        }
        TypeMemberName::String(string) => TypeMemberName::String(string),
        TypeMemberName::Number { span, text } => TypeMemberName::Number { span, text },
    })
}

pub(super) fn substitute_type_match_expression(
    type_match: TypeMatchExpression,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<TypeMatchExpression> {
    Ok(TypeMatchExpression {
        span: type_match.span,
        subject: Box::new(substitute_type_node(*type_match.subject, interpolations)?),
        arms: type_match
            .arms
            .into_iter()
            .map(|arm| {
                Ok(TypeMatchArm {
                    span: arm.span,
                    pattern: substitute_type_node(arm.pattern, interpolations)?,
                    guard: arm
                        .guard
                        .map(|guard| substitute_type_node(guard, interpolations))
                        .transpose()?,
                    body: match arm.body {
                        TypeMatchArmBody::Type(type_node) => {
                            TypeMatchArmBody::Type(substitute_type_node(type_node, interpolations)?)
                        }
                        TypeMatchArmBody::Block(block) => TypeMatchArmBody::Block(
                            substitute_type_match_block(block, interpolations)?,
                        ),
                    },
                })
            })
            .collect::<MacroResult<Vec<_>>>()?,
    })
}

pub(super) fn substitute_type_match_block(
    block: TypeMatchBlock,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<TypeMatchBlock> {
    Ok(TypeMatchBlock {
        span: block.span,
        statements: block
            .statements
            .into_iter()
            .map(|statement| match statement {
                TypeMatchBlockStatement::Yield { span, type_node } => {
                    Ok(TypeMatchBlockStatement::Yield {
                        span,
                        type_node: substitute_type_node(type_node, interpolations)?,
                    })
                }
                TypeMatchBlockStatement::Return { span, type_node } => {
                    Ok(TypeMatchBlockStatement::Return {
                        span,
                        type_node: substitute_type_node(type_node, interpolations)?,
                    })
                }
                TypeMatchBlockStatement::Expression {
                    span,
                    type_node,
                    has_semicolon,
                } => Ok(TypeMatchBlockStatement::Expression {
                    span,
                    type_node: substitute_type_node(type_node, interpolations)?,
                    has_semicolon,
                }),
            })
            .collect::<MacroResult<Vec<_>>>()?,
    })
}

pub(super) fn substitute_pattern(
    pattern: Pattern,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<Pattern> {
    if let Some(value) = take_single_interpolation(interpolations, pattern.span)? {
        return value_to_pattern(value, pattern.span);
    }
    let kind = match pattern.kind {
        PatternKind::Wildcard => PatternKind::Wildcard,
        PatternKind::Hole => PatternKind::Hole,
        PatternKind::Binding(identifier) => {
            PatternKind::Binding(substitute_identifier(identifier, interpolations)?)
        }
        PatternKind::Literal(literal) => PatternKind::Literal(literal),
        PatternKind::FloatConstant(identifier) => {
            PatternKind::FloatConstant(substitute_identifier(identifier, interpolations)?)
        }
        PatternKind::Type { binding, type_node } => PatternKind::Type {
            binding: binding
                .map(|binding| substitute_identifier(binding, interpolations))
                .transpose()?,
            type_node: substitute_type_node(type_node, interpolations)?,
        },
        PatternKind::Or(patterns) => PatternKind::Or(
            patterns
                .into_iter()
                .map(|pattern| substitute_pattern(pattern, interpolations))
                .collect::<MacroResult<Vec<_>>>()?,
        ),
        PatternKind::Array(array) => PatternKind::Array(ArrayPattern {
            span: array.span,
            elements: array
                .elements
                .into_iter()
                .map(|pattern| substitute_pattern(pattern, interpolations))
                .collect::<MacroResult<Vec<_>>>()?,
        }),
        PatternKind::Enum {
            name,
            member,
            payload,
        } => PatternKind::Enum {
            name: substitute_entity_name(name, interpolations)?,
            member: substitute_identifier(member, interpolations)?,
            payload: payload
                .map(|payload| {
                    payload
                        .into_iter()
                        .map(|pattern| substitute_pattern(pattern, interpolations))
                        .collect::<MacroResult<Vec<_>>>()
                })
                .transpose()?,
        },
        PatternKind::Rest(inner) => {
            PatternKind::Rest(Box::new(substitute_pattern(*inner, interpolations)?))
        }
    };
    Ok(Pattern {
        span: pattern.span,
        kind,
    })
}
