//! Member, namespace, and index access checking.

use std::collections::HashSet;

use super::const_int_of_expr;

use tsp_diagnostics::Span;
use tsp_syntax::ast::{AccessModifier, Expr, ExprKind, Ident};

use super::super::TypeChecker;
use crate::symbol::{SymbolId, SymbolKind};
use crate::ty::arena::{TupleElementType, Type, TypeId};

impl<'a> TypeChecker<'a> {
    pub(super) fn check_member(
        &mut self,
        expr: &Expr,
        object: &Expr,
        property: &Ident,
        optional: bool,
    ) -> TypeId {
        // Namespace/class members such as `Int.Int8`, `Math.getPi`, and
        // `Color.Red` are resolved directly to a declaration symbol.
        if let Some(symbol) = self.resolve_namespace_member(expr, object, property) {
            self.check_macro_context_use(symbol, property.span);
            if let Some(parent) = self.object_symbol_of_expr(object) {
                if self.analysis.symbols.symbol(parent).kind == SymbolKind::Enum {
                    return self.instance_nominal(parent, Vec::new());
                }
            }
            let ty = self.symbol_value_type(symbol);
            if ty != TypeId::UNKNOWN {
                return ty;
            }
        }
        let mut object_ty = self.synth_expr(object);
        if optional {
            let stripped = self.strip_nullish(object_ty);
            let nullable = stripped != object_ty;
            object_ty = stripped;
            if object_ty == TypeId::ERROR || object_ty == TypeId::UNKNOWN {
                return object_ty;
            }
            let access_receiver = matches!(object.kind, ExprKind::Super)
                .then(|| self.classes.last().map(|c| c.this_type))
                .flatten();
            let member_ty = self.member_type(object_ty, property, expr, access_receiver);
            return if nullable {
                self.arena_mut().optional(member_ty)
            } else {
                member_ty
            };
        }
        if object_ty == TypeId::ERROR || object_ty == TypeId::UNKNOWN {
            return object_ty;
        }
        if self.is_nullish_union(object_ty) {
            let display = self.display(object_ty);
            self.error(
                "E3043",
                format!(
                    "object of type `{display}` may be null or undefined; use optional chaining"
                ),
                object.span,
            );
            return TypeId::ERROR;
        }
        let access_receiver = matches!(object.kind, ExprKind::Super)
            .then(|| self.classes.last().map(|c| c.this_type))
            .flatten();
        self.member_type(object_ty, property, expr, access_receiver)
    }

    pub(crate) fn resolve_namespace_member(
        &mut self,
        expr: &Expr,
        object: &Expr,
        property: &Ident,
    ) -> Option<SymbolId> {
        if let Some(symbol) = self.analysis.value_refs.get(&(self.module, expr.id)) {
            return Some(*symbol);
        }
        let parent = self.object_symbol_of_expr(object)?;
        let info = self.analysis.symbols.symbol(parent);
        info.namespace_scope?;
        self.analysis
            .symbols
            .lookup_member_in_namespace(parent, &property.name)
    }

    pub(crate) fn object_symbol_of_expr(&self, expr: &Expr) -> Option<SymbolId> {
        match &expr.kind {
            ExprKind::Ident(ident) => self.resolve_ident_symbol(expr.id, ident),
            ExprKind::Member {
                object, property, ..
            } => self.resolve_namespace_member_name(object, property),
            ExprKind::Paren(inner) => self.object_symbol_of_expr(inner),
            _ => None,
        }
    }

    pub(super) fn resolve_namespace_member_name(
        &self,
        object: &Expr,
        property: &Ident,
    ) -> Option<SymbolId> {
        let parent = self.object_symbol_of_expr(object)?;
        self.analysis
            .symbols
            .lookup_member_in_namespace(parent, &property.name)
    }

