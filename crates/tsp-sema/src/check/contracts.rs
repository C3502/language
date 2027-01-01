//! Declaration contract checks.
//!
//! Validates class `extends` / `implements`, interface `extends`, inheritance
//! cycles, abstract member implementation, multiple default-method conflicts,
//! and duplicate equivalent callable parameter signatures. The checks consult
//! the nominal registry built by `TypeWorld` and lower parameter types only
//! when comparing overload shapes.

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::{Diagnostic, Span};
use tsp_syntax::ast::{
    ClassDeclaration, ClassMember, Declaration, InterfaceDeclaration, InterfaceMember, ModuleItem,
    NamespaceItem, Parameter, Statement, StmtKind, TypeParameter,
};

use super::overloads::{visibility_covers, Nominal};
use super::{DeclRef, TypeChecker};
use crate::module_graph::ModuleId;
use crate::symbol::{SymbolId, SymbolKind};
use crate::ty::arena::{Type, TypeId};

/// One parameter shape used when deciding whether two overloads collide.
#[derive(Clone, Debug)]
struct ParamShape {
    ty: TypeId,
    optional: bool,
    rest: bool,
}

/// A fully lowered list of parameter shapes plus its generic parameter map.
#[derive(Clone, Debug)]
struct Shape {
    type_params: Vec<SymbolId>,
    params: Vec<ParamShape>,
    span: Span,
}

impl<'a> TypeChecker<'a> {
    /// Runs declaration contract checks for every declaration in `module`.
    pub(crate) fn check_module_contracts(&mut self, module: ModuleId) {
        let analysis = self.analysis;
        let loaded = analysis.modules.module(module);
        for item in &loaded.ast.items {
            if let ModuleItem::Statement(statement) = item {
                self.check_contract_statement(statement);
            }
        }
        self.check_function_overload_duplicates(module);
    }

    fn check_contract_statement(&mut self, statement: &'a Statement) {
        match &statement.kind {
            StmtKind::Decl(declaration) => self.check_contract_declaration(declaration),
            StmtKind::Block(block) => {
                for statement in &block.statements {
                    self.check_contract_statement(statement);
                }
            }
            StmtKind::If(if_stmt) => {
                self.check_contract_statement(&if_stmt.then_branch);
                if let Some(branch) = &if_stmt.else_branch {
                    self.check_contract_statement(branch);
                }
            }
            StmtKind::While(while_stmt) => self.check_contract_statement(&while_stmt.body),
            StmtKind::DoWhile(do_while) => self.check_contract_statement(&do_while.body),
            StmtKind::For(for_stmt) => self.check_contract_statement(&for_stmt.body),
            StmtKind::ForIn(for_in) => self.check_contract_statement(&for_in.body),
            StmtKind::ForOf(for_of) => self.check_contract_statement(&for_of.body),
            StmtKind::Try(try_stmt) => {
                for statement in &try_stmt.body.statements {
                    self.check_contract_statement(statement);
                }
                for catch in &try_stmt.catches {
                    for statement in &catch.body.statements {
                        self.check_contract_statement(statement);
                    }
                }
                if let Some(finally) = &try_stmt.finally {
                    for statement in &finally.statements {
                        self.check_contract_statement(statement);
                    }
                }
            }
            _ => {}
        }
    }

    fn check_contract_declaration(&mut self, declaration: &'a Declaration) {
        match declaration {
            Declaration::Class(class) => self.check_class_contract(class),
            Declaration::Interface(interface) => self.check_interface_contract(interface),
            Declaration::Effect(effect) => self.check_effect_contract(effect),
            Declaration::Namespace(namespace) => {
                for item in &namespace.items {
                    if let NamespaceItem::Statement(statement) = item {
                        self.check_contract_statement(statement);
                    }
                }
            }
            Declaration::DeclareGlobal(global) => {
                for statement in &global.statements {
                    self.check_contract_statement(statement);
                }
            }
            _ => {}
        }
    }

