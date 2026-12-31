//! Shared body state for standalone function emission.

pub(crate) mod expr;
pub(crate) mod stmt;

use std::collections::{HashMap, HashSet};

use tsp_ir::{
    ClassId, CoreBinaryOp, CoreConst, CoreExpr, CoreExprKind, CoreProgram, CoreUnaryOp, LocalId,
    LoopId,
};

use super::emit_c::c_return_type;
use super::types::{Signature, Solution, ValueKind};

struct LoopEmit {
    pub(crate) id: LoopId,
    pub(crate) break_label: String,
    pub(crate) continue_label: String,
    pub(crate) break_used: bool,
    pub(crate) continue_used: bool,
}

pub(crate) struct BodyEmitter<'a> {
    pub(crate) solution: &'a Solution,
    pub(crate) program: &'a CoreProgram,
    locals: HashMap<LocalId, ValueKind>,
    current_class: Option<ClassId>,
    out: String,
    temps: Vec<ValueKind>,
    pub(crate) uses_math: bool,
    return_kind: ValueKind,
    is_constructor: bool,
    indent: usize,
    loops: Vec<LoopEmit>,
    loop_counter: u32,
}

impl<'a> BodyEmitter<'a> {
    pub(crate) fn new(
        solution: &'a Solution,
        program: &'a CoreProgram,
        locals: HashMap<LocalId, ValueKind>,
        return_kind: ValueKind,
        current_class: Option<ClassId>,
        is_constructor: bool,
    ) -> Self {
        Self {
            solution,
            program,
            locals,
            return_kind,
            current_class,
            is_constructor,
            out: String::new(),
            indent: 1,
            temps: Vec::new(),
            loops: Vec::new(),
            loop_counter: 0,
            uses_math: false,
        }
    }

