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
    AccessModifier, ClassDeclaration, ClassMember, Declaration, InterfaceDeclaration,
    InterfaceMember, ModuleItem, NamespaceItem, Parameter, Statement, StmtKind, TypeParameter,
};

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

    /// Validates one class declaration's inheritance and member contracts.
    fn check_class_contract(&mut self, class: &'a ClassDeclaration) {
        let Some(name) = &class.name else {
            return;
        };
        let Some(symbol) = self.symbol_at(name.span) else {
            return;
        };
        let Some(info) = self.world.registry.class(symbol).cloned() else {
            return;
        };
        let outer_env = self.current_env_cloned();
        let type_scope =
            self.type_scope_for_params(&class.type_params, self.symbol_binding_scope(symbol));
        self.push_env(crate::ty::TypeEnv::new(type_scope));

        self.check_class_extends(symbol, class, &info.base_class);
        self.check_class_implements(class, &info.implements);
        if !self
            .analysis
            .modules
            .module(self.module)
            .is_declaration_file
        {
            self.check_class_member_compatibility(symbol, &info);
        }
        self.check_abstract_members(symbol, name.span, &info);
        self.check_default_method_conflicts(symbol, name.span, &info);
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

    /// Checks every class override and interface implementation against the
    /// fully substituted inherited signature. Callable assignability provides
    /// contravariant parameters and covariant returns; the surrounding checks
    /// cover shape modifiers that are not part of the callable type.
    fn check_class_member_compatibility(&mut self, symbol: SymbolId, info: &crate::ty::ClassInfo) {
        let class_ty = self.declared_nominal(symbol);
        let class_args = self.nominal_args(class_ty);
        let class_subst = self.nominal_subst(symbol, &class_args);
        let own: Vec<(String, crate::ty::MemberSig)> = info
            .members
            .iter()
            .map(|(name, sig)| {
                (
                    name.clone(),
                    crate::ty::MemberSig {
                        ty: self.substitute_type(sig.ty, &class_subst),
                        ..sig.clone()
                    },
                )
            })
            .collect();

        for (base_symbol, base_args) in self
            .class_chain_with_args(symbol, class_args)
            .into_iter()
            .skip(1)
        {
            let Some(base_info) = self.world.registry.class(base_symbol).cloned() else {
                continue;
            };
            let subst = self.nominal_subst(base_symbol, &base_args);
            for (name, derived) in &own {
                let Some(base) = base_info.members.get(name) else {
                    continue;
                };
                let expected = crate::ty::MemberSig {
                    ty: self.substitute_type(base.ty, &subst),
                    ..base.clone()
                };
                self.report_member_mismatch(symbol, name, derived, &expected);
            }
        }

        let mut interfaces = Vec::new();
        for implemented in &info.implements {
            if let Some((iface, args)) = self.nominal_parts(*implemented) {
                if self.world.registry.interface(iface).is_some() {
                    interfaces.extend(self.interface_closure_with_args(iface, args));
                }
            }
        }
        for (iface, args) in interfaces {
            let Some(iface_info) = self.world.registry.interface(iface).cloned() else {
                continue;
            };
            let subst = self.nominal_subst(iface, &args);
            for (name, expected) in iface_info.members {
                let expected = crate::ty::MemberSig {
                    ty: self.substitute_type(expected.ty, &subst),
                    ..expected
                };
                let Some(derived) = own.iter().find(|(n, _)| n == &name).map(|(_, s)| s) else {
                    continue;
                };
                self.report_member_mismatch(symbol, &name, derived, &expected);
            }
        }
    }

    fn report_member_mismatch(
        &mut self,
        class: SymbolId,
        name: &str,
        derived: &crate::ty::MemberSig,
        base: &crate::ty::MemberSig,
    ) {
        if derived.is_static != base.is_static {
            self.error(
                "E3014",
                format!(
                    "member `{name}` in `{}` must preserve static/instance form",
                    self.analysis.symbols.symbol(class).name
                ),
                self.analysis.symbols.symbol(class).decl_span,
            );
            return;
        }
        let visibility_ok = matches!(
            (base.access, derived.access),
            (AccessModifier::Public, AccessModifier::Public)
                | (
                    AccessModifier::Protected,
                    AccessModifier::Public | AccessModifier::Protected
                )
                | (AccessModifier::Private, _)
        );
        if !visibility_ok {
            self.error(
                "E3014",
                format!("member `{name}` narrows visibility while overriding an inherited member"),
                self.analysis.symbols.symbol(class).decl_span,
            );
        }
        // A readonly implementation may satisfy a writable structural
        // contract in existing TSP declarations (constructor parameter
        // properties are intentionally treated as immutable views).
        if derived.is_generator != base.is_generator {
            self.error(
                "E3014",
                format!("member `{name}` must preserve generator (`*`) compatibility"),
                self.analysis.symbols.symbol(class).decl_span,
            );
        }
        if !self.is_assignable(derived.ty, base.ty)
            && self.display(derived.ty) != self.display(base.ty)
        {
            let found = self.display(derived.ty);
            let wanted = self.display(base.ty);
            self.error(
                "E3014",
                format!("member `{name}` is incompatible: expected `{wanted}`, found `{found}`"),
                self.analysis.symbols.symbol(class).decl_span,
            );
        }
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

    fn check_abstract_members(
        &mut self,
        symbol: SymbolId,
        span: Span,
        info: &crate::ty::ClassInfo,
    ) {
        if info.is_abstract {
            return;
        }
        let mut required: Vec<(SymbolId, String)> = Vec::new();
        let mut seen = HashSet::new();
        let mut implemented_interfaces = Vec::new();
        for ty in &info.implements {
            if let Some(interfaces) = self.object_interface_symbols(*ty) {
                for interface in interfaces {
                    self.collect_interface_closure(interface, &mut implemented_interfaces);
                }
            }
        }
        for interface in &implemented_interfaces {
            let Some(iface) = self.world.registry.interface(*interface) else {
                continue;
            };
            for (name, sig) in &iface.members {
                if sig.is_abstract
                    && !sig.has_default
                    && !sig.is_static
                    && seen.insert((*interface, name.clone()))
                {
                    required.push((*interface, name.clone()));
                }
            }
        }
        // Abstract members declared by any ancestor class are also required.
        let mut base = info
            .base_class
            .and_then(|ty| self.nominal_parts(ty).map(|(symbol, _)| symbol));
        let mut class_seen = HashSet::new();
        while let Some(base_symbol) = base {
            if !class_seen.insert(base_symbol) {
                break;
            }
            let Some(base_info) = self.world.registry.class(base_symbol) else {
                break;
            };
            for (name, sig) in &base_info.members {
                if sig.is_abstract && !sig.is_static && seen.insert((base_symbol, name.clone())) {
                    required.push((base_symbol, name.clone()));
                }
            }
            base = base_info
                .base_class
                .and_then(|ty| self.nominal_parts(ty).map(|(symbol, _)| symbol));
        }

        for (origin, member) in required {
            if self.class_provides_member(symbol, &member)
                || implemented_interfaces.iter().any(|interface| {
                    self.world
                        .registry
                        .interface(*interface)
                        .and_then(|iface| iface.members.get(&member))
                        .is_some_and(|sig| sig.has_default && !sig.is_abstract)
                })
            {
                continue;
            }
            let class_name = self.analysis.symbols.symbol(symbol).name.clone();
            let origin_name = self.analysis.symbols.symbol(origin).name.clone();
            self.error(
                "E3010",
                format!(
                    "class `{class_name}` does not implement abstract member `{member}` from `{origin_name}`"
                ),
                span,
            );
        }
    }

    /// Returns whether `class` or one of its ancestors concretely provides a
    /// public instance member named `name`.
    fn class_provides_member(&self, class: SymbolId, name: &str) -> bool {
        let mut current = Some(class);
        let mut seen = HashSet::new();
        while let Some(symbol) = current {
            if !seen.insert(symbol) {
                break;
            }
            let Some(info) = self.world.registry.class(symbol) else {
                break;
            };
            if let Some(member) = info.members.get(name) {
                if !member.is_static {
                    return !member.is_abstract && member.access == AccessModifier::Public;
                }
            }
            current = info
                .base_class
                .and_then(|ty| self.nominal_parts(ty).map(|(symbol, _)| symbol));
        }
        false
    }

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