    /// Validates an `effect` declaration: it may only extend other effects
    /// and its operations may not be annotated with `@Throws`.
    fn check_effect_contract(&mut self, effect: &'a tsp_syntax::ast::EffectDeclaration) {
        let Some(symbol) = self.symbol_at(effect.name.span) else {
            return;
        };
        let Some(info) = self.world.registry.effect(symbol).cloned() else {
            return;
        };
        for (index, parent) in info.extends.iter().enumerate() {
            let span = effect
                .extends
                .get(index)
                .map_or(effect.span, |node| node.span);
            let parent_symbol = self.nominal_parts(*parent).map(|(symbol, _)| symbol);
            let is_effect = parent_symbol.is_some_and(|s| self.world.registry.is_effect(s));
            if !is_effect {
                let display = self.display(*parent);
                let name = self.analysis.symbols.symbol(symbol).name.clone();
                self.error(
                    "E3009",
                    format!(
                        "effect `{name}` can only extend another `effect`, but `{display}` is not an effect"
                    ),
                    span,
                );
            }
        }
        // Reject `@Throws(...)` on operation signatures.
        for operation in &effect.operations {
            for annotation in &operation.annotations {
                if self.is_capability_annotation(annotation, "Throws") {
                    self.error(
                        "E3010",
                        "`@Throws` is not allowed on an `effect` operation",
                        annotation.span,
                    );
                }
            }
        }
    }

    /// Validates one class declaration's inheritance and member contracts.
    fn check_class_contract(&mut self, class: &'a ClassDeclaration) {
        let Some(symbol) = self.class_declaration_symbol(class) else {
            return;
        };
        let Some(info) = self.world.registry.class(symbol).cloned() else {
            return;
        };
        let declaration_span = class.name.as_ref().map_or(class.span, |name| name.span);
        let outer_env = self.current_env_cloned();
        let type_scope =
            self.type_scope_for_params(&class.type_params, self.symbol_binding_scope(symbol));
        self.push_env(crate::ty::TypeEnv::new(type_scope));

        self.check_class_extends(symbol, class, &info.base_class);
        self.check_class_implements(class, &info.implements);
        self.check_member_contracts(symbol, declaration_span, &info);
        self.check_default_method_conflicts(symbol, declaration_span, &info);
        self.check_class_member_duplicates(class, type_scope);

        self.pop_env();
        self.type_envs.push(outer_env);
    }

    fn check_class_extends(
        &mut self,
        symbol: SymbolId,
        class: &'a ClassDeclaration,
        base: &Option<TypeId>,
    ) {
        let Some(base_ty) = base else {
            return;
        };
        let primary_span = class
            .extends
            .as_ref()
            .map_or(class.span, |reference| reference.span);
        let Some((base_symbol, _)) = self.nominal_parts(*base_ty) else {
            self.error(
                "E3001",
                "a class can only extend another class",
                primary_span,
            );
            return;
        };
        if !self.is_class_symbol(base_symbol) {
            let name = self.analysis.symbols.symbol(base_symbol).name.clone();
            self.error(
                "E3001",
                format!("a class can only extend a class, but `{name}` is not a class"),
                primary_span,
            );
            return;
        }
        let mut visited = HashSet::new();
        visited.insert(symbol);
        let mut current = Some(base_symbol);
        while let Some(next) = current {
            if !visited.insert(next) {
                let name = self.analysis.symbols.symbol(symbol).name.clone();
                self.error(
                    "E3002",
                    format!("class `{name}` has a cyclic `extends` chain"),
                    primary_span,
                );
                break;
            }
            current = self
                .world
                .registry
                .class(next)
                .and_then(|info| info.base_class)
                .and_then(|ty| self.nominal_parts(ty).map(|(symbol, _)| symbol));
        }
    }

    fn check_class_implements(&mut self, class: &'a ClassDeclaration, implements: &[TypeId]) {
        for (index, ty) in implements.iter().enumerate() {
            let span = class
                .implements
                .get(index)
                .map_or(class.span, |node| node.span);
            if !self.is_object_interface_type(*ty) {
                let display = self.display(*ty);
                self.error(
                    "E3003",
                    format!("`{display}` is not an object interface and cannot be implemented"),
                    span,
                );
            }
        }
    }

