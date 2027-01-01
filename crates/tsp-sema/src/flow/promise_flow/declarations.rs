//! Declaration and function-like body traversal for promise rejection flow.
//!
//! Declarations introduce nested function-like scopes (functions, methods,
//! getters, setters, constructors, static blocks, arrows, generators, and
//! macros). Each scope gets its own declared error type and rejection
//! accumulator; tracks without a body are skipped.

use tsp_syntax::ast::{
    ArrowBody, ArrowFnExpr, ArrowFnParams, ClassDeclaration, ClassMember, Declaration,
    FunctionDeclaration, GeneratorFnExpr, InterfaceDeclaration, InterfaceMember, NamespaceItem,
};

use super::super::{callable_return_type, promise_error_type};
use super::{FunctionFlow, FunctionSpec};
use crate::ty::TypeId;

impl FunctionFlow<'_, '_> {
    pub(super) fn declaration(&mut self, declaration: &Declaration) {
        match declaration {
            Declaration::Function(function) => self.function_declaration(function),
            Declaration::Class(class) => self.class_declaration(class),
            Declaration::Interface(interface) => self.interface_declaration(interface),
            Declaration::Macro(macro_decl) => {
                let Some(body) = &macro_decl.body else {
                    return;
                };
                let symbol = self.context.symbol_at_span(macro_decl.name.span);
                let declared_error = self.declared_error_from_symbol(symbol);
                let has_parameter_throws = self.symbol_has_parameter_throws(symbol);
                self.analyze_child(
                    FunctionSpec {
                        is_async: macro_decl.is_async,
                        symbol,
                        declared_error,
                        has_parameter_throws,
                        span: macro_decl.span,
                        name: macro_decl.name.name.clone(),
                    },
                    |flow| flow.block(body),
                );
            }
            Declaration::Namespace(namespace) => {
                for item in &namespace.items {
                    match item {
                        NamespaceItem::Statement(statement) => {
                            let mut rejects = Vec::new();
                            self.statement(statement, &mut rejects);
                        }
                        NamespaceItem::Import(_) | NamespaceItem::Export(_) => {}
                    }
                }
            }
            Declaration::DeclareGlobal(global) => {
                for statement in &global.statements {
                    let mut rejects = Vec::new();
                    self.statement(statement, &mut rejects);
                }
            }
            Declaration::Effect(_)
            | Declaration::Enum(_)
            | Declaration::TypeBlock(_)
            | Declaration::Annotation(_) => {}
        }
    }

    fn function_declaration(&mut self, function: &FunctionDeclaration) {
        let Some(body) = &function.body else {
            return;
        };
        let symbol = function
            .name
            .as_ref()
            .and_then(|name| self.context.symbol_at_span(name.span));
        let declared_error = if function.is_async {
            if function.return_type.is_some() {
                self.declared_error_from_symbol(symbol)
            } else {
                None
            }
        } else {
            Some(
                self.context
                    .body_throw_contract(function.span)
                    .unwrap_or_else(|| self.symbol_throws(symbol)),
            )
        };
        let name = function
            .name
            .as_ref()
            .map(|name| name.name.clone())
            .unwrap_or_else(|| "<anonymous>".to_string());
        let has_parameter_throws = self.symbol_has_parameter_throws(symbol);
        self.analyze_child(
            FunctionSpec {
                is_async: function.is_async,
                symbol,
                declared_error,
                has_parameter_throws,
                span: function.span,
                name,
            },
            |flow| {
                flow.params(&function.params);
                flow.block(body)
            },
        );
    }

