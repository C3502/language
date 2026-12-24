//! Macros: expansion.

use super::*;

pub(super) fn resolve_macro<'a>(
    world: &'a World,
    module: usize,
    name: &str,
) -> Option<(MacroReference, &'a MacroDeclaration)> {
    let current = &world.modules[module];
    let reference = if let Some(index) = current.macro_names.get(name) {
        MacroReference {
            module,
            name: *index,
        }
    } else {
        match current.imports.get(name) {
            Some(ImportBinding::Macro(reference)) => *reference,
            _ => return None,
        }
    };
    let declaration = world
        .modules
        .get(reference.module)?
        .macros
        .get(reference.name)?;
    Some((reference, declaration))
}

pub(super) fn resolve_annotation_macro<'a>(
    world: &'a World,
    module: usize,
    annotation: &Annotation,
) -> Option<(MacroReference, &'a MacroDeclaration)> {
    let mut module = module;
    if let Some(origin) = annotation.name.segments.first()?.quote_origin.as_deref() {
        module = world.quote_definition_module(origin, module)?;
    }
    match annotation.name.segments.as_slice() {
        [name] => resolve_macro(world, module, &name.name),
        [namespace, name] => {
            let ImportBinding::Namespace(target) =
                world.modules[module].imports.get(&namespace.name)?
            else {
                return None;
            };
            let ImportBinding::Macro(reference) = world.modules[*target].exports.get(&name.name)?
            else {
                return None;
            };
            let declaration = world
                .modules
                .get(reference.module)?
                .macros
                .get(reference.name)?;
            Some((*reference, declaration))
        }
        _ => None,
    }
}

pub(super) fn expand_statement_list(
    world: &World,
    module: usize,
    statements: Vec<Statement>,
    depth: usize,
    state: &mut ExpansionState,
) -> Vec<Statement> {
    let mut expanded = Vec::new();
    for statement in statements {
        expanded.extend(expand_statement(world, module, statement, depth, state));
    }
    expanded
}

pub(super) fn expand_statement(
    world: &World,
    module: usize,
    statement: Statement,
    depth: usize,
    state: &mut ExpansionState,
) -> Vec<Statement> {
    if depth > MAX_EXPANSION_DEPTH {
        state.push_error(MacroError::new(
            statement.span,
            "macro-recursion-limit",
            format!("macro expansion exceeded the depth limit of {MAX_EXPANSION_DEPTH}"),
        ));
        return vec![statement];
    }
    if let Err(error) = state.tick(statement.span) {
        state.push_error(error);
        return vec![statement];
    }

    if let StatementKind::Export(export) = statement.kind {
        let export_span = export.span;
        return match export.kind {
            ExportKind::Declaration(declaration) => {
                expand_statement(world, module, *declaration, depth, state)
                    .into_iter()
                    .map(|declaration| {
                        if matches!(declaration.kind, StatementKind::Export(_)) {
                            declaration
                        } else {
                            Statement {
                                span: export_span,
                                kind: StatementKind::Export(ExportDeclaration {
                                    span: export_span,
                                    kind: ExportKind::Declaration(Box::new(declaration)),
                                }),
                            }
                        }
                    })
                    .collect()
            }
            ExportKind::DefaultDeclaration(declaration) => {
                expand_statement(world, module, *declaration, depth, state)
                    .into_iter()
                    .map(|declaration| {
                        if matches!(declaration.kind, StatementKind::Export(_)) {
                            declaration
                        } else {
                            Statement {
                                span: export_span,
                                kind: StatementKind::Export(ExportDeclaration {
                                    span: export_span,
                                    kind: ExportKind::DefaultDeclaration(Box::new(declaration)),
                                }),
                            }
                        }
                    })
                    .collect()
            }
            ExportKind::DefaultExpression(mut expression) => {
                expand_expression_children(world, module, &mut expression, depth + 1, state);
                vec![Statement {
                    span: statement.span,
                    kind: StatementKind::Export(ExportDeclaration {
                        span: export_span,
                        kind: ExportKind::DefaultExpression(expression),
                    }),
                }]
            }
            other => vec![Statement {
                span: statement.span,
                kind: StatementKind::Export(ExportDeclaration {
                    span: export_span,
                    kind: other,
                }),
            }],
        };
    }

    let annotations = statement_annotations(&statement)
        .cloned()
        .unwrap_or_default();
    let mut macro_calls = Vec::new();
    for annotation in &annotations {
        if let Some((reference, declaration)) = resolve_annotation_macro(world, module, annotation)
        {
            macro_calls.push((annotation.clone(), reference, declaration.clone()));
        }
    }

    let mut current = vec![statement];
    let macro_count = macro_calls.len();
    for (macro_index, (annotation, reference, declaration)) in macro_calls.into_iter().enumerate() {
        let mut next = Vec::new();
        for candidate in current {
            let mut candidate = remove_annotation_from_statement(candidate, &annotation);
            match execute_statement_macro(
                world,
                module,
                &reference,
                &declaration,
                &annotation,
                &mut candidate,
                state,
            ) {
                Ok(MacroOutcome::Keep(updated)) => next.push(updated),
                Ok(MacroOutcome::Replace(statements)) => {
                    if statements.len() > 1 && macro_index + 1 < macro_count {
                        state.push_error(MacroError::new(
                            annotation.span,
                            "macro-expansion",
                            "a macro that expands to multiple statements cannot be followed by another macro on the same target",
                        ));
                    }
                    next.extend(statements);
                }
                Err(error) => {
                    state.push_error(error);
                    next.push(candidate);
                }
            }
        }
        current = next;
    }

    let mut expanded = Vec::new();
    for statement in current {
        let has_follow_up_macro = statement_annotations(&statement).is_some_and(|annotations| {
            annotations
                .iter()
                .any(|annotation| resolve_annotation_macro(world, module, annotation).is_some())
        });
        if has_follow_up_macro {
            expanded.extend(expand_statement(world, module, statement, depth + 1, state));
        } else {
            expanded.push(expand_statement_children(
                world, module, statement, depth, state,
            ));
        }
    }
    expanded
}

