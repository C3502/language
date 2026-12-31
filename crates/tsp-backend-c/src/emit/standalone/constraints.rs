//! Type constraint solving for the standalone subset.
//!
//! A small union-find over semantic type handles reconstructs the native C
//! representation.  Core IR intentionally does not carry the semantic type
//! arena, so only the categories the standalone emitter needs are recovered.

use std::collections::HashMap;

use tsp_ir::{
    ClassId, CoreBinaryOp, CoreConst, CoreExpr, CoreExprKind, CoreProgram, CoreStmt, CoreTarget,
    CoreUnaryOp, GlobalId, LocalId,
};
use tsp_sema::ty::TypeId;

use super::types::{Owners, ValueKind};

#[derive(Default)]
pub(crate) struct Constraints {
    pub(crate) parent: HashMap<TypeId, TypeId>,
    pub(crate) fixed: HashMap<TypeId, ValueKind>,
    pub(crate) global_types: HashMap<GlobalId, TypeId>,
    pub(crate) member_reads: Vec<MemberRead>,
    pub(crate) member_writes: Vec<MemberWrite>,
    pub(crate) index_reads: Vec<IndexRead>,
    pub(crate) index_writes: Vec<IndexWrite>,
    pub(crate) method_calls: Vec<MethodCallRecord>,
    pub(crate) make_arrays: Vec<MakeArrayRecord>,
}

pub(crate) struct MemberRead {
    pub(crate) object_ty: TypeId,
    pub(crate) member: String,
    pub(crate) result_ty: TypeId,
    pub(crate) resolved: bool,
}

pub(crate) struct MemberWrite {
    pub(crate) object_ty: TypeId,
    pub(crate) member: String,
    pub(crate) value_ty: TypeId,
    pub(crate) resolved: bool,
}

pub(crate) struct IndexRead {
    pub(crate) object_ty: TypeId,
    pub(crate) index_ty: TypeId,
    pub(crate) result_ty: TypeId,
    pub(crate) resolved: bool,
}

pub(crate) struct IndexWrite {
    pub(crate) object_ty: TypeId,
    pub(crate) index_ty: TypeId,
    pub(crate) value_ty: TypeId,
    pub(crate) resolved: bool,
}

pub(crate) struct MethodCallRecord {
    pub(crate) object_ty: TypeId,
    pub(crate) method: String,
    pub(crate) arg_tys: Vec<TypeId>,
    pub(crate) result_ty: TypeId,
    pub(crate) resolved: bool,
}

pub(crate) struct MakeArrayRecord {
    pub(crate) result_ty: TypeId,
    pub(crate) element_ty: Option<TypeId>,
    pub(crate) resolved: bool,
}

impl Constraints {
    pub(crate) fn new() -> Self {
        let mut result = Self::default();
        result.fixed.insert(TypeId::VOID, ValueKind::Void);
        result.fixed.insert(TypeId::UNDEFINED, ValueKind::Undefined);
        result
    }

    pub(crate) fn find(&mut self, ty: TypeId) -> TypeId {
        let parent = *self.parent.entry(ty).or_insert(ty);
        if parent == ty {
            ty
        } else {
            let root = self.find(parent);
            self.parent.insert(ty, root);
            root
        }
    }

    pub(crate) fn fix(&mut self, ty: TypeId, kind: ValueKind) -> Result<bool, ()> {
        let root = self.find(ty);
        if let Some(existing) = self.fixed.get(&root) {
            return if *existing == kind {
                Ok(false)
            } else {
                Err(())
            };
        }
        self.fixed.insert(root, kind);
        Ok(true)
    }

    pub(crate) fn unify(&mut self, left: TypeId, right: TypeId) -> Result<bool, ()> {
        let left = self.find(left);
        let right = self.find(right);
        if left == right {
            return Ok(false);
        }
        let left_kind = self.fixed.get(&left).copied();
        let right_kind = self.fixed.get(&right).copied();
        if let (Some(a), Some(b)) = (left_kind, right_kind) {
            if a != b {
                return Err(());
            }
        }
        self.parent.insert(right, left);
        if left_kind.is_none() {
            if let Some(kind) = right_kind {
                self.fixed.insert(left, kind);
            }
        }
        self.fixed.remove(&right);
        Ok(true)
    }

    pub(crate) fn kind(&mut self, ty: TypeId) -> Option<ValueKind> {
        let root = self.find(ty);
        self.fixed.get(&root).copied()
    }

