//! Effect-handler `catch (Eff.op(...), resume)` clause checking: operation
//! lookup, resume signature construction, and handle type inference.

use tsp_syntax::ast::{BlockStmt, EffectCatchPattern, Expr, ExprKind, Statement, StmtKind};
use tsp_syntax::visit::Visitor;

use crate::check::{EffectCatchInfo, LocalBinding, TypeChecker};
use crate::symbol::SymbolId;
use crate::ty::arena::{CallableParam, CallableType, Type, TypeId};

impl<'a> TypeChecker<'a> {
    /// Resolves and binds one `catch (Eff.op(args...), resume)` clause.
    pub(super) fn check_effect_catch(
        &mut self,
        effect: &EffectCatchPattern,
        try_body: &BlockStmt,
        result_ty: TypeId,
        uncaught: TypeId,
        is_async: bool,
        guarded: bool,
    ) {
        let symbol = self
            .analysis
            .span_refs
            .get(&effect.effect_type.name.span)
            .copied();
        let Some(symbol) = symbol else {
            // Name resolution already reported the unknown type.
            return;
        };
        if !self.world.registry.is_effect(symbol) {
            self.error(
                "E3080",
                "`catch` effect handler target must be an `effect` declaration",
                effect.effect_type.span,
            );
            return;
        }
        let Some(info) = self.world.registry.effect(symbol).cloned() else {
            return;
        };
        // `State.get()` deliberately omits type arguments. Lowering the bare
        // reference normally diagnoses missing arguments, but this spelling is
        // the inference form for effect handlers; seed the parameters with
        // unknowns and resolve them from the `try` body below.
        let lowered = if effect.effect_type.type_args.is_empty() && !info.type_params.is_empty() {
            self.arena_mut()
                .nominal(symbol, vec![TypeId::UNKNOWN; info.type_params.len()])
        } else {
            self.lower_type_reference_here(&effect.effect_type)
        };
        // Instantiate the effect's type parameters. Explicit source arguments
        // win; otherwise infer from the `try` body's effect handles.
        let mut effect_ty = lowered;
        if let Type::Nominal { args, .. } = self.arena().get(lowered).clone() {
            let needs_inference = effect.effect_type.type_args.is_empty()
                && !info.type_params.is_empty()
                && args.contains(&TypeId::UNKNOWN);
            if needs_inference {
                let mut found: Vec<Vec<TypeId>> = Vec::new();
                self.collect_effect_handles(try_body, symbol, info.type_params.len(), &mut found);
                found.sort();
                found.dedup();
                let inferred: Vec<TypeId> = match found.len() {
                    1 => found.remove(0),
                    _ => {
                        self.error(
                            "E3082",
                            format!(
                                "cannot infer type arguments for effect `{}`; write them explicitly",
                                self.analysis.symbols.symbol(symbol).name
                            ),
                            effect.effect_type.span,
                        );
                        vec![TypeId::UNKNOWN; info.type_params.len()]
                    }
                };
                effect_ty = self.arena_mut().nominal(symbol, inferred);
            }
        }
        let args: Vec<TypeId> = match self.arena().get(effect_ty) {
            Type::Nominal { args, .. } => args.clone(),
            _ => Vec::new(),
        };
        let mut visited = std::collections::HashSet::new();
        let Some((owner_symbol, member)) =
            self.lookup_effect_operation(symbol, &args, &effect.operation.name, 0, &mut visited)
        else {
            self.error(
                "E3081",
                format!(
                    "effect `{}` has no operation named `{}`",
                    self.analysis.symbols.symbol(symbol).name,
                    effect.operation.name
                ),
                effect.operation.span,
            );
            return;
        };
        // Record the operation reference so editor tooling can resolve it,
        // including operations inherited from a parent effect.
        if let Some(operation_symbol) = self
            .analysis
            .symbols
            .lookup_member_in_namespace(owner_symbol, &effect.operation.name)
        {
            self.result
                .effect_catch_operations
                .insert(effect.operation.span, operation_symbol);
        };
        let sig_ty = member.ty;
        let callable = match self.arena().get(sig_ty).clone() {
            Type::Callable(callable) => callable,
            _ => CallableType {
                is_constructor: false,
                is_async: false,
                type_params: Vec::new(),
                params: Vec::new(),
                return_type: TypeId::UNKNOWN,
                throws: TypeId::NEVER,
                injects: Vec::new(),
                throws_params: Vec::new(),
                inject_params: Vec::new(),
                with_row_vars: Vec::new(),
            },
        };
        let op_return = callable.return_type;
        let op_params = callable.params.clone();

        for (index, pattern) in effect.args.iter().enumerate() {
            let ty = op_params
                .get(index)
                .map_or(TypeId::UNKNOWN, |param| param.ty);
            self.bind_pattern(pattern, ty);
        }
        if effect.args.len() > op_params.len() {
            self.error(
                "E3083",
                format!(
                    "effect operation `{}` takes {} argument(s), but the handler pattern binds {}",
                    effect.operation.name,
                    op_params.len(),
                    effect.args.len()
                ),
                effect.span,
            );
        }

        // `ctx` is one-shot and non-escaping. Its type is the compiler-managed
        // `std::CatchContext<ResumeValue, Result, ThrowError, ResumeError>`
        // interface, instantiated from the operation signature and the
        // enclosing `try` group.
        if is_async && !self.await_allowed() {
            self.error(
                "E3075",
                "an asynchronous `try`/`catch` effect handler is only allowed in an `async` context",
                effect.span,
            );
        }
        let resume_return = if is_async {
            match self.well_known().promise {
                Some(promise) => self.arena_mut().nominal(promise, vec![result_ty, uncaught]),
                None => result_ty,
            }
        } else {
            result_ty
        };
        let operation_throws = callable.throws;
        let resume_error = if is_async { TypeId::NEVER } else { uncaught };
        let resume_type = match self.well_known().catch_context {
            Some(catch_context) => self.arena_mut().nominal(
                catch_context,
                vec![op_return, resume_return, operation_throws, resume_error],
            ),
            None => self.arena_mut().intern(Type::Callable(CallableType {
                is_constructor: false,
                is_async,
                type_params: Vec::new(),
                params: vec![CallableParam {
                    name: "value".to_string(),
                    ty: op_return,
                    is_optional: false,
                    is_rest: false,
                }],
                return_type: resume_return,
                throws: resume_error,
                injects: Vec::new(),
                throws_params: Vec::new(),
                inject_params: Vec::new(),
                with_row_vars: Vec::new(),
            })),
        };
        let resume_symbol = self.analysis.span_refs.get(&effect.resume.span).copied();
        self.record_binding(resume_symbol, resume_type);
        self.bind_local(
            &effect.resume.name,
            LocalBinding {
                symbol: resume_symbol,
                ty: resume_type,
                mutable: false,
                initialized: true,
            },
        );
        self.result.effect_catches.insert(
            effect.span,
            EffectCatchInfo {
                effect_symbol: symbol,
                effect_type: effect_ty,
                operation: effect.operation.name.clone(),
                guarded,
                operation_return: op_return,
                operation_throws,
                resume_error,
                is_async,
                resume_type,
            },
        );
    }