pub(super) fn expand_statement_children(
    world: &World,
    module: usize,
    mut statement: Statement,
    depth: usize,
    state: &mut ExpansionState,
) -> Statement {
    match &mut statement.kind {
        StatementKind::Function(function) => {
            function.parameters = expand_parameters(
                world,
                module,
                std::mem::take(&mut function.parameters),
                depth + 1,
                state,
            );
            expand_block_children(world, module, &mut function.body, depth + 1, state);
        }
        StatementKind::Variable(variable) => {
            expand_variable_children(world, module, variable, depth + 1, state);
        }
        StatementKind::Class(class) => {
            expand_class_heritage_children(world, module, &mut class.extends, depth + 1, state);
            expand_class_members(world, module, &mut class.members, depth + 1, state);
        }
        StatementKind::Enum(enumeration) => {
            for member in &mut enumeration.members {
                if let Some(initializer) = &mut member.initializer {
                    expand_expression_children(world, module, initializer, depth + 1, state);
                }
            }
        }
        StatementKind::Interface(interface) => {
            expand_interface_members(world, module, &mut interface.members, depth + 1, state);
        }
        StatementKind::Namespace(namespace) => {
            namespace.body = expand_statement_list(
                world,
                module,
                std::mem::take(&mut namespace.body),
                depth + 1,
                state,
            );
        }
        StatementKind::DeclareGlobal(global) => {
            global.body = expand_statement_list(
                world,
                module,
                std::mem::take(&mut global.body),
                depth + 1,
                state,
            );
        }
        StatementKind::Block(block) => {
            expand_block_children(world, module, block, depth + 1, state);
        }
        StatementKind::If(branch) => {
            expand_expression_children(world, module, &mut branch.condition, depth + 1, state);
            *branch.then_branch = expand_statement_children(
                world,
                module,
                (*branch.then_branch).clone(),
                depth + 1,
                state,
            );
            if let Some(else_branch) = &mut branch.else_branch {
                **else_branch = expand_statement_children(
                    world,
                    module,
                    (**else_branch).clone(),
                    depth + 1,
                    state,
                );
            }
        }
        StatementKind::While(loop_statement) => {
            expand_expression_children(
                world,
                module,
                &mut loop_statement.condition,
                depth + 1,
                state,
            );
            *loop_statement.body = expand_statement_children(
                world,
                module,
                (*loop_statement.body).clone(),
                depth + 1,
                state,
            );
        }
        StatementKind::DoWhile(loop_statement) => {
            *loop_statement.body = expand_statement_children(
                world,
                module,
                (*loop_statement.body).clone(),
                depth + 1,
                state,
            );
            expand_expression_children(
                world,
                module,
                &mut loop_statement.condition,
                depth + 1,
                state,
            );
        }
        StatementKind::For(loop_statement) => {
            if let Some(initializer) = &mut loop_statement.initializer {
                match initializer {
                    ForInitializer::Variable(variable) => {
                        expand_variable_children(world, module, variable, depth + 1, state);
                    }
                    ForInitializer::Expression(expression) => {
                        expand_expression_children(world, module, expression, depth + 1, state);
                    }
                }
            }
            if let Some(condition) = &mut loop_statement.condition {
                expand_expression_children(world, module, condition, depth + 1, state);
            }
            if let Some(update) = &mut loop_statement.update {
                expand_expression_children(world, module, update, depth + 1, state);
            }
            *loop_statement.body = expand_statement_children(
                world,
                module,
                (*loop_statement.body).clone(),
                depth + 1,
                state,
            );
        }
        StatementKind::ForIn(loop_statement) => {
            expand_each_binding_children(
                world,
                module,
                &mut loop_statement.binding,
                depth + 1,
                state,
            );
            expand_expression_children(
                world,
                module,
                &mut loop_statement.expression,
                depth + 1,
                state,
            );
            *loop_statement.body = expand_statement_children(
                world,
                module,
                (*loop_statement.body).clone(),
                depth + 1,
                state,
            );
        }
        StatementKind::ForOf(loop_statement) => {
            expand_each_binding_children(
                world,
                module,
                &mut loop_statement.binding,
                depth + 1,
                state,
            );
            expand_expression_children(
                world,
                module,
                &mut loop_statement.expression,
                depth + 1,
                state,
            );
            *loop_statement.body = expand_statement_children(
                world,
                module,
                (*loop_statement.body).clone(),
                depth + 1,
                state,
            );
        }
        StatementKind::Try(try_statement) => {
            expand_block_children(world, module, &mut try_statement.body, depth + 1, state);
            for clause in &mut try_statement.catch_clauses {
                if let Some(parameter) = &mut clause.parameter {
                    if let Some(guard) = &mut parameter.guard {
                        expand_expression_children(world, module, guard, depth + 1, state);
                    }
                }
                expand_block_children(world, module, &mut clause.body, depth + 1, state);
            }
            if let Some(finally_body) = &mut try_statement.finally_body {
                expand_block_children(world, module, finally_body, depth + 1, state);
            }
        }
        StatementKind::Return(return_statement) => {
            if let Some(argument) = &mut return_statement.argument {
                expand_expression_children(world, module, argument, depth + 1, state);
            }
        }
        StatementKind::Expression(expression) => {
            expand_expression_children(world, module, &mut expression.expression, depth + 1, state);
        }
        StatementKind::Using(using_statement) => {
            for declaration in &mut using_statement.declarations {
                expand_expression_children(
                    world,
                    module,
                    &mut declaration.initializer,
                    depth + 1,
                    state,
                );
            }
        }
        _ => {}
    }
    statement
}

