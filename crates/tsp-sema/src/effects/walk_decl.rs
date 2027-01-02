//! Declaration traversal for functions, classes, and interfaces.

use std::collections::HashSet;

use tsp_syntax::ast::{
    ClassDeclaration, ClassMember, Declaration, FunctionDeclaration, InterfaceDeclaration,
    InterfaceMember, NamespaceItem,
};

use super::{AccessorKind, Analyzer, EffectNode, LexicalEnv};

impl Analyzer<'_> {
    pub(super) fn walk_declaration(
        &mut self,
        declaration: &Declaration,
        module: crate::ModuleId,
        env: &LexicalEnv,
        _owner: Option<&EffectNode>,
        closure: bool,
        depth: usize,
    ) {
        match declaration {
            Declaration::Function(function) => {
                self.analyze_function(function, module, env, depth);
            }
            Declaration::Class(class) => self.analyze_class(class, module, env, depth),
            Declaration::Interface(interface) => self.analyze_interface(interface, module),
            Declaration::Namespace(namespace) => {
                for item in &namespace.items {
                    match item {
                        NamespaceItem::Statement(statement) => {
                            let mut env = env.clone();
                            let mut locals = HashSet::new();
                            self.walk_statement(
                                statement,
                                module,
                                &mut env,
                                &mut locals,
                                None,
                                closure,
                                depth,
                            );
                        }
                        NamespaceItem::Import(_) | NamespaceItem::Export(_) => {}
                    }
                }
            }
            Declaration::DeclareGlobal(global) => {
                let mut env = env.clone();
                let mut locals = HashSet::new();
                for statement in &global.statements {
                    self.walk_statement(
                        statement,
                        module,
                        &mut env,
                        &mut locals,
                        None,
                        closure,
                        depth,
                    );
                }
            }
            _ => {}
        }
    }

    pub(super) fn analyze_function(
        &mut self,
        function: &FunctionDeclaration,
        module: crate::ModuleId,
        env: &LexicalEnv,
        depth: usize,
    ) {
        let Some(name) = &function.name else {
            return;
        };
        let Some(symbol) = self.analysis.span_refs.get(&name.span).copied() else {
            return;
        };
        let explicit = self.declared_injects(symbol);
        let contract_only = self.is_declaration_file(module) || function.body.is_none();
        let node = EffectNode::Symbol(symbol);
        self.register_callable(node.clone(), Some(symbol), explicit, contract_only);
        let inject_params = self
            .binding_type(symbol)
            .map(|ty| {
                super::callable_inject_params_in(self.arena(), &self.world.registry, ty, None)
            })
            .unwrap_or_default();
        self.register_inject_param_symbols(&node, &function.params, &inject_params);
        if let Some(body) = &function.body {
            self.without_handled_effects(|analyzer| {
                analyzer.walk_block(body, module, env, Some(&node), false, depth + 1);
            });
        }
    }

    pub(super) fn analyze_class(
        &mut self,
        class: &ClassDeclaration,
        module: crate::ModuleId,
        env: &LexicalEnv,
        depth: usize,
    ) {
        let Some(name) = &class.name else {
            return;
        };
        let Some(symbol) = self.analysis.span_refs.get(&name.span).copied() else {
            return;
        };
        let declaration_file = self.is_declaration_file(module);
        let mut declared = std::collections::BTreeSet::new();
        // Field injection capabilities are lowered into the class registry and
        // are shared by every constructor, including in `.d.tsp` files where
        // member symbols do not carry checked binding types.
        if let Some(info) = self.world.registry.class(symbol) {
            declared.extend(info.field_injects.iter().cloned());
        }
        let mut constructor_index = 0usize;
        let mut method_overloads = std::collections::HashMap::<String, usize>::new();
        for member in &class.members {
            match member {
                ClassMember::Field {
                    name,
                    annotations,
                    is_static,
                    default,
                    span,
                    ..
                } => {
                    let Some(field_symbol) = self.analysis.span_refs.get(&name.span).copied()
                    else {
                        continue;
                    };
                    if let Some(key) = self.injected_field_key(annotations, field_symbol) {
                        declared.insert(key);
                    }
                    if let Some(init) = default {
                        if *is_static {
                            // Static initializers run at module initialization,
                            // so their requirements are checked at top level.
                            let owner = EffectNode::Module(module);
                            self.walk_expr(init, module, env, Some(&owner), false, depth);
                        } else {
                            // Instance initializers run as part of construction;
                            // their requirements flow into the class.
                            let node = EffectNode::Span(*span);
                            self.register_callable(node.clone(), None, Vec::new(), false);
                            self.class_initializers
                                .entry(symbol)
                                .or_default()
                                .push(node.clone());
                            self.walk_expr(init, module, env, Some(&node), false, depth + 1);
                        }
                    }
                }
                ClassMember::Method { name, body, .. } => {
                    let Some(method_symbol) = self.analysis.span_refs.get(&name.span).copied()
                    else {
                        continue;
                    };
                    let overload_index = method_overloads.entry(name.name.clone()).or_default();
                    let selected_ty = self
                        .world
                        .registry
                        .class(symbol)
                        .and_then(|info| info.members.get(&name.name))
                        .and_then(|member| member.overloads.get(*overload_index))
                        .map(|signature| signature.ty);
                    *overload_index += 1;
                    // Class member symbols do not carry recorded binding
                    // types; their eagerly-lowered registry signature is the
                    // authoritative source for declaration-head `@Inject`.
                    let explicit = selected_ty
                        .map(|ty| self.member_injects(ty))
                        .unwrap_or_else(|| self.declared_injects(method_symbol));
                    let contract_only = declaration_file || body.is_none();
                    let node = EffectNode::Symbol(method_symbol);
                    self.register_callable(
                        node.clone(),
                        Some(method_symbol),
                        explicit,
                        contract_only,
                    );
                    let inject_params = selected_ty
                        .map(|ty| {
                            super::callable_inject_params_in(
                                self.arena(),
                                &self.world.registry,
                                ty,
                                None,
                            )
                        })
                        .unwrap_or_default();
                    // Recover the authored parameter list for this method from
                    // the AST to map indices to parameter symbols.
                    if let ClassMember::Method { params, .. } = member {
                        self.register_inject_param_symbols(&node, params, &inject_params);
                    }
                    if let Some(body) = body {
                        self.without_handled_effects(|analyzer| {
                            analyzer.walk_block(body, module, env, Some(&node), false, depth + 1);
                        });
                    }
                }
                ClassMember::Constructor {
                    annotations,
                    span,
                    body,
                    params,
                    ..
                } => {
                    let contract_only = declaration_file || body.is_none();
                    let explicit_annotation = annotations
                        .iter()
                        .any(|annotation| self.capability_macro_name(annotation) == Some("Inject"));
                    let constructor = self
                        .world
                        .registry
                        .class(symbol)
                        .and_then(|info| info.constructors.get(constructor_index));
                    let explicit = if contract_only || explicit_annotation {
                        constructor.map_or_else(Vec::new, |ctor| ctor.injects.clone())
                    } else {
                        // An unannotated `.tsp` constructor auto-aggregates
                        // its body requirements.
                        Vec::new()
                    };
                    let node = EffectNode::Span(*span);
                    self.register_callable(node.clone(), None, explicit, contract_only);
                    let inject_params = constructor
                        .map(|ctor| ctor.inject_params.clone())
                        .unwrap_or_default();
                    self.register_inject_param_symbols(&node, params, &inject_params);
                    constructor_index += 1;
                    // Injected fields are shared by every constructor even
                    // when this constructor auto-aggregates its body.
                    if self
                        .infos
                        .get(&node)
                        .is_some_and(|info| info.explicit.is_empty())
                    {
                        if let Some(info) = self.world.registry.class(symbol) {
                            self.needs
                                .entry(node.clone())
                                .or_default()
                                .extend(info.field_injects.iter().cloned());
                        }
                    }
                    self.class_constructors
                        .entry(symbol)
                        .or_default()
                        .push(node.clone());
                    if let Some(body) = body {
                        self.without_handled_effects(|analyzer| {
                            analyzer.walk_block(body, module, env, Some(&node), false, depth + 1);
                        });
                    }
                }
                ClassMember::Getter {
                    name, span, body, ..
                } => {
                    let explicit = self
                        .world
                        .registry
                        .class(symbol)
                        .and_then(|info| info.members.get(&name.name))
                        .map(|member| member.read_injects.clone())
                        .unwrap_or_default();
                    let contract_only = declaration_file || body.is_none();
                    let node = EffectNode::Span(*span);
                    self.register_callable(node.clone(), None, explicit, contract_only);
                    self.accessor_nodes.insert(
                        (symbol, name.name.clone(), AccessorKind::Getter),
                        node.clone(),
                    );
                    if let Some(body) = body {
                        self.without_handled_effects(|analyzer| {
                            analyzer.walk_block(body, module, env, Some(&node), false, depth + 1);
                        });
                    }
                }
                ClassMember::Setter {
                    name, span, body, ..
                } => {
                    let explicit = self
                        .world
                        .registry
                        .class(symbol)
                        .and_then(|info| info.members.get(&name.name))
                        .map(|member| member.write_injects.clone())
                        .unwrap_or_default();
                    let contract_only = declaration_file || body.is_none();
                    let node = EffectNode::Span(*span);
                    self.register_callable(node.clone(), None, explicit, contract_only);
                    self.accessor_nodes.insert(
                        (symbol, name.name.clone(), AccessorKind::Setter),
                        node.clone(),
                    );
                    if let Some(body) = body {
                        self.without_handled_effects(|analyzer| {
                            analyzer.walk_block(body, module, env, Some(&node), false, depth + 1);
                        });
                    }
                }
                ClassMember::StaticBlock { body, .. } => {
                    let owner = EffectNode::Module(module);
                    self.without_handled_effects(|analyzer| {
                        analyzer.walk_block(body, module, env, Some(&owner), false, depth + 1);
                    });
                }
            }
        }
        self.class_declared
            .entry(symbol)
            .or_default()
            .extend(declared.iter().cloned());
        self.class_requirements
            .entry(symbol)
            .or_default()
            .extend(declared);
    }

    pub(super) fn analyze_interface(
        &mut self,
        interface: &InterfaceDeclaration,
        _module: crate::ModuleId,
    ) {
        let Some(symbol) = self.analysis.span_refs.get(&interface.name.span).copied() else {
            return;
        };
        let mut call_signature_index = 0;
        for member in &interface.members {
            let (name, span) = match member {
                InterfaceMember::Method { name, span, .. }
                | InterfaceMember::Getter { name, span, .. }
                | InterfaceMember::Setter { name, span, .. } => (Some(name), *span),
                InterfaceMember::Field { name, span, .. } => (Some(name), *span),
                InterfaceMember::CallSignature { span, .. }
                | InterfaceMember::ConstructSignature { span, .. } => (None, *span),
            };
            let accessor = match member {
                InterfaceMember::Getter { .. } => Some(AccessorKind::Getter),
                InterfaceMember::Setter { .. } => Some(AccessorKind::Setter),
                _ => None,
            };
            if let (Some(kind), Some(name)) = (accessor, name) {
                let explicit = self
                    .world
                    .registry
                    .interface(symbol)
                    .and_then(|info| info.members.get(&name.name))
                    .map(|member| match kind {
                        AccessorKind::Getter => member.read_injects.clone(),
                        AccessorKind::Setter => member.write_injects.clone(),
                    })
                    .unwrap_or_default();
                let node = EffectNode::Span(span);
                self.register_callable(node.clone(), None, explicit, true);
                self.accessor_nodes
                    .insert((symbol, name.name.clone(), kind), node);
                continue;
            }
            let member_symbol =
                name.and_then(|name| self.analysis.span_refs.get(&name.span).copied());
            let node = if let Some(symbol) = member_symbol {
                EffectNode::Symbol(symbol)
            } else {
                EffectNode::Span(span)
            };
            let explicit = self
                .world
                .registry
                .interface(symbol)
                .and_then(|info| {
                    if let Some(name) = name {
                        info.members
                            .get(&name.name)
                            .map(|member| self.member_injects(member.ty))
                    } else if matches!(member, InterfaceMember::CallSignature { .. }) {
                        info.call_signatures
                            .get(call_signature_index)
                            .map(|callable| callable.injects.clone())
                    } else {
                        None
                    }
                })
                .unwrap_or_default();
            if matches!(member, InterfaceMember::CallSignature { .. }) {
                call_signature_index += 1;
            }
            self.register_callable(node, member_symbol, explicit, true);
        }
    }
}
