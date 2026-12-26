//! Call resolution and overload checking for the TSP type checker.
//!
//! This module owns the shared call model and the top-level call-checking
//! pipeline. The child modules split the work by responsibility:
//! - `resolve` resolves callees (functions, members, constructors, `super`);
//! - `candidates` and `constructors` build candidate signatures;
//! - `generics` lowers parameter/generic signatures and completes calls;
//! - `matching` prepares arguments, matches candidates, and ranks overloads;
//! - `closures` checks trailing closures and unifies inferred types;
//! - `templates` checks tagged templates.

mod candidates;
mod closures;
mod constructors;
mod context;
mod generics;
mod matching;
mod resolve;
mod templates;

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::Span;
use tsp_syntax::ast::{Argument, BlockStmt, Expr, Parameter, TypeNode, TypeParameter};

use super::{ResolvedCall, TypeChecker};
use crate::symbol::SymbolId;
use crate::ty::arena::TypeId;
use crate::ScopeId;

/// How a selected call should be desugared later.
#[derive(Clone, Debug)]
enum CallKind {
    Function {
        symbol: SymbolId,
        overload_index: usize,
    },
    Method {
        owner: SymbolId,
        name: String,
        overload_index: usize,
    },
    Constructor {
        class_symbol: SymbolId,
        overload_index: usize,
    },
    Callable,
}

impl CallKind {
    fn into_resolved(self) -> ResolvedCall {
        match self {
            CallKind::Function {
                symbol,
                overload_index,
            } => ResolvedCall::Function {
                symbol,
                overload_index,
            },
            CallKind::Method {
                owner,
                name,
                overload_index,
            } => ResolvedCall::Method {
                owner,
                name,
                overload_index,
            },
            CallKind::Constructor {
                class_symbol,
                overload_index,
            } => ResolvedCall::Constructor {
                class_symbol,
                overload_index,
            },
            CallKind::Callable => ResolvedCall::CallableValue,
        }
    }
}

/// One parameter slot of a candidate signature.
#[derive(Clone, Copy, Debug)]
struct ParamSpec {
    ty: TypeId,
    is_optional: bool,
    is_rest: bool,
}

/// One candidate-level generic parameter with its lowered constraint/default.
#[derive(Clone, Debug)]
struct GenericSpec {
    symbol: Option<SymbolId>,
    constraint: Option<TypeId>,
    default: Option<TypeId>,
}

/// Declaration context used to re-lower a method return type once the method
/// type arguments are known. Type computations over an unresolved type
/// parameter (for example `FlattenElement<U>`) only collapse to a bound while
/// lowering, so the declared node is kept to recover the precise result after
/// substitution.
#[derive(Clone, Debug)]
struct ReturnTemplate {
    node: Option<TypeNode>,
    scope: ScopeId,
    subst: HashMap<SymbolId, TypeId>,
    is_async: bool,
    receiver: Option<TypeId>,
}

/// A callable overload ready for argument matching.
#[derive(Clone, Debug)]
struct Candidate {
    kind: CallKind,
    params: Vec<ParamSpec>,
    return_type: TypeId,
    return_template: Option<ReturnTemplate>,
    is_constructor: bool,
    generics: Vec<GenericSpec>,
    declared_generics: usize,
}

/// Identifies the parameter slot that receives a particular argument.
#[derive(Copy, Clone, Debug)]
enum ParamRef {
    Fixed(usize),
    Rest(usize),
}

/// One prepared argument, after tuple-spread expansion.
#[derive(Clone, Debug)]
struct ArgInfo {
    ty: TypeId,
    is_spread: bool,
    is_trailing: bool,
    expr_index: Option<usize>,
    from_tuple_spread: bool,
}

/// Result of matching one candidate against the prepared arguments.
#[derive(Clone, Debug)]
struct MatchOutcome {
    subst: HashMap<SymbolId, TypeId>,
    omitted: usize,
    uses_rest: bool,
    adaptations: usize,
    arg_params: Vec<Option<ParamRef>>,
    trailing_param: Option<ParamRef>,
}