pub(super) fn expand_each_binding_children(
    world: &World,
    module: usize,
    binding: &mut ForEachBinding,
    depth: usize,
    state: &mut ExpansionState,
) {
    match binding {
        ForEachBinding::Variable(variable) => {
            expand_variable_children(world, module, variable, depth, state);
        }
        ForEachBinding::Expression(expression) => {
            expand_expression_children(world, module, expression, depth, state);
        }
    }
}

pub(super) fn expand_variable_children(
    world: &World,
    module: usize,
    variable: &mut VariableStatement,
    depth: usize,
    state: &mut ExpansionState,
) {
    for declaration in &mut variable.declarations {
        expand_binding_pattern_children(world, module, &mut declaration.pattern, depth, state);
        if let Some(initializer) = &mut declaration.initializer {
            expand_expression_children(world, module, initializer, depth, state);
        }
    }
}

pub(super) fn expand_binding_pattern_children(
    world: &World,
    module: usize,
    pattern: &mut BindingPattern,
    depth: usize,
    state: &mut ExpansionState,
) {
    let BindingPattern::Array(array) = pattern else {
        return;
    };
    for element in &mut array.elements {
        match element {
            ArrayBindingElement::Binding {
                pattern,
                default_value,
                ..
            } => {
                expand_binding_pattern_children(world, module, pattern, depth, state);
                if let Some(default_value) = default_value {
                    expand_expression_children(world, module, default_value, depth, state);
                }
            }
            ArrayBindingElement::Rest(rest) => {
                expand_binding_pattern_children(world, module, &mut rest.pattern, depth, state);
            }
            ArrayBindingElement::Hole(_) => {}
        }
    }
}

pub(super) fn expand_class_heritage_children(
    world: &World,
    module: usize,
    heritage: &mut Option<ClassHeritage>,
    depth: usize,
    state: &mut ExpansionState,
) {
    if let Some(ClassHeritage::Expression(expression)) = heritage {
        expand_expression_children(world, module, expression, depth, state);
    }
}

