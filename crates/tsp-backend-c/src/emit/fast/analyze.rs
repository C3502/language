//! Eligibility analysis and scalar type constraints for fast functions.
//!
//! A fast function has a raw C ABI and contains no heap-object, global,
//! closure, or exception operations.  The candidates are solved with the same
//! scalar lattice the standalone backend uses.

use std::collections::{HashMap, HashSet};

use tsp_ir::{
    CoreBinaryOp, CoreConst, CoreExpr, CoreExprKind, CoreFunction, CoreProgram, CoreStmt,
    CoreUnaryOp, FuncId, LocalId,
};
use tsp_sema::ty::TypeId;

use super::super::scalar::{collect_locals_function, LocalsMode, ScalarKind};
use super::super::FuncRole;

/// Raw scalar values carried by a fast function.
///
/// This is the shared scalar lattice; the fast backend adds the `TspValue`
/// boxing and argument-unboxing helpers below.
pub(crate) type FastKind = ScalarKind;

impl ScalarKind {
    /// Converts a `TspValue` argument into the native scalar representation.
    pub(crate) fn unbox(self, value: &str) -> Option<String> {
        match self {
            Self::Int => Some(format!("tsp_fast_arg_int({value})")),
            Self::Float => Some(format!("tsp_fast_arg_float({value})")),
            Self::Bool => Some(format!("tsp_fast_arg_bool({value})")),
            Self::String | Self::Undefined | Self::Void => None,
        }
    }

