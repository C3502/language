use super::*;

pub(in crate::macro_ast) fn block(
    value: &syntax::BlockStmt,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> BlockChild {
    block_child(block_node(value, source, module))
}

pub(in crate::macro_ast) fn statement_value(
    value: &syntax::Statement,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> RuntimeValue {
    RuntimeValue::ast(statement_node(value, source, module))
}

pub(super) fn block_node(
    value: &syntax::BlockStmt,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    node_with_state(
        AstNodeKind::BlockStatement,
        NodeState::Statement(StatementData::Block {
            statements: value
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
    )
}

pub(super) fn block_child(node: AstNode) -> BlockChild {
    BlockChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed block")
}

pub(in crate::macro_ast) fn type_block_node(
    value: &syntax::TypeBlock,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> BlockChild {
    let statements = value
        .items
        .iter()
        .map(|item| {
            statement_child(match item {
                syntax::TypeBlockItem::TypeAlias(statement) => {
                    type_alias_statement_node(statement, source, module)
                }
                syntax::TypeBlockItem::Return(statement) => {
                    return_statement_node(statement, source, module)
                }
                syntax::TypeBlockItem::Match(match_type) => node_with_state(
                    AstNodeKind::Statement,
                    NodeState::Statement(StatementData::TypeMatch {
                        type_match: type_child(type_match_node(match_type, source, module)),
                    }),
                    match_type.span,
                    source,
                    module,
                ),
            })
        })
        .collect();
    block_child(node_with_state(
        AstNodeKind::BlockStatement,
        NodeState::Statement(StatementData::Block { statements }),
        value.span,
        source,
        module,
    ))
}

pub(in crate::macro_ast) fn statements(
    values: &[syntax::Statement],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<StatementChild> {
    values
        .iter()
        .map(|statement| statement_child(statement_syntax_node(statement, source, module, 0)))
        .collect()
}

pub(in crate::macro_ast) fn namespace_items(
    values: &[syntax::NamespaceItem],
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> Vec<StatementChild> {
    values
        .iter()
        .map(|item| {
            statement_child(match item {
                syntax::NamespaceItem::Import(declaration) => import_syntax_node(
                    declaration,
                    source.slice(declaration.span).to_owned(),
                    source,
                    module,
                    visible_from,
                ),
                syntax::NamespaceItem::Export(declaration) => export_syntax_node(
                    declaration,
                    source.slice(declaration.span).to_owned(),
                    source,
                    module,
                    visible_from,
                ),
                syntax::NamespaceItem::Statement(statement) => {
                    statement_syntax_node(statement, source, module, visible_from)
                }
            })
        })
        .collect()
}

pub(in crate::macro_ast) fn class_members(
    values: &[syntax::ClassMember],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<ClassMemberChild> {
    values
        .iter()
        .map(|member| class_member_child(class_member_node(member, source, module, 0)))
        .collect()
}

pub(in crate::macro_ast) fn class_member_value(
    value: &syntax::ClassMember,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> RuntimeValue {
    RuntimeValue::ast(class_member_node(value, source, module, 0))
}

pub(crate) fn class_member_target_node(
    value: &syntax::ClassMember,
    exact: String,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    let mut node = class_member_node(value, source, module, visible_from);
    node.replace_exact_source(exact);
    node
}

pub(super) fn class_member_node(
    value: &syntax::ClassMember,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    match value {
        syntax::ClassMember::Field {
            annotations,
            access,
            is_static,
            is_abstract,
            is_readonly,
            name,
            is_optional,
            ty,
            default,
            span,
        } => node_with_state(
            AstNodeKind::ClassFieldDeclaration,
            NodeState::ClassMember(ClassMemberData::Field(
                super::super::nodes::class_field_declaration::ClassFieldData {
                    identifier: identifier(name, source, module),
                    type_node: ty
                        .as_ref()
                        .map(|ty| type_child(type_syntax_node(ty, source, module))),
                    initializer: default.as_ref().map(|value| {
                        expression_child(expression_syntax_node(value, source, module))
                    }),
                    access_modifier: access.map(access_modifier),
                    is_optional: *is_optional,
                    is_readonly: *is_readonly,
                    is_static: *is_static,
                    is_abstract: *is_abstract,
                    is_override: false,
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::ClassMember::Method {
            annotations,
            access,
            is_static,
            is_abstract,
            is_async,
            is_generator,
            name,
            is_optional,
            type_params,
            params,
            return_type,
            with_effects,
            body,
            span,
        } => node_with_state(
            AstNodeKind::ClassMethodDeclaration,
            NodeState::ClassMember(ClassMemberData::Method(
                super::super::nodes::class_method_declaration::ClassMethodData {
                    identifier: identifier(name, source, module),
                    is_optional: *is_optional,
                    type_parameters: type_parameters(type_params, source, module),
                    parameters: parameters(params, source, module),
                    return_type: return_type
                        .as_ref()
                        .map(|ty| type_child(type_syntax_node(ty, source, module))),
                    with_effects: type_nodes(with_effects, source, module),
                    body: body
                        .as_ref()
                        .map(|body| block_child(block_node(body, source, module))),
                    access_modifier: access.map(access_modifier),
                    is_static: *is_static,
                    is_abstract: *is_abstract,
                    is_override: false,
                    is_async: *is_async,
                    is_generator: *is_generator,
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::ClassMember::Getter {
            annotations,
            access,
            is_static,
            is_abstract,
            name,
            return_type,
            body,
            span,
        } => node_with_state(
            AstNodeKind::ClassGetterDeclaration,
            NodeState::ClassMember(ClassMemberData::Getter(
                super::super::nodes::class_getter_declaration::ClassGetterData {
                    identifier: identifier(name, source, module),
                    return_type: return_type
                        .as_ref()
                        .map(|ty| type_child(type_syntax_node(ty, source, module))),
                    body: body
                        .as_ref()
                        .map(|body| block_child(block_node(body, source, module))),
                    access_modifier: access.map(access_modifier),
                    is_static: *is_static,
                    is_abstract: *is_abstract,
                    is_async: false,
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::ClassMember::Setter {
            annotations,
            access,
            is_static,
            is_abstract,
            name,
            param,
            body,
            span,
        } => node_with_state(
            AstNodeKind::ClassSetterDeclaration,
            NodeState::ClassMember(ClassMemberData::Setter(
                super::super::nodes::class_setter_declaration::ClassSetterData {
                    identifier: identifier(name, source, module),
                    parameters: vec![parameter_child(parameter_node(param, source, module))],
                    body: body
                        .as_ref()
                        .map(|body| block_child(block_node(body, source, module))),
                    access_modifier: access.map(access_modifier),
                    is_static: *is_static,
                    is_abstract: *is_abstract,
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::ClassMember::Constructor {
            annotations,
            access,
            type_params,
            params,
            body,
            span,
        } => node_with_state(
            AstNodeKind::ClassConstructorDeclaration,
            NodeState::ClassMember(ClassMemberData::Constructor(
                super::super::nodes::class_constructor_declaration::ClassConstructorData {
                    type_parameters: type_parameters(type_params, source, module),
                    parameters: parameters(params, source, module),
                    body: body
                        .as_ref()
                        .map(|body| block_child(block_node(body, source, module))),
                    access_modifier: access.map(access_modifier),
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::ClassMember::StaticBlock { body, span } => node_with_state(
            AstNodeKind::StaticBlockDeclaration,
            NodeState::ClassMember(ClassMemberData::StaticBlock(
                super::super::nodes::static_block_declaration::StaticBlockData {
                    body: block_child(block_node(body, source, module)),
                    annotations: Vec::new(),
                },
            )),
            *span,
            source,
            module,
        ),
    }
}

pub(super) fn class_member_child(node: AstNode) -> ClassMemberChild {
    ClassMemberChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed class member")
}

pub(in crate::macro_ast) fn interface_members(
    values: &[syntax::InterfaceMember],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<InterfaceMemberChild> {
    values
        .iter()
        .map(|member| interface_member_child(interface_member_node(member, source, module, 0)))
        .collect()
}

pub(in crate::macro_ast) fn interface_member_value(
    value: &syntax::InterfaceMember,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> RuntimeValue {
    RuntimeValue::ast(interface_member_node(value, source, module, 0))
}

pub(crate) fn interface_member_target_node(
    value: &syntax::InterfaceMember,
    exact: String,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    let mut node = interface_member_node(value, source, module, visible_from);
    node.replace_exact_source(exact);
    node
}

pub(super) fn interface_member_node(
    value: &syntax::InterfaceMember,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    match value {
        syntax::InterfaceMember::Field {
            annotations,
            is_readonly,
            name,
            is_optional,
            ty,
            span,
        } => node_with_state(
            AstNodeKind::InterfaceFieldDeclaration,
            NodeState::InterfaceMember(InterfaceMemberData::Field(
                super::super::nodes::interface_field_declaration::InterfaceFieldData {
                    identifier: identifier(name, source, module),
                    type_node: type_child(type_syntax_node(ty, source, module)),
                    is_optional: *is_optional,
                    is_readonly: *is_readonly,
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::InterfaceMember::Method {
            annotations,
            is_default,
            name,
            is_optional,
            type_params,
            params,
            return_type,
            with_effects,
            body,
            span,
        } => node_with_state(
            AstNodeKind::InterfaceMethodDeclaration,
            NodeState::InterfaceMember(InterfaceMemberData::Method(
                super::super::nodes::interface_method_declaration::InterfaceMethodData {
                    identifier: identifier(name, source, module),
                    type_parameters: type_parameters(type_params, source, module),
                    parameters: parameters(params, source, module),
                    return_type: return_type
                        .as_ref()
                        .map(|ty| type_child(type_syntax_node(ty, source, module))),
                    with_effects: type_nodes(with_effects, source, module),
                    body: body
                        .as_ref()
                        .map(|body| block_child(block_node(body, source, module))),
                    is_optional: *is_optional,
                    is_async: false,
                    is_generator: false,
                    is_default: *is_default,
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::InterfaceMember::Getter {
            annotations,
            is_default,
            name,
            return_type,
            body,
            span,
        } => node_with_state(
            AstNodeKind::InterfaceGetterDeclaration,
            NodeState::InterfaceMember(InterfaceMemberData::Getter(
                super::super::nodes::interface_getter_declaration::InterfaceGetterData {
                    identifier: identifier(name, source, module),
                    return_type: return_type
                        .as_ref()
                        .map(|ty| type_child(type_syntax_node(ty, source, module))),
                    body: body
                        .as_ref()
                        .map(|body| block_child(block_node(body, source, module))),
                    is_default: *is_default,
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::InterfaceMember::Setter {
            annotations,
            is_default,
            name,
            param,
            body,
            span,
        } => node_with_state(
            AstNodeKind::InterfaceSetterDeclaration,
            NodeState::InterfaceMember(InterfaceMemberData::Setter(
                super::super::nodes::interface_setter_declaration::InterfaceSetterData {
                    identifier: identifier(name, source, module),
                    parameters: vec![parameter_child(parameter_node(param, source, module))],
                    body: body
                        .as_ref()
                        .map(|body| block_child(block_node(body, source, module))),
                    is_default: *is_default,
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::InterfaceMember::CallSignature {
            annotations,
            type_params,
            params,
            return_type,
            with_effects,
            span,
        } => node_with_state(
            AstNodeKind::InterfaceCallSignature,
            NodeState::InterfaceMember(InterfaceMemberData::CallSignature(
                super::super::nodes::interface_call_signature::InterfaceCallSignatureData {
                    type_parameters: type_parameters(type_params, source, module),
                    parameters: parameters(params, source, module),
                    return_type: return_type
                        .as_ref()
                        .map(|ty| type_child(type_syntax_node(ty, source, module))),
                    with_effects: type_nodes(with_effects, source, module),
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::InterfaceMember::ConstructSignature {
            annotations,
            type_params,
            params,
            return_type,
            span,
        } => node_with_state(
            AstNodeKind::InterfaceConstructSignature,
            NodeState::InterfaceMember(InterfaceMemberData::ConstructSignature(
                super::super::nodes::interface_construct_signature::InterfaceConstructSignatureData {
                    type_parameters: type_parameters(type_params, source, module),
                    parameters: parameters(params, source, module),
                    return_type: return_type
                        .as_ref()
                        .map(|ty| type_child(type_syntax_node(ty, source, module))),
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
    }
}

pub(super) fn interface_member_child(node: AstNode) -> InterfaceMemberChild {
    InterfaceMemberChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed interface member")
}

pub(crate) fn declaration(
    syntax: &syntax::Declaration,
    exact: String,
    span: Span,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    let state = match syntax {
        syntax::Declaration::Class(declaration) => NodeState::ClassDeclaration(
            super::super::nodes::class_declaration::ClassDeclarationData::from_syntax(
                declaration,
                source,
                module,
                visible_from,
            ),
        ),
        syntax::Declaration::Interface(declaration) => NodeState::InterfaceDeclaration(
            super::super::nodes::interface_declaration::InterfaceDeclarationData::from_syntax(
                declaration,
                source,
                module,
                visible_from,
            ),
        ),
        syntax::Declaration::Effect(declaration) => NodeState::EffectDeclaration(
            EffectDeclarationData::from_syntax(declaration, source, module, visible_from),
        ),
        syntax::Declaration::Enum(declaration) => NodeState::EnumDeclaration(
            super::super::nodes::enum_declaration::EnumDeclarationData::from_syntax(
                declaration,
                source,
                module,
                visible_from,
            ),
        ),
        syntax::Declaration::TypeBlock(declaration) => NodeState::TypeDeclaration(
            super::super::nodes::type_declaration::TypeDeclarationData::from_syntax(
                declaration,
                source,
                module,
                visible_from,
            ),
        ),
        syntax::Declaration::Function(declaration) => {
            let mut node = AstNode::bridged_in_module(
                AstNodeKind::FunctionDeclaration,
                exact,
                span,
                source,
                module,
            );
            node.state = NodeState::FunctionDeclaration(
                super::super::nodes::function_declaration::FunctionDeclarationData::from_syntax(
                    declaration,
                    source,
                    module,
                    visible_from,
                ),
            );
            return node;
        }
        syntax::Declaration::Namespace(declaration) => NodeState::NamespaceDeclaration(
            super::super::nodes::namespace_declaration::NamespaceDeclarationData::from_syntax(
                declaration,
                source,
                module,
                visible_from,
            ),
        ),
        syntax::Declaration::Annotation(declaration) => NodeState::AnnotationDeclaration(
            super::super::nodes::annotation_declaration::AnnotationDeclarationData::from_syntax(
                declaration,
                source,
                module,
                visible_from,
            ),
        ),
        syntax::Declaration::Macro(declaration) => NodeState::MacroDeclaration(
            super::super::nodes::macro_declaration::MacroDeclarationData::from_syntax(
                declaration,
                source,
                module,
                visible_from,
            ),
        ),
        syntax::Declaration::DeclareGlobal(declaration) => NodeState::DeclareGlobalDeclaration(
            super::super::nodes::declare_global_declaration::DeclareGlobalDeclarationData::from_syntax(
                declaration,
                source,
                module,
            ),
        ),
    };
    let kind = match syntax {
        syntax::Declaration::Class(_) => AstNodeKind::ClassDeclaration,
        syntax::Declaration::Interface(_) => AstNodeKind::InterfaceDeclaration,
        syntax::Declaration::Effect(_) => AstNodeKind::EffectDeclaration,
        syntax::Declaration::Enum(_) => AstNodeKind::EnumDeclaration,
        syntax::Declaration::TypeBlock(_) => AstNodeKind::TypeDeclaration,
        syntax::Declaration::Function(_) => unreachable!("function declarations return above"),
        syntax::Declaration::Namespace(_) => AstNodeKind::NamespaceDeclaration,
        syntax::Declaration::Annotation(_) => AstNodeKind::AnnotationDeclaration,
        syntax::Declaration::Macro(_) => AstNodeKind::MacroDeclaration,
        syntax::Declaration::DeclareGlobal(_) => AstNodeKind::DeclareGlobalDeclaration,
    };
    let mut node = data_node(kind, state, exact, span, source, module);
    match syntax {
        syntax::Declaration::Class(_)
        | syntax::Declaration::Interface(_)
        | syntax::Declaration::Effect(_)
        | syntax::Declaration::Enum(_)
        | syntax::Declaration::Function(_)
        | syntax::Declaration::Annotation(_)
        | syntax::Declaration::DeclareGlobal(_) => {}
        syntax::Declaration::TypeBlock(declaration) => node.set_leading_annotations(annotations(
            &declaration.annotations,
            visible_from,
            source,
            module,
        )),
        syntax::Declaration::Namespace(declaration) => node.set_leading_annotations(annotations(
            &declaration.annotations,
            visible_from,
            source,
            module,
        )),
        syntax::Declaration::Macro(declaration) => node.set_leading_annotations(annotations(
            &declaration.annotations,
            visible_from,
            source,
            module,
        )),
    }
    node
}

pub(crate) fn import(
    syntax: &syntax::ImportDeclaration,
    exact: String,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    let state = NodeState::ImportDeclaration(
        super::super::nodes::import_declaration::ImportDeclarationData::from_syntax(
            syntax,
            source,
            module,
            visible_from,
        ),
    );
    data_node(
        AstNodeKind::ImportDeclaration,
        state,
        exact,
        syntax.span,
        source,
        module,
    )
}

pub(crate) fn export(
    syntax: &syntax::ExportDeclaration,
    exact: String,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    let state = NodeState::ExportDeclaration(
        super::super::nodes::export_declaration::ExportDeclarationData::from_syntax(
            syntax, source, module,
        ),
    );
    let mut node = data_node(
        AstNodeKind::ExportDeclaration,
        state,
        exact,
        syntax.span,
        source,
        module,
    );
    node.set_leading_annotations(annotations(
        &syntax.annotations,
        visible_from,
        source,
        module,
    ));
    node
}

pub(crate) fn export_default(
    syntax: &syntax::ExportDefaultDeclaration,
    exact: String,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    let state = NodeState::ExportDefaultDeclaration(
        super::super::nodes::export_default_declaration::ExportDefaultDeclarationData::from_syntax(
            syntax, source, module,
        ),
    );
    let mut node = data_node(
        AstNodeKind::ExportDefaultDeclaration,
        state,
        exact,
        syntax.span,
        source,
        module,
    );
    node.set_leading_annotations(annotations(
        &syntax.annotations,
        visible_from,
        source,
        module,
    ));
    node
}

pub(in crate::macro_ast) fn effect_operations(
    values: &[syntax::EffectOperation],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<EffectOperationChild> {
    values
        .iter()
        .map(|value| {
            EffectOperationChild::parse(
                BRIDGE,
                &RuntimeValue::ast(effect_operation_node(value, source, module)),
            )
            .expect("typed effect operation")
        })
        .collect()
}

pub(super) fn effect_operation_node(
    value: &syntax::EffectOperation,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    node_with_state(
        AstNodeKind::EffectOperation,
        NodeState::EffectOperation(
            super::super::nodes::effect_operation::EffectOperationData::new(
                identifier(&value.name, source, module),
                type_parameters(&value.type_params, source, module),
                parameters(&value.params, source, module),
                Some(type_child(type_syntax_node(
                    &value.return_type,
                    source,
                    module,
                ))),
                annotations(&value.annotations, 0, source, module),
            ),
        ),
        value.span,
        source,
        module,
    )
}