pub(super) fn expand_expression_children(
    world: &World,
    module: usize,
    expression: &mut Expression,
    depth: usize,
    state: &mut ExpansionState,
) {
    match &mut expression.kind {
        ExpressionKind::ArrayLiteral(elements) => {
            for element in elements {
                match element {
                    ArrayElement::Expression(expression) => {
                        expand_expression_children(world, module, expression, depth, state)
                    }
                    ArrayElement::Spread(spread) => expand_expression_children(
                        world,
                        module,
                        &mut spread.argument,
                        depth,
                        state,
                    ),
                    ArrayElement::Hole => {}
                }
            }
        }
        ExpressionKind::Parenthesized(inner)
        | ExpressionKind::Unary { operand: inner, .. }
        | ExpressionKind::Update { operand: inner, .. }
        | ExpressionKind::Await(inner) => {
            expand_expression_children(world, module, inner, depth, state);
        }
        ExpressionKind::Binary { left, right, .. } => {
            expand_expression_children(world, module, left, depth, state);
            expand_expression_children(world, module, right, depth, state);
        }
        ExpressionKind::InstanceOf { value, .. } => {
            expand_expression_children(world, module, value, depth, state);
        }
        ExpressionKind::Conditional {
            condition,
            when_true,
            when_false,
        } => {
            expand_expression_children(world, module, condition, depth, state);
            expand_expression_children(world, module, when_true, depth, state);
            expand_expression_children(world, module, when_false, depth, state);
        }
        ExpressionKind::Assignment { target, value, .. } => {
            expand_expression_children(world, module, target, depth, state);
            expand_expression_children(world, module, value, depth, state);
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
            expand_expression_children(world, module, callee, depth, state);
            for argument in arguments {
                match argument {
                    CallArgument::Expression(expression) => {
                        expand_expression_children(world, module, expression, depth, state)
                    }
                    CallArgument::Spread(spread) => expand_expression_children(
                        world,
                        module,
                        &mut spread.argument,
                        depth,
                        state,
                    ),
                }
            }
            if let Some(closure) = trailing_closure {
                expand_arrow_function_children(world, module, closure, depth, state);
            }
        }
        ExpressionKind::Member { object, .. } => {
            expand_expression_children(world, module, object, depth, state);
        }
        ExpressionKind::Index { object, index, .. } => {
            expand_expression_children(world, module, object, depth, state);
            expand_expression_children(world, module, index, depth, state);
        }
        ExpressionKind::Yield(yield_expression) => {
            if let Some(argument) = &mut yield_expression.argument {
                expand_expression_children(world, module, argument, depth, state);
            }
        }
        ExpressionKind::Arrow(arrow) => {
            expand_arrow_function_children(world, module, arrow, depth, state);
        }
        ExpressionKind::Function(function) => {
            function.parameters = expand_parameters(
                world,
                module,
                std::mem::take(&mut function.parameters),
                depth + 1,
                state,
            );
            expand_block_children(world, module, &mut function.body, depth + 1, state);
        }
        ExpressionKind::Class(class) => {
            expand_class_heritage_children(world, module, &mut class.extends, depth + 1, state);
            expand_class_members(world, module, &mut class.members, depth + 1, state);
        }
        ExpressionKind::Import(import) => {
            expand_expression_children(world, module, &mut import.argument, depth, state);
        }
        ExpressionKind::As { expression, .. } => {
            expand_expression_children(world, module, expression, depth, state);
        }
        ExpressionKind::Match(match_expression) => {
            expand_expression_children(world, module, &mut match_expression.subject, depth, state);
            for arm in &mut match_expression.arms {
                if let Some(guard) = &mut arm.guard {
                    expand_expression_children(world, module, guard, depth, state);
                }
                match &mut arm.body {
                    MatchArmBody::Expression(expression) => {
                        expand_expression_children(world, module, expression, depth, state)
                    }
                    MatchArmBody::Block(block) => {
                        expand_block_children(world, module, block, depth + 1, state)
                    }
                }
            }
        }
        ExpressionKind::Template(template) => {
            for expression in &mut template.expressions {
                expand_expression_children(world, module, expression, depth, state);
            }
        }
        ExpressionKind::Quote(_) => {}
        ExpressionKind::Identifier(_)
        | ExpressionKind::IntLiteral(_)
        | ExpressionKind::FloatLiteral(_)
        | ExpressionKind::StringLiteral(_)
        | ExpressionKind::BooleanLiteral(_)
        | ExpressionKind::NullLiteral
        | ExpressionKind::UndefinedLiteral
        | ExpressionKind::This
        | ExpressionKind::Super
        | ExpressionKind::Annotation(_) => {}
    }
}

pub(super) fn expand_arrow_function_children(
    world: &World,
    module: usize,
    arrow: &mut ArrowFunctionExpression,
    depth: usize,
    state: &mut ExpansionState,
) {
    arrow.parameters = expand_parameters(
        world,
        module,
        std::mem::take(&mut arrow.parameters),
        depth + 1,
        state,
    );
    match &mut arrow.body {
        ArrowFunctionBody::Block(block) => {
            expand_block_children(world, module, block, depth + 1, state);
        }
        ArrowFunctionBody::Expression(expression) => {
            expand_expression_children(world, module, expression, depth + 1, state);
        }
    }
}

pub(super) fn expand_block_children(
    world: &World,
    module: usize,
    block: &mut BlockStatement,
    depth: usize,
    state: &mut ExpansionState,
) {
    block.statements = expand_statement_list(
        world,
        module,
        std::mem::take(&mut block.statements),
        depth,
        state,
    );
}

pub(super) fn expand_class_members(
    world: &World,
    module: usize,
    members: &mut Vec<ClassMember>,
    depth: usize,
    state: &mut ExpansionState,
) {
    let mut expanded = Vec::new();
    for member in std::mem::take(members) {
        let annotations = member.annotations.clone();
        let macro_calls = annotations
            .iter()
            .filter_map(|annotation| {
                let (reference, declaration) = resolve_annotation_macro(world, module, annotation)?;
                Some((annotation.clone(), reference, declaration.clone()))
            })
            .collect::<Vec<_>>();

        if macro_calls.is_empty() {
            expanded.push(expand_class_member_children(
                world, module, member, depth, state,
            ));
            continue;
        }

        let mut current = vec![member];
        let macro_count = macro_calls.len();
        for (macro_index, (annotation, reference, declaration)) in
            macro_calls.into_iter().enumerate()
        {
            let mut next = Vec::new();
            for mut candidate in current {
                candidate.annotations.retain(|item| item != &annotation);
                match execute_class_member_macro(
                    world,
                    module,
                    &reference,
                    &declaration,
                    &annotation,
                    &mut candidate,
                    state,
                ) {
                    Ok(MacroOutcome::Keep(updated)) => next.push(updated),
                    Ok(MacroOutcome::Replace(mut values)) => {
                        if values.len() > 1 && macro_index + 1 < macro_count {
                            state.push_error(MacroError::new(
                                annotation.span,
                                "macro-expansion",
                                "a macro that expands to multiple class members cannot be followed by another macro on the same target",
                            ));
                        }
                        next.append(&mut values);
                    }
                    Err(error) => {
                        state.push_error(error);
                        next.push(candidate);
                    }
                }
            }
            current = next;
        }
        for member in current {
            expanded.push(expand_class_member_children(
                world, module, member, depth, state,
            ));
        }
    }
    *members = expanded;
}