    /// Looks up an operation on `effect` (or one of its `extends` ancestors),
    /// instantiating the signature through each generic inheritance edge.
    fn lookup_effect_operation(
        &mut self,
        effect: SymbolId,
        args: &[TypeId],
        operation: &str,
        depth: usize,
        visited: &mut std::collections::HashSet<(SymbolId, Vec<TypeId>)>,
    ) -> Option<(SymbolId, crate::ty::nominal::MemberSig)> {
        if depth > 32 || !visited.insert((effect, args.to_vec())) {
            return None;
        }
        let info = self.world.registry.effect(effect)?.clone();
        let subst = self.nominal_subst(effect, args);
        if let Some(member) = info.members.get(operation).cloned() {
            let mut member = member;
            member.ty = self.substitute_type(member.ty, &subst);
            return Some((effect, member));
        }
        let parents: Vec<TypeId> = info
            .extends
            .iter()
            .map(|parent| self.substitute_type(*parent, &subst))
            .collect();
        for parent in parents {
            if let Type::Nominal { symbol, args } = self.arena().get(parent).clone() {
                if let Some(found) =
                    self.lookup_effect_operation(symbol, &args, operation, depth + 1, visited)
                {
                    return Some(found);
                }
            }
        }
        None
    }

    /// Collects explicit type-argument instantiations of effect handles that
    /// are declared inside the `try` body, used to infer `State.get()`-style
    /// handlers.
    fn collect_effect_handles(
        &mut self,
        block: &BlockStmt,
        symbol: SymbolId,
        arity: usize,
        out: &mut Vec<Vec<TypeId>>,
    ) {
        for statement in &block.statements {
            self.collect_effect_handles_in_statement(statement, symbol, arity, out);
        }
        // The try body normally references an `@Inject` handle declared in an
        // enclosing block. Inspect those references as well as declarations
        // nested in the body; the handle's recorded binding type supplies the
        // instantiation used for inference.
        struct References<'a> {
            analysis: &'a crate::NameAnalysis,
            world: &'a crate::ty::TypeWorld,
            result: &'a crate::check::TypeCheckResult,
            module: crate::ModuleId,
            symbol: SymbolId,
            arity: usize,
            out: &'a mut Vec<Vec<TypeId>>,
        }
        impl<'a> Visitor<'a> for References<'_> {
            fn visit_expr(&mut self, expr: &'a Expr) {
                let ExprKind::Ident(_) = &expr.kind else {
                    tsp_syntax::visit::walk_expr(self, expr);
                    return;
                };
                let Some(bound) = self
                    .analysis
                    .value_refs
                    .get(&(self.module, expr.id))
                    .copied()
                else {
                    return;
                };
                let ty = self
                    .result
                    .binding_types
                    .get(&bound)
                    .or_else(|| self.world.value_types.get(&bound))
                    .copied();
                let Some(ty) = ty else {
                    return;
                };
                if let Type::Nominal { symbol, args } = self.world.arena.get(ty) {
                    if *symbol == self.symbol
                        && args.len() == self.arity
                        && !args.contains(&TypeId::UNKNOWN)
                    {
                        self.out.push(args.clone());
                    }
                }
            }
        }
        let mut references = References {
            analysis: self.analysis,
            world: self.world,
            result: &self.result,
            module: self.module,
            symbol,
            arity,
            out,
        };
        references.visit_block(block);
    }

    fn collect_effect_handles_in_statement(
        &mut self,
        statement: &Statement,
        symbol: SymbolId,
        arity: usize,
        out: &mut Vec<Vec<TypeId>>,
    ) {
        match &statement.kind {
            StmtKind::Variable(variable) => {
                if let Some(ty) = &variable.ty {
                    let lowered = self.lower_type(ty);
                    if let Type::Nominal { args, .. } = self.arena().get(lowered).clone() {
                        if self.world.registry.is_effect(symbol)
                            && matches!(self.arena().get(lowered), Type::Nominal { symbol: s, .. } if *s == symbol)
                            && args.len() == arity
                            && !args.contains(&TypeId::UNKNOWN)
                        {
                            out.push(args);
                        }
                    }
                }
            }
            StmtKind::Block(inner) => self.collect_effect_handles(inner, symbol, arity, out),
            StmtKind::If(item) => {
                self.collect_effect_handles_in_statement(&item.then_branch, symbol, arity, out);
                if let Some(branch) = &item.else_branch {
                    self.collect_effect_handles_in_statement(branch, symbol, arity, out);
                }
            }
            StmtKind::While(item) => {
                self.collect_effect_handles_in_statement(&item.body, symbol, arity, out)
            }
            StmtKind::DoWhile(item) => {
                self.collect_effect_handles_in_statement(&item.body, symbol, arity, out)
            }
            StmtKind::For(item) => {
                self.collect_effect_handles_in_statement(&item.body, symbol, arity, out)
            }
            StmtKind::ForIn(item) => {
                self.collect_effect_handles_in_statement(&item.body, symbol, arity, out)
            }
            StmtKind::ForOf(item) => {
                self.collect_effect_handles_in_statement(&item.body, symbol, arity, out)
            }
            StmtKind::Try(item) => {
                self.collect_effect_handles(&item.body, symbol, arity, out);
                for catch in &item.catches {
                    self.collect_effect_handles(&catch.body, symbol, arity, out);
                }
                if let Some(finally) = &item.finally {
                    self.collect_effect_handles(finally, symbol, arity, out);
                }
            }
            _ => {}
        }
    }
}
