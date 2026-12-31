//! Shared imports for the lowering pass.
//!
//! Input: none; this module only centralizes names used across the lowering
//! submodules so each file can focus on one responsibility.

pub(crate) use std::collections::{HashMap, HashSet};

pub(crate) use tsp_diagnostics::Span;
pub(crate) use tsp_sema::model::MethodKey;
pub(crate) use tsp_sema::module_graph::{LoadedModule, ModuleGraph};
pub(crate) use tsp_sema::symbol::{SymbolId, SymbolKind};
pub(crate) use tsp_sema::ty::{LiteralTypeValue, Type, TypeId};
pub(crate) use tsp_sema::{ExportTarget, ModuleId, ResolvedCall, SemanticModel};
pub(crate) use tsp_syntax::ast::{
    Argument, ArrayElement, ArrowBody, ArrowFnExpr, ArrowFnParams, AssignOp, BinaryOp,
    BindingPattern, BlockStmt, CatchClause, ClassDeclaration, ClassMember,
    Declaration as AstDeclaration, EnumBody, EnumConstantValue, EnumDeclaration, Expr, ExprKind,
    FloatConstant, ForOfStmt, ForTarget, FunctionDeclaration, GeneratorFnExpr, Ident,
    InterfaceDeclaration, InterfaceMember, Literal, LiteralKind, MatchArm, MatchArmBody, MatchExpr,
    ModuleItem, NamespaceItem, NodeId, Parameter, Pattern, PatternKind, QualifiedName, QuotePart,
    ReturnValue, Statement, StmtKind, TemplateExpr, TemplatePart, TryStmt, TypeKind, TypeNode,
    UnaryOp, UpdateOp, VariableKind, YieldValue,
};

pub(crate) use crate::ir::{
    ClassId, CoreBinaryOp, CoreCapability, CoreCapabilityArgument, CoreCapture, CoreClass,
    CoreConst, CoreEnum, CoreEnumVariant, CoreExport, CoreExpr, CoreExprKind, CoreField,
    CoreFunction, CoreGlobal, CoreImport, CoreMethod, CoreMethodAlias, CoreModule, CoreParam,
    CoreProgram, CoreStmt, CoreTarget, CoreUnaryOp, DispatchType, EnumId, FuncId, GlobalId,
    LocalId, LoopId, RuntimeTypeDesc,
};