pub(super) fn expand_class_member_children(
    world: &World,
    module: usize,
    mut member: ClassMember,
    depth: usize,
    state: &mut ExpansionState,
) -> ClassMember {
    match &mut member.kind {
        ClassMemberKind::Field(field) => {
            if let MemberName::Computed(expression) = &mut field.name {
                expand_expression_children(world, module, expression, depth + 1, state);
            }
            if let Some(initializer) = &mut field.initializer {
                expand_expression_children(world, module, initializer, depth + 1, state);
            }
        }
        ClassMemberKind::Method(method) => {
            if let MemberName::Computed(expression) = &mut method.name {
                expand_expression_children(world, module, expression, depth + 1, state);
            }
            method.parameters = expand_parameters(
                world,
                module,
                std::mem::take(&mut method.parameters),
                depth + 1,
                state,
            );
            expand_block_children(world, module, &mut method.body, depth + 1, state);
        }
        ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
            if let MemberName::Computed(expression) = &mut accessor.name {
                expand_expression_children(world, module, expression, depth + 1, state);
            }
            accessor.parameters = expand_parameters(
                world,
                module,
                std::mem::take(&mut accessor.parameters),
                depth + 1,
                state,
            );
            if let Some(body) = &mut accessor.body {
                expand_block_children(world, module, body, depth + 1, state);
            }
        }
        ClassMemberKind::Constructor(constructor) => {
            constructor.parameters = expand_parameters(
                world,
                module,
                std::mem::take(&mut constructor.parameters),
                depth + 1,
                state,
            );
            expand_block_children(world, module, &mut constructor.body, depth + 1, state);
        }
        ClassMemberKind::StaticBlock(block) => {
            expand_block_children(world, module, &mut block.body, depth + 1, state);
        }
        _ => {}
    }
    member
}

pub(super) fn expand_interface_members(
    world: &World,
    module: usize,
    members: &mut Vec<InterfaceMember>,
    depth: usize,
    state: &mut ExpansionState,
) {
    let mut expanded = Vec::new();
    for member in std::mem::take(members) {
        let macro_calls = member
            .annotations
            .iter()
            .filter_map(|annotation| {
                let (reference, declaration) = resolve_annotation_macro(world, module, annotation)?;
                Some((annotation.clone(), reference, declaration.clone()))
            })
            .collect::<Vec<_>>();

        if macro_calls.is_empty() {
            expanded.push(expand_interface_member_children(
                world, module, member, depth, state,
            ));
            continue;
        }

        let mut current = vec![member];
        let macro_count = macro_calls.len();
        for (macro_index, (annotation, reference, declaration)) in
            macro_calls.into_iter().enumerate()
        {
            let mut next = Vec::new();
            for mut candidate in current {
                candidate.annotations.retain(|item| item != &annotation);
                match execute_interface_member_macro(
                    world,
                    module,
                    &reference,
                    &declaration,
                    &annotation,
                    &mut candidate,
                    state,
                ) {
                    Ok(MacroOutcome::Keep(updated)) => next.push(updated),
                    Ok(MacroOutcome::Replace(mut values)) => {
                        if values.len() > 1 && macro_index + 1 < macro_count {
                            state.push_error(MacroError::new(
                                annotation.span,
                                "macro-expansion",
                                "a macro that expands to multiple interface members cannot be followed by another macro on the same target",
                            ));
                        }
                        next.append(&mut values);
                    }
                    Err(error) => {
                        state.push_error(error);
                        next.push(candidate);
                    }
                }
            }
            current = next;
        }
        for member in current {
            expanded.push(expand_interface_member_children(
                world, module, member, depth, state,
            ));
        }
    }
    *members = expanded;
}

pub(super) fn expand_interface_member_children(
    world: &World,
    module: usize,
    mut member: InterfaceMember,
    depth: usize,
    state: &mut ExpansionState,
) -> InterfaceMember {
    match &mut member.kind {
        InterfaceMemberKind::Field(field) => {
            if let MemberName::Computed(expression) = &mut field.name {
                expand_expression_children(world, module, expression, depth + 1, state);
            }
        }
        InterfaceMemberKind::Method(method)
        | InterfaceMemberKind::Getter(method)
        | InterfaceMemberKind::Setter(method) => {
            if let MemberName::Computed(expression) = &mut method.name {
                expand_expression_children(world, module, expression, depth + 1, state);
            }
            method.parameters = expand_parameters(
                world,
                module,
                std::mem::take(&mut method.parameters),
                depth + 1,
                state,
            );
            if let Some(body) = &mut method.body {
                expand_block_children(world, module, body, depth + 1, state);
            }
        }
        InterfaceMemberKind::CallSignature(signature)
        | InterfaceMemberKind::ConstructSignature(signature) => {
            signature.parameters = expand_parameters(
                world,
                module,
                std::mem::take(&mut signature.parameters),
                depth + 1,
                state,
            );
        }
        _ => {}
    }
    member
}

