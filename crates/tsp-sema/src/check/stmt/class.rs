//! Class and interface declaration checking.

use tsp_syntax::ast::{
    Annotation, ClassDeclaration, ClassMember, InterfaceDeclaration, InterfaceMember,
};

use super::super::{ClassContext, TypeChecker};
use super::BodySpec;
use crate::ty::arena::{Type, TypeId};
use crate::ty::lower::TypeEnv;

impl<'a> TypeChecker<'a> {
    pub(super) fn check_class_declaration(&mut self, class: &ClassDeclaration) {
        // Class construction requirements are declared by injected fields,
        // field initializers, and constructors. A class declaration itself is
        // not a callable contract.
        self.check_declaration_capability_annotations(&class.annotations, false);
        let Some(symbol) = self.class_declaration_symbol(class) else {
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
            self.push_env(TypeEnv::new(type_scope));
            let (target, annotations) = class_member_macro_target(member);
            self.check_macro_annotations(target, annotations);
            match member {
                ClassMember::Field {
                    annotations,
                    is_readonly,
                    is_static,
                    ty,
                    default,
                    ..
                } => {
                    self.class_field_capability_macro(
                        annotations,
                        *is_readonly,
                        *is_static,
                        ty.as_ref(),
                        default.as_ref(),
                    );
                }
                _ => self.check_declaration_capability_annotations(annotations, true),
            }
            self.pop_env();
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
                            self.with_sync_await_context(|checker| {
                                checker.check_expr(default, Some(annotation));
                            });
                        }
                        if *is_optional {
                            self.arena_mut().optional(annotation)
                        } else {
                            annotation
                        }
                    } else if let Some(default) = default {
                        let inferred =
                            self.with_sync_await_context(|checker| checker.synth_expr(default));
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
                    with_effects,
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
                        with_effects,
                    });
                }
                ClassMember::Getter {
                    is_static,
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
                        declared_span: Some(*span),
                        with_effects: &[],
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
                        with_effects: &[],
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
                        with_effects: &[],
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

    pub(super) fn check_interface_declaration(&mut self, interface: &InterfaceDeclaration) {
        let is_function_interface = interface
            .members
            .iter()
            .any(|member| matches!(member, InterfaceMember::CallSignature { .. }));
        self.check_macro_annotations("InterfaceDeclaration", &interface.annotations);
        self.check_declaration_capability_annotations(
            &interface.annotations,
            is_function_interface,
        );
        if !is_function_interface {
            for annotation in &interface.annotations {
                if self.is_capability_annotation(annotation, "Throws") {
                    self.error(
                        "E4051",
                        "`@Throws` is not valid on an interface without a call signature",
                        annotation.span,
                    );
                }
            }
        }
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
            self.push_env(TypeEnv::new(type_scope));
            let (target, annotations) = interface_member_macro_target(member);
            self.check_macro_annotations(target, annotations);
            self.check_declaration_capability_annotations(annotations, true);
            self.pop_env();
            match member {
                InterfaceMember::Method {
                    type_params,
                    params,
                    return_type,
                    with_effects,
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
                        with_effects,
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
                        with_effects: &[],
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
                        with_effects: &[],
                    });
                }
                _ => {}
            }
        }
    }
}

fn class_member_macro_target(member: &ClassMember) -> (&'static str, &[Annotation]) {
    match member {
        ClassMember::Field { annotations, .. } => ("ClassFieldDeclaration", annotations.as_slice()),
        ClassMember::Method { annotations, .. } => {
            ("ClassMethodDeclaration", annotations.as_slice())
        }
        ClassMember::Getter { annotations, .. } => {
            ("ClassGetterDeclaration", annotations.as_slice())
        }
        ClassMember::Setter { annotations, .. } => {
            ("ClassSetterDeclaration", annotations.as_slice())
        }
        ClassMember::Constructor { annotations, .. } => {
            ("ClassConstructorDeclaration", annotations.as_slice())
        }
        ClassMember::StaticBlock { .. } => ("StaticBlockDeclaration", &[]),
    }
}

fn interface_member_macro_target(member: &InterfaceMember) -> (&'static str, &[Annotation]) {
    match member {
        InterfaceMember::Field { annotations, .. } => {
            ("InterfaceFieldDeclaration", annotations.as_slice())
        }
        InterfaceMember::Method { annotations, .. } => {
            ("InterfaceMethodDeclaration", annotations.as_slice())
        }
        InterfaceMember::Getter { annotations, .. } => {
            ("InterfaceGetterDeclaration", annotations.as_slice())
        }
        InterfaceMember::Setter { annotations, .. } => {
            ("InterfaceSetterDeclaration", annotations.as_slice())
        }
        InterfaceMember::CallSignature { annotations, .. } => {
            ("InterfaceCallSignature", annotations.as_slice())
        }
        InterfaceMember::ConstructSignature { annotations, .. } => {
            ("InterfaceConstructSignature", annotations.as_slice())
        }
    }
}
