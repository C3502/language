//! Consistency checks for declaration kinds and their implementation targets.

use std::collections::HashMap;

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    ClassDeclaration, ClassMember, EnumDeclaration, InterfaceDeclaration, MacroDeclaration,
    NamespaceDeclaration, TypeNode, VariableKind,
};

use crate::module_graph::ModuleId;
use crate::symbol::{SymbolId, SymbolKind};
use crate::ty::{MemberSig, TypeEnv, TypeId};

use super::collect::{target_macro, target_variable_type, DeclKind, TopLevelDecl};
use super::signature::{
    access_covers, callable_compatible, is_wildcard, lower_macro_signature, type_param_subst,
    types_assignable_with_aliases, types_compatible_subst,
};
use super::Linker;

impl Linker<'_> {
    /// Maps declaration-side type symbols to the same-named symbol in the
    /// implementation module, so signatures that mention local classes,
    /// interfaces, enums, or aliases compare equal across the layer boundary.
    pub(super) fn module_link_aliases(
        &self,
        decl_module: ModuleId,
        target_module: ModuleId,
    ) -> HashMap<SymbolId, SymbolId> {
        let mut aliases = HashMap::new();
        let Some(target_scope) = self.analysis.module_scopes.get(&target_module).copied() else {
            return aliases;
        };
        for symbol in self.analysis.symbols.iter_symbols() {
            if symbol.module != decl_module {
                continue;
            }
            if !matches!(
                symbol.kind,
                SymbolKind::Class
                    | SymbolKind::Interface
                    | SymbolKind::Effect
                    | SymbolKind::Enum
                    | SymbolKind::TypeAlias
                    | SymbolKind::TypeBlock
                    | SymbolKind::Namespace
            ) {
                continue;
            }
            let target = self
                .analysis
                .symbols
                .lookup_type_in_scope(target_scope, &symbol.name)
                .or_else(|| {
                    self.analysis
                        .symbols
                        .lookup_value_in_scope(target_scope, &symbol.name)
                });
            if let Some(target) = target {
                aliases.insert(symbol.id, target);
            }
        }
        aliases
    }

    pub(super) fn kind_mismatch(
        &mut self,
        decl: &TopLevelDecl<'_>,
        target_symbol: SymbolId,
        expected: &str,
    ) {
        let target = self.analysis.symbols.symbol(target_symbol);
        let target_module = self.analysis.modules.module(target.module);
        let message = format!(
            "declaration `{}` links to `{}` in `{}`, but the implementation must be a {} declaration",
            decl.name, target.name, target_module.path, expected
        );
        self.error(
            "E5006",
            message,
            decl.decl_span,
            "incompatible implementation declaration",
        );
    }

    pub(super) fn check_class_link(
        &mut self,
        decl: &TopLevelDecl<'_>,
        class: &ClassDeclaration,
        target_symbol: SymbolId,
        target_kind: SymbolKind,
    ) -> Option<Span> {
        if target_kind != SymbolKind::Class {
            self.kind_mismatch(decl, target_symbol, "class");
            return None;
        }
        let target_span = self.analysis.symbols.symbol(target_symbol).decl_span;
        let source_info = self.world.registry.class(decl.symbol).cloned();
        let target_info = self.world.registry.class(target_symbol).cloned();
        if let (Some(source_info), Some(target_info)) = (source_info, target_info) {
            if source_info.type_params.len() != target_info.type_params.len() {
                self.error(
                    "E5008",
                    format!(
                        "class `{}` declares {} type parameters, but implementation `{}` declares {}",
                        decl.name,
                        source_info.type_params.len(),
                        self.analysis.symbols.symbol(target_symbol).name,
                        target_info.type_params.len()
                    ),
                    decl.decl_span,
                    "class type parameter count mismatch",
                );
            } else {
                let subst = type_param_subst(
                    self.world,
                    &source_info.type_params,
                    &target_info.type_params,
                );
                let target_module = self.analysis.symbols.symbol(target_symbol).module;
                let mut aliases = self.module_link_aliases(decl.module, target_module);
                aliases.insert(decl.symbol, target_symbol);
                self.check_type_param_constraints(
                    &source_info.type_params,
                    &target_info.type_params,
                    &subst,
                    &aliases,
                    decl.decl_span,
                );
                self.check_members(
                    &source_info.members,
                    &target_info.members,
                    &subst,
                    &aliases,
                    &decl.name,
                    decl.decl_span,
                );
                let has_explicit_constructors = class
                    .members
                    .iter()
                    .any(|member| matches!(member, ClassMember::Constructor { .. }));
                if has_explicit_constructors {
                    self.check_constructors(
                        &source_info.constructors,
                        &source_info.constructor_access,
                        &target_info.constructors,
                        &target_info.constructor_access,
                        &subst,
                        &aliases,
                        &decl.name,
                        decl.decl_span,
                    );
                }
            }
        }
        Some(target_span)
    }

    pub(super) fn check_interface_link(
        &mut self,
        decl: &TopLevelDecl<'_>,
        _interface: &InterfaceDeclaration,
        target_symbol: SymbolId,
        target_kind: SymbolKind,
    ) -> Option<Span> {
        if target_kind != SymbolKind::Interface {
            self.kind_mismatch(decl, target_symbol, "interface");
            return None;
        }
        let target_span = self.analysis.symbols.symbol(target_symbol).decl_span;
        let source_info = self.world.registry.interface(decl.symbol).cloned();
        let target_info = self.world.registry.interface(target_symbol).cloned();
        if let (Some(source_info), Some(target_info)) = (source_info, target_info) {
            if source_info.type_params.len() != target_info.type_params.len() {
                self.error(
                    "E5008",
                    format!(
                        "interface `{}` declares {} type parameters, but implementation `{}` declares {}",
                        decl.name,
                        source_info.type_params.len(),
                        self.analysis.symbols.symbol(target_symbol).name,
                        target_info.type_params.len()
                    ),
                    decl.decl_span,
                    "interface type parameter count mismatch",
                );
            } else {
                let subst = type_param_subst(
                    self.world,
                    &source_info.type_params,
                    &target_info.type_params,
                );
                let target_module = self.analysis.symbols.symbol(target_symbol).module;
                let mut aliases = self.module_link_aliases(decl.module, target_module);
                aliases.insert(decl.symbol, target_symbol);
                self.check_type_param_constraints(
                    &source_info.type_params,
                    &target_info.type_params,
                    &subst,
                    &aliases,
                    decl.decl_span,
                );
                self.check_members(
                    &source_info.members,
                    &target_info.members,
                    &subst,
                    &aliases,
                    &decl.name,
                    decl.decl_span,
                );
            }
        }
        Some(target_span)
    }

    pub(super) fn check_enum_link(
        &mut self,
        decl: &TopLevelDecl<'_>,
        _enumeration: &EnumDeclaration,
        target_symbol: SymbolId,
        target_kind: SymbolKind,
    ) -> Option<Span> {
        if target_kind != SymbolKind::Enum {
            self.kind_mismatch(decl, target_symbol, "enum");
            return None;
        }
        let target_span = self.analysis.symbols.symbol(target_symbol).decl_span;
        let source_info = self.world.registry.enumeration(decl.symbol).cloned();
        let target_info = self.world.registry.enumeration(target_symbol).cloned();
        if let (Some(source_info), Some(target_info)) = (source_info, target_info) {
            if source_info.type_params.len() != target_info.type_params.len() {
                self.error(
                    "E5008",
                    format!(
                        "enum `{}` declares {} type parameters, but implementation `{}` declares {}",
                        decl.name,
                        source_info.type_params.len(),
                        self.analysis.symbols.symbol(target_symbol).name,
                        target_info.type_params.len()
                    ),
                    decl.decl_span,
                    "enum type parameter count mismatch",
                );
            }
        }
        Some(target_span)
    }

    pub(super) fn check_namespace_link(
        &mut self,
        decl: &TopLevelDecl<'_>,
        _namespace: &NamespaceDeclaration,
        target_symbol: SymbolId,
        target_kind: SymbolKind,
    ) -> Option<Span> {
        let target = self.analysis.symbols.symbol(target_symbol);
        if target_kind != SymbolKind::Namespace && target.namespace_scope.is_none() {
            self.kind_mismatch(decl, target_symbol, "namespace");
            return None;
        }
        Some(target.decl_span)
    }

    pub(super) fn check_macro_link(
        &mut self,
        decl: &TopLevelDecl<'_>,
        macro_declaration: &MacroDeclaration,
        target_symbol: SymbolId,
        target_kind: SymbolKind,
    ) -> Option<Span> {
        if target_kind != SymbolKind::Macro {
            self.kind_mismatch(decl, target_symbol, "macro");
            return None;
        }
        let target_module = self.analysis.symbols.symbol(target_symbol).module;
        let target_ast = self.analysis.modules.module(target_module).ast.clone();
        let Some(target_macro) = target_macro(self.analysis, &target_ast, target_symbol) else {
            self.error(
                "E5005",
                format!(
                    "macro `{}` has no declaration in `{}`",
                    decl.name,
                    self.analysis.modules.module(target_module).path
                ),
                decl.decl_span,
                "missing macro implementation",
            );
            return None;
        };
        let source_scope = self.analysis.module_scopes[&decl.module];
        let target_scope = self.analysis.module_scopes[&target_module];
        let source_sig =
            lower_macro_signature(self.analysis, self.world, macro_declaration, source_scope);
        let target_sig =
            lower_macro_signature(self.analysis, self.world, target_macro, target_scope);
        if !callable_compatible(
            self.world,
            &source_sig,
            &target_sig,
            &HashMap::new(),
            &HashMap::new(),
        ) {
            self.error(
                "E5009",
                format!(
                    "macro `{}` is not compatible with its implementation `{}` in `{}`",
                    decl.name,
                    self.analysis.symbols.symbol(target_symbol).name,
                    self.analysis.modules.module(target_module).path
                ),
                decl.decl_span,
                "macro implementation signature mismatch",
            );
        }
        Some(target_macro.name.span)
    }

    pub(super) fn check_variable_link(
        &mut self,
        decl: &TopLevelDecl<'_>,
        kind: VariableKind,
        ty: Option<&TypeNode>,
        target_symbol: SymbolId,
        target_kind: SymbolKind,
    ) -> Option<Span> {
        let matches_kind = matches!(target_kind, SymbolKind::Variable(target)
            if target == kind);
        if !matches_kind {
            let expected = match kind {
                VariableKind::Const => "const",
                VariableKind::Let => "let",
                VariableKind::Using => "using",
            };
            self.kind_mismatch(decl, target_symbol, expected);
            return None;
        }
        let target_span = self.analysis.symbols.symbol(target_symbol).decl_span;
        let source_scope = self.analysis.module_scopes[&decl.module];
        let source_ty = ty.map(|ty| {
            self.world
                .lower(self.analysis, ty, &TypeEnv::new(source_scope))
        });
        let target_ty = self.value_type_of(target_symbol);
        if let (Some(source_ty), Some(target_ty)) = (source_ty, target_ty) {
            let target_module = self.analysis.symbols.symbol(target_symbol).module;
            let aliases = self.module_link_aliases(decl.module, target_module);
            let compatible = match kind {
                VariableKind::Const => {
                    types_assignable_with_aliases(self.world, target_ty, source_ty, &aliases)
                }
                VariableKind::Let => {
                    types_assignable_with_aliases(self.world, target_ty, source_ty, &aliases)
                        && types_assignable_with_aliases(self.world, source_ty, target_ty, &aliases)
                }
                VariableKind::Using => {
                    types_assignable_with_aliases(self.world, target_ty, source_ty, &aliases)
                }
            };
            if !compatible {
                let target_module = self.analysis.symbols.symbol(target_symbol).module;
                self.error(
                    "E5010",
                    format!(
                        "the type of `{}` in `{}` is not compatible with the declaration `{}`",
                        self.analysis.symbols.symbol(target_symbol).name,
                        self.analysis.modules.module(target_module).path,
                        decl.name
                    ),
                    decl.decl_span,
                    "variable implementation type mismatch",
                );
            }
        }
        Some(target_span)
    }

    pub(super) fn check_type_like_link(
        &mut self,
        decl: &TopLevelDecl<'_>,
        target_symbol: SymbolId,
        target_kind: SymbolKind,
        expected: &str,
    ) -> Option<Span> {
        let compatible = matches!(
            (&decl.kind, target_kind),
            (DeclKind::Annotation, SymbolKind::Annotation)
                | (
                    DeclKind::TypeAlias | DeclKind::TypeBlock,
                    SymbolKind::TypeAlias | SymbolKind::TypeBlock
                )
        );
        if !compatible {
            self.kind_mismatch(decl, target_symbol, expected);
            return None;
        }
        Some(self.analysis.symbols.symbol(target_symbol).decl_span)
    }

    /// Type of a value symbol: recorded by the checker, or fallen back to the
    /// declaration's type annotation.
    fn value_type_of(&mut self, symbol: SymbolId) -> Option<TypeId> {
        if let Some(ty) = self.checked.binding_types.get(&symbol) {
            return Some(*ty);
        }
        if let Some(ty) = self.world.value_types.get(&symbol) {
            return Some(*ty);
        }
        let module = self.analysis.symbols.symbol(symbol).module;
        let scope = self.analysis.module_scopes.get(&module).copied()?;
        let ast = self.analysis.modules.module(module).ast.clone();
        let ty = target_variable_type(self.analysis, &ast, symbol)?;
        Some(self.world.lower(self.analysis, ty, &TypeEnv::new(scope)))
    }

    fn check_type_param_constraints(
        &mut self,
        source: &[crate::ty::TypeParamInfo],
        target: &[crate::ty::TypeParamInfo],
        subst: &HashMap<SymbolId, TypeId>,
        aliases: &HashMap<SymbolId, SymbolId>,
        span: Span,
    ) {
        for (source, target) in source.iter().zip(target) {
            let compatible = match (source.constraint, target.constraint) {
                (None, None) => true,
                (Some(left), Some(right)) => {
                    types_compatible_subst(self.world, left, right, subst, aliases)
                }
                (Some(left), None) => is_wildcard(self.world, left),
                (None, Some(right)) => is_wildcard(self.world, right),
            };
            if !compatible {
                self.error(
                    "E5011",
                    format!(
                        "generic parameter `{}` constraint is incompatible with implementation `{}`",
                        source.name, target.name
                    ),
                    span,
                    "generic constraint mismatch",
                );
            }
        }
    }

    fn check_members(
        &mut self,
        source_members: &HashMap<String, MemberSig>,
        target_members: &HashMap<String, MemberSig>,
        subst: &HashMap<SymbolId, TypeId>,
        aliases: &HashMap<SymbolId, SymbolId>,
        owner: &str,
        span: Span,
    ) {
        let mut names: Vec<&String> = source_members.keys().collect();
        names.sort();
        let names: Vec<String> = names.into_iter().cloned().collect();
        for name in names {
            let source = &source_members[&name];
            let Some(target) = target_members.get(&name) else {
                if source.is_optional {
                    continue;
                }
                self.error(
                    "E5012",
                    format!("`{owner}` implementation is missing member `{name}`"),
                    span,
                    "missing implementation member",
                );
                continue;
            };
            if source.is_static != target.is_static {
                self.error(
                    "E5012",
                    format!("member `{name}` of `{owner}` must have the same staticness in the implementation"),
                    span,
                    "incompatible member staticness",
                );
                continue;
            }
            let source_is_method = !source.overloads.is_empty();
            let target_is_method = !target.overloads.is_empty();
            if source_is_method != target_is_method {
                self.error(
                    "E5012",
                    format!(
                        "member `{name}` of `{owner}` has a different kind in the implementation"
                    ),
                    span,
                    "incompatible member kind",
                );
                continue;
            }
            if source_is_method {
                self.check_member_overloads(owner, &name, source, target, subst, aliases, span);
            } else {
                self.check_member_property(owner, &name, source, target, subst, aliases, span);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn check_member_property(
        &mut self,
        owner: &str,
        name: &str,
        source: &MemberSig,
        target: &MemberSig,
        subst: &HashMap<SymbolId, TypeId>,
        aliases: &HashMap<SymbolId, SymbolId>,
        span: Span,
    ) {
        if let Some(source_read) = source.read_ty {
            match target.read_ty {
                Some(target_read) => {
                    if !access_covers(target.read_access, source.read_access)
                        || !types_compatible_subst(
                            self.world,
                            source_read,
                            target_read,
                            subst,
                            aliases,
                        )
                    {
                        self.error(
                            "E5012",
                            format!(
                                "property `{name}` of `{owner}` is incompatible with the implementation"
                            ),
                            span,
                            "incompatible property signature",
                        );
                    }
                }
                None => self.error(
                    "E5012",
                    format!("property `{name}` of `{owner}` is not readable in the implementation"),
                    span,
                    "missing property reader",
                ),
            }
        }
        if let Some(source_write) = source.write_ty {
            match target.write_ty {
                Some(target_write) => {
                    if !access_covers(target.write_access, source.write_access)
                        || !types_compatible_subst(
                            self.world,
                            source_write,
                            target_write,
                            subst,
                            aliases,
                        )
                    {
                        self.error(
                            "E5012",
                            format!(
                                "property `{name}` of `{owner}` is not writable with the declared type"
                            ),
                            span,
                            "incompatible setter signature",
                        );
                    }
                }
                None => self.error(
                    "E5012",
                    format!("property `{name}` of `{owner}` is not writable in the implementation"),
                    span,
                    "missing property writer",
                ),
            }
        }
    }
}