pub(super) fn expand_parameters(
    world: &World,
    module: usize,
    parameters: Vec<Parameter>,
    depth: usize,
    state: &mut ExpansionState,
) -> Vec<Parameter> {
    let mut expanded = Vec::new();
    for parameter in parameters {
        let macro_calls = parameter
            .annotations
            .iter()
            .filter_map(|annotation| {
                let (reference, declaration) = resolve_annotation_macro(world, module, annotation)?;
                Some((annotation.clone(), reference, declaration.clone()))
            })
            .collect::<Vec<_>>();

        if macro_calls.is_empty() {
            let mut parameter = parameter;
            expand_parameter_children(world, module, &mut parameter, depth, state);
            expanded.push(parameter);
            continue;
        }

        let mut current = vec![parameter];
        let macro_count = macro_calls.len();
        for (macro_index, (annotation, reference, declaration)) in
            macro_calls.into_iter().enumerate()
        {
            let mut next = Vec::new();
            for mut candidate in current {
                candidate.annotations.retain(|item| item != &annotation);
                match execute_parameter_macro(
                    world,
                    module,
                    &reference,
                    &declaration,
                    &annotation,
                    &mut candidate,
                    state,
                ) {
                    Ok(MacroOutcome::Keep(updated)) => next.push(updated),
                    Ok(MacroOutcome::Replace(mut values)) => {
                        if values.len() > 1 && macro_index + 1 < macro_count {
                            state.push_error(MacroError::new(
                                annotation.span,
                                "macro-expansion",
                                "a macro that expands to multiple parameters cannot be followed by another macro on the same target",
                            ));
                        }
                        next.append(&mut values);
                    }
                    Err(error) => {
                        state.push_error(error);
                        next.push(candidate);
                    }
                }
            }
            current = next;
        }
        for mut parameter in current {
            expand_parameter_children(world, module, &mut parameter, depth, state);
            expanded.push(parameter);
        }
    }
    expanded
}

pub(super) fn expand_parameter_children(
    world: &World,
    module: usize,
    parameter: &mut Parameter,
    depth: usize,
    state: &mut ExpansionState,
) {
    expand_binding_pattern_children(world, module, &mut parameter.pattern, depth, state);
    if let Some(default_value) = &mut parameter.default_value {
        expand_expression_children(world, module, default_value, depth, state);
    }
}

pub(super) enum MacroOutcome<T> {
    Keep(T),
    Replace(Vec<T>),
}

pub(super) fn retained_statement(fallback: &Statement, retained: Option<MacroNode>) -> Statement {
    match retained {
        Some(MacroNode::Statement(statement)) => *statement,
        _ => fallback.clone(),
    }
}

pub(super) fn execute_statement_macro(
    world: &World,
    module: usize,
    reference: &MacroReference,
    declaration: &MacroDeclaration,
    annotation: &Annotation,
    target: &mut Statement,
    state: &mut ExpansionState,
) -> MacroResult<MacroOutcome<Statement>> {
    let (value, retained) = execute_macro(
        world,
        module,
        *reference,
        declaration,
        annotation,
        MacroNode::Statement(Box::new(target.clone())),
        state,
    )?;
    validate_macro_return(world, reference.module, declaration, &value)?;
    if matches!(value, MacroValue::Void | MacroValue::Undefined) {
        return Ok(MacroOutcome::Keep(retained_statement(target, retained)));
    }
    macro_value_to_statements(value, annotation.span).map(MacroOutcome::Replace)
}

pub(super) fn execute_class_member_macro(
    world: &World,
    module: usize,
    reference: &MacroReference,
    declaration: &MacroDeclaration,
    annotation: &Annotation,
    target: &mut ClassMember,
    state: &mut ExpansionState,
) -> MacroResult<MacroOutcome<ClassMember>> {
    let (value, retained) = execute_macro(
        world,
        module,
        *reference,
        declaration,
        annotation,
        MacroNode::ClassMember(target.clone()),
        state,
    )?;
    validate_macro_return(world, reference.module, declaration, &value)?;
    if matches!(value, MacroValue::Void | MacroValue::Undefined) {
        let retained = match retained {
            Some(MacroNode::ClassMember(member)) => member,
            _ => target.clone(),
        };
        return Ok(MacroOutcome::Keep(retained));
    }
    macro_value_to_class_members(value, annotation.span).map(MacroOutcome::Replace)
}

