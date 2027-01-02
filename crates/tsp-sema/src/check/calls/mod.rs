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
mod values;

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    Annotation, AnnotationArg, Argument, BlockStmt, Expr, Parameter, TypeKind, TypeNode,
    TypeParameter,
};

use super::{CallArgument, CallArgumentSlot, MethodKey, ResolvedCall, TypeChecker};
use crate::symbol::{SymbolId, SymbolKind};
use crate::ty::arena::{Type, TypeId};
use crate::ScopeId;

/// How a selected call should be desugared later.
#[derive(Clone, Debug)]
enum CallKind {
    Function {
        symbol: SymbolId,
        overload_index: usize,
    },
    Method(MethodKey),
    Constructor {
        class_symbol: SymbolId,
        overload_index: usize,
    },
    Callable,
    ConstructValue(TypeId),
    OverloadValue(usize),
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
            CallKind::Method(MethodKey {
                owner,
                name,
                overload_index,
                ..
            }) => ResolvedCall::Method {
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
            CallKind::OverloadValue(index) => ResolvedCall::OverloadValue { index },
            CallKind::Callable => ResolvedCall::CallableValue,
            CallKind::ConstructValue(_) => ResolvedCall::ConstructValue {
                targets: Vec::new(),
            },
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
    is_effect_row: bool,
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
    throws: TypeId,
    /// Receiver-level generic substitution applied when this candidate's
    /// declaration was lowered. The throws-inference pass re-reads raw
    /// registry signatures after bodies are inferred, so it needs this map to
    /// recover concrete method contracts such as `CatchContext<..., never>`.
    owner_subst: HashMap<SymbolId, TypeId>,
    throws_params: Vec<usize>,
    inject_params: Vec<usize>,
    /// Unresolved effect-row variables of the declared callable. They are
    /// realized into `throws` after the call's generic substitution so a row
    /// like `<T with E>` contributes the errors bound to `E`.
    with_row_vars: Vec<SymbolId>,
    /// Whether errors realized from the callable's effect-row clause (or its
    /// `async` modifier) become rejections of a returned `Promise` rather
    /// than synchronous throws at the call site.
    defer_row_errors: bool,
    return_template: Option<ReturnTemplate>,
    is_constructor: bool,
    is_async: bool,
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
    /// Source expression span, used to attach an inline closure's eagerly
    /// scanned effect row during generic argument inference.
    closure_span: Option<tsp_diagnostics::Span>,
    is_spread: bool,
    /// Exact element count when a spread comes from an array literal whose
    /// length is statically knowable. Variable-length spreads remain `None`.
    spread_arity: Option<usize>,
    is_trailing: bool,
    expr_index: Option<usize>,
    from_tuple_spread: bool,
}

fn param_ref_index(reference: ParamRef) -> usize {
    match reference {
        ParamRef::Fixed(index) | ParamRef::Rest(index) => index,
    }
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
    /// Every group must accept the call; overloads within a group are alternatives.
    Union(Vec<Vec<Candidate>>),
}

/// The full result of callee resolution.
#[derive(Clone, Debug)]
struct CalleeResolution {
    lookup: CalleeLookup,
    optional_result: bool,
    is_super_constructor: bool,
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
    annotations: Vec<Annotation>,
    is_async: bool,
    is_generator: bool,
    span: Span,
    type_params: Vec<TypeParameter>,
    params: Vec<Parameter>,
    return_type: Option<TypeNode>,
    with_effects: Vec<TypeNode>,
}

/// One call expression as seen by call resolution.
pub(crate) struct CallSite<'a> {
    pub(crate) expr: &'a Expr,
    pub(crate) callee: &'a Expr,
    pub(crate) is_new: bool,
    pub(crate) is_optional: bool,
    pub(crate) type_args: &'a [TypeNode],
    pub(crate) effect_args: &'a [TypeNode],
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
    /// Source expression that should receive a resolved-call entry. Macro
    /// invocations have no expression node and therefore omit it.
    expr: Option<&'a Expr>,
    span: Span,
    candidate: &'a Candidate,
    subst: HashMap<SymbolId, TypeId>,
    optional_result: bool,
    is_optional: bool,
    is_super_constructor: bool,
    extra_throws: TypeId,
}

