//! Assignment, update, and lvalue checking.

use super::const_int_of_expr;

use tsp_syntax::ast::{AssignOp, Expr, ExprKind, UpdateOp, VariableKind};

use super::super::TypeChecker;
use crate::symbol::SymbolKind;
use crate::ty::arena::{Type, TypeId};

pub(crate) struct Lvalue {
    pub(crate) ty: TypeId,
    pub(crate) mutable: bool,
    read: TypeId,
}

impl Lvalue {
    fn new(ty: TypeId, mutable: bool) -> Self {
        Self {
            ty,
            mutable,
            read: ty,
        }
    }
}

impl<'a> TypeChecker<'a> {
    pub(super) fn check_update(&mut self, expr: &Expr, op: UpdateOp, operand: &Expr) -> TypeId {
        let lvalue = self.check_lvalue_access(operand, true);
        if !lvalue.mutable && lvalue.ty != TypeId::ERROR {
            let display = self.display(lvalue.ty);
            self.error(
                "E3046",
                format!("cannot update immutable value of type `{display}`"),
                operand.span,
            );
        }
        let result = self.check_update_op(expr, op, lvalue.read);
        self.validate_expected(expr, result, Some(lvalue.ty));
        self.invalidate_lvalue(operand);
        result
    }

    pub(super) fn check_assign(
        &mut self,
        expr: &Expr,
        op: AssignOp,
        left: &Expr,
        right: &Expr,
    ) -> TypeId {
        let lvalue = self.check_lvalue_access(left, op != AssignOp::Assign);
        if !lvalue.mutable && lvalue.ty != TypeId::ERROR {
            let display = self.display(lvalue.ty);
            self.error(
                "E3046",
                format!("cannot assign to immutable value of type `{display}`"),
                left.span,
            );
        }
        if op == AssignOp::Assign {
            self.check_expr(right, Some(lvalue.ty));
            self.mark_initialized(left);
            self.invalidate_lvalue(left);
            return lvalue.ty;
        }
        if lvalue.ty == TypeId::ERROR {
            self.synth_expr(right);
            return TypeId::ERROR;
        }
        let result = self.check_compound_assign(expr, op, lvalue.read, lvalue.ty, right);
        self.invalidate_lvalue(left);
        result
    }

    pub(crate) fn invalidate_lvalue(&mut self, expr: &Expr) {
        if let Some(symbol) = self.narrowable_symbol(expr) {
            self.clear_narrowed(symbol);
        }
    }