pub(super) fn execute_interface_member_macro(
    world: &World,
    module: usize,
    reference: &MacroReference,
    declaration: &MacroDeclaration,
    annotation: &Annotation,
    target: &mut InterfaceMember,
    state: &mut ExpansionState,
) -> MacroResult<MacroOutcome<InterfaceMember>> {
    let (value, retained) = execute_macro(
        world,
        module,
        *reference,
        declaration,
        annotation,
        MacroNode::InterfaceMember(target.clone()),
        state,
    )?;
    validate_macro_return(world, reference.module, declaration, &value)?;
    if matches!(value, MacroValue::Void | MacroValue::Undefined) {
        let retained = match retained {
            Some(MacroNode::InterfaceMember(member)) => member,
            _ => target.clone(),
        };
        return Ok(MacroOutcome::Keep(retained));
    }
    macro_value_to_interface_members(value, annotation.span).map(MacroOutcome::Replace)
}

pub(super) fn execute_parameter_macro(
    world: &World,
    module: usize,
    reference: &MacroReference,
    declaration: &MacroDeclaration,
    annotation: &Annotation,
    target: &mut Parameter,
    state: &mut ExpansionState,
) -> MacroResult<MacroOutcome<Parameter>> {
    let (value, retained) = execute_macro(
        world,
        module,
        *reference,
        declaration,
        annotation,
        MacroNode::Parameter(target.clone()),
        state,
    )?;
    validate_macro_return(world, reference.module, declaration, &value)?;
    if matches!(value, MacroValue::Void | MacroValue::Undefined) {
        let retained = match retained {
            Some(MacroNode::Parameter(parameter)) => parameter,
            _ => target.clone(),
        };
        return Ok(MacroOutcome::Keep(retained));
    }
    macro_value_to_parameters(value, annotation.span).map(MacroOutcome::Replace)
}

pub(super) fn statement_annotations(statement: &Statement) -> Option<&Vec<Annotation>> {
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

pub(super) fn remove_annotation_from_statement(
    mut statement: Statement,
    annotation: &Annotation,
) -> Statement {
    if let Some(annotations) = statement_annotations_mut(&mut statement) {
        annotations.retain(|item| item != annotation);
    }
    statement
}

pub(super) fn statement_annotations_mut(statement: &mut Statement) -> Option<&mut Vec<Annotation>> {
    match &mut statement.kind {
        StatementKind::Import(declaration) => Some(&mut declaration.annotations),
        StatementKind::Function(declaration) => Some(&mut declaration.annotations),
        StatementKind::Class(declaration) => Some(&mut declaration.annotations),
        StatementKind::Enum(declaration) => Some(&mut declaration.annotations),
        StatementKind::Interface(declaration) => Some(&mut declaration.annotations),
        StatementKind::TypeAlias(declaration) => Some(&mut declaration.annotations),
        StatementKind::Namespace(declaration) => Some(&mut declaration.annotations),
        StatementKind::Annotation(declaration) => Some(&mut declaration.annotations),
        StatementKind::Macro(declaration) => Some(&mut declaration.annotations),
        _ => None,
    }
}

pub(super) fn statement_kind_name(kind: &StatementKind) -> &'static str {
    match kind {
        StatementKind::Import(_) => "ImportDeclaration",
        StatementKind::Export(export) => match export.kind {
            ExportKind::DefaultDeclaration(_) | ExportKind::DefaultExpression(_) => {
                "ExportDefaultDeclaration"
            }
            _ => "ExportDeclaration",
        },
        StatementKind::Function(_) => "FunctionDeclaration",
        StatementKind::Class(_) => "ClassDeclaration",
        StatementKind::Enum(_) => "EnumDeclaration",
        StatementKind::Interface(_) => "InterfaceDeclaration",
        StatementKind::TypeAlias(declaration) => {
            if declaration.is_computation() {
                "TypeDeclaration"
            } else {
                "TypeStatement"
            }
        }
        StatementKind::Namespace(_) => "NamespaceDeclaration",
        StatementKind::Annotation(_) => "AnnotationDeclaration",
        StatementKind::Macro(_) => "MacroDeclaration",
        StatementKind::DeclareGlobal(_) => "DeclareGlobalDeclaration",
        StatementKind::Variable(_) => "VariableStatement",
        StatementKind::Return(_) => "ReturnStatement",
        StatementKind::If(_) => "IfStatement",
        StatementKind::While(_) => "WhileStatement",
        StatementKind::DoWhile(_) => "DoWhileStatement",
        StatementKind::For(_) => "ForStatement",
        StatementKind::ForIn(_) => "ForInStatement",
        StatementKind::ForOf(_) => "ForOfStatement",
        StatementKind::Break(_) => "BreakStatement",
        StatementKind::Continue(_) => "ContinueStatement",
        StatementKind::Try(_) => "TryStatement",
        StatementKind::Using(_) => "VariableStatement",
        StatementKind::Block(_) => "BlockStatement",
        StatementKind::Expression(_) => "ExpressionStatement",
        StatementKind::Empty => "Statement",
    }
}

pub(crate) fn class_member_kind_name(kind: &ClassMemberKind) -> &'static str {
    match kind {
        ClassMemberKind::Field(_) => "ClassFieldDeclaration",
        ClassMemberKind::Method(_) => "ClassMethodDeclaration",
        ClassMemberKind::Getter(_) => "ClassGetterDeclaration",
        ClassMemberKind::Setter(_) => "ClassSetterDeclaration",
        ClassMemberKind::Constructor(_) => "ClassConstructorDeclaration",
        ClassMemberKind::IndexSignature(_) => "ClassMember",
        ClassMemberKind::StaticBlock(_) => "StaticBlockDeclaration",
    }
}