    /// Checks inherited property capabilities and each individual method slot.
    fn check_member_contracts(
        &mut self,
        symbol: SymbolId,
        span: Span,
        info: &crate::ty::ClassInfo,
    ) {
        let receiver = self.declared_nominal(symbol);
        let classes = self.class_chain_with_args(symbol, self.nominal_args(receiver));
        let interfaces = self.class_interfaces(&classes);
        let ambient = self
            .analysis
            .modules
            .module(self.module)
            .is_declaration_file;
        if !ambient {
            self.record_method_aliases(symbol, receiver, &classes, &interfaces);
        }
        let mut names = std::collections::BTreeSet::new();
        for (owner, _) in classes.iter().chain(&interfaces) {
            if let Some(members) = self.nominal_members(*owner) {
                names.extend(members.keys().cloned());
            }
        }
        for name in names {
            for is_static in [false, true] {
                let class_methods = self.methods_in(&classes, &name, is_static, receiver);
                let interface_methods = self.methods_in(&interfaces, &name, is_static, receiver);
                let effective = self.effective_methods(class_methods.clone());
                let defaults = self.effective_methods(interface_methods.clone());
                let provided: Vec<_> = effective
                    .iter()
                    .filter(|method| !method.sig.is_abstract)
                    .chain(defaults.iter().filter(|method| method.sig.has_default))
                    .collect();
                for expected in class_methods.iter().chain(&interface_methods) {
                    if !ambient {
                        for method in effective.iter().filter(|method| {
                            method.key.owner == symbol && method.key != expected.key
                        }) {
                            if self.same_method_shape(method.sig.ty, expected.sig.ty)
                                && !self.method_satisfies(method, expected)
                            {
                                let wanted = self.display(expected.sig.ty);
                                let found = self.display(method.sig.ty);
                                self.error("E3014", format!("method `{name}` has an incompatible override: expected `{wanted}`, found `{found}`"), span);
                            }
                        }
                    }
                    if !info.is_abstract
                        && expected.sig.is_abstract
                        && !expected.sig.is_optional
                        && !provided.iter().any(|method| {
                            // Ambient library declarations describe external implementations
                            // whose specialized signatures need not be structurally identical.
                            if ambient {
                                visibility_covers(method.sig.access, expected.sig.access)
                            } else {
                                self.method_satisfies(method, expected)
                            }
                        })
                    {
                        let signature = self.display(expected.sig.ty);
                        self.report_missing_member(
                            symbol,
                            span,
                            expected.key.owner,
                            &format!("{name}` with signature `{signature}"),
                        );
                    }
                }
            }
            self.check_property_contract(
                symbol,
                span,
                &name,
                receiver,
                &classes,
                &interfaces,
                info,
                ambient,
            );
        }
    }