    pub(crate) fn finish(mut self) -> HashMap<TypeId, ValueKind> {
        let mut keys = self
            .parent
            .keys()
            .chain(self.fixed.keys())
            .copied()
            .collect::<Vec<_>>();
        keys.sort_by_key(|ty| ty.0);
        keys.dedup();
        keys.into_iter()
            .filter_map(|ty| self.kind(ty).map(|kind| (ty, kind)))
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn constrain_stmt(
        &mut self,
        stmt: &CoreStmt,
        locals: &HashMap<LocalId, TypeId>,
        return_type: Option<TypeId>,
        current_class: Option<ClassId>,
        is_constructor: bool,
        program: &CoreProgram,
        owners: &Owners,
    ) -> Result<(), ()> {
        match stmt {
            CoreStmt::Let {
                local, init, ty, ..
            } => {
                let init = init.as_ref().ok_or(())?;
                self.constrain_expr(init, locals, current_class, program, owners)?;
                let declared = *locals.get(local).ok_or(())?;
                let _ = self.unify(*ty, init.ty)?;
                let _ = self.unify(declared, *ty)?;
                Ok(())
            }
            CoreStmt::Assign { target, value } => {
                self.constrain_expr(value, locals, current_class, program, owners)?;
                match target {
                    CoreTarget::Local(local) => {
                        let ty = *locals.get(local).ok_or(())?;
                        let _ = self.unify(ty, value.ty)?;
                    }
                    CoreTarget::Global(global) => {
                        let ty = *self.global_types.get(global).ok_or(())?;
                        let _ = self.unify(ty, value.ty)?;
                    }
                    CoreTarget::Member { object, member } => {
                        self.constrain_expr(object, locals, current_class, program, owners)?;
                        self.member_writes.push(MemberWrite {
                            object_ty: object.ty,
                            member: member.clone(),
                            value_ty: value.ty,
                            resolved: false,
                        });
                    }
                    CoreTarget::Index { object, index } => {
                        self.constrain_expr(object, locals, current_class, program, owners)?;
                        self.constrain_expr(index, locals, current_class, program, owners)?;
                        self.index_writes.push(IndexWrite {
                            object_ty: object.ty,
                            index_ty: index.ty,
                            value_ty: value.ty,
                            resolved: false,
                        });
                    }
                }
                Ok(())
            }
            CoreStmt::Expr(expr) => {
                self.constrain_expr(expr, locals, current_class, program, owners)
            }
            CoreStmt::Block(stmts) => {
                for stmt in stmts {
                    self.constrain_stmt(
                        stmt,
                        locals,
                        return_type,
                        current_class,
                        is_constructor,
                        program,
                        owners,
                    )?;
                }
                Ok(())
            }
            CoreStmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                self.constrain_expr(cond, locals, current_class, program, owners)?;
                for stmt in then_branch.iter().chain(else_branch) {
                    self.constrain_stmt(
                        stmt,
                        locals,
                        return_type,
                        current_class,
                        is_constructor,
                        program,
                        owners,
                    )?;
                }
                Ok(())
            }
            CoreStmt::Loop {
                cond, body, step, ..
            } => {
                if let Some(cond) = cond {
                    self.constrain_expr(cond, locals, current_class, program, owners)?;
                }
                for stmt in body.iter().chain(step) {
                    self.constrain_stmt(
                        stmt,
                        locals,
                        return_type,
                        current_class,
                        is_constructor,
                        program,
                        owners,
                    )?;
                }
                Ok(())
            }
            CoreStmt::Break(_) | CoreStmt::Continue(_) | CoreStmt::Trap { .. } => Ok(()),
            CoreStmt::Return(value) => {
                if is_constructor {
                    if let Some(value) = value {
                        if !matches!(value.kind, CoreExprKind::This) {
                            return Err(());
                        }
                    }
                    return Ok(());
                }
                let result = return_type.ok_or(())?;
                match value {
                    Some(value) => {
                        self.constrain_expr(value, locals, current_class, program, owners)?;
                        let _ = self.unify(result, value.ty)?;
                    }
                    None => {
                        let _ = self.fix(result, ValueKind::Void)?;
                    }
                }
                Ok(())
            }
            CoreStmt::Try { .. } | CoreStmt::Throw(_) => Err(()),
        }
    }

