//! Source-backed AST bridge.

use super::*;

pub(super) fn statement_child(node: AstNode) -> StatementChild {
    StatementChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed statement")
}

pub(super) fn statement_syntax_node(
    value: &syntax::Statement,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    let mut node = match &value.kind {
        syntax::StmtKind::Block(block) => node_with_state(
            AstNodeKind::BlockStatement,
            NodeState::Statement(StatementData::Block {
                statements: block
                    .statements
                    .iter()
                    .map(|statement| {
                        statement_child(statement_syntax_node(statement, source, module, 0))
                    })
                    .collect(),
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::Variable(variable) => variable_statement_node(
            VariableSyntax {
                pattern: &variable.pattern,
                kind: variable.kind,
                type_node: variable.ty.as_deref(),
                default: variable.default.as_deref(),
                is_await: variable.is_await,
                is_exported: variable.is_export,
                span: value.span,
            },
            source,
            module,
        ),
        syntax::StmtKind::TypeAlias(declaration) => {
            type_alias_statement_node_at(declaration, value.span, source, module)
        }
        syntax::StmtKind::If(statement) => node_with_state(
            AstNodeKind::IfStatement,
            NodeState::Statement(StatementData::If {
                condition: expression_child(expression_syntax_node(
                    &statement.condition,
                    source,
                    module,
                )),
                then_branch: statement_child(statement_syntax_node(
                    &statement.then_branch,
                    source,
                    module,
                    0,
                )),
                else_branch: statement.else_branch.as_ref().map(|branch| {
                    statement_child(statement_syntax_node(branch, source, module, 0))
                }),
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::While(statement) => node_with_state(
            AstNodeKind::WhileStatement,
            NodeState::Statement(StatementData::While {
                label: statement
                    .label
                    .as_ref()
                    .map(|label| identifier(label, source, module)),
                condition: expression_child(expression_syntax_node(
                    &statement.condition,
                    source,
                    module,
                )),
                body: statement_child(statement_syntax_node(&statement.body, source, module, 0)),
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::DoWhile(statement) => node_with_state(
            AstNodeKind::DoWhileStatement,
            NodeState::Statement(StatementData::DoWhile {
                label: statement
                    .label
                    .as_ref()
                    .map(|label| identifier(label, source, module)),
                condition: expression_child(expression_syntax_node(
                    &statement.condition,
                    source,
                    module,
                )),
                body: statement_child(statement_syntax_node(&statement.body, source, module, 0)),
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::For(statement) => node_with_state(
            AstNodeKind::ForStatement,
            NodeState::Statement(StatementData::For {
                label: statement
                    .label
                    .as_ref()
                    .map(|label| identifier(label, source, module)),
                initializer: statement
                    .init
                    .as_ref()
                    .map(|target| for_target_value(target, source, module)),
                condition: statement.condition.as_ref().map(|condition| {
                    expression_child(expression_syntax_node(condition, source, module))
                }),
                update: statement
                    .update
                    .as_ref()
                    .map(|update| expression_child(expression_syntax_node(update, source, module))),
                body: statement_child(statement_syntax_node(&statement.body, source, module, 0)),
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::ForIn(statement) => node_with_state(
            AstNodeKind::ForInStatement,
            NodeState::Statement(StatementData::ForIn {
                label: statement
                    .label
                    .as_ref()
                    .map(|label| identifier(label, source, module)),
                binding: loop_binding(&statement.target, source, module),
                expression: expression_child(expression_syntax_node(
                    &statement.iterable,
                    source,
                    module,
                )),
                body: statement_child(statement_syntax_node(&statement.body, source, module, 0)),
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::ForOf(statement) => node_with_state(
            AstNodeKind::ForOfStatement,
            NodeState::Statement(StatementData::ForOf {
                label: statement
                    .label
                    .as_ref()
                    .map(|label| identifier(label, source, module)),
                binding: loop_binding(&statement.target, source, module),
                expression: expression_child(expression_syntax_node(
                    &statement.iterable,
                    source,
                    module,
                )),
                body: statement_child(statement_syntax_node(&statement.body, source, module, 0)),
                is_await: statement.is_await,
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::Return(statement) => {
            return_statement_node_at(statement, value.span, source, module)
        }
        syntax::StmtKind::Throw(statement) => node_with_state(
            AstNodeKind::ThrowStatement,
            NodeState::Statement(StatementData::Throw {
                value: expression_child(expression_syntax_node(&statement.value, source, module)),
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::Break(statement) => node_with_state(
            AstNodeKind::BreakStatement,
            NodeState::Statement(StatementData::Break {
                label: statement
                    .label
                    .as_ref()
                    .map(|label| identifier(label, source, module)),
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::Continue(statement) => node_with_state(
            AstNodeKind::ContinueStatement,
            NodeState::Statement(StatementData::Continue {
                label: statement
                    .label
                    .as_ref()
                    .map(|label| identifier(label, source, module)),
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::Try(statement) => node_with_state(
            AstNodeKind::TryStatement,
            NodeState::Statement(StatementData::Try {
                body: block_child(block_node(&statement.body, source, module)),
                catches: statement
                    .catches
                    .iter()
                    .map(|catch| catch_clause_node(catch, source, module))
                    .collect(),
                finally_block: statement
                    .finally
                    .as_ref()
                    .map(|block| block_child(block_node(block, source, module))),
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::Expr {
            expr,
            has_semicolon,
        } => node_with_state(
            AstNodeKind::ExpressionStatement,
            NodeState::Statement(StatementData::Expression {
                expression: expression_child(expression_syntax_node(expr, source, module)),
                has_semicolon: *has_semicolon,
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::Decl(declaration_value) => declaration(
            declaration_value,
            source.slice(value.span).to_owned(),
            value.span,
            source,
            module,
            visible_from,
        ),
    };
    if matches!(node.state, NodeState::Statement(_)) {
        node.set_leading_annotations(annotations(
            &value.annotations,
            visible_from,
            source,
            module,
        ));
    }
    node
}

struct VariableSyntax<'a> {
    pattern: &'a syntax::BindingPattern,
    kind: syntax::VariableKind,
    type_node: Option<&'a syntax::TypeNode>,
    default: Option<&'a syntax::Expr>,
    is_await: bool,
    is_exported: bool,
    span: Span,
}

fn variable_statement_node(
    variable: VariableSyntax<'_>,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    node_with_state(
        AstNodeKind::VariableStatement,
        NodeState::Statement(StatementData::Variable {
            variable_kind: match variable.kind {
                syntax::VariableKind::Let => VariableKindValue::Let,
                syntax::VariableKind::Const => VariableKindValue::Const,
                syntax::VariableKind::Using => VariableKindValue::Using,
            },
            pattern: binding_child(binding_pattern_node(variable.pattern, source, module)),
            type_node: variable
                .type_node
                .map(|ty| type_child(type_syntax_node(ty, source, module))),
            initializer: variable
                .default
                .map(|value| expression_child(expression_syntax_node(value, source, module))),
            is_await: variable.is_await,
            is_exported: variable.is_exported,
        }),
        variable.span,
        source,
        module,
    )
}

pub(super) fn for_target_value(
    target: &syntax::ForTarget,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> StatementOrExpressionChild {
    match target {
        syntax::ForTarget::Variable(variable) => {
            StatementOrExpressionChild::Statement(statement_child(variable_statement_node(
                VariableSyntax {
                    pattern: &variable.pattern,
                    kind: variable.kind,
                    type_node: variable.ty.as_deref(),
                    default: variable.default.as_deref(),
                    is_await: variable.is_await,
                    is_exported: false,
                    span: variable.span,
                },
                source,
                module,
            )))
        }
        syntax::ForTarget::Expr(expression) => StatementOrExpressionChild::Expression(
            expression_child(expression_syntax_node(expression, source, module)),
        ),
    }
}

pub(super) fn loop_binding(
    target: &syntax::ForTarget,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> LoopBinding {
    match target {
        syntax::ForTarget::Variable(variable) => LoopBinding::declaration(
            binding_child(binding_pattern_node(&variable.pattern, source, module)),
            match variable.kind {
                syntax::VariableKind::Let => VariableKindValue::Let,
                syntax::VariableKind::Const => VariableKindValue::Const,
                syntax::VariableKind::Using => VariableKindValue::Using,
            },
            variable.is_await,
            variable
                .ty
                .as_deref()
                .map(|ty| type_child(type_syntax_node(ty, source, module))),
        ),
        syntax::ForTarget::Expr(expression) => match &expression.kind {
            syntax::ExprKind::Ident(name) => {
                LoopBinding::plain(binding_child(binding_pattern_node(
                    &syntax::BindingPattern::Ident {
                        is_mutable: false,
                        name: name.clone(),
                        span: expression.span,
                    },
                    source,
                    module,
                )))
            }
            syntax::ExprKind::Literal(_)
            | syntax::ExprKind::This
            | syntax::ExprKind::Super
            | syntax::ExprKind::Paren(_)
            | syntax::ExprKind::Array(_)
            | syntax::ExprKind::Template(_)
            | syntax::ExprKind::Unary { op: _, operand: _ }
            | syntax::ExprKind::Update {
                op: _,
                prefix: _,
                operand: _,
            }
            | syntax::ExprKind::Binary {
                op: _,
                left: _,
                right: _,
            }
            | syntax::ExprKind::Assign {
                op: _,
                left: _,
                right: _,
            }
            | syntax::ExprKind::Conditional {
                condition: _,
                then_branch: _,
                else_branch: _,
            }
            | syntax::ExprKind::InstanceOf { expr: _, ty: _ }
            | syntax::ExprKind::As { expr: _, ty: _ }
            | syntax::ExprKind::Await(_)
            | syntax::ExprKind::Yield {
                delegate: _,
                value: _,
            }
            | syntax::ExprKind::Member {
                object: _,
                property: _,
                optional: _,
            }
            | syntax::ExprKind::Index {
                object: _,
                index: _,
                optional: _,
            }
            | syntax::ExprKind::Call {
                callee: _,
                is_new: _,
                is_optional: _,
                type_args: _,
                effect_args: _,
                args: _,
                trailing_closure: _,
            }
            | syntax::ExprKind::ArrowFunction(_)
            | syntax::ExprKind::GeneratorFunction(_)
            | syntax::ExprKind::Match(_)
            | syntax::ExprKind::Try(_)
            | syntax::ExprKind::Import(_)
            | syntax::ExprKind::Quote(_) => LoopBinding::expression(expression_child(
                expression_syntax_node(expression, source, module),
            )),
        },
    }
}

pub(super) fn type_alias_statement_node(
    value: &syntax::TypeAliasStmt,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    type_alias_statement_node_at(value, value.span, source, module)
}

pub(super) fn type_alias_statement_node_at(
    value: &syntax::TypeAliasStmt,
    span: Span,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    node_with_state(
        AstNodeKind::TypeStatement,
        NodeState::Statement(StatementData::Type {
            identifier: identifier(&value.name, source, module),
            type_parameters: type_parameters(&value.type_params, source, module),
            type_node: type_child(type_syntax_node(&value.ty, source, module)),
            is_exported: value.is_export,
        }),
        span,
        source,
        module,
    )
}

pub(super) fn return_statement_node(
    value: &syntax::ReturnStmt,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    return_statement_node_at(value, value.span, source, module)
}

pub(super) fn return_statement_node_at(
    value: &syntax::ReturnStmt,
    span: Span,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    node_with_state(
        AstNodeKind::ReturnStatement,
        NodeState::Statement(StatementData::Return {
            value: value.value.as_ref().map(|value| match value {
                syntax::ReturnValue::Expr(expression) => ExpressionOrTypeChild::Expression(
                    expression_child(expression_syntax_node(expression, source, module)),
                ),
                syntax::ReturnValue::Type(ty) => {
                    ExpressionOrTypeChild::Type(type_child(type_syntax_node(ty, source, module)))
                }
            }),
        }),
        span,
        source,
        module,
    )
}

pub(super) fn catch_clause_node(
    value: &syntax::CatchClause,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> CatchChild {
    CatchChild::parse(
        BRIDGE,
        &RuntimeValue::ast(node_with_state(
            AstNodeKind::CatchClause,
            NodeState::Statement(StatementData::Catch {
                pattern: value
                    .pattern()
                    .map(|pattern| pattern_child(pattern_syntax_node(pattern, source, module))),
                effect: value.effect().map(|effect| {
                    EffectCatchChild::parse(
                        BRIDGE,
                        &RuntimeValue::ast(effect_catch_pattern_node(effect, source, module)),
                    )
                    .expect("typed effect catch pattern")
                }),
                guard: value
                    .guard
                    .as_ref()
                    .map(|guard| expression_child(expression_syntax_node(guard, source, module))),
                body: block_child(block_node(&value.body, source, module)),
            }),
            value.span,
            source,
            module,
        )),
    )
    .expect("typed catch clause")
}

pub(super) fn effect_catch_pattern_node(
    value: &syntax::EffectCatchPattern,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    node_with_state(
        AstNodeKind::EffectCatchPattern,
        NodeState::EffectCatchPattern(
            super::super::nodes::effect_catch_pattern::EffectCatchPatternData::new(
                type_reference(&value.effect_type, source, module),
                identifier(&value.operation, source, module),
                identifier(&value.resume, source, module),
                value
                    .args
                    .iter()
                    .map(|pattern| pattern_child(pattern_syntax_node(pattern, source, module)))
                    .collect(),
            ),
        ),
        value.span,
        source,
        module,
    )
}

pub(super) fn import_syntax_node(
    value: &syntax::ImportDeclaration,
    exact: String,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    import(value, exact, source, module, visible_from)
}

pub(super) fn export_syntax_node(
    value: &syntax::ExportDeclaration,
    exact: String,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    export(value, exact, source, module, visible_from)
}

pub(in crate::macro_ast) fn import_specifiers(
    values: &[syntax::ImportSpecifier],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<ImportSpecifierChild> {
    values
        .iter()
        .map(|specifier| {
            let node = data_node(
                AstNodeKind::ImportSpecifier,
                NodeState::ImportSpecifier(ImportSpecifierData::from_syntax(
                    specifier, source, module,
                )),
                source.slice(specifier.span).to_owned(),
                specifier.span,
                source,
                module,
            );
            ImportSpecifierChild::parse(BRIDGE, &RuntimeValue::ast(node))
                .expect("parsed import specifier")
        })
        .collect()
}

pub(in crate::macro_ast) fn export_specifiers(
    values: &[syntax::ExportSpecifier],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<ExportSpecifierChild> {
    values
        .iter()
        .map(|specifier| {
            let node = data_node(
                AstNodeKind::ExportSpecifier,
                NodeState::ExportSpecifier(ExportSpecifierData::from_syntax(
                    specifier, source, module,
                )),
                source.slice(specifier.span).to_owned(),
                specifier.span,
                source,
                module,
            );
            ExportSpecifierChild::parse(BRIDGE, &RuntimeValue::ast(node))
                .expect("parsed export specifier")
        })
        .collect()
}

pub(in crate::macro_ast) fn initializer(
    value: &syntax::EnumConstantValue,
    span: Span,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Option<ExpressionChild> {
    let text = source.slice(span);
    let (_, expression_text) = text.split_once('=')?;
    let expression_text = expression_text.trim().trim_end_matches(',').trim();
    if expression_text.trim().is_empty() {
        return None;
    }
    let after_equals = text.find('=')? + 1;
    let trailing = text[after_equals..].trim_start();
    let leading = text[after_equals..].len() - trailing.len();
    let start = (span.start as usize + after_equals + leading) as u32;
    let end = start + expression_text.len() as u32;
    let expression_span = Span::new(span.source, start, end);
    let (kind, literal) = match value {
        syntax::EnumConstantValue::Int { negative, raw } => (
            AstNodeKind::IntLiteral,
            super::super::parse_signed_int_literal(raw, *negative).map_or_else(
                || LiteralData::RawInt(expression_text.to_owned()),
                LiteralData::Int,
            ),
        ),
        syntax::EnumConstantValue::String(raw) => (
            AstNodeKind::StringLiteral,
            LiteralData::String(tsp_syntax::decode_string_literal(raw)),
        ),
    };
    let exact = source.slice(expression_span).to_owned();
    let mut node = node_with_state(
        kind,
        NodeState::Literal(literal),
        expression_span,
        source,
        module,
    );
    node.set_literal_source(exact.clone());
    node.preserve_source(exact, node.canonical_render());
    Some(expression_child(node))
}

pub(in crate::macro_ast) fn statement_node(
    value: &syntax::Statement,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    statement_syntax_node(value, source, module, 0)
}

pub(crate) fn statement_target_node(
    value: &syntax::Statement,
    exact: String,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    let mut node = statement_syntax_node(value, source, module, visible_from);
    node.replace_exact_source(exact);
    node
}