    pub(crate) fn line(&mut self, text: &str) {
        for _ in 0..self.indent {
            self.out.push_str("  ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    pub(crate) fn alloc_temp(&mut self, kind: ValueKind) -> Option<String> {
        let index = self.temps.len();
        self.temps.push(kind);
        Some(format!("t{index}"))
    }

    pub(crate) fn finish_function(
        self,
        name: &str,
        params: &[tsp_ir::CoreParam],
        signature: &Signature,
        has_self: bool,
    ) -> Option<String> {
        let mut parameter_text = params
            .iter()
            .zip(&signature.params)
            .map(|(param, kind)| Some(format!("{} v{}", kind.c_type()?, param.local.0)))
            .collect::<Option<Vec<_>>>()?
            .join(", ");
        if has_self {
            let class = self.current_class?;
            let self_parameter = format!("TspClass_{} *self", class.0);
            parameter_text = if parameter_text.is_empty() {
                self_parameter
            } else {
                format!("{self_parameter}, {parameter_text}")
            };
        } else if parameter_text.is_empty() {
            parameter_text = "void".to_string();
        }
        self.finish_common(name, signature, &parameter_text, params, has_self)
    }

    pub(crate) fn finish_constructor(
        self,
        name: &str,
        params: &[tsp_ir::CoreParam],
    ) -> Option<String> {
        let class = self.current_class?;
        let parameter_text = params
            .iter()
            .map(|param| {
                let kind = *self.locals.get(&param.local)?;
                Some(format!("{} v{}", kind.c_type()?, param.local.0))
            })
            .collect::<Option<Vec<_>>>()?
            .join(", ");
        let signature = Signature {
            params: params
                .iter()
                .map(|param| self.locals.get(&param.local).copied())
                .collect::<Option<Vec<_>>>()?,
            result: ValueKind::Class(class),
        };
        let parameters = if parameter_text.is_empty() {
            "void".to_string()
        } else {
            parameter_text
        };
        self.finish_common(name, &signature, &parameters, params, false)
    }

    pub(crate) fn finish_common(
        self,
        name: &str,
        signature: &Signature,
        parameters: &str,
        params: &[tsp_ir::CoreParam],
        has_self: bool,
    ) -> Option<String> {
        let parameter_ids = params
            .iter()
            .map(|param| param.local)
            .collect::<HashSet<_>>();
        let mut locals = self
            .locals
            .iter()
            .filter(|(local, _)| !parameter_ids.contains(local))
            .map(|(local, kind)| (*local, *kind))
            .collect::<Vec<_>>();
        locals.sort_by_key(|(local, _)| local.0);
        let mut code = format!(
            "static {} {name}({parameters}) {{\n",
            c_return_type(signature.result)?
        );
        for param in params {
            code.push_str(&format!("  (void)v{};\n", param.local.0));
        }
        for (local, kind) in locals {
            code.push_str(&format!(
                "  {} v{} = {};\n  (void)v{};\n",
                kind.c_type()?,
                local.0,
                kind.zero()?,
                local.0
            ));
        }
        for (index, kind) in self.temps.iter().copied().enumerate() {
            code.push_str(&format!(
                "  {} t{index} = {};\n  (void)t{index};\n",
                kind.c_type()?,
                kind.zero()?
            ));
        }
        if has_self {
            code.push_str("  (void)self;\n");
        }
        code.push_str(&self.out);
        code.push_str("}\n");
        Some(code)
    }

    pub(crate) fn expr_kind(&self, expr: &CoreExpr) -> Option<ValueKind> {
        match &expr.kind {
            CoreExprKind::Const(value) => match value {
                CoreConst::Int(_) => Some(ValueKind::Int),
                CoreConst::Float(_) => Some(ValueKind::Float),
                CoreConst::Bool(_) => Some(ValueKind::Bool),
                CoreConst::String(_) => Some(ValueKind::String),
                CoreConst::Undefined => Some(ValueKind::Undefined),
                CoreConst::Null | CoreConst::RegExp { .. } => None,
            },
            CoreExprKind::Local(local) => self.locals.get(local).copied(),
            CoreExprKind::Global(global) => self.solution.globals.get(global).copied(),
            CoreExprKind::This => self.current_class.map(ValueKind::Class),
            CoreExprKind::Unary { op, .. } => Some(match op {
                CoreUnaryOp::IntNeg | CoreUnaryOp::IntBitNot => ValueKind::Int,
                CoreUnaryOp::FloatNeg => ValueKind::Float,
                CoreUnaryOp::BoolNot => ValueKind::Bool,
            }),
            CoreExprKind::Binary { op, .. } => Some(match op {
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
                | CoreBinaryOp::IntUshr => ValueKind::Int,
                CoreBinaryOp::FloatAdd
                | CoreBinaryOp::FloatSub
                | CoreBinaryOp::FloatMul
                | CoreBinaryOp::FloatDiv
                | CoreBinaryOp::FloatRem
                | CoreBinaryOp::FloatPow => ValueKind::Float,
                CoreBinaryOp::Eq
                | CoreBinaryOp::Ne
                | CoreBinaryOp::Lt
                | CoreBinaryOp::Le
                | CoreBinaryOp::Gt
                | CoreBinaryOp::Ge
                | CoreBinaryOp::LogicalAnd
                | CoreBinaryOp::LogicalOr => ValueKind::Bool,
                CoreBinaryOp::StringConcat | CoreBinaryOp::NullishCoalesce => return None,
            }),
            CoreExprKind::Call { callee, .. } => {
                let CoreExprKind::FuncRef(function) = callee.kind else {
                    return None;
                };
                self.solution
                    .signatures
                    .get(&function)
                    .map(|signature| signature.result)
            }
            CoreExprKind::CallMethod { method, .. } if method == "pop" => None,
            CoreExprKind::CallMethod { .. }
            | CoreExprKind::New { .. }
            | CoreExprKind::MakeArray(_)
            | CoreExprKind::MemberGet { .. }
            | CoreExprKind::IndexGet { .. } => self.solution.types.get(&expr.ty).copied(),
            CoreExprKind::Conditional {
                then_expr,
                else_expr,
                ..
            } => {
                let left = self.expr_kind(then_expr)?;
                let right = self.expr_kind(else_expr)?;
                (left == right).then_some(left)
            }
            CoreExprKind::BlockExpr { tail, .. } => self.expr_kind(tail),
            _ => None,
        }
    }
}
