//! Class and interface declaration checking.

use tsp_syntax::ast::{
    AssignOp, ClassDeclaration, ClassMember, Expr, ExprKind, InterfaceDeclaration, InterfaceMember,
    Statement, StmtKind,
};

use super::super::{ClassContext, TypeChecker};
use super::BodySpec;
use crate::ty::arena::{Type, TypeId};
use crate::ty::lower::TypeEnv;

impl<'a> TypeChecker<'a> {
    pub(super) fn check_class_declaration(&mut self, class: &ClassDeclaration) {
        let Some(name) = &class.name else {
            return;
        };
        let Some(symbol) = self.declaration_symbol(name) else {
            return;
        };
        let Some(info) = self.world.registry.class(symbol).cloned() else {
            return;
        };
        let type_scope = self.symbol_type_scope(symbol);
        let instance_type = self.declared_nominal(symbol);
        let static_type = self.arena_mut().intern(Type::ConstructorOf(symbol));
        let super_type = info.base_class;
        let static_super_type = super_type.and_then(|base| {
            let (base_symbol, _) = self.nominal_parts(base)?;
            Some(self.arena_mut().intern(Type::ConstructorOf(base_symbol)))
        });

        self.check_uninitialized_instance_fields(class);

        for member in &class.members {
            match member {
                ClassMember::Field {
                    is_static,
                    is_readonly,
                    name,
                    is_optional,
                    ty,
                    default,
                    ..
                } => {
                    let this_type = if *is_static {
                        static_type
                    } else {
                        instance_type
                    };
                    let context = ClassContext {
                        symbol,
                        this_type,
                        super_type: if *is_static {
                            static_super_type
                        } else {
                            super_type
                        },
                    };
                    self.push_env(TypeEnv::new(type_scope));
                    self.push_locals();
                    self.classes.push(context);
                    let annotation = ty.as_ref().map(|ty| {
                        let lowered = self.lower_type_in(ty, &TypeEnv::new(type_scope));
                        self.replace_this(lowered, this_type)
                    });
                    let field_ty = if let Some(annotation) = annotation {
                        if let Some(default) = default {
                            self.check_expr(default, Some(annotation));
                        }
                        if *is_optional {
                            self.arena_mut().optional(annotation)
                        } else {
                            annotation
                        }
                    } else if let Some(default) = default {
                        let inferred = self.synth_expr(default);
                        let inferred = if *is_readonly {
                            inferred
                        } else {
                            self.widen_literal(inferred)
                        };
                        if *is_optional {
                            self.arena_mut().optional(inferred)
                        } else {
                            inferred
                        }
                    } else {
                        TypeId::UNKNOWN
                    };
                    let field_symbol = self.symbol_at(name.span);
                    self.record_binding(field_symbol, field_ty);
                    self.classes.pop();
                    self.pop_locals();
                    self.pop_env();
                }
                ClassMember::Method {
                    is_static,
                    is_async,
                    is_generator,
                    type_params,
                    params,
                    return_type,
                    body,
                    span,
                    ..
                } => {
                    let Some(body) = body else {
                        continue;
                    };
                    let this_type = if *is_static {
                        static_type
                    } else {
                        instance_type
                    };
                    let context = ClassContext {
                        symbol,
                        this_type,
                        super_type: if *is_static {
                            static_super_type
                        } else {
                            super_type
                        },
                    };
                    self.check_body(BodySpec {
                        type_params,
                        params,
                        return_type: return_type.as_ref(),
                        body,
                        is_async: *is_async,
                        is_constructor: false,
                        fixed_body_return: None,
                        base_scope: type_scope,
                        class_context: Some(context),
                        is_generator: *is_generator,
                        declared_span: Some(*span),
                    });
                }
                ClassMember::Getter {
                    is_static,
                    return_type,
                    body,
                    ..
                } => {
                    let Some(body) = body else {
                        continue;
                    };
                    let this_type = if *is_static {
                        static_type
                    } else {
                        instance_type
                    };
                    let context = ClassContext {
                        symbol,
                        this_type,
                        super_type: if *is_static {
                            static_super_type
                        } else {
                            super_type
                        },
                    };
                    self.check_body(BodySpec {
                        type_params: &[],
                        params: &[],
                        return_type: return_type.as_ref(),
                        body,
                        is_async: false,
                        is_constructor: false,
                        fixed_body_return: None,
                        base_scope: type_scope,
                        class_context: Some(context),
                        is_generator: false,
                        declared_span: None,
                    });
                }
                ClassMember::Setter {
                    is_static,
                    param,
                    body,
                    ..
                } => {
                    let Some(body) = body else {
                        continue;
                    };
                    let this_type = if *is_static {
                        static_type
                    } else {
                        instance_type
                    };
                    let context = ClassContext {
                        symbol,
                        this_type,
                        super_type: if *is_static {
                            static_super_type
                        } else {
                            super_type
                        },
                    };
                    self.check_body(BodySpec {
                        type_params: &[],
                        params: std::slice::from_ref(param.as_ref()),
                        return_type: None,
                        body,
                        is_async: false,
                        is_constructor: false,
                        fixed_body_return: Some(TypeId::VOID),
                        base_scope: type_scope,
                        class_context: Some(context),
                        is_generator: false,
                        declared_span: None,
                    });
                }
                ClassMember::Constructor {
                    type_params,
                    params,
                    body,
                    ..
                } => {
                    let Some(body) = body else {
                        continue;
                    };
                    let context = ClassContext {
                        symbol,
                        this_type: instance_type,
                        super_type,
                    };
                    self.check_body(BodySpec {
                        type_params,
                        params,
                        return_type: None,
                        body,
                        is_async: false,
                        is_constructor: true,
                        fixed_body_return: Some(TypeId::VOID),
                        base_scope: type_scope,
                        class_context: Some(context),
                        is_generator: false,
                        declared_span: None,
                    });
                }
                ClassMember::StaticBlock { body, .. } => {
                    let context = ClassContext {
                        symbol,
                        this_type: static_type,
                        super_type: static_super_type,
                    };
                    let saved_classes = std::mem::replace(&mut self.classes, vec![context]);
                    let saved_trailing = self.in_trailing_closure;
                    self.in_trailing_closure = false;
                    self.push_env(TypeEnv::new(type_scope));
                    self.check_block(body);
                    self.pop_env();
                    self.in_trailing_closure = saved_trailing;
                    self.classes = saved_classes;
                }
            }
        }
    }