    pub(crate) fn constrain_expr(
        &mut self,
        expr: &CoreExpr,
        locals: &HashMap<LocalId, TypeId>,
        current_class: Option<ClassId>,
        program: &CoreProgram,
        owners: &Owners,
    ) -> Result<(), ()> {
        match &expr.kind {
            CoreExprKind::Const(value) => match value {
                CoreConst::Int(_) => {
                    let _ = self.fix(expr.ty, ValueKind::Int)?;
                }
                CoreConst::Float(_) => {
                    let _ = self.fix(expr.ty, ValueKind::Float)?;
                }
                CoreConst::Bool(_) => {
                    let _ = self.fix(expr.ty, ValueKind::Bool)?;
                }
                CoreConst::String(value) => {
                    if value.as_bytes().contains(&0) {
                        return Err(());
                    }
                    let _ = self.fix(expr.ty, ValueKind::String)?;
                }
                CoreConst::Undefined => {
                    let _ = self.fix(expr.ty, ValueKind::Undefined)?;
                }
                CoreConst::Null | CoreConst::RegExp { .. } => return Err(()),
            },
            CoreExprKind::Local(local) => {
                let ty = *locals.get(local).ok_or(())?;
                let _ = self.unify(expr.ty, ty)?;
            }
            CoreExprKind::Global(global) => {
                let ty = *self.global_types.get(global).ok_or(())?;
                let _ = self.unify(expr.ty, ty)?;
            }
            CoreExprKind::This => {
                let class = current_class.ok_or(())?;
                let _ = self.fix(expr.ty, ValueKind::Class(class))?;
            }
            CoreExprKind::Unary { op, operand } => {
                self.constrain_expr(operand, locals, current_class, program, owners)?;
                match op {
                    CoreUnaryOp::IntNeg | CoreUnaryOp::IntBitNot => {
                        let _ = self.fix(expr.ty, ValueKind::Int)?;
                        let _ = self.fix(operand.ty, ValueKind::Int)?;
                    }
                    CoreUnaryOp::FloatNeg => {
                        let _ = self.fix(expr.ty, ValueKind::Float)?;
                        let _ = self.fix(operand.ty, ValueKind::Float)?;
                    }
                    CoreUnaryOp::BoolNot => {
                        let _ = self.fix(expr.ty, ValueKind::Bool)?;
                    }
                }
            }
            CoreExprKind::Binary { op, left, right } => {
                self.constrain_expr(left, locals, current_class, program, owners)?;
                self.constrain_expr(right, locals, current_class, program, owners)?;
                match op {
                    CoreBinaryOp::IntAdd
                    | CoreBinaryOp::IntSub
                    | CoreBinaryOp::IntMul
                    | CoreBinaryOp::IntDiv
                    | CoreBinaryOp::IntRem
                    | CoreBinaryOp::IntPow
                    | CoreBinaryOp::IntBitAnd
                    | CoreBinaryOp::IntBitOr
                    | CoreBinaryOp::IntBitXor
                    | CoreBinaryOp::IntShl
                    | CoreBinaryOp::IntShr
                    | CoreBinaryOp::IntUshr => {
                        let _ = self.fix(expr.ty, ValueKind::Int)?;
                        let _ = self.fix(left.ty, ValueKind::Int)?;
                        let _ = self.fix(right.ty, ValueKind::Int)?;
                    }
                    CoreBinaryOp::FloatAdd
                    | CoreBinaryOp::FloatSub
                    | CoreBinaryOp::FloatMul
                    | CoreBinaryOp::FloatDiv
                    | CoreBinaryOp::FloatRem
                    | CoreBinaryOp::FloatPow => {
                        let _ = self.fix(expr.ty, ValueKind::Float)?;
                        let _ = self.fix(left.ty, ValueKind::Float)?;
                        let _ = self.fix(right.ty, ValueKind::Float)?;
                    }
                    CoreBinaryOp::Eq
                    | CoreBinaryOp::Ne
                    | CoreBinaryOp::LogicalAnd
                    | CoreBinaryOp::LogicalOr => {
                        let _ = self.fix(expr.ty, ValueKind::Bool)?;
                        if matches!(op, CoreBinaryOp::Eq | CoreBinaryOp::Ne) {
                            let _ = self.unify(left.ty, right.ty)?;
                        }
                    }
                    CoreBinaryOp::Lt | CoreBinaryOp::Le | CoreBinaryOp::Gt | CoreBinaryOp::Ge => {
                        let _ = self.fix(expr.ty, ValueKind::Bool)?;
                        let _ = self.unify(left.ty, right.ty)?;
                    }
                    CoreBinaryOp::StringConcat | CoreBinaryOp::NullishCoalesce => return Err(()),
                }
            }
            CoreExprKind::Call { callee, args } => {
                let CoreExprKind::FuncRef(function_id) = callee.kind else {
                    return Err(());
                };
                if owners.owner.contains_key(&function_id) {
                    return Err(());
                }
                let function = program.function(function_id).ok_or(())?;
                if function.params.len() != args.len() {
                    return Err(());
                }
                for (arg, param) in args.iter().zip(&function.params) {
                    self.constrain_expr(arg, locals, current_class, program, owners)?;
                    let _ = self.unify(arg.ty, param.ty)?;
                }
                let _ = self.unify(expr.ty, function.return_type)?;
            }
            CoreExprKind::CallMethod {
                object,
                method,
                optional,
                args,
            } => {
                if *optional {
                    return Err(());
                }
                if matches!(
                    object.kind,
                    CoreExprKind::StdBuiltin {
                        ref module,
                        ref name
                    } if module == "std/process" && name == "Console"
                ) {
                    if !matches!(method.as_str(), "info" | "warn" | "error") {
                        return Err(());
                    }
                    for arg in args {
                        match &arg.kind {
                            CoreExprKind::Const(CoreConst::String(_)) => {}
                            CoreExprKind::CallMethod {
                                object,
                                method,
                                optional: false,
                                args,
                            } if method == "toString" && args.is_empty() => {
                                self.constrain_expr(
                                    object,
                                    locals,
                                    current_class,
                                    program,
                                    owners,
                                )?;
                            }
                            _ => return Err(()),
                        }
                    }
                    match self.kind(expr.ty) {
                        Some(ValueKind::Void | ValueKind::Undefined) => {}
                        Some(_) => return Err(()),
                        None => {
                            let _ = self.fix(expr.ty, ValueKind::Undefined)?;
                        }
                    }
                    return Ok(());
                }
                self.constrain_expr(object, locals, current_class, program, owners)?;
                let mut arg_tys = Vec::with_capacity(args.len());
                for arg in args {
                    self.constrain_expr(arg, locals, current_class, program, owners)?;
                    arg_tys.push(arg.ty);
                }
                self.method_calls.push(MethodCallRecord {
                    object_ty: object.ty,
                    method: method.clone(),
                    arg_tys,
                    result_ty: expr.ty,
                    resolved: false,
                });
            }
            CoreExprKind::New {
                class, ctor, args, ..
            } => {
                let _ = self.fix(expr.ty, ValueKind::Class(*class))?;
                let class_info = program.class(*class).ok_or(())?;
                if let Some(ctor) = ctor {
                    if !class_info.constructors.contains(ctor)
                        || owners.owner.get(ctor) != Some(class)
                    {
                        return Err(());
                    }
                    let function = program.function(*ctor).ok_or(())?;
                    if function.params.len() != args.len() {
                        return Err(());
                    }
                    for (arg, param) in args.iter().zip(&function.params) {
                        self.constrain_expr(arg, locals, current_class, program, owners)?;
                        let _ = self.unify(arg.ty, param.ty)?;
                    }
                } else if !args.is_empty() {
                    return Err(());
                }
            }
            CoreExprKind::MakeArray(items) => {
                for item in items {
                    self.constrain_expr(item, locals, current_class, program, owners)?;
                    if let Some(first) = items.first() {
                        let _ = self.unify(first.ty, item.ty)?;
                    }
                }
                self.make_arrays.push(MakeArrayRecord {
                    result_ty: expr.ty,
                    element_ty: items.first().map(|item| item.ty),
                    resolved: false,
                });
            }
            CoreExprKind::MemberGet { object, member, .. } => {
                self.constrain_expr(object, locals, current_class, program, owners)?;
                self.member_reads.push(MemberRead {
                    object_ty: object.ty,
                    member: member.clone(),
                    result_ty: expr.ty,
                    resolved: false,
                });
            }
            CoreExprKind::IndexGet { object, index, .. } => {
                self.constrain_expr(object, locals, current_class, program, owners)?;
                self.constrain_expr(index, locals, current_class, program, owners)?;
                self.index_reads.push(IndexRead {
                    object_ty: object.ty,
                    index_ty: index.ty,
                    result_ty: expr.ty,
                    resolved: false,
                });
            }
            CoreExprKind::Conditional {
                cond,
                then_expr,
                else_expr,
            } => {
                self.constrain_expr(cond, locals, current_class, program, owners)?;
                self.constrain_expr(then_expr, locals, current_class, program, owners)?;
                self.constrain_expr(else_expr, locals, current_class, program, owners)?;
                let _ = self.unify(expr.ty, then_expr.ty)?;
                let _ = self.unify(then_expr.ty, else_expr.ty)?;
            }
            CoreExprKind::BlockExpr { stmts, tail } => {
                for stmt in stmts {
                    self.constrain_stmt(stmt, locals, None, current_class, false, program, owners)?;
                }
                self.constrain_expr(tail, locals, current_class, program, owners)?;
                let _ = self.unify(expr.ty, tail.ty)?;
            }
            _ => return Err(()),
        }
        Ok(())
    }
}