/// Why a candidate rejected the argument list.
#[derive(Copy, Clone, Debug)]
enum RejectReason {
    ExplicitArity,
    NoMatch,
}

/// Outcome of resolving the callee expression.
#[derive(Clone, Debug)]
enum CalleeLookup {
    Unknown,
    Rejected,
    NotCallable(TypeId),
    Candidates(Vec<Candidate>),
}

/// The full result of callee resolution.
#[derive(Clone, Debug)]
struct CalleeResolution {
    lookup: CalleeLookup,
    optional_result: bool,
    is_super: bool,
    label: String,
}

/// How constructor class type arguments are supplied.
enum ConstructorArgs {
    /// Infer class type parameters from the call arguments or explicit type
    /// arguments.
    Infer,
    /// Class type arguments are already known (for example from `super`).
    Known(Vec<TypeId>),
}

/// The AST pieces of one method overload used to build a candidate.
struct MethodDecl {
    is_async: bool,
    is_generator: bool,
    span: Span,
    type_params: Vec<TypeParameter>,
    params: Vec<Parameter>,
    return_type: Option<TypeNode>,
}

/// One call expression as seen by call resolution.
pub(crate) struct CallSite<'a> {
    pub(crate) expr: &'a Expr,
    pub(crate) callee: &'a Expr,
    pub(crate) is_new: bool,
    pub(crate) is_optional: bool,
    pub(crate) type_args: &'a [TypeNode],
    pub(crate) args: &'a [Argument],
    pub(crate) trailing_closure: Option<&'a BlockStmt>,
    pub(crate) expected: Option<TypeId>,
}

/// Inputs to overload selection for one resolved callee.
struct CandidateSelection<'a> {
    candidates: &'a [Candidate],
    infos: &'a [ArgInfo],
    explicit_type_args: &'a [TypeId],
    args: &'a [Argument],
    expected: Option<TypeId>,
    span: Span,
    label: &'a str,
}

/// Inputs for completing the selected call once arguments are checked.
struct CallCompletion<'a> {
    expr: &'a Expr,
    candidate: &'a Candidate,
    subst: HashMap<SymbolId, TypeId>,
    optional_result: bool,
    is_optional: bool,
    is_super: bool,
}