    fn class_declaration(&mut self, class: &ClassDeclaration) {
        let owner = class
            .name
            .as_ref()
            .and_then(|name| self.context.symbol_at_span(name.span));
        for (member_index, member) in class.members.iter().enumerate() {
            let method_index = match member {
                ClassMember::Method { name, .. } => class.members[..member_index]
                    .iter()
                    .filter(|earlier| {
                        matches!(earlier, ClassMember::Method { name: prior, .. } if prior.name == name.name)
                    })
                    .count(),
                _ => 0,
            };
            let constructor_index = class.members[..member_index]
                .iter()
                .filter(|earlier| matches!(earlier, ClassMember::Constructor { .. }))
                .count();
            match member {
                ClassMember::Field {
                    default: Some(default),
                    is_static,
                    ..
                } => {
                    let field_throws = if *is_static {
                        TypeId::NEVER
                    } else {
                        owner
                            .map(|owner| self.constructor_field_throws(owner))
                            .unwrap_or(TypeId::NEVER)
                    };
                    self.analyze_child(
                        FunctionSpec {
                            is_async: false,
                            symbol: None,
                            declared_error: Some(field_throws),
                            has_parameter_throws: false,
                            span: default.span,
                            name: "<field initializer>".to_string(),
                        },
                        |flow| {
                            let mut rejects = Vec::new();
                            flow.expr(default, &mut rejects);
                            rejects
                        },
                    );
                }
                ClassMember::Method {
                    name,
                    is_async,
                    return_type,
                    body: Some(body),
                    span,
                    ..
                } => {
                    let declared_error = if *is_async {
                        self.method_declared_error(owner, &name.name, return_type.is_some())
                    } else {
                        Some(self.context.body_throw_contract(*span).unwrap_or_else(|| {
                            owner
                                .map(|owner| {
                                    self.member_overload_throws(owner, &name.name, method_index)
                                })
                                .unwrap_or(TypeId::NEVER)
                        }))
                    };
                    let has_parameter_throws = self.member_has_parameter_throws(owner, &name.name);
                    self.analyze_child(
                        FunctionSpec {
                            is_async: *is_async,
                            symbol: None,
                            declared_error,
                            has_parameter_throws,
                            span: *span,
                            name: name.name.clone(),
                        },
                        |flow| flow.block(body),
                    );
                }
                ClassMember::Getter {
                    name,
                    body: Some(body),
                    span,
                    ..
                } => {
                    self.analyze_child(
                        FunctionSpec {
                            is_async: false,
                            symbol: None,
                            declared_error: Some(
                                self.context.body_throw_contract(*span).unwrap_or_else(|| {
                                    owner
                                        .map(|owner| self.member_throws(owner, &name.name))
                                        .unwrap_or(TypeId::NEVER)
                                }),
                            ),
                            has_parameter_throws: false,
                            span: *span,
                            name: name.name.clone(),
                        },
                        |flow| flow.block(body),
                    );
                }
                ClassMember::Setter {
                    name,
                    body: Some(body),
                    span,
                    ..
                } => {
                    self.analyze_child(
                        FunctionSpec {
                            is_async: false,
                            symbol: None,
                            declared_error: Some(
                                self.context.body_throw_contract(*span).unwrap_or_else(|| {
                                    owner
                                        .map(|owner| self.member_throws(owner, &name.name))
                                        .unwrap_or(TypeId::NEVER)
                                }),
                            ),
                            has_parameter_throws: false,
                            span: *span,
                            name: name.name.clone(),
                        },
                        |flow| flow.block(body),
                    );
                }
                ClassMember::Constructor {
                    body: Some(body),
                    span,
                    ..
                } => {
                    let has_parameter_throws = self.constructor_has_parameter_throws(owner);
                    self.analyze_child(
                        FunctionSpec {
                            is_async: false,
                            symbol: None,
                            declared_error: Some(
                                self.context.body_throw_contract(*span).unwrap_or_else(|| {
                                    owner
                                        .and_then(|owner| {
                                            self.constructor_overload_throws(
                                                owner,
                                                constructor_index,
                                            )
                                        })
                                        .unwrap_or(TypeId::NEVER)
                                }),
                            ),
                            has_parameter_throws,
                            span: *span,
                            name: "constructor".to_string(),
                        },
                        |flow| flow.block(body),
                    );
                }
                ClassMember::StaticBlock { body, span } => {
                    self.analyze_child(
                        FunctionSpec {
                            is_async: false,
                            symbol: None,
                            declared_error: Some(TypeId::NEVER),
                            has_parameter_throws: false,
                            span: *span,
                            name: "<static block>".to_string(),
                        },
                        |flow| flow.block(body),
                    );
                }
                _ => {}
            }
        }
    }