    fn check_uninitialized_instance_fields(&mut self, class: &ClassDeclaration) {
        let required: Vec<_> = class
            .members
            .iter()
            .filter_map(|member| match member {
                ClassMember::Field {
                    is_static: false,
                    is_optional: false,
                    default: None,
                    name,
                    ..
                } => Some(name),
                _ => None,
            })
            .collect();
        if required.is_empty() {
            return;
        }
        let constructors: Vec<_> = class
            .members
            .iter()
            .filter_map(|member| match member {
                ClassMember::Constructor {
                    body: Some(body), ..
                } => Some(body),
                _ => None,
            })
            .collect();
        for field in required {
            let assigned = !constructors.is_empty()
                && constructors.iter().all(|body| {
                    body.statements
                        .iter()
                        .any(|stmt| statement_assigns_field(stmt, &field.name))
                });
            let parameter_bound = class.members.iter().any(|member| {
                matches!(
                    member,
                    ClassMember::Constructor { params, .. }
                        if params.iter().any(|param| match &param.pattern {
                            tsp_syntax::ast::BindingPattern::Ident { name, .. } => name.name == field.name,
                            _ => false,
                        })
                )
            });
            if !assigned && !parameter_bound {
                self.error(
                    "E3071",
                    format!(
                        "instance field `{}` is not definitely assigned in a constructor",
                        field.name
                    ),
                    field.span,
                );
            }
        }
    }