    pub(super) fn member_type(
        &mut self,
        object_ty: TypeId,
        property: &Ident,
        expr: &Expr,
        access_receiver: Option<TypeId>,
    ) -> TypeId {
        let static_access = self.is_static_member_receiver(object_ty);
        if let Some(found) = self.lookup_member(object_ty, &property.name, static_access) {
            if !self.check_member_access(
                found.read_owner,
                found.sig.read_access,
                expr.span,
                access_receiver.or(Some(object_ty)),
            ) {
                return TypeId::ERROR;
            }
            let Some(read_ty) = found.sig.read_ty else {
                self.error(
                    "E3043",
                    format!(
                        "property `{}` is write-only and cannot be read",
                        property.name
                    ),
                    property.span,
                );
                return TypeId::ERROR;
            };
            if !found.sig.overloads.is_empty() {
                if let Some(ty) = self.method_value_type(
                    expr,
                    object_ty,
                    found.owner,
                    &property.name,
                    static_access,
                ) {
                    return ty;
                }
            }
            return read_ty;
        }
        // Tuple and string-like structural members not modeled as nominals.
        if property.name == "length"
            && (matches!(self.arena().get(object_ty), Type::Tuple { .. })
                || self.is_string_like(object_ty))
        {
            return self.int_type();
        }
        if let Type::Tuple { elements, .. } = self.arena().get(object_ty).clone() {
            if let Some(rest) = elements.iter().find(|element| element.is_rest) {
                let inner = self
                    .arena()
                    .array_element(rest.ty)
                    .unwrap_or(TypeId::UNKNOWN);
                if let Some(member) = self.lookup_member(inner, &property.name, false) {
                    if !self.check_member_access(
                        member.owner,
                        member.sig.access,
                        expr.span,
                        access_receiver.or(Some(inner)),
                    ) {
                        return TypeId::ERROR;
                    }
                    return member.summary.ty;
                }
            }
        }
        let display = self.display(object_ty);
        self.error(
            "E3043",
            format!(
                "property `{}` does not exist on type `{display}`",
                property.name
            ),
            property.span,
        )
    }

    /// Reports visibility violations for a member owned by `owner`.
    pub(crate) fn check_member_access(
        &mut self,
        owner: SymbolId,
        access: AccessModifier,
        span: Span,
        receiver: Option<TypeId>,
    ) -> bool {
        match access {
            AccessModifier::Public => true,
            AccessModifier::Private => {
                if self
                    .classes
                    .last()
                    .is_some_and(|context| context.symbol == owner)
                {
                    true
                } else {
                    let owner_name = self.analysis.symbols.symbol(owner).name.clone();
                    self.error(
                        "E3044",
                        format!("`private` member of `{owner_name}` is not accessible here"),
                        span,
                    );
                    false
                }
            }
            AccessModifier::Protected => {
                let Some(current) = self.classes.last().map(|context| context.symbol) else {
                    let owner_name = self.analysis.symbols.symbol(owner).name.clone();
                    self.error(
                        "E3044",
                        format!("`protected` member of `{owner_name}` is not accessible here"),
                        span,
                    );
                    return false;
                };
                if current != owner && !self.class_is_subclass(current, owner) {
                    let owner_name = self.analysis.symbols.symbol(owner).name.clone();
                    self.error(
                        "E3044",
                        format!("`protected` member of `{owner_name}` is not accessible here"),
                        span,
                    );
                    false
                } else if let Some(receiver) = receiver {
                    // Static and `super` access do not carry an instance
                    // receiver restriction. For instance members, protected
                    // access is only valid through the current lexical class
                    // (or a subtype), not an arbitrary base-typed value.
                    if self.is_static_member_receiver(receiver) {
                        true
                    } else {
                        let current_ty = self.classes.last().map(|c| c.this_type);
                        if current_ty.is_some_and(|ty| self.is_assignable(receiver, ty)) {
                            true
                        } else {
                            let owner_name = self.analysis.symbols.symbol(owner).name.clone();
                            self.error(
                                "E3044",
                                format!(
                                    "`protected` member of `{owner_name}` requires a receiver of the current class type"
                                ),
                                span,
                            );
                            false
                        }
                    }
                } else {
                    true
                }
            }
        }
    }

    /// Returns whether `sub` is a class that directly or transitively extends
    /// `base`.
    pub(crate) fn class_is_subclass(&self, sub: SymbolId, base: SymbolId) -> bool {
        let mut current = Some(sub);
        let mut seen = HashSet::new();
        while let Some(symbol) = current {
            if symbol == base {
                return true;
            }
            if !seen.insert(symbol) {
                return false;
            }
            current = self
                .world
                .registry
                .class(symbol)
                .and_then(|info| info.base_class)
                .and_then(|base_ty| match self.arena().get(base_ty) {
                    Type::Nominal { symbol, .. } => Some(*symbol),
                    _ => None,
                });
        }
        false
    }

    pub(super) fn check_index(
        &mut self,
        expr: &Expr,
        object: &Expr,
        index: &Expr,
        optional: bool,
    ) -> TypeId {
        let mut object_ty = self.synth_expr(object);
        let mut nullable = false;
        if optional {
            let stripped = self.strip_nullish(object_ty);
            nullable = stripped != object_ty;
            object_ty = stripped;
        } else if self.is_nullish_union(object_ty) {
            let display = self.display(object_ty);
            self.error(
                "E3043",
                format!(
                    "object of type `{display}` may be null or undefined; use optional chaining"
                ),
                object.span,
            );
            return TypeId::ERROR;
        }
        if object_ty == TypeId::ERROR || object_ty == TypeId::UNKNOWN {
            self.synth_expr(index);
            return object_ty;
        }
        let result = self.index_read_type(expr, object_ty, index);
        if nullable {
            self.arena_mut().optional(result)
        } else {
            result
        }
    }