    /// Boxes a native scalar result back into a `TspValue`.
    pub(crate) fn boxed(self, expression: &str) -> Option<String> {
        match self {
            Self::Int => Some(format!("tsp_int({expression})")),
            Self::Float => Some(format!("tsp_float({expression})")),
            Self::Bool => Some(format!("tsp_bool({expression})")),
            Self::String | Self::Undefined | Self::Void => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct FastSignature {
    pub(crate) params: Vec<FastKind>,
    pub(crate) result: FastKind,
}

#[derive(Clone, Debug)]
pub(crate) struct FastFunction {
    pub(crate) name: String,
    pub(crate) signature: FastSignature,
    pub(crate) local_types: HashMap<LocalId, FastKind>,
    pub(crate) expression_types: HashMap<TypeId, FastKind>,
}

pub(crate) fn analyse(program: &CoreProgram) -> HashMap<FuncId, FastFunction> {
    let mut candidates = HashSet::new();
    let mut class_members = HashSet::new();
    for class in &program.classes {
        class_members.extend(class.constructors.iter().copied());
        class_members.extend(class.methods.iter().map(|method| method.func));
        class_members.extend(class.default_methods.iter().map(|method| method.func));
    }

    for function in &program.functions {
        if function.is_macro
            || function.is_async
            || function.is_generator
            || !function.captures.is_empty()
            || function.lexical_receiver.is_some()
            || function.calls_super
            || class_members.contains(&function.id)
            || !matches!(role_of(program, function.id), Some(FuncRole::Plain))
            || function
                .params
                .iter()
                .any(|param| param.is_optional || param.is_rest || param.default.is_some())
        {
            continue;
        }
        if function_shape_is_scalar(function) {
            candidates.insert(function.id);
        }
    }

    // Calls form a graph; remove functions whose callees are not themselves
    // eligible.  The loop also handles self/mutual recursion.
    loop {
        let mut changed = false;
        let current = candidates.clone();
        for id in &current {
            let Some(function) = program.function(*id) else {
                candidates.remove(id);
                changed = true;
                continue;
            };
            let mut valid = true;
            for_each_call(function, |callee| {
                if !current.contains(&callee) {
                    valid = false;
                }
            });
            if !valid {
                candidates.remove(id);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    if candidates.is_empty() {
        return HashMap::new();
    }

    let mut constraints = FastConstraints::new();
    for &id in &candidates {
        let Some(function) = program.function(id) else {
            return HashMap::new();
        };
        let mut locals = function
            .params
            .iter()
            .map(|param| (param.local, param.ty))
            .collect::<HashMap<_, _>>();
        if collect_locals_function(function, &mut locals, LocalsMode::Fast).is_err() {
            return HashMap::new();
        }
        if constraints
            .solve_function(function, &locals, program, &candidates)
            .is_err()
        {
            return HashMap::new();
        }
    }

    let mut result = HashMap::new();
    for &id in &candidates {
        let Some(function) = program.function(id) else {
            return HashMap::new();
        };
        let params = match function
            .params
            .iter()
            .map(|param| constraints.kind(param.ty))
            .collect::<Option<Vec<_>>>()
        {
            Some(params) if params.iter().all(|kind| kind.is_value()) => params,
            _ => return HashMap::new(),
        };
        let result_kind = match constraints.kind(function.return_type) {
            Some(kind) => kind,
            None => return HashMap::new(),
        };
        let mut local_types = HashMap::new();
        let mut locals = function
            .params
            .iter()
            .map(|param| (param.local, param.ty))
            .collect::<HashMap<_, _>>();
        if collect_locals_function(function, &mut locals, LocalsMode::Fast).is_err() {
            return HashMap::new();
        }
        for (local, ty) in &locals {
            let Some(kind) = constraints.kind(*ty) else {
                return HashMap::new();
            };
            if !kind.is_value() {
                return HashMap::new();
            }
            local_types.insert(*local, kind);
        }
        result.insert(
            id,
            FastFunction {
                name: format!(
                    "tsp_fast_fn_{}_{}",
                    id.0,
                    super::super::c_ident(&function.mangled_name)
                ),
                signature: FastSignature {
                    params,
                    result: result_kind,
                },
                local_types,
                expression_types: constraints.fixed_for_function(function),
            },
        );
    }
    result
}

fn role_of(program: &CoreProgram, function: FuncId) -> Option<FuncRole> {
    for class in &program.classes {
        if class.constructors.contains(&function) {
            return Some(FuncRole::Constructor(class.id));
        }
        if class.methods.iter().any(|method| method.func == function) {
            let method = class
                .methods
                .iter()
                .find(|method| method.func == function)?;
            return Some(if method.is_static {
                FuncRole::StaticMethod(class.id)
            } else {
                FuncRole::Method(class.id)
            });
        }
    }
    program
        .functions
        .iter()
        .find(|item| item.id == function)
        .map(|_| FuncRole::Plain)
}

fn function_shape_is_scalar(function: &CoreFunction) -> bool {
    function.body.iter().all(stmt_shape_is_scalar)
}

fn stmt_shape_is_scalar(stmt: &CoreStmt) -> bool {
    match stmt {
        CoreStmt::Let { init, .. } => init.as_ref().is_some_and(expr_shape_is_scalar),
        CoreStmt::Assign { target, value } => {
            matches!(target, tsp_ir::CoreTarget::Local(_)) && expr_shape_is_scalar(value)
        }
        CoreStmt::Expr(expr) => expr_shape_is_scalar(expr),
        CoreStmt::Block(stmts) => stmts.iter().all(stmt_shape_is_scalar),
        CoreStmt::If {
            cond,
            then_branch,
            else_branch,
        } => {
            expr_shape_is_scalar(cond)
                && then_branch.iter().all(stmt_shape_is_scalar)
                && else_branch.iter().all(stmt_shape_is_scalar)
        }
        CoreStmt::Loop {
            cond, body, step, ..
        } => {
            cond.as_ref().is_none_or(expr_shape_is_scalar)
                && body.iter().all(stmt_shape_is_scalar)
                && step.iter().all(stmt_shape_is_scalar)
        }
        CoreStmt::Break(_) | CoreStmt::Continue(_) | CoreStmt::Trap { .. } => true,
        CoreStmt::Return(value) => value.as_ref().is_none_or(expr_shape_is_scalar),
        CoreStmt::Try { .. } | CoreStmt::Throw(_) => false,
    }
}

fn expr_shape_is_scalar(expr: &CoreExpr) -> bool {
    match &expr.kind {
        CoreExprKind::Const(value) => matches!(
            value,
            CoreConst::Int(_) | CoreConst::Float(_) | CoreConst::Bool(_)
        ),
        CoreExprKind::Local(_) => true,
        CoreExprKind::Unary { operand, .. } => expr_shape_is_scalar(operand),
        CoreExprKind::Binary { left, right, .. } => {
            expr_shape_is_scalar(left) && expr_shape_is_scalar(right)
        }
        CoreExprKind::Call { callee, args } => {
            matches!(callee.kind, CoreExprKind::FuncRef(_))
                && args.iter().all(|arg| {
                    !matches!(arg.kind, CoreExprKind::Spread { .. }) && expr_shape_is_scalar(arg)
                })
        }
        CoreExprKind::Conditional {
            cond,
            then_expr,
            else_expr,
        } => {
            expr_shape_is_scalar(cond)
                && expr_shape_is_scalar(then_expr)
                && expr_shape_is_scalar(else_expr)
        }
        CoreExprKind::BlockExpr { stmts, tail } => {
            stmts.iter().all(stmt_shape_is_scalar) && expr_shape_is_scalar(tail)
        }
        _ => false,
    }
}

fn for_each_call(function: &CoreFunction, mut visit: impl FnMut(FuncId)) {
    fn expr(value: &CoreExpr, visit: &mut impl FnMut(FuncId)) {
        match &value.kind {
            CoreExprKind::Call { callee, args } => {
                if let CoreExprKind::FuncRef(id) = callee.kind {
                    visit(id);
                }
                for arg in args {
                    expr(arg, visit);
                }
            }
            CoreExprKind::Unary { operand, .. } => expr(operand, visit),
            CoreExprKind::Binary { left, right, .. } => {
                expr(left, visit);
                expr(right, visit);
            }
            CoreExprKind::Conditional {
                cond,
                then_expr,
                else_expr,
            } => {
                expr(cond, visit);
                expr(then_expr, visit);
                expr(else_expr, visit);
            }
            CoreExprKind::BlockExpr { stmts, tail } => {
                for stmt in stmts {
                    stmt_calls(stmt, visit);
                }
                expr(tail, visit);
            }
            _ => {}
        }
    }
    fn stmt_calls(stmt: &CoreStmt, visit: &mut impl FnMut(FuncId)) {
        match stmt {
            CoreStmt::Let { init, .. } => {
                if let Some(init) = init {
                    expr(init, visit);
                }
            }
            CoreStmt::Assign { value, .. } | CoreStmt::Throw(value) => expr(value, visit),
            CoreStmt::Expr(value) => expr(value, visit),
            CoreStmt::Block(stmts) => {
                for stmt in stmts {
                    stmt_calls(stmt, visit);
                }
            }
            CoreStmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                expr(cond, visit);
                for stmt in then_branch.iter().chain(else_branch) {
                    stmt_calls(stmt, visit);
                }
            }
            CoreStmt::Loop {
                cond, body, step, ..
            } => {
                if let Some(cond) = cond {
                    expr(cond, visit);
                }
                for stmt in body.iter().chain(step) {
                    stmt_calls(stmt, visit);
                }
            }
            CoreStmt::Return(value) => {
                if let Some(value) = value {
                    expr(value, visit);
                }
            }
            CoreStmt::Try {
                body,
                catch_body,
                finally_body,
                ..
            } => {
                for stmt in body.iter().chain(catch_body).chain(finally_body) {
                    stmt_calls(stmt, visit);
                }
            }
            CoreStmt::Break(_) | CoreStmt::Continue(_) | CoreStmt::Trap { .. } => {}
        }
    }
    for stmt in &function.body {
        stmt_calls(stmt, &mut visit);
    }
}

#[derive(Default)]
struct FastConstraints {
    parent: HashMap<TypeId, TypeId>,
    fixed: HashMap<TypeId, FastKind>,
}

impl FastConstraints {
    fn new() -> Self {
        let mut result = Self::default();
        result.fixed.insert(TypeId::VOID, FastKind::Void);
        result
    }

    fn find(&mut self, ty: TypeId) -> TypeId {
        let parent = *self.parent.entry(ty).or_insert(ty);
        if parent == ty {
            ty
        } else {
            let root = self.find(parent);
            self.parent.insert(ty, root);
            root
        }
    }

    fn fix(&mut self, ty: TypeId, kind: FastKind) -> Result<(), ()> {
        let root = self.find(ty);
        if let Some(existing) = self.fixed.get(&root) {
            return (*existing == kind).then_some(()).ok_or(());
        }
        self.fixed.insert(root, kind);
        Ok(())
    }

    fn unify(&mut self, left: TypeId, right: TypeId) -> Result<(), ()> {
        let left = self.find(left);
        let right = self.find(right);
        if left == right {
            return Ok(());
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
        Ok(())
    }

    fn kind(&mut self, ty: TypeId) -> Option<FastKind> {
        let root = self.find(ty);
        self.fixed.get(&root).copied()
    }

    fn fixed_for_function(&mut self, function: &CoreFunction) -> HashMap<TypeId, FastKind> {
        let _ = self;
        let mut types = self.parent.keys().copied().collect::<Vec<_>>();
        types.push(function.return_type);
        types.extend(function.params.iter().map(|param| param.ty));
        types
            .into_iter()
            .filter_map(|ty| self.kind(ty).map(|kind| (ty, kind)))
            .collect()
    }

    fn solve_function(
        &mut self,
        function: &CoreFunction,
        locals: &HashMap<LocalId, TypeId>,
        program: &CoreProgram,
        candidates: &HashSet<FuncId>,
    ) -> Result<(), ()> {
        for stmt in &function.body {
            self.constrain_stmt(
                stmt,
                locals,
                Some(function.return_type),
                program,
                candidates,
            )?;
        }
        Ok(())
    }

    fn constrain_stmt(
        &mut self,
        stmt: &CoreStmt,
        locals: &HashMap<LocalId, TypeId>,
        return_type: Option<TypeId>,
        program: &CoreProgram,
        candidates: &HashSet<FuncId>,
    ) -> Result<(), ()> {
        match stmt {
            CoreStmt::Let {
                local, init, ty, ..
            } => {
                let init = init.as_ref().ok_or(())?;
                self.constrain_expr(init, locals, program, candidates)?;
                let declared = *locals.get(local).ok_or(())?;
                self.unify(*ty, init.ty)?;
                self.unify(declared, *ty)
            }
            CoreStmt::Assign { target, value } => {
                self.constrain_expr(value, locals, program, candidates)?;
                let tsp_ir::CoreTarget::Local(local) = target else {
                    return Err(());
                };
                let ty = *locals.get(local).ok_or(())?;
                self.unify(ty, value.ty)
            }
            CoreStmt::Expr(expr) => self.constrain_expr(expr, locals, program, candidates),
            CoreStmt::Block(stmts) => {
                for stmt in stmts {
                    self.constrain_stmt(stmt, locals, return_type, program, candidates)?;
                }
                Ok(())
            }
            CoreStmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                self.constrain_expr(cond, locals, program, candidates)?;
                for stmt in then_branch.iter().chain(else_branch) {
                    self.constrain_stmt(stmt, locals, return_type, program, candidates)?;
                }
                Ok(())
            }
            CoreStmt::Loop {
                cond, body, step, ..
            } => {
                if let Some(cond) = cond {
                    self.constrain_expr(cond, locals, program, candidates)?;
                }
                for stmt in body.iter().chain(step) {
                    self.constrain_stmt(stmt, locals, return_type, program, candidates)?;
                }
                Ok(())
            }
            CoreStmt::Break(_) | CoreStmt::Continue(_) | CoreStmt::Trap { .. } => Ok(()),
            CoreStmt::Return(value) => {
                let result = return_type.ok_or(())?;
                match value {
                    Some(value) => {
                        self.constrain_expr(value, locals, program, candidates)?;
                        self.unify(result, value.ty)
                    }
                    None => self.fix(result, FastKind::Void),
                }
            }
            CoreStmt::Try { .. } | CoreStmt::Throw(_) => Err(()),
        }
    }

    fn constrain_expr(
        &mut self,
        expr: &CoreExpr,
        locals: &HashMap<LocalId, TypeId>,
        program: &CoreProgram,
        candidates: &HashSet<FuncId>,
    ) -> Result<(), ()> {
        match &expr.kind {
            CoreExprKind::Const(value) => {
                let kind = match value {
                    CoreConst::Int(_) => FastKind::Int,
                    CoreConst::Float(_) => FastKind::Float,
                    CoreConst::Bool(_) => FastKind::Bool,
                    _ => return Err(()),
                };
                self.fix(expr.ty, kind)
            }
            CoreExprKind::Local(local) => {
                let ty = *locals.get(local).ok_or(())?;
                self.unify(expr.ty, ty)
            }
            CoreExprKind::Unary { op, operand } => {
                self.constrain_expr(operand, locals, program, candidates)?;
                match op {
                    CoreUnaryOp::IntNeg | CoreUnaryOp::IntBitNot => {
                        self.fix(expr.ty, FastKind::Int)?;
                        self.fix(operand.ty, FastKind::Int)
                    }
                    CoreUnaryOp::FloatNeg => {
                        self.fix(expr.ty, FastKind::Float)?;
                        self.fix(operand.ty, FastKind::Float)
                    }
                    CoreUnaryOp::BoolNot => self.fix(expr.ty, FastKind::Bool),
                }
            }
            CoreExprKind::Binary { op, left, right } => {
                self.constrain_expr(left, locals, program, candidates)?;
                self.constrain_expr(right, locals, program, candidates)?;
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
                        self.fix(expr.ty, FastKind::Int)?;
                        self.fix(left.ty, FastKind::Int)?;
                        self.fix(right.ty, FastKind::Int)
                    }
                    CoreBinaryOp::FloatAdd
                    | CoreBinaryOp::FloatSub
                    | CoreBinaryOp::FloatMul
                    | CoreBinaryOp::FloatDiv
                    | CoreBinaryOp::FloatRem
                    | CoreBinaryOp::FloatPow => {
                        self.fix(expr.ty, FastKind::Float)?;
                        self.fix(left.ty, FastKind::Float)?;
                        self.fix(right.ty, FastKind::Float)
                    }
                    CoreBinaryOp::Eq
                    | CoreBinaryOp::Ne
                    | CoreBinaryOp::LogicalAnd
                    | CoreBinaryOp::LogicalOr => {
                        self.fix(expr.ty, FastKind::Bool)?;
                        if matches!(op, CoreBinaryOp::Eq | CoreBinaryOp::Ne) {
                            self.unify(left.ty, right.ty)
                        } else {
                            Ok(())
                        }
                    }
                    CoreBinaryOp::Lt | CoreBinaryOp::Le | CoreBinaryOp::Gt | CoreBinaryOp::Ge => {
                        self.fix(expr.ty, FastKind::Bool)?;
                        self.unify(left.ty, right.ty)
                    }
                    CoreBinaryOp::StringConcat | CoreBinaryOp::NullishCoalesce => Err(()),
                }
            }
            CoreExprKind::Call { callee, args } => {
                let CoreExprKind::FuncRef(function_id) = callee.kind else {
                    return Err(());
                };
                if !candidates.contains(&function_id) {
                    return Err(());
                }
                let function = program.function(function_id).ok_or(())?;
                if function.params.len() != args.len() {
                    return Err(());
                }
                for (arg, param) in args.iter().zip(&function.params) {
                    self.constrain_expr(arg, locals, program, candidates)?;
                    self.unify(arg.ty, param.ty)?;
                }
                self.unify(expr.ty, function.return_type)
            }
            CoreExprKind::Conditional {
                cond,
                then_expr,
                else_expr,
            } => {
                self.constrain_expr(cond, locals, program, candidates)?;
                self.constrain_expr(then_expr, locals, program, candidates)?;
                self.constrain_expr(else_expr, locals, program, candidates)?;
                self.unify(expr.ty, then_expr.ty)?;
                self.unify(then_expr.ty, else_expr.ty)
            }
            CoreExprKind::BlockExpr { stmts, tail } => {
                for stmt in stmts {
                    self.constrain_stmt(stmt, locals, None, program, candidates)?;
                }
                self.constrain_expr(tail, locals, program, candidates)?;
                self.unify(expr.ty, tail.ty)
            }
            _ => Err(()),
        }
    }
}