pub(crate) fn interface_member_kind_name(kind: &InterfaceMemberKind) -> &'static str {
    match kind {
        InterfaceMemberKind::Field(_) => "InterfaceFieldDeclaration",
        InterfaceMemberKind::Method(_) => "InterfaceMethodDeclaration",
        InterfaceMemberKind::Getter(_) => "InterfaceGetterDeclaration",
        InterfaceMemberKind::Setter(_) => "InterfaceSetterDeclaration",
        InterfaceMemberKind::IndexSignature(_) => "InterfaceMember",
        InterfaceMemberKind::CallSignature(_) => "InterfaceCallSignature",
        InterfaceMemberKind::ConstructSignature(_) => "InterfaceConstructSignature",
    }
}

pub(super) fn expression_kind_name(kind: &ExpressionKind) -> &'static str {
    match kind {
        ExpressionKind::Identifier(_) => "Identifier",
        ExpressionKind::IntLiteral(_) => "IntLiteral",
        ExpressionKind::FloatLiteral(_) => "FloatLiteral",
        ExpressionKind::StringLiteral(_) => "StringLiteral",
        ExpressionKind::BooleanLiteral(_) => "BooleanLiteral",
        ExpressionKind::NullLiteral => "NullLiteral",
        ExpressionKind::UndefinedLiteral => "UndefinedLiteral",
        ExpressionKind::This => "ThisExpression",
        ExpressionKind::Super => "SuperExpression",
        ExpressionKind::ArrayLiteral(_) => "ArrayLiteral",
        ExpressionKind::Parenthesized(_) => "ParenthesizedExpression",
        ExpressionKind::Unary { .. } => "UnaryExpression",
        ExpressionKind::Update { .. } => "UpdateExpression",
        ExpressionKind::Binary { .. } => "BinaryExpression",
        ExpressionKind::InstanceOf { .. } => "InstanceOfExpression",
        ExpressionKind::Conditional { .. } => "ConditionalExpression",
        ExpressionKind::Assignment { .. } => "AssignmentExpression",
        ExpressionKind::Call { .. } => "CallExpression",
        ExpressionKind::Member { .. } => "MemberExpression",
        ExpressionKind::Index { .. } => "IndexExpression",
        ExpressionKind::New { .. } => "CallExpression",
        ExpressionKind::Await(_) => "AwaitExpression",
        ExpressionKind::Yield(_) => "YieldExpression",
        ExpressionKind::Arrow(_) => "ArrowFunctionExpression",
        ExpressionKind::Function(_) => "GeneratorFunctionExpression",
        ExpressionKind::Class(_) => "Expression",
        ExpressionKind::Import(_) => "ImportExpression",
        ExpressionKind::As { .. } => "AsExpression",
        ExpressionKind::Match(_) => "MatchExpression",
        ExpressionKind::Quote(_) => "QuoteExpression",
        ExpressionKind::Template(_) => "TemplateLiteral",
        ExpressionKind::Annotation(_) => "Annotation",
    }
}

pub(super) fn pattern_kind_name(kind: &PatternKind) -> &'static str {
    match kind {
        PatternKind::Wildcard => "WildcardPattern",
        PatternKind::Hole => "WildcardPattern",
        PatternKind::Binding(_) => "IdentifierPattern",
        PatternKind::Literal(_) => "LiteralPattern",
        PatternKind::FloatConstant(_) => "FloatConstantPattern",
        PatternKind::Type { .. } => "TypePattern",
        PatternKind::Or(_) => "OrPattern",
        PatternKind::Array(_) => "ArrayPattern",
        PatternKind::Enum { .. } => "EnumPattern",
        PatternKind::Rest(_) => "Pattern",
    }
}

pub(super) fn type_kind_name(kind: &TypeNodeKind) -> &'static str {
    match kind {
        TypeNodeKind::Named { name, .. } => {
            if matches!(name.name.as_str(), "unknown" | "never" | "void" | "this") {
                "KeywordType"
            } else {
                "TypeReference"
            }
        }
        TypeNodeKind::Qualified { .. } => "TypeReference",
        TypeNodeKind::Array(_) => "ArrayType",
        TypeNodeKind::Tuple(_) => "TupleType",
        TypeNodeKind::Union(_) => "UnionType",
        TypeNodeKind::Intersection(_) => "IntersectionType",
        TypeNodeKind::Literal(_) => "LiteralType",
        TypeNodeKind::TypeQuery(_) => "TypeQuery",
        TypeNodeKind::Conditional { .. } => "ConditionalType",
        TypeNodeKind::Match(_) => "TypeMatch",
        TypeNodeKind::Infer { .. } => "InferType",
        TypeNodeKind::IndexedAccess { .. } => "IndexedAccessType",
        TypeNodeKind::Parenthesized(_) => "ParenthesizedType",
        TypeNodeKind::Mapped(_)
        | TypeNodeKind::TemplateLiteral(_)
        | TypeNodeKind::Function(_)
        | TypeNodeKind::Object(_) => "TypeNode",
        _ => "TypeNode",
    }
}