    fn mark_initialized(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Paren(inner) => self.mark_initialized(inner),
            ExprKind::Ident(ident) => self.set_local_initialized(&ident.name, true),
            ExprKind::Array(elements) => {
                for element in elements.iter().flatten() {
                    self.mark_initialized(&element.expr);
                }
            }
            _ => {}
        }
    }

    /// Checks an assignment target and returns its type and writability.
    pub(crate) fn check_lvalue(&mut self, expr: &Expr) -> Lvalue {
        self.check_lvalue_access(expr, false)
    }

    fn check_lvalue_access(&mut self, expr: &Expr, needs_read: bool) -> Lvalue {
        match &expr.kind {
            ExprKind::Paren(inner) => self.check_lvalue_access(inner, needs_read),
            ExprKind::Ident(ident) => {
                let symbol = self.resolve_ident_symbol(expr.id, ident);
                if let Some(symbol) = symbol {
                    if let Some(binding) = self.local_by_symbol(symbol) {
                        self.record_expr(expr, binding.ty);
                        let mut result = Lvalue::new(binding.ty, binding.mutable);
                        if needs_read {
                            result.read = self.check_ident(expr.id, ident, None);
                        }
                        return result;
                    }
                }
                if let Some(binding) = self.lookup_local(&ident.name) {
                    self.record_expr(expr, binding.ty);
                    return Lvalue::new(binding.ty, binding.mutable);
                }
                let Some(symbol) = symbol else {
                    self.record_expr(expr, TypeId::UNKNOWN);
                    return Lvalue::new(TypeId::UNKNOWN, false);
                };
                let ty = self.symbol_value_type(symbol);
                let mutable = matches!(
                    self.analysis.symbols.symbol(symbol).kind,
                    SymbolKind::Variable(VariableKind::Let) | SymbolKind::Parameter
                );
                self.record_expr(expr, ty);
                if ty == TypeId::UNKNOWN && !mutable {
                    // A declaration-backed variable may still have a type.
                    let error_ty = self.error(
                        "E3046",
                        format!("`{}` is not assignable", ident.name),
                        expr.span,
                    );
                    return Lvalue::new(error_ty, false);
                }
                Lvalue::new(ty, mutable)
            }
            ExprKind::Member {
                object,
                property,
                optional,
            } => {
                let object_ty = self.synth_expr(object);
                if *optional {
                    self.error(
                        "E3046",
                        "optional-chain member access is not writable",
                        expr.span,
                    );
                    return Lvalue::new(TypeId::ERROR, false);
                }
                if object_ty == TypeId::ERROR || object_ty == TypeId::UNKNOWN {
                    self.record_expr(expr, object_ty);
                    return Lvalue::new(object_ty, false);
                }
                let static_access = self.is_static_member_receiver(object_ty);
                let Some(found) = self.lookup_member(object_ty, &property.name, static_access)
                else {
                    let display = self.display(object_ty);
                    self.error(
                        "E3043",
                        format!(
                            "property `{}` does not exist on type `{display}`",
                            property.name
                        ),
                        property.span,
                    );
                    return Lvalue::new(TypeId::ERROR, false);
                };
                let mut receiver = object.as_ref();
                while let ExprKind::Paren(inner) = &receiver.kind {
                    receiver = inner;
                }
                let access_receiver = if matches!(receiver.kind, ExprKind::Super) {
                    None
                } else {
                    Some(object_ty)
                };
                // Simple initialization is legal here; constructor flow rejects
                // it if the field may already have been written on this path.
                let readonly_constructor_write = !needs_read
                    && !static_access
                    && !found.sig.is_accessor
                    && found.sig.is_readonly()
                    && found.sig.overloads.is_empty()
                    && matches!(receiver.kind, ExprKind::This)
                    && self
                        .returns
                        .last()
                        .is_some_and(|context| context.is_constructor)
                    && self
                        .classes
                        .last()
                        .is_some_and(|context| context.symbol == found.owner);
                let can_write = self.check_member_access(
                    found.write_owner,
                    found.sig.write_access,
                    property.span,
                    access_receiver,
                );
                let read = if needs_read {
                    match found.sig.read_ty {
                        Some(ty)
                            if self.check_member_access(
                                found.read_owner,
                                found.sig.read_access,
                                property.span,
                                access_receiver,
                            ) =>
                        {
                            ty
                        }
                        Some(_) => TypeId::ERROR,
                        None => self.error(
                            "E3043",
                            format!(
                                "property `{}` is write-only and cannot be read",
                                property.name
                            ),
                            property.span,
                        ),
                    }
                } else {
                    found.summary.ty
                };
                let ty = if can_write {
                    found.sig.write_ty.unwrap_or(found.summary.ty)
                } else {
                    TypeId::ERROR
                };
                self.record_expr(expr, ty);
                Lvalue {
                    ty,
                    read,
                    mutable: found.sig.write_ty.is_some() || readonly_constructor_write,
                }
            }
            ExprKind::Index {
                object,
                index,
                optional,
            } => {
                let object_ty = self.synth_expr(object);
                if *optional {
                    self.synth_expr(index);
                    self.error(
                        "E3046",
                        "optional-chain index access is not writable",
                        expr.span,
                    );
                    return Lvalue::new(TypeId::ERROR, false);
                }
                if object_ty == TypeId::ERROR || object_ty == TypeId::UNKNOWN {
                    self.synth_expr(index);
                    self.record_expr(expr, object_ty);
                    return Lvalue::new(object_ty, false);
                }
                if let Some(element) = self.array_element_of(object_ty) {
                    let is_readonly = matches!(
                        self.arena().get(object_ty),
                        Type::Nominal { symbol, .. } if self.well_known().is_readonly_array(*symbol)
                    );
                    let int_ty = self.int_type();
                    self.check_expr(index, Some(int_ty));
                    self.record_expr(expr, element);
                    return Lvalue::new(element, !is_readonly);
                }
                if self.is_string_like(object_ty) {
                    let int_ty = self.int_type();
                    self.check_expr(index, Some(int_ty));
                    let string_ty = self.string_type();
                    self.record_expr(expr, string_ty);
                    return Lvalue::new(string_ty, false);
                }
                match self.arena().get(object_ty).clone() {
                    Type::Tuple {
                        is_readonly,
                        elements,
                    } => {
                        let int_ty = self.int_type();
                        self.check_expr(index, Some(int_ty));
                        let ty = match const_int_of_expr(index) {
                            Some(value) => self.tuple_index_type(&elements, value, expr.span),
                            None => {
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
                        };
                        self.record_expr(expr, ty);
                        Lvalue::new(ty, !is_readonly)
                    }
                    _ => {
                        let index_ty = self.synth_expr(index);
                        let Some(protocol) = self.protocols.get("IndexReadable") else {
                            self.error("E3043", "type is not indexable", expr.span);
                            return Lvalue::new(TypeId::ERROR, false);
                        };
                        let Some(args) = self.find_protocol_implementation(object_ty, protocol)
                        else {
                            let display = self.display(object_ty);
                            self.error(
                                "E3043",
                                format!("type `{display}` does not implement `IndexReadable`"),
                                expr.span,
                            );
                            return Lvalue::new(TypeId::ERROR, false);
                        };
                        let ty = self.dispatch_protocol(
                            expr,
                            protocol,
                            "get",
                            object_ty,
                            args,
                            &[index_ty],
                        );
                        let writable =
                            self.protocols.get("IndexWritable").is_some_and(|writable| {
                                self.find_protocol_implementation(object_ty, writable)
                                    .is_some()
                            });
                        Lvalue::new(ty, writable)
                    }
                }
            }
            ExprKind::Array(elements) => {
                let mut element_types = Vec::new();
                for element in elements.iter().flatten() {
                    let lvalue = self.check_lvalue_access(&element.expr, needs_read);
                    if !lvalue.mutable && lvalue.ty != TypeId::ERROR {
                        let display = self.display(lvalue.ty);
                        self.error(
                            "E3046",
                            format!("cannot assign to immutable value of type `{display}`"),
                            element.expr.span,
                        );
                    }
                    let element_ty = if element.is_spread {
                        self.arena().array_element(lvalue.ty).unwrap_or(lvalue.ty)
                    } else {
                        lvalue.ty
                    };
                    element_types.push(element_ty);
                }
                let element_ty = if element_types.is_empty() {
                    TypeId::UNKNOWN
                } else {
                    self.arena_mut().union(&element_types)
                };
                let ty = self.arena_mut().array(element_ty, false);
                self.record_expr(expr, ty);
                Lvalue::new(ty, true)
            }
            _ => {
                let ty = self.synth_expr(expr);
                Lvalue::new(ty, false)
            }
        }
    }
}