    pub(super) fn check_interface_declaration(&mut self, interface: &InterfaceDeclaration) {
        let Some(symbol) = self.declaration_symbol(&interface.name) else {
            return;
        };
        let type_scope = self.symbol_type_scope(symbol);
        let instance_type = self.declared_nominal(symbol);
        let context = ClassContext {
            symbol,
            this_type: instance_type,
            super_type: None,
        };
        for member in &interface.members {
            match member {
                InterfaceMember::Method {
                    type_params,
                    params,
                    return_type,
                    body: Some(body),
                    ..
                } => {
                    self.check_body(BodySpec {
                        type_params,
                        params,
                        return_type: return_type.as_ref(),
                        body,
                        is_async: false,
                        is_constructor: false,
                        fixed_body_return: None,
                        base_scope: type_scope,
                        class_context: Some(context.clone()),
                        is_generator: false,
                        declared_span: None,
                    });
                }
                InterfaceMember::Getter {
                    return_type,
                    body: Some(body),
                    ..
                } => {
                    self.check_body(BodySpec {
                        type_params: &[],
                        params: &[],
                        return_type: return_type.as_ref(),
                        body,
                        is_async: false,
                        is_constructor: false,
                        fixed_body_return: None,
                        base_scope: type_scope,
                        class_context: Some(context.clone()),
                        is_generator: false,
                        declared_span: None,
                    });
                }
                InterfaceMember::Setter {
                    param,
                    body: Some(body),
                    ..
                } => {
                    self.check_body(BodySpec {
                        type_params: &[],
                        params: std::slice::from_ref(param.as_ref()),
                        return_type: None,
                        body,
                        is_async: false,
                        is_constructor: false,
                        fixed_body_return: Some(TypeId::VOID),
                        base_scope: type_scope,
                        class_context: Some(context.clone()),
                        is_generator: false,
                        declared_span: None,
                    });
                }
                _ => {}
            }
        }
    }
}

fn statement_assigns_field(statement: &Statement, name: &str) -> bool {
    match &statement.kind {
        StmtKind::Expr { expr, .. } => expr_assigns_field(expr, name),
        StmtKind::Block(block) => block
            .statements
            .iter()
            .any(|statement| statement_assigns_field(statement, name)),
        StmtKind::If(if_stmt) => {
            statement_assigns_field(&if_stmt.then_branch, name)
                && if_stmt
                    .else_branch
                    .as_deref()
                    .is_some_and(|branch| statement_assigns_field(branch, name))
        }
        StmtKind::While(_) => false,
        StmtKind::DoWhile(stmt) => statement_assigns_field(&stmt.body, name),
        StmtKind::For(_) | StmtKind::ForIn(_) | StmtKind::ForOf(_) => false,
        StmtKind::Try(stmt) => {
            let body = stmt
                .body
                .statements
                .iter()
                .any(|statement| statement_assigns_field(statement, name));
            let catches = stmt.catches.iter().all(|catch| {
                catch
                    .body
                    .statements
                    .iter()
                    .any(|statement| statement_assigns_field(statement, name))
            });
            let finally = stmt.finally.as_ref().is_some_and(|body| {
                body.statements
                    .iter()
                    .any(|statement| statement_assigns_field(statement, name))
            });
            finally || (body && catches)
        }
        _ => false,
    }
}

fn expr_assigns_field(expr: &Expr, name: &str) -> bool {
    match &expr.kind {
        ExprKind::Assign {
            op: AssignOp::Assign,
            left,
            ..
        } => matches!(
            &left.kind,
            ExprKind::Member { object, property, .. }
                if matches!(object.kind, ExprKind::This) && property.name == name
        ),
        ExprKind::Paren(inner) => expr_assigns_field(inner, name),
        _ => false,
    }
}