    fn nominal_members(&self, symbol: SymbolId) -> Option<&HashMap<String, crate::ty::MemberSig>> {
        self.world
            .registry
            .class(symbol)
            .map(|info| &info.members)
            .or_else(|| {
                self.world
                    .registry
                    .interface(symbol)
                    .map(|info| &info.members)
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn check_property_contract(
        &mut self,
        symbol: SymbolId,
        span: Span,
        name: &str,
        receiver: TypeId,
        classes: &[Nominal],
        interfaces: &[Nominal],
        info: &crate::ty::ClassInfo,
        ambient: bool,
    ) {
        for is_static in [false, true] {
            let mut class_properties = Vec::new();
            let mut interface_properties = Vec::new();
            for (entries, properties) in [
                (classes, &mut class_properties),
                (interfaces, &mut interface_properties),
            ] {
                for (owner, args) in entries {
                    let Some(member) = self.world.registry.member(*owner, name).cloned() else {
                        continue;
                    };
                    if !member.overloads.is_empty() || member.is_static != is_static {
                        continue;
                    }
                    let subst = self.nominal_subst(*owner, args);
                    let mut specialize = |ty| {
                        let ty = self.substitute_type(ty, &subst);
                        self.replace_this(ty, receiver)
                    };
                    let member = crate::ty::MemberSig {
                        read_ty: member.read_ty.map(&mut specialize),
                        write_ty: member.write_ty.map(&mut specialize),
                        ..member
                    };
                    properties.push((*owner, member));
                }
            }
            let Some((owner, found)) = self.effective_property(&class_properties) else {
                continue;
            };
            if owner == symbol && !ambient {
                let incompatible_override = class_properties
                    .iter()
                    .chain(&interface_properties)
                    .any(|(origin, expected)| {
                        *origin != symbol && !self.property_satisfies(&found, expected)
                    });
                let own = class_properties.first().map(|(_, member)| member);
                let inherited = self.effective_property(&class_properties[1..]);
                let incompatible_added_direction =
                    own.zip(inherited).is_some_and(|(own, (_, inherited))| {
                        (own.read_ty.is_some()
                            && own.write_ty.is_none()
                            && inherited.write_ty.is_some()
                            && inherited.read_ty.is_none()
                            && !self
                                .is_assignable(own.read_ty.unwrap(), inherited.write_ty.unwrap()))
                            || (own.write_ty.is_some()
                                && own.read_ty.is_none()
                                && inherited.read_ty.is_some()
                                && inherited.write_ty.is_none()
                                && !self.is_assignable(
                                    inherited.read_ty.unwrap(),
                                    own.write_ty.unwrap(),
                                ))
                    });
                if incompatible_override || incompatible_added_direction {
                    self.error("E3014", format!("member `{name}` must preserve the type, visibility, and read/write capabilities of its inherited declaration"), span);
                }
            }
            if info.is_abstract {
                continue;
            }
            for (origin, expected) in class_properties.iter().chain(&interface_properties) {
                if !expected.is_abstract || expected.is_optional {
                    continue;
                }
                let implemented = if ambient {
                    !found.is_abstract
                        && found.is_static == expected.is_static
                        && visibility_covers(found.access, expected.access)
                } else {
                    self.property_implements(&found, expected)
                };
                let has_default = interface_properties.iter().any(|(_, found)| {
                    found.has_default && self.property_satisfies(found, expected)
                });
                if !implemented && !has_default {
                    self.report_missing_member(symbol, span, *origin, name);
                }
            }
        }
    }

    /// Returns the first class property with missing accessor directions
    /// filled from its nearest ancestor. A field is a complete property and
    /// stops the merge even when it supplies only the readable direction.
    fn effective_property(
        &self,
        properties: &[(SymbolId, crate::ty::MemberSig)],
    ) -> Option<(SymbolId, crate::ty::MemberSig)> {
        let (owner, first) = properties.first()?;
        let mut effective = first.clone();
        if effective.is_accessor {
            for (_, ancestor) in &properties[1..] {
                if effective.read_ty.is_none() && ancestor.read_ty.is_some() {
                    effective.read_ty = ancestor.read_ty;
                    effective.read_access = ancestor.read_access;
                    effective.read_is_abstract = ancestor.read_is_abstract;
                }
                if effective.write_ty.is_none() && ancestor.write_ty.is_some() {
                    effective.write_ty = ancestor.write_ty;
                    effective.write_access = ancestor.write_access;
                    effective.write_is_abstract = ancestor.write_is_abstract;
                }
                if !ancestor.is_accessor
                    || (effective.read_ty.is_some() && effective.write_ty.is_some())
                {
                    break;
                }
            }
            effective.ty = effective
                .read_ty
                .or(effective.write_ty)
                .unwrap_or(effective.ty);
            effective.is_abstract = effective
                .read_ty
                .is_some_and(|_| effective.read_is_abstract)
                || effective
                    .write_ty
                    .is_some_and(|_| effective.write_is_abstract);
        }
        Some((*owner, effective))
    }

    fn property_satisfies(
        &self,
        found: &crate::ty::MemberSig,
        wanted: &crate::ty::MemberSig,
    ) -> bool {
        found.is_static == wanted.is_static
            && wanted.read_ty.is_none_or(|ty| {
                found
                    .read_ty
                    .is_some_and(|read| self.is_assignable(read, ty))
                    && visibility_covers(found.read_access, wanted.read_access)
            })
            && wanted.write_ty.is_none_or(|ty| {
                found
                    .write_ty
                    .is_some_and(|write| self.is_assignable(ty, write))
                    && visibility_covers(found.write_access, wanted.write_access)
            })
    }

    /// A concrete implementation must provide a concrete declaration for
    /// every accessor direction required by the abstract member.
    fn property_implements(
        &self,
        found: &crate::ty::MemberSig,
        wanted: &crate::ty::MemberSig,
    ) -> bool {
        self.property_satisfies(found, wanted)
            && wanted
                .read_ty
                .is_none_or(|_| found.read_ty.is_some() && !found.read_is_abstract)
            && wanted
                .write_ty
                .is_none_or(|_| found.write_ty.is_some() && !found.write_is_abstract)
    }

    fn report_missing_member(
        &mut self,
        class: SymbolId,
        span: Span,
        origin: SymbolId,
        member: &str,
    ) {
        let class_name = &self.analysis.symbols.symbol(class).name;
        let origin_name = &self.analysis.symbols.symbol(origin).name;
        self.error("E3010", format!("class `{class_name}` does not implement abstract member `{member}` from `{origin_name}`"), span);
    }

    /// Returns whether `ty` is an object interface (or an intersection of
    /// object interfaces) rather than a class, union, primitive, or callable
    /// signature interface.
    pub(crate) fn is_object_interface_type(&self, ty: TypeId) -> bool {
        match self.arena().get(ty) {
            Type::Nominal { symbol, .. } => {
                let Some(interface) = self.world.registry.interface(*symbol) else {
                    return false;
                };
                interface.call_signatures.is_empty() && interface.construct_signatures.is_empty()
            }
            Type::Intersection(members) => members
                .iter()
                .all(|member| self.is_object_interface_type(*member)),
            _ => false,
        }
    }

    /// Validates one interface declaration's `extends` clauses and signatures.
    fn check_interface_contract(&mut self, interface: &'a InterfaceDeclaration) {
        let Some(symbol) = self.symbol_at(interface.name.span) else {
            return;
        };
        let Some(info) = self.world.registry.interface(symbol).cloned() else {
            return;
        };
        let outer_env = self.current_env_cloned();
        let type_scope =
            self.type_scope_for_params(&interface.type_params, self.symbol_binding_scope(symbol));
        self.push_env(crate::ty::TypeEnv::new(type_scope));

        for (index, ty) in info.extends.iter().enumerate() {
            let span = interface
                .extends
                .get(index)
                .map_or(interface.span, |node| node.span);
            if !self.is_object_interface_type(*ty) {
                let display = self.display(*ty);
                self.error(
                    "E3004",
                    format!("an interface can only extend an interface, not `{display}`"),
                    span,
                );
            }
        }
        self.check_interface_cycle(symbol, interface.span);

        let mut call_shapes = Vec::new();
        let mut construct_shapes = Vec::new();
        for member in &interface.members {
            match member {
                InterfaceMember::CallSignature {
                    type_params,
                    params,
                    span,
                    ..
                } => call_shapes.push(self.signature_shape(type_params, params, *span)),
                InterfaceMember::ConstructSignature {
                    type_params,
                    params,
                    span,
                    ..
                } => construct_shapes.push(self.signature_shape(type_params, params, *span)),
                _ => {}
            }
        }
        self.report_duplicate_shapes(&call_shapes, "call signature", "E3005");
        self.report_duplicate_shapes(&construct_shapes, "construct signature", "E3006");

        let mut groups: HashMap<(bool, String), Vec<&'a InterfaceMember>> = HashMap::new();
        for member in &interface.members {
            if let InterfaceMember::Method {
                name,
                type_params,
                params,
                span,
                ..
            } = member
            {
                groups
                    .entry((false, name.name.clone()))
                    .or_default()
                    .push(member);
                let _ = (type_params, params, span);
            }
        }
        let mut group_list: Vec<_> = groups.into_iter().collect();
        group_list.sort_by(|a, b| a.0 .1.cmp(&b.0 .1));
        for ((_, name), members) in group_list {
            let mut shapes = Vec::new();
            for member in members {
                if let InterfaceMember::Method {
                    type_params,
                    params,
                    span,
                    ..
                } = member
                {
                    shapes.push(self.signature_shape(type_params, params, *span));
                }
            }
            self.report_duplicate_shapes(&shapes, &format!("method `{name}`"), "E3007");
        }

        self.pop_env();
        self.type_envs.push(outer_env);
    }

    fn check_interface_cycle(&mut self, symbol: SymbolId, span: Span) {
        let mut path = HashSet::new();
        path.insert(symbol);
        if self.interface_cycle_reaches(symbol, symbol, &mut path) {
            let name = self.analysis.symbols.symbol(symbol).name.clone();
            self.error(
                "E3008",
                format!("interface `{name}` has a cyclic `extends` chain"),
                span,
            );
        }
    }

    /// Depth-first search over `extends` edges that reports whether `current`
    /// can reach `origin` again without reusing an edge already on the path.
    fn interface_cycle_reaches(
        &self,
        origin: SymbolId,
        current: SymbolId,
        path: &mut HashSet<SymbolId>,
    ) -> bool {
        for next in self.interface_supertypes(current) {
            if next == origin {
                return true;
            }
            if path.insert(next) {
                let found = self.interface_cycle_reaches(origin, next, path);
                path.remove(&next);
                if found {
                    return true;
                }
            }
        }
        false
    }

    fn interface_supertypes(&self, symbol: SymbolId) -> Vec<SymbolId> {
        let Some(info) = self.world.registry.interface(symbol) else {
            return Vec::new();
        };
        info.extends
            .iter()
            .filter_map(|ty| self.object_interface_symbols(*ty))
            .flatten()
            .collect()
    }

    fn object_interface_symbols(&self, ty: TypeId) -> Option<Vec<SymbolId>> {
        match self.arena().get(ty) {
            Type::Nominal { symbol, .. } => self
                .world
                .registry
                .interface(*symbol)
                .map(|_| vec![*symbol]),
            Type::Intersection(members) => {
                let mut out = Vec::new();
                for member in members {
                    out.extend(self.object_interface_symbols(*member)?);
                }
                Some(out)
            }
            _ => None,
        }
    }

    // ------------------------------------------------------------------
    // Abstract members and default conflicts
    // ------------------------------------------------------------------

    fn collect_interface_closure(&self, symbol: SymbolId, out: &mut Vec<SymbolId>) {
        if out.contains(&symbol) {
            return;
        }
        out.push(symbol);
        for next in self.interface_supertypes(symbol) {
            self.collect_interface_closure(next, out);
        }
    }

    fn check_default_method_conflicts(
        &mut self,
        symbol: SymbolId,
        span: Span,
        info: &crate::ty::ClassInfo,
    ) {
        let mut defaults: HashMap<String, Vec<SymbolId>> = HashMap::new();
        let mut all_interfaces = Vec::new();
        for ty in &info.implements {
            if let Some(interfaces) = self.object_interface_symbols(*ty) {
                for interface in interfaces {
                    self.collect_interface_closure(interface, &mut all_interfaces);
                }
            }
        }
        for interface in &all_interfaces {
            let Some(iface) = self.world.registry.interface(*interface) else {
                continue;
            };
            for (name, sig) in &iface.members {
                if sig.has_default && !sig.is_abstract {
                    defaults.entry(name.clone()).or_default().push(*interface);
                }
            }
        }
        for (name, providers) in defaults {
            if providers.len() < 2 {
                continue;
            }
            if self.class_has_any_member(symbol, &name) {
                continue;
            }
            let mut maximal: Vec<SymbolId> = Vec::new();
            for provider in &providers {
                let more_specific_exists = providers
                    .iter()
                    .any(|other| other != provider && self.interface_extends(*other, *provider));
                if !more_specific_exists && !maximal.contains(provider) {
                    maximal.push(*provider);
                }
            }
            if maximal.len() > 1 {
                let class_name = self.analysis.symbols.symbol(symbol).name.clone();
                let names = maximal
                    .iter()
                    .map(|id| self.analysis.symbols.symbol(*id).name.clone())
                    .collect::<Vec<_>>()
                    .join("` and `");
                self.error(
                    "E3011",
                    format!(
                        "class `{class_name}` inherits conflicting default implementations of `{name}` from `{names}`"
                    ),
                    span,
                );
            }
        }
    }

    fn class_has_any_member(&self, symbol: SymbolId, name: &str) -> bool {
        let mut current = Some(symbol);
        let mut seen = HashSet::new();
        while let Some(class) = current {
            if !seen.insert(class) {
                break;
            }
            let Some(info) = self.world.registry.class(class) else {
                break;
            };
            if info
                .members
                .get(name)
                .is_some_and(|member| !member.is_static)
            {
                return true;
            }
            current = info
                .base_class
                .and_then(|ty| self.nominal_parts(ty).map(|(symbol, _)| symbol));
        }
        false
    }

    fn interface_extends(&self, child: SymbolId, ancestor: SymbolId) -> bool {
        let mut out = Vec::new();
        self.collect_interface_closure(child, &mut out);
        out.contains(&ancestor)
    }

    // ------------------------------------------------------------------
    // Duplicate signatures and overload shapes
    // ------------------------------------------------------------------

    fn check_class_member_duplicates(
        &mut self,
        class: &'a ClassDeclaration,
        type_scope: crate::symbol::ScopeId,
    ) {
        let mut method_groups: HashMap<(bool, String), Vec<&'a ClassMember>> = HashMap::new();
        let mut constructor_params: Vec<(&'a [Parameter], Span)> = Vec::new();
        for member in &class.members {
            match member {
                ClassMember::Method {
                    is_static, name, ..
                } => {
                    method_groups
                        .entry((*is_static, name.name.clone()))
                        .or_default()
                        .push(member);
                }
                ClassMember::Constructor { params, span, .. } => {
                    constructor_params.push((params, *span));
                }
                _ => {}
            }
        }
        let mut groups: Vec<_> = method_groups.into_iter().collect();
        groups.sort_by(|a, b| a.0 .1.cmp(&b.0 .1).then(a.0 .0.cmp(&b.0 .0)));
        for ((_, name), members) in groups {
            let mut shapes = Vec::new();
            for member in members {
                if let ClassMember::Method {
                    type_params,
                    params,
                    span,
                    ..
                } = member
                {
                    let scope = self.type_scope_for_params(type_params, type_scope);
                    let env = crate::ty::TypeEnv::new(scope);
                    let shape = self.signature_shape_in(type_params, params, *span, &env);
                    shapes.push(shape);
                } else if let ClassMember::Getter { span, .. } | ClassMember::Setter { span, .. } =
                    member
                {
                    let _ = span;
                }
            }
            self.report_duplicate_shapes(&shapes, &format!("method `{name}`"), "E3007");
        }
        let mut shapes = Vec::new();
        for (params, span) in constructor_params {
            let env = crate::ty::TypeEnv::new(type_scope);
            shapes.push(self.signature_shape_in(&[], params, span, &env));
        }
        self.report_duplicate_shapes(&shapes, "constructor", "E3012");
    }

    fn check_function_overload_duplicates(&mut self, module: ModuleId) {
        let analysis = self.analysis;
        let mut symbols: Vec<(SymbolId, Vec<Shape>)> = Vec::new();
        for symbol in analysis.symbols.iter_symbols() {
            if symbol.module != module || symbol.kind != SymbolKind::Function {
                continue;
            }
            if symbol.overloads.len() < 2 {
                continue;
            }
            let mut shapes = Vec::new();
            for node in &symbol.overloads {
                let Some(DeclRef::Function(function)) = self.decls.get(&(symbol.module, *node))
                else {
                    continue;
                };
                let base = self.symbol_binding_scope(symbol.id);
                let scope = self.type_scope_for_params(&function.type_params, base);
                let env = crate::ty::TypeEnv::new(scope);
                let shape = self.signature_shape_in(
                    &function.type_params,
                    &function.params,
                    function.span,
                    &env,
                );
                shapes.push(shape);
            }
            symbols.push((symbol.id, shapes));
        }
        let mut report: Vec<(Span, Span, String)> = Vec::new();
        for (_symbol, shapes) in symbols {
            for (index, shape) in shapes.iter().enumerate() {
                if let Some(previous) = shapes[..index]
                    .iter()
                    .find(|other| self.shape_matches(other, shape))
                {
                    report.push((shape.span, previous.span, "function".to_string()));
                }
            }
        }
        for (current, previous, label) in report {
            self.result.diagnostics.push(
                Diagnostic::error(format!("duplicate equivalent {label} overload signature"))
                    .with_code("E3013")
                    .with_primary(current, "duplicate signature")
                    .with_secondary(previous, "previous signature here"),
            );
        }
    }

    fn signature_shape(
        &mut self,
        type_params: &[TypeParameter],
        params: &[Parameter],
        span: Span,
    ) -> Shape {
        let scope = self.type_scope_for_params(type_params, self.current_env_scope());
        let env = crate::ty::TypeEnv::new(scope);
        self.signature_shape_in(type_params, params, span, &env)
    }

    fn signature_shape_in(
        &mut self,
        type_params: &[TypeParameter],
        params: &[Parameter],
        span: Span,
        env: &crate::ty::TypeEnv,
    ) -> Shape {
        let type_param_symbols = type_params
            .iter()
            .filter_map(|param| self.world.span_symbols.get(&param.name.span).copied())
            .collect();
        let params = params
            .iter()
            .map(|param| ParamShape {
                ty: param
                    .ty
                    .as_ref()
                    .map(|ty| self.lower_type_in(ty, env))
                    .unwrap_or(TypeId::UNKNOWN),
                optional: param.is_optional || param.default.is_some(),
                rest: param.is_rest,
            })
            .collect();
        Shape {
            type_params: type_param_symbols,
            params,
            span,
        }
    }

    fn report_duplicate_shapes(&mut self, shapes: &[Shape], label: &str, code: &'static str) {
        for (index, shape) in shapes.iter().enumerate() {
            if let Some(previous) = shapes[..index]
                .iter()
                .find(|other| self.shape_matches(shape, other))
            {
                self.result.diagnostics.push(
                    Diagnostic::error(format!("duplicate equivalent {label} signature"))
                        .with_code(code)
                        .with_primary(shape.span, "duplicate signature")
                        .with_secondary(previous.span, "previous signature here"),
                );
            }
        }
    }

    fn shape_matches(&mut self, left: &Shape, right: &Shape) -> bool {
        if left.type_params.len() != right.type_params.len()
            || left.params.len() != right.params.len()
        {
            return false;
        }
        let mut subst = HashMap::new();
        for (left_param, right_param) in left.type_params.iter().zip(&right.type_params) {
            let name = self.analysis.symbols.symbol(*right_param).name.clone();
            let ty = self.arena_mut().intern(Type::TypeParam {
                symbol: *right_param,
                name,
            });
            subst.insert(*left_param, ty);
        }
        for (a, b) in left.params.iter().zip(&right.params) {
            if a.optional != b.optional || a.rest != b.rest {
                return false;
            }
            let substituted = self.substitute_type(a.ty, &subst);
            if !self.is_equivalent(substituted, b.ty) {
                return false;
            }
        }
        true
    }
}
