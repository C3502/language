//! Declaration traversal for functions, classes, and interfaces.

use std::collections::HashSet;

use tsp_syntax::ast::{
    ClassDeclaration, ClassMember, Declaration, FunctionDeclaration, InterfaceDeclaration,
    InterfaceMember, NamespaceItem,
};

use super::{Analyzer, EffectNode, LexicalEnv};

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
        if let Some(body) = &function.body {
            self.walk_block(body, module, env, Some(&node), false, depth + 1);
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
        // Whether the class or one of its constructors spells out an explicit
        // `@Inject(...)` contract at the declaration head.
        let explicit_head = class
            .annotations
            .iter()
            .any(|annotation| self.capability_macro_name(annotation) == Some("Inject"))
            || class.members.iter().any(|member| match member {
                ClassMember::Constructor { annotations, .. } => annotations
                    .iter()
                    .any(|annotation| self.capability_macro_name(annotation) == Some("Inject")),
                _ => false,
            });
        let mut declared = std::collections::BTreeSet::new();
        if let Some(info) = self.world.registry.class(symbol) {
            for constructor in &info.constructors {
                declared.extend(constructor.injects.iter().cloned());
            }
        }
        let mut constructor_index = 0usize;
        for member in &class.members {
            match member {
                ClassMember::Field {
                    name, annotations, ..
                } => {
                    let Some(field_symbol) = self.analysis.span_refs.get(&name.span).copied()
                    else {
                        continue;
                    };
                    if let Some(key) = self.injected_field_key(annotations, field_symbol) {
                        declared.insert(key);
                    }
                }
                ClassMember::Method { name, body, .. } => {
                    let Some(method_symbol) = self.analysis.span_refs.get(&name.span).copied()
                    else {
                        continue;
                    };
                    // Class member symbols do not carry recorded binding
                    // types; their eagerly-lowered registry signature is the
                    // authoritative source for declaration-head `@Inject`.
                    let explicit = self
                        .world
                        .registry
                        .class(symbol)
                        .and_then(|info| info.members.get(&name.name))
                        .map(|member| self.member_injects(member.ty))
                        .unwrap_or_else(|| self.declared_injects(method_symbol));
                    let contract_only = declaration_file || body.is_none();
                    let node = EffectNode::Symbol(method_symbol);
                    self.register_callable(
                        node.clone(),
                        Some(method_symbol),
                        explicit,
                        contract_only,
                    );
                    if let Some(body) = body {
                        self.walk_block(body, module, env, Some(&node), false, depth + 1);
                    }
                }
                ClassMember::Constructor { span, body, .. } => {
                    let contract_only = declaration_file || body.is_none();
                    let explicit = if contract_only || explicit_head {
                        self.world
                            .registry
                            .class(symbol)
                            .and_then(|info| info.constructors.get(constructor_index))
                            .map_or_else(Vec::new, |ctor| ctor.injects.clone())
                    } else {
                        // A `.tsp` class without a declaration-head contract
                        // auto-aggregates its fields and constructor body.
                        Vec::new()
                    };
                    constructor_index += 1;
                    let node = EffectNode::Span(*span);
                    self.register_callable(node.clone(), None, explicit, contract_only);
                    self.class_constructors
                        .entry(symbol)
                        .or_default()
                        .push(node.clone());
                    if let Some(body) = body {
                        self.walk_block(body, module, env, Some(&node), false, depth + 1);
                    }
                }
                ClassMember::Getter { span, body, .. } | ClassMember::Setter { span, body, .. } => {
                    let node = EffectNode::Span(*span);
                    let contract_only = declaration_file || body.is_none();
                    self.register_callable(node.clone(), None, Vec::new(), contract_only);
                    if let Some(body) = body {
                        self.walk_block(body, module, env, Some(&node), false, depth + 1);
                    }
                }
                ClassMember::StaticBlock { body, .. } => {
                    let owner = EffectNode::Symbol(symbol);
                    if self.infos.contains_key(&owner) {
                        self.walk_block(body, module, env, Some(&owner), false, depth + 1);
                    }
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
        for member in &interface.members {
            let (name, span) = match member {
                InterfaceMember::Method { name, span, .. }
                | InterfaceMember::Getter { name, span, .. }
                | InterfaceMember::Setter { name, span, .. } => (Some(name), *span),
                InterfaceMember::Field { name, span, .. } => (Some(name), *span),
                InterfaceMember::CallSignature { span, .. }
                | InterfaceMember::ConstructSignature { span, .. } => (None, *span),
            };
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
                    name.and_then(|name| info.members.get(&name.name))
                        .map(|member| self.member_injects(member.ty))
                        .or_else(|| {
                            info.call_signatures
                                .first()
                                .map(|callable| callable.injects.clone())
                        })
                })
                .unwrap_or_default();
            self.register_callable(node, member_symbol, explicit, true);
        }
    }
}