    pub(super) fn index_read_type(
        &mut self,
        expr: &Expr,
        object_ty: TypeId,
        index: &Expr,
    ) -> TypeId {
        if let Some(element) = self.array_element_of(object_ty) {
            self.check_index_type(index);
            return element;
        }
        if self.is_string_like(object_ty) {
            self.check_index_type(index);
            return self.string_type();
        }
        match self.arena().get(object_ty).clone() {
            Type::Tuple { elements, .. } => {
                self.check_index_type(index);
                let constant = const_int_of_expr(index);
                if let Some(value) = constant {
                    return self.tuple_index_type(&elements, value, expr.span);
                }
                let mut members = Vec::new();
                for element in &elements {
                    if element.is_rest {
                        members.push(
                            self.arena()
                                .array_element(element.ty)
                                .unwrap_or(TypeId::UNKNOWN),
                        );
                    } else {
                        members.push(element.ty);
                    }
                }
                if members.is_empty() {
                    TypeId::UNDEFINED
                } else {
                    self.arena_mut().union(&members)
                }
            }
            _ => {
                let index_ty = self.synth_expr(index);
                let Some(protocol) = self.protocols.get("IndexReadable") else {
                    let display = self.display(object_ty);
                    self.error(
                        "E3043",
                        format!("type `{display}` is not indexable"),
                        expr.span,
                    );
                    return TypeId::ERROR;
                };
                let Some(args) = self.find_protocol_implementation(object_ty, protocol) else {
                    let display = self.display(object_ty);
                    self.error(
                        "E3043",
                        format!("type `{display}` does not implement `IndexReadable`"),
                        expr.span,
                    );
                    return TypeId::ERROR;
                };
                self.dispatch_protocol(expr, protocol, "get", object_ty, args, &[index_ty])
            }
        }
    }

    /// Checks that an array, string, or tuple index expression is an `Int`.
    pub(super) fn check_index_type(&mut self, index: &Expr) -> TypeId {
        let int_ty = self.int_type();
        let index_ty = self.synth_expr(index);
        if index_ty != TypeId::ERROR
            && index_ty != TypeId::UNKNOWN
            && !self.is_assignable(index_ty, int_ty)
        {
            let found = self.display(index_ty);
            self.error(
                "E3043",
                format!("index must be `Int`, found `{found}`"),
                index.span,
            );
            return TypeId::ERROR;
        }
        index_ty
    }

    pub(super) fn tuple_index_type(
        &mut self,
        elements: &[TupleElementType],
        value: i64,
        span: Span,
    ) -> TypeId {
        if value < 0 {
            self.error(
                "E3045",
                format!("tuple index `{value}` is out of bounds"),
                span,
            );
            return TypeId::ERROR;
        }
        let index = value as usize;
        let rest_pos = elements.iter().position(|element| element.is_rest);
        let fixed = elements.iter().filter(|element| !element.is_rest).count();
        if rest_pos.is_none_or(|rest_pos| index < rest_pos) {
            if let Some(element) = elements.get(index) {
                if !element.is_rest {
                    return element.ty;
                }
            }
        }
        if let Some(rest_pos) = rest_pos {
            if index >= rest_pos {
                let mut possible = Vec::new();
                if let Some(rest) = elements.get(rest_pos) {
                    possible.push(self.arena().array_element(rest.ty).unwrap_or(rest.ty));
                }
                possible.extend(
                    elements[rest_pos + 1..]
                        .iter()
                        .filter(|element| !element.is_rest)
                        .map(|element| element.ty),
                );
                return self.arena_mut().union(&possible);
            }
        }
        self.error(
            "E3045",
            format!("tuple index `{index}` is out of bounds for tuple of length `{fixed}`"),
            span,
        );
        TypeId::ERROR
    }

    /// Returns whether `ty` is a nullable union (includes null or undefined).
    pub(crate) fn is_nullish_union(&self, ty: TypeId) -> bool {
        match self.arena().get(ty) {
            Type::Null | Type::Undefined => true,
            Type::Union(members) => members
                .iter()
                .any(|member| matches!(self.arena().get(*member), Type::Null | Type::Undefined)),
            _ => false,
        }
    }

    pub(crate) fn array_element_of(&self, ty: TypeId) -> Option<TypeId> {
        self.arena().array_element(ty)
    }
}