impl<'a> TypeChecker<'a> {
    /// Checks one call expression (`callee(...)`, `new C(...)`, `super(...)`).
    pub(crate) fn check_call(&mut self, site: CallSite<'_>) -> TypeId {
        let CallSite {
            expr,
            callee,
            is_new,
            is_optional,
            type_args,
            args,
            trailing_closure,
            expected,
        } = site;
        let resolution = self.resolve_callee(callee, is_new);
        let infos = self.prepare_arguments(args, trailing_closure);
        let CalleeResolution {
            lookup,
            optional_result,
            is_super,
            label,
        } = resolution;
        let candidates = match lookup {
            CalleeLookup::Unknown => {
                self.check_arguments_untyped(args, trailing_closure);
                return TypeId::UNKNOWN;
            }
            CalleeLookup::Rejected => {
                self.check_arguments_untyped(args, trailing_closure);
                return TypeId::ERROR;
            }
            CalleeLookup::NotCallable(ty) => {
                self.report_not_callable(ty, is_new, expr.span);
                self.check_arguments_untyped(args, trailing_closure);
                return TypeId::ERROR;
            }
            CalleeLookup::Candidates(candidates) => candidates,
        };
        if candidates.is_empty() {
            self.report_not_callable(TypeId::UNKNOWN, is_new, expr.span);
            self.check_arguments_untyped(args, trailing_closure);
            return TypeId::ERROR;
        }

        let explicit = self.lower_type_arguments(type_args);
        let Some((candidate, outcome)) = self.select_candidate(CandidateSelection {
            candidates: &candidates,
            infos: &infos,
            explicit_type_args: &explicit,
            args,
            expected,
            span: expr.span,
            label: &label,
        }) else {
            self.check_arguments_untyped(args, trailing_closure);
            return TypeId::ERROR;
        };

        if is_new && !candidate.is_constructor {
            self.error(
                "E3047",
                format!("`{label}` is not a constructor"),
                expr.span,
            );
            self.check_arguments_untyped(args, trailing_closure);
            return TypeId::ERROR;
        }

        let generic_symbols: HashSet<SymbolId> = candidate
            .generics
            .iter()
            .filter_map(|generic| generic.symbol)
            .collect();
        let mut subst = outcome.subst.clone();

        let mut trailing_checked = false;
        if let (Some(block), Some(param_ref)) = (trailing_closure, outcome.trailing_param) {
            let raw = self.raw_param_type(&candidate, param_ref);
            let erased = self.erase_unbound_generics(raw, &generic_symbols, &subst);
            let expected_closure = self.usable_expected(erased);
            let closure_ty = self.check_closure_value(block, expected_closure);
            let mut trial = subst.clone();
            if self.unify_inner(raw, closure_ty, &generic_symbols, &mut trial, 0) {
                subst = trial;
            } else if self.contains_generic(raw, &generic_symbols) {
                let expected_ty = self.substitute_type(raw, &subst);
                let wanted = self.display(expected_ty);
                let found = self.display(closure_ty);
                self.error(
                    "E3055",
                    format!("type mismatch: expected `{wanted}`, found `{found}`"),
                    block.span,
                );
            }
            trailing_checked = true;
        }

        let mut checked = vec![false; args.len()];
        for (position, info) in infos.iter().enumerate() {
            if info.is_trailing {
                continue;
            }
            let Some(expr_index) = info.expr_index else {
                continue;
            };
            if checked[expr_index] {
                continue;
            }
            checked[expr_index] = true;
            let arg = &args[expr_index];
            if info.is_spread || info.from_tuple_spread {
                self.check_expr(&arg.expr, None);
                continue;
            }
            let param_ref = outcome.arg_params.get(position).copied().flatten();
            let raw = param_ref.map(|reference| self.raw_param_type(&candidate, reference));
            let expected_ty = raw.and_then(|raw| {
                self.argument_expected_type(
                    &candidate,
                    param_ref,
                    raw,
                    &generic_symbols,
                    &subst,
                    &arg.expr,
                )
            });
            let checked_ty = self.check_expr(&arg.expr, expected_ty);
            if let Some(raw) = raw {
                let mut trial = subst.clone();
                if self.unify_inner(raw, checked_ty, &generic_symbols, &mut trial, 0) {
                    subst = trial;
                } else if self.contains_generic(raw, &generic_symbols) {
                    let expected_ty = self.substitute_type(raw, &subst);
                    let wanted = self.display(expected_ty);
                    let found = self.display(checked_ty);
                    self.error(
                        "E3055",
                        format!("type mismatch: expected `{wanted}`, found `{found}`"),
                        arg.span,
                    );
                }
            }
        }
        for (index, arg) in args.iter().enumerate() {
            if !checked[index] {
                checked[index] = true;
                self.check_expr(&arg.expr, None);
            }
        }
        if let Some(block) = trailing_closure {
            if !trailing_checked {
                self.check_closure_value(block, None);
            }
        }

        self.complete_call(CallCompletion {
            expr,
            candidate: &candidate,
            subst,
            optional_result,
            is_optional,
            is_super,
        })
    }

    fn report_not_callable(&mut self, ty: TypeId, is_new: bool, span: Span) {
        let display = if ty == TypeId::UNKNOWN {
            "unknown".to_string()
        } else {
            self.display(ty)
        };
        let message = if is_new {
            format!("value of type `{display}` is not a constructor")
        } else {
            format!("value of type `{display}` is not callable")
        };
        self.error("E3047", message, span);
    }

    fn check_arguments_untyped(&mut self, args: &[Argument], trailing_closure: Option<&BlockStmt>) {
        for arg in args {
            self.check_expr(&arg.expr, None);
        }
        if let Some(block) = trailing_closure {
            self.check_closure_value(block, None);
        }
    }

    fn check_expressions_untyped(&mut self, expressions: &[&Expr]) {
        for expression in expressions {
            self.check_expr(expression, None);
        }
    }
}