struct SelectedCall<'a> {
    expr: Option<&'a Expr>,
    span: Span,
    candidate: Candidate,
    outcome: MatchOutcome,
    args: &'a [Argument],
    trailing_closure: Option<&'a BlockStmt>,
    infos: &'a [ArgInfo],
    prepared: &'a [bool],
    optional_result: bool,
    is_optional: bool,
    is_super_constructor: bool,
}

fn annotation_argument_as_argument(argument: &AnnotationArg) -> Option<Argument> {
    let expr = argument.as_expr()?;
    Some(Argument {
        is_spread: argument.is_spread(),
        expr: expr.clone(),
        span: argument.span(),
    })
}

impl<'a> TypeChecker<'a> {
    /// Checks every macro annotation in `annotations` at the lexical position
    /// where `target` appears. The target's concrete `std/ast` contract is the
    /// implicit first macro argument, so both its kind and the explicit
    /// arguments participate in one candidate match.
    pub(crate) fn check_macro_annotations(
        &mut self,
        target: &'static str,
        annotations: &[Annotation],
    ) {
        if annotations.is_empty() {
            return;
        }
        let target_type = self.ast_contract_type(target);
        for annotation in annotations {
            let Some(symbol) = self.analysis.span_refs.get(&annotation.name.span).copied() else {
                continue;
            };
            if self.analysis.symbols.symbol(symbol).kind != SymbolKind::Macro {
                continue;
            }
            if self.is_builtin_type_macro(symbol) {
                // `@Throws` / `@Inject` / `@Provide` arguments denote types or
                // string tags rather than ordinary call arguments. Their
                // semantics are validated during lowering and flow checking.
                for argument in annotation.arguments.iter().flatten() {
                    if let AnnotationArg::Type(ty) = argument {
                        // A bare identifier may name a callable parameter of
                        // the annotated declaration (`@Forward`), which is
                        // resolved by signature lowering rather than as a type.
                        if is_bare_type_identifier(ty) {
                            continue;
                        }
                        let _ = self.lower_type(ty);
                    }
                }
                continue;
            }

            // Macro arguments describe a compile-time call. They must be
            // checked in the target's lexical scope, but their expressions
            // must not alter control-flow facts for the runtime target.
            let initialized = self.initialized_snapshot();
            let narrowed = self.narrowed_snapshot();
            let narrowing_mutations = self.narrowing_mutations.clone();
            self.check_macro_invocation(annotation, symbol, target_type);
            self.restore_initialized(&initialized);
            self.restore_narrowed(&narrowed);
            self.narrowing_mutations = narrowing_mutations;
        }
    }

    fn is_builtin_type_macro(&self, symbol: SymbolId) -> bool {
        let symbol = self.analysis.symbols.symbol(symbol);
        symbol.kind == SymbolKind::Macro
            && symbol.module == self.analysis.modules.std
            && matches!(
                symbol.name.as_str(),
                "Throws" | "Inject" | "Provide" | "Forward"
            )
    }

    fn ast_contract_type(&mut self, name: &str) -> TypeId {
        let Some(module) = self
            .analysis
            .modules
            .iter()
            .find(|module| module.specifier == "std/ast")
        else {
            return TypeId::UNKNOWN;
        };
        let Some(export) = self
            .analysis
            .symbols
            .module_exports(module.id)
            .and_then(|exports| exports.named.get(name))
        else {
            return TypeId::UNKNOWN;
        };
        let Some(symbol) = export.ty.or(export.value) else {
            return TypeId::UNKNOWN;
        };
        self.arena_mut().nominal(symbol, Vec::new())
    }

