//! Assignment, update, and lvalue checking.

use super::const_int_of_expr;

use tsp_syntax::ast::{AssignOp, Expr, ExprKind, UpdateOp, VariableKind};

use super::super::TypeChecker;
use crate::symbol::SymbolKind;
use crate::ty::arena::{Type, TypeId};

pub(crate) struct Lvalue {
    pub(crate) ty: TypeId,
    pub(crate) mutable: bool,
}

impl<'a> TypeChecker<'a> {
    pub(super) fn check_update(&mut self, expr: &Expr, op: UpdateOp, operand: &Expr) -> TypeId {
        let lvalue = self.check_lvalue(operand);
        if !lvalue.mutable && lvalue.ty != TypeId::ERROR {
            let display = self.display(lvalue.ty);
            self.error(
                "E3046",
                format!("cannot update immutable value of type `{display}`"),
                operand.span,
            );
        }
        let result = self.check_update_op(expr, op, lvalue.ty);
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
        let lvalue = self.check_lvalue(left);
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
        let result = self.check_compound_assign(expr, op, lvalue.ty, right);
        self.invalidate_lvalue(left);
        result
    }

    fn invalidate_lvalue(&mut self, expr: &Expr) {
        if let Some(symbol) = self.narrowable_symbol(expr) {
            self.clear_narrowed(symbol);
        }
    }

    fn mark_initialized(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Paren(inner) => self.mark_initialized(inner),
            ExprKind::Ident(ident) => self.set_local_initialized(&ident.name, true),
            _ => {}
        }
    }

    /// Checks an assignment target and returns its type and writability.
    pub(crate) fn check_lvalue(&mut self, expr: &Expr) -> Lvalue {
        match &expr.kind {
            ExprKind::Paren(inner) => self.check_lvalue(inner),
            ExprKind::Ident(ident) => {
                let symbol = self.resolve_ident_symbol(expr.id, ident);
                if let Some(symbol) = symbol {
                    if let Some(binding) = self.local_by_symbol(symbol) {
                        self.record_expr(expr, binding.ty);
                        return Lvalue {
                            ty: binding.ty,
                            mutable: binding.mutable,
                        };
                    }
                }
                if let Some(binding) = self.lookup_local(&ident.name) {
                    self.record_expr(expr, binding.ty);
                    return Lvalue {
                        ty: binding.ty,
                        mutable: binding.mutable,
                    };
                }
                let Some(symbol) = symbol else {
                    self.record_expr(expr, TypeId::UNKNOWN);
                    return Lvalue {
                        ty: TypeId::UNKNOWN,
                        mutable: false,
                    };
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
                    return Lvalue {
                        ty: error_ty,
                        mutable: false,
                    };
                }
                Lvalue { ty, mutable }
            }
            ExprKind::Member {
                object,
                property,
                optional: _,
            } => {
                let object_ty = self.synth_expr(object);
                if object_ty == TypeId::ERROR || object_ty == TypeId::UNKNOWN {
                    self.record_expr(expr, object_ty);
                    return Lvalue {
                        ty: object_ty,
                        mutable: false,
                    };
                }
                let static_access = matches!(
                    self.arena().get(object_ty),
                    Type::ConstructorOf(_) | Type::Namespace(_)
                );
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
                    return Lvalue {
                        ty: TypeId::ERROR,
                        mutable: false,
                    };
                };
                let _ = self.check_member_access(
                    found.owner,
                    found.sig.write_access,
                    property.span,
                    Some(object_ty),
                );
                let ty = found.sig.write_ty.unwrap_or(found.ty);
                self.record_expr(expr, ty);
                Lvalue {
                    ty,
                    mutable: found.sig.write_ty.is_some(),
                }
            }
            ExprKind::Index { object, index, .. } => {
                let object_ty = self.synth_expr(object);
                if object_ty == TypeId::ERROR || object_ty == TypeId::UNKNOWN {
                    self.synth_expr(index);
                    self.record_expr(expr, object_ty);
                    return Lvalue {
                        ty: object_ty,
                        mutable: false,
                    };
                }
                if let Some(element) = self.array_element_of(object_ty) {
                    let is_readonly = matches!(
                        self.arena().get(object_ty),
                        Type::Nominal { symbol, .. } if self.well_known().is_readonly_array(*symbol)
                    );
                    let int_ty = self.int_type();
                    self.check_expr(index, Some(int_ty));
                    self.record_expr(expr, element);
                    return Lvalue {
                        ty: element,
                        mutable: !is_readonly,
                    };
                }
                if self.is_string_like(object_ty) {
                    let int_ty = self.int_type();
                    self.check_expr(index, Some(int_ty));
                    let string_ty = self.string_type();
                    self.record_expr(expr, string_ty);
                    return Lvalue {
                        ty: string_ty,
                        mutable: false,
                    };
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
                        Lvalue {
                            ty,
                            mutable: !is_readonly,
                        }
                    }
                    _ => {
                        let index_ty = self.synth_expr(index);
                        let Some(protocol) = self.protocols.get("IndexReadable") else {
                            self.error("E3043", "type is not indexable", expr.span);
                            return Lvalue {
                                ty: TypeId::ERROR,
                                mutable: false,
                            };
                        };
                        let Some(args) = self.find_protocol_implementation(object_ty, protocol)
                        else {
                            let display = self.display(object_ty);
                            self.error(
                                "E3043",
                                format!("type `{display}` does not implement `IndexReadable`"),
                                expr.span,
                            );
                            return Lvalue {
                                ty: TypeId::ERROR,
                                mutable: false,
                            };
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
                        Lvalue {
                            ty,
                            mutable: writable,
                        }
                    }
                }
            }
            _ => {
                let ty = self.synth_expr(expr);
                Lvalue { ty, mutable: false }
            }
        }
    }
}
