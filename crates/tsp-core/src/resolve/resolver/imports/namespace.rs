//! Resolver import submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn materialize_linked_namespace(
        &mut self,
        prefix: &str,
        namespace: &LinkedNamespace,
        module: &LinkedModule,
        values: bool,
    ) {
        for (name, export) in &namespace.members {
            let path = join_namespace_path(prefix, name);
            let definition =
                self.register_linked_namespace_member_module(export.origin.as_deref(), module);
            let module = definition.as_deref().unwrap_or(module);
            if let Some(ty) = &export.ty {
                self.record_runtime_type_import(ty, !values || export.value.is_none());
                match ty {
                    LinkedType::Class { .. } => {
                        self.register_linked_type(ty, module);
                        self.qualified_types.insert(
                            path.clone(),
                            TypeBinding {
                                span: export_span(export),
                                kind: TypeBindingKind::Class,
                                arity: linked_type_arity(ty),
                                canonical: ty.canonical().map(str::to_owned),
                            },
                        );
                    }
                    LinkedType::Annotation { .. } | LinkedType::Interface { .. } => {
                        self.register_linked_type(ty, module);
                        self.qualified_types.insert(
                            path.clone(),
                            TypeBinding {
                                span: export_span(export),
                                kind: if matches!(ty, LinkedType::Annotation { .. }) {
                                    TypeBindingKind::Annotation
                                } else {
                                    TypeBindingKind::Interface
                                },
                                arity: linked_type_arity(ty),
                                canonical: ty.canonical().map(str::to_owned),
                            },
                        );
                    }
                    LinkedType::Enum { .. } => {
                        self.register_linked_type(ty, module);
                        self.qualified_types.insert(
                            path.clone(),
                            TypeBinding {
                                span: export_span(export),
                                kind: TypeBindingKind::Enum,
                                arity: linked_type_arity(ty),
                                canonical: ty.canonical().map(str::to_owned),
                            },
                        );
                    }
                    LinkedType::TypeAlias { .. } => {
                        self.register_linked_type(ty, module);
                        self.qualified_types.insert(
                            path.clone(),
                            TypeBinding {
                                span: export_span(export),
                                kind: TypeBindingKind::TypeAlias,
                                arity: linked_type_arity(ty),
                                canonical: ty.canonical().map(str::to_owned),
                            },
                        );
                    }
                    LinkedType::Namespace(_) => {
                        self.qualified_types
                            .entry(path.clone())
                            .or_insert(TypeBinding {
                                span: export_span(export),
                                kind: TypeBindingKind::Namespace,
                                arity: None,
                                canonical: None,
                            });
                    }
                }
            }

            if values {
                if let Some(value) = &export.value {
                    let qualified = match value {
                        LinkedValue::Functions(functions) => {
                            let span = functions
                                .first()
                                .map_or_else(|| Span::empty(0), |function| function.name.span);
                            let mut contracts = Vec::with_capacity(functions.len());
                            for function in functions {
                                let function = self.rewrite_linked_function(function, module);
                                let mut contract = self.callable_contract(
                                    function.span,
                                    MemberAccess::Public,
                                    &function.type_parameters,
                                    &function.parameters,
                                    function.return_type.as_ref(),
                                    false,
                                    function.is_async && !function.is_generator,
                                    false,
                                );
                                contract.is_std_parse_ast =
                                    export.origin.as_deref() == Some(STD_PARSE_AST_ORIGIN);
                                if !function.type_parameters.is_empty() {
                                    contract.descriptor_owner =
                                        export.origin.as_ref().map(|origin| DescriptorCallable {
                                            origin: origin.clone(),
                                            span: function.span,
                                        });
                                }
                                contracts.push(contract);
                            }
                            self.apply_linked_callable_returns(
                                &mut contracts,
                                export.origin.as_deref(),
                            );
                            QualifiedValue {
                                kind: BindingKind::Function,
                                namespace: false,
                                constructible: false,
                                span,
                                declaration: Some(NamespaceValueDeclaration::Function(contracts)),
                                type_id: self.linked_semantic_value_type(export.origin.as_deref()),
                            }
                        }
                        LinkedValue::Class { canonical, .. } => QualifiedValue {
                            kind: BindingKind::Class,
                            namespace: false,
                            constructible: std_prelude_class_name(canonical).is_none(),
                            span: export_span(export),
                            declaration: Some(NamespaceValueDeclaration::Class {
                                canonical: canonical.clone(),
                            }),
                            type_id: None,
                        },
                        LinkedValue::Enum { canonical, .. } => QualifiedValue {
                            kind: BindingKind::Enum,
                            namespace: false,
                            constructible: false,
                            span: export_span(export),
                            declaration: Some(NamespaceValueDeclaration::Enum {
                                canonical: canonical.clone(),
                            }),
                            type_id: None,
                        },
                        LinkedValue::Annotation(_) => QualifiedValue {
                            kind: BindingKind::Annotation,
                            namespace: false,
                            constructible: false,
                            span: export_span(export),
                            declaration: None,
                            type_id: None,
                        },
                        LinkedValue::Macro(_) => QualifiedValue {
                            kind: BindingKind::Macro,
                            namespace: false,
                            constructible: false,
                            span: export_span(export),
                            declaration: None,
                            type_id: None,
                        },
                        LinkedValue::Variable {
                            kind,
                            type_node,
                            initializer,
                        } => QualifiedValue {
                            kind: match kind {
                                VariableKind::Let => BindingKind::Let,
                                VariableKind::Const => BindingKind::Const,
                            },
                            namespace: false,
                            constructible: false,
                            span: export_span(export),
                            declaration: Some(NamespaceValueDeclaration::Variable {
                                type_node: type_node
                                    .as_ref()
                                    .map(|node| self.rewrite_linked_type_node(node, module)),
                                initializer: initializer.clone(),
                            }),
                            type_id: self.linked_semantic_value_type(export.origin.as_deref()),
                        },
                        LinkedValue::Namespace => QualifiedValue {
                            kind: BindingKind::Namespace,
                            namespace: true,
                            constructible: false,
                            span: export_span(export),
                            declaration: None,
                            type_id: None,
                        },
                        LinkedValue::Expression(expression) => QualifiedValue {
                            kind: BindingKind::Const,
                            namespace: false,
                            constructible: false,
                            span: export_span(export),
                            declaration: Some(NamespaceValueDeclaration::Expression(
                                expression.clone(),
                            )),
                            type_id: self.linked_semantic_value_type(export.origin.as_deref()),
                        },
                    };
                    self.insert_namespace_member(prefix, name.clone(), qualified);
                }
            }

            if let Some(nested) = &export.namespace {
                self.materialize_linked_namespace(&path, nested, module, values);
            }
        }
    }
}