    fn check_macro_invocation(
        &mut self,
        annotation: &Annotation,
        symbol: SymbolId,
        target_type: TypeId,
    ) {
        let annotation_args = annotation.arguments.as_deref().unwrap_or_default();
        let args: Vec<Argument> = annotation_args
            .iter()
            .filter_map(annotation_argument_as_argument)
            .collect();
        let args = args.as_slice();
        let CalleeLookup::Candidates(candidates) = self.macro_candidates(symbol) else {
            self.check_arguments_untyped(args, None);
            return;
        };
        let single = (candidates.len() == 1).then(|| &candidates[0]);
        // The annotated target occupies the first parameter slot. Explicit
        // annotation arguments therefore begin at parameter offset one while
        // their expression indexes remain relative to `args`.
        let (mut infos, prepared) = self.prepare_arguments(args, None, single, 1);
        infos.insert(
            0,
            ArgInfo {
                ty: target_type,
                closure_span: None,
                is_spread: false,
                spread_arity: None,
                is_trailing: false,
                expr_index: None,
                from_tuple_spread: false,
            },
        );
        let label = self.analysis.symbols.symbol(symbol).name.clone();
        let Some((candidate, outcome)) = self.select_candidate(CandidateSelection {
            candidates: &candidates,
            infos: &infos,
            explicit_type_args: &[],
            args,
            expected: None,
            span: annotation.span,
            label: &label,
        }) else {
            self.finish_untyped_arguments(args, &prepared, None);
            return;
        };
        let mut argument_checks = HashMap::new();
        self.check_selected_call(
            SelectedCall {
                expr: None,
                span: annotation.span,
                candidate,
                outcome,
                args,
                trailing_closure: None,
                infos: &infos,
                prepared: &prepared,
                optional_result: false,
                is_optional: false,
                is_super_constructor: false,
            },
            &mut argument_checks,
        );
    }

    /// Checks one call expression (`callee(...)`, `new C(...)`, `super(...)`).
    pub(crate) fn check_call(&mut self, site: CallSite<'_>) -> TypeId {
        let CallSite {
            expr,
            callee,
            is_new,
            is_optional,
            type_args,
            effect_args,
            args,
            trailing_closure,
            expected,
        } = site;
        // Every call gets a semantic resolution, including rejected or
        // dynamically callable calls. Concrete resolutions below overwrite
        // this marker before the result is consumed by IR lowering.
        self.record_call(expr, ResolvedCall::CallableValue);
        let resolution = self.resolve_callee(callee, is_new, is_optional);
        let callee_ty = self
            .result
            .expr_types
            .get(&(self.module, callee.id))
            .copied()
            .unwrap_or(TypeId::UNKNOWN);
        self.result
            .call_callee_types
            .insert((self.module, expr.id), callee_ty);
        let CalleeResolution {
            lookup,
            optional_result,
            is_super_constructor,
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
            CalleeLookup::Candidates(candidates) => vec![candidates],
            CalleeLookup::Union(groups) => groups,
        };
        if candidates.is_empty() {
            self.report_not_callable(TypeId::UNKNOWN, is_new, expr.span);
            self.check_arguments_untyped(args, trailing_closure);
            return TypeId::ERROR;
        }

        let full_explicit =
            self.lower_call_type_arguments(type_args, effect_args, &candidates, expr.span);
        let explicit = full_explicit;
        let single = (candidates.len() == 1 && candidates[0].len() == 1).then(|| &candidates[0][0]);
        let (infos, prepared) = self.prepare_arguments(args, trailing_closure, single, 0);
        let mut selected = Vec::new();
        for group in &candidates {
            let Some((candidate, outcome)) = self.select_candidate(CandidateSelection {
                candidates: group,
                infos: &infos,
                explicit_type_args: &explicit,
                args,
                expected,
                span: expr.span,
                label: &label,
            }) else {
                self.finish_untyped_arguments(args, &prepared, trailing_closure);
                return TypeId::ERROR;
            };
            if is_new && !candidate.is_constructor {
                self.error(
                    "E3047",
                    format!("`{label}` is not a constructor"),
                    expr.span,
                );
                self.finish_untyped_arguments(args, &prepared, trailing_closure);
                return TypeId::ERROR;
            }
            selected.push((candidate, outcome));
        }
        let construct_value = selected
            .iter()
            .any(|(candidate, _)| matches!(candidate.kind, CallKind::ConstructValue(_)));
        let construction = if (is_new && (selected.len() > 1 || construct_value))
            || (!is_new && construct_value)
        {
            let mut targets = std::collections::BTreeMap::new();
            for (candidate, _) in &selected {
                if let CallKind::ConstructValue(signature) = candidate.kind {
                    for (class, index) in self.construct_value_targets(signature) {
                        targets.entry(class).or_insert(index);
                    }
                }
            }
            // When the union names a concrete class, prefer its exact overload.
            if is_new {
                for (candidate, _) in &selected {
                    if let CallKind::Constructor {
                        class_symbol,
                        overload_index,
                    } = candidate.kind
                    {
                        targets.insert(class_symbol, overload_index);
                    }
                }
            }
            Some(ResolvedCall::ConstructValue {
                targets: targets.into_iter().collect(),
            })
        } else {
            None
        };
        let mut results = Vec::new();
        let mut argument_checks = HashMap::new();
        let initialized = self.initialized_snapshot();
        let narrowed = self.narrowed_snapshot();
        for (index, (candidate, outcome)) in selected.into_iter().enumerate() {
            if index != 0 {
                // Alternatives are possible callees, not consecutive executions.
                self.restore_initialized(&initialized);
                self.restore_narrowed(&narrowed);
            }
            results.push(self.check_selected_call(
                SelectedCall {
                    expr: Some(expr),
                    span: expr.span,
                    candidate,
                    outcome,
                    args,
                    trailing_closure,
                    infos: &infos,
                    prepared: &prepared,
                    optional_result,
                    is_optional,
                    is_super_constructor,
                },
                &mut argument_checks,
            ));
        }
        if results.len() > 1 {
            // A union call does not have one statically selected declaration.
            self.restore_initialized(&initialized);
            self.narrowed_types
                .retain(|symbol, _| !self.narrowing_mutations.contains(symbol));
        }
        if let Some(resolution) = construction {
            self.record_call(expr, resolution);
        } else if results.len() > 1 {
            self.record_call(expr, ResolvedCall::CallableValue);
        }
        self.arena_mut().union(&results)
    }