    fn interface_declaration(&mut self, interface: &InterfaceDeclaration) {
        let owner = self.context.symbol_at_span(interface.name.span);
        for (member_index, member) in interface.members.iter().enumerate() {
            let method_index = match member {
                InterfaceMember::Method { name, .. } => interface.members[..member_index]
                    .iter()
                    .filter(|earlier| {
                        matches!(earlier, InterfaceMember::Method { name: prior, .. } if prior.name == name.name)
                    })
                    .count(),
                _ => 0,
            };
            match member {
                InterfaceMember::Method {
                    name,
                    body: Some(body),
                    span,
                    ..
                } => {
                    let declared_error =
                        Some(self.context.body_throw_contract(*span).unwrap_or_else(|| {
                            owner
                                .map(|owner| {
                                    self.member_overload_throws(owner, &name.name, method_index)
                                })
                                .unwrap_or(TypeId::NEVER)
                        }));
                    let has_parameter_throws = self.member_has_parameter_throws(owner, &name.name);
                    self.analyze_child(
                        FunctionSpec {
                            is_async: false,
                            symbol: None,
                            declared_error,
                            has_parameter_throws,
                            span: *span,
                            name: name.name.clone(),
                        },
                        |flow| flow.block(body),
                    );
                }
                InterfaceMember::Getter {
                    name,
                    body: Some(body),
                    span,
                    ..
                } => {
                    self.analyze_child(
                        FunctionSpec {
                            is_async: false,
                            symbol: None,
                            declared_error: Some(
                                self.context.body_throw_contract(*span).unwrap_or_else(|| {
                                    owner
                                        .map(|owner| self.member_throws(owner, &name.name))
                                        .unwrap_or(TypeId::NEVER)
                                }),
                            ),
                            has_parameter_throws: false,
                            span: *span,
                            name: name.name.clone(),
                        },
                        |flow| flow.block(body),
                    );
                }
                InterfaceMember::Setter {
                    name,
                    body: Some(body),
                    span,
                    ..
                } => {
                    self.analyze_child(
                        FunctionSpec {
                            is_async: false,
                            symbol: None,
                            declared_error: Some(
                                self.context.body_throw_contract(*span).unwrap_or_else(|| {
                                    owner
                                        .map(|owner| self.member_throws(owner, &name.name))
                                        .unwrap_or(TypeId::NEVER)
                                }),
                            ),
                            has_parameter_throws: false,
                            span: *span,
                            name: name.name.clone(),
                        },
                        |flow| flow.block(body),
                    );
                }
                _ => {}
            }
        }
    }

    pub(super) fn arrow_function(&mut self, id: tsp_syntax::ast::NodeId, arrow: &ArrowFnExpr) {
        let declared_error = if arrow.is_async {
            if arrow.return_type.is_some() {
                self.context
                    .expr_type_id(arrow.span.source, id)
                    .and_then(|ty| callable_return_type(self.context.arena(), ty))
                    .and_then(|ret| promise_error_type(self.context.arena(), ret))
            } else {
                None
            }
        } else {
            Some(
                self.context
                    .closure_context_throws(arrow.span)
                    .or_else(|| {
                        self.context
                            .expr_type_id(arrow.span.source, id)
                            .map(|ty| self.body_throws_from_type(ty))
                    })
                    .unwrap_or(TypeId::NEVER),
            )
        };
        let has_parameter_throws = self
            .context
            .expr_type_id(arrow.span.source, id)
            .is_some_and(|ty| self.context.callable_has_throws_params(ty));
        self.analyze_child(
            FunctionSpec {
                is_async: arrow.is_async,
                symbol: None,
                declared_error,
                has_parameter_throws,
                span: arrow.span,
                name: "<arrow>".to_string(),
            },
            |flow| {
                if let ArrowFnParams::List { params, .. } = &arrow.params {
                    flow.params(params);
                }
                match &arrow.body {
                    ArrowBody::Block(block) => flow.block(block),
                    ArrowBody::Expr(expr) => {
                        let mut rejects = Vec::new();
                        flow.expr(expr, &mut rejects);
                        rejects
                    }
                }
            },
        );
    }

    pub(super) fn generator_function(
        &mut self,
        id: tsp_syntax::ast::NodeId,
        generator: &GeneratorFnExpr,
    ) {
        let declared_error = if generator.is_async {
            if generator.return_type.is_some() {
                self.context
                    .expr_type_id(generator.span.source, id)
                    .and_then(|ty| callable_return_type(self.context.arena(), ty))
                    .and_then(|ret| promise_error_type(self.context.arena(), ret))
            } else {
                None
            }
        } else {
            Some(
                self.context
                    .closure_context_throws(generator.span)
                    .or_else(|| {
                        self.context
                            .expr_type_id(generator.span.source, id)
                            .map(|ty| self.body_throws_from_type(ty))
                    })
                    .unwrap_or(TypeId::NEVER),
            )
        };
        let has_parameter_throws = self
            .context
            .expr_type_id(generator.span.source, id)
            .is_some_and(|ty| self.context.callable_has_throws_params(ty));
        self.analyze_child(
            FunctionSpec {
                is_async: generator.is_async,
                symbol: None,
                declared_error,
                has_parameter_throws,
                span: generator.span,
                name: "<generator>".to_string(),
            },
            |flow| {
                flow.params(&generator.params);
                flow.block(&generator.body)
            },
        );
    }
}