    /// A concrete `never` parameter (for example `CatchContext.throw` when
    /// the operation declares no `@Throws`) accepts no arguments.
    /// `validate_expected` treats `never` as "no expectation", so diagnose the
    /// mismatch here.
    fn reject_concrete_never_argument(&mut self, raw: TypeId, checked_ty: TypeId, span: Span) {
        if raw != TypeId::NEVER
            || matches!(checked_ty, TypeId::NEVER | TypeId::UNKNOWN | TypeId::ERROR)
        {
            return;
        }
        let found = self.display(checked_ty);
        self.error(
            "E3055",
            format!("type mismatch: expected `never`, found `{found}`"),
            span,
        );
    }

    fn finish_untyped_arguments(
        &mut self,
        args: &[Argument],
        prepared: &[bool],
        trailing: Option<&BlockStmt>,
    ) {
        for (arg, prepared) in args.iter().zip(prepared) {
            if !prepared {
                self.synth_expr(&arg.expr);
            }
        }
        if let Some(block) = trailing {
            self.check_closure_value(block, None);
        }
    }

    fn check_selected_call(
        &mut self,
        call: SelectedCall<'_>,
        checks: &mut HashMap<(usize, Option<TypeId>, bool), TypeId>,
    ) -> TypeId {
        let SelectedCall {
            expr,
            span,
            candidate,
            outcome,
            args,
            trailing_closure,
            infos,
            prepared,
            optional_result,
            is_optional,
            is_super_constructor,
        } = call;
        let generic_symbols: HashSet<SymbolId> = candidate
            .generics
            .iter()
            .filter_map(|generic| generic.symbol)
            .collect();
        let mut subst = outcome.subst.clone();
        let mut actual_callables: Vec<(usize, TypeId)> = Vec::new();

        let mut trailing_checked = false;
        if let (Some(block), Some(param_ref)) = (trailing_closure, outcome.trailing_param) {
            let param_index = param_ref_index(param_ref);
            let raw = self.raw_param_type(&candidate, param_ref);
            let erased = self.erase_unbound_generics(raw, &generic_symbols, &subst);
            let expected_closure = self.usable_expected(erased);
            let expected_closure = if candidate.throws_params.contains(&param_index) {
                expected_closure.map(|ty| self.widen_callback_throws(ty))
            } else {
                expected_closure
            };
            let closure_ty = self.check_closure_value(block, expected_closure);
            actual_callables.push((param_index, closure_ty));
            let closure_for_unify = self.attach_closure_row(closure_ty, block.span);
            let mut trial = subst.clone();
            if self.unify_inner(raw, closure_for_unify, &generic_symbols, &mut trial, 0) {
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

        let mut checked = prepared.to_vec();
        for (position, info) in infos.iter().enumerate() {
            if info.is_trailing {
                continue;
            }
            let Some(expr_index) = info.expr_index else {
                continue;
            };
            let arg = &args[expr_index];
            let param_ref = outcome.arg_params.get(position).copied().flatten();
            let param_index = param_ref.map(param_ref_index);
            if info.is_spread || info.from_tuple_spread {
                if !checked[expr_index] {
                    checked[expr_index] = true;
                    self.check_expr(&arg.expr, None);
                }
                continue;
            }
            let inject_slot =
                param_index.is_some_and(|index| candidate.inject_params.contains(&index));
            let raw = param_ref.map(|reference| self.raw_param_type(&candidate, reference));
            if checked[expr_index] {
                // Arguments already checked while preparing the candidate keep
                // their recorded callable type for parameter-level `@Throws` /
                // `@Inject` instantiation.
                let recorded = self
                    .result
                    .expr_types
                    .get(&(self.module, arg.expr.id))
                    .copied();
                if let Some(param_index) = param_index {
                    if let Some(ty) = recorded {
                        actual_callables.push((param_index, ty));
                    }
                }
                if let (Some(raw), Some(checked_ty)) = (raw, recorded) {
                    self.reject_concrete_never_argument(raw, checked_ty, arg.span);
                }
                continue;
            }
            checked[expr_index] = true;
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
            let expected_ty =
                if param_index.is_some_and(|index| candidate.throws_params.contains(&index)) {
                    expected_ty.map(|ty| self.widen_callback_throws(ty))
                } else {
                    expected_ty
                };
            let checked_ty = *checks
                .entry((expr_index, expected_ty, inject_slot))
                .or_insert_with(|| {
                    if inject_slot {
                        self.check_expr_allowing_capabilities(&arg.expr, expected_ty)
                    } else {
                        self.check_expr(&arg.expr, expected_ty)
                    }
                });
            if let Some(param_index) = param_index {
                actual_callables.push((param_index, checked_ty));
            }
            if let Some(raw) = raw {
                let unified_ty = self.attach_closure_row(checked_ty, arg.expr.span);
                let mut trial = subst.clone();
                if self.unify_inner(raw, unified_ty, &generic_symbols, &mut trial, 0) {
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
                } else {
                    self.reject_concrete_never_argument(raw, checked_ty, arg.span);
                }
            }
        }
        for (index, arg) in args.iter().enumerate() {
            if !checked[index] {
                self.check_expr(&arg.expr, None);
            }
        }
        if let Some(block) = trailing_closure {
            if !trailing_checked {
                let closure_ty = self.check_closure_value(block, None);
                if let Some(param_ref) = outcome.trailing_param {
                    actual_callables.push((param_ref_index(param_ref), closure_ty));
                }
            }
        }

        let mut callback_throws = Vec::new();
        for (param_index, ty) in &actual_callables {
            if candidate.throws_params.contains(param_index) {
                self.callable_throws_in(*ty, &mut callback_throws, 0);
            }
        }
        let extra_throws = if callback_throws.is_empty() {
            TypeId::NEVER
        } else {
            self.arena_mut().union(&callback_throws)
        };
        self.record_call_argument_slots(expr, &outcome, infos, args, trailing_closure);
        self.complete_call(CallCompletion {
            expr,
            span,
            candidate: &candidate,
            subst,
            optional_result,
            is_optional,
            is_super_constructor,
            extra_throws,
        })
    }

    fn record_call_argument_slots(
        &mut self,
        expr: Option<&Expr>,
        outcome: &MatchOutcome,
        infos: &[ArgInfo],
        args: &[Argument],
        trailing_closure: Option<&BlockStmt>,
    ) {
        let Some(expr) = expr else {
            return;
        };
        let mut slots = Vec::new();
        for (position, info) in infos.iter().enumerate() {
            let Some(param_ref) = outcome.arg_params.get(position).copied().flatten() else {
                continue;
            };
            if info.from_tuple_spread || info.is_spread {
                continue;
            }
            let argument = if info.is_trailing {
                let Some(block) = trailing_closure else {
                    continue;
                };
                CallArgument::TrailingClosure(block.span)
            } else {
                let Some(expr_index) = info.expr_index else {
                    continue;
                };
                let Some(argument) = args.get(expr_index) else {
                    continue;
                };
                CallArgument::Expr(argument.expr.id)
            };
            slots.push(CallArgumentSlot {
                param_index: param_ref_index(param_ref),
                argument,
            });
        }
        slots.sort_by_key(|slot| {
            (
                slot.param_index,
                match slot.argument {
                    CallArgument::Expr(node) => (0u8, node.0, 0, 0),
                    CallArgument::TrailingClosure(span) => {
                        (1u8, span.start, span.end, span.source.0)
                    }
                },
            )
        });
        slots.dedup();
        self.result
            .call_argument_slots
            .entry((self.module, expr.id))
            .or_default()
            .extend(slots);
    }

    fn callback_error_type(&mut self) -> TypeId {
        match self.well_known().error {
            Some(symbol) => self.arena_mut().nominal(symbol, Vec::new()),
            None => TypeId::ERROR,
        }
    }

    /// A parameter listed by `@Forward` accepts a callback with any thrown
    /// error. Widen only the contextual callback error slot; the enclosing
    /// callable's concrete return type stays unchanged.
    fn widen_callback_throws(&mut self, ty: TypeId) -> TypeId {
        let error = self.callback_error_type();
        match self.arena().get(ty).clone() {
            Type::Callable(mut callable) => {
                callable.throws = error;
                self.arena_mut().intern(Type::Callable(callable))
            }
            Type::Nominal { symbol, args } => {
                let Some(signature) = self
                    .world
                    .registry
                    .call_signatures(symbol)
                    .and_then(|signatures| signatures.first().cloned())
                else {
                    return ty;
                };
                let subst = self.nominal_subst(symbol, &args);
                let mut callable = self.substitute_callable(signature, &subst);
                callable.throws = error;
                self.arena_mut().intern(Type::Callable(callable))
            }
            Type::Union(members) => {
                let widened: Vec<_> = members
                    .into_iter()
                    .map(|member| self.widen_callback_throws(member))
                    .collect();
                self.arena_mut().union(&widened)
            }
            Type::Intersection(members) => {
                let widened: Vec<_> = members
                    .into_iter()
                    .map(|member| self.widen_callback_throws(member))
                    .collect();
                self.arena_mut().intersection(&widened)
            }
            _ => ty,
        }
    }

    fn callable_throws_in(&self, ty: TypeId, out: &mut Vec<TypeId>, depth: u32) {
        if depth > 32 {
            return;
        }
        match self.arena().get(ty) {
            Type::Callable(callable) => {
                if callable.throws != TypeId::NEVER {
                    out.push(callable.throws);
                }
            }
            Type::OverloadSet(signatures) => {
                for &signature in signatures {
                    self.callable_throws_in(signature, out, depth + 1);
                }
            }
            Type::Union(members) => {
                for &member in members {
                    self.callable_throws_in(member, out, depth + 1);
                }
            }
            Type::Nominal { symbol, .. } => {
                if let Some(signatures) = self.world.registry.call_signatures(*symbol) {
                    for signature in signatures {
                        if signature.throws != TypeId::NEVER {
                            out.push(signature.throws);
                        }
                    }
                }
            }
            _ => {}
        }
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

fn is_bare_type_identifier(ty: &TypeNode) -> bool {
    match &ty.kind {
        TypeKind::Paren(inner) => is_bare_type_identifier(inner),
        TypeKind::Reference(reference) => {
            reference.type_args.is_empty() && reference.name.parts.len() == 1
        }
        _ => false,
    }
}
