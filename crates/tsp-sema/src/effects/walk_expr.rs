//! Expression, call, closure, and generator traversal.

use tsp_syntax::ast::{
    Argument, ArrowBody, ArrowFnExpr, AssignOp, BlockStmt, Expr, ExprKind, GeneratorFnExpr, Ident,
};

use super::{callable_injects_in, AccessorKind, Analyzer, EffectNode, LexicalEnv};
use crate::check::{CallArgument, ResolvedCall};
use crate::ty::TypeId;

impl Analyzer<'_> {
    pub(super) fn walk_expr(
        &mut self,
        expr: &Expr,
        module: crate::ModuleId,
        env: &LexicalEnv,
        owner: Option<&EffectNode>,
        closure: bool,
        depth: usize,
    ) {
        match &expr.kind {
            ExprKind::ArrowFunction(arrow) => {
                self.analyze_arrow(arrow, expr.id, module, env, depth);
            }
            ExprKind::GeneratorFunction(generator) => {
                self.analyze_generator(generator, expr.id, module, env, depth);
            }
            ExprKind::Call {
                callee,
                args,
                trailing_closure,
                ..
            } => {
                self.check_scoped_call(callee, args, env, module, expr.span);
                self.analyze_call(
                    expr,
                    callee,
                    args,
                    trailing_closure.as_ref(),
                    module,
                    env,
                    owner,
                    closure,
                    depth,
                );
                self.walk_expr(callee, module, env, owner, closure, depth);
                for argument in args {
                    self.walk_expr(&argument.expr, module, env, owner, closure, depth);
                }
                if let Some(body) = trailing_closure {
                    let node = EffectNode::Span(body.span);
                    self.register_callable(node.clone(), None, Vec::new(), false);
                    self.without_handled_effects(|analyzer| {
                        analyzer.walk_block(body, module, env, Some(&node), true, depth + 1);
                    });
                }
            }
            ExprKind::Paren(inner)
            | ExprKind::Await(inner)
            | ExprKind::Unary { operand: inner, .. }
            | ExprKind::As { expr: inner, .. }
            | ExprKind::InstanceOf { expr: inner, .. } => {
                self.walk_expr(inner, module, env, owner, closure, depth);
            }
            ExprKind::Update { operand, .. } => {
                self.walk_assign_target(
                    operand,
                    AssignOp::AddAssign,
                    expr.id,
                    expr.span,
                    module,
                    env,
                    owner,
                    closure,
                    depth,
                );
            }
            ExprKind::Binary { left, right, .. } => {
                self.walk_expr(left, module, env, owner, closure, depth);
                self.walk_expr(right, module, env, owner, closure, depth);
            }
            ExprKind::Assign { op, left, right } => {
                self.check_scoped_assignment(left, right, env, module, depth);
                self.walk_assign_target(
                    left, *op, expr.id, expr.span, module, env, owner, closure, depth,
                );
                self.walk_expr(right, module, env, owner, closure, depth);
            }
            ExprKind::Conditional {
                condition,
                then_branch,
                else_branch,
            } => {
                self.walk_expr(condition, module, env, owner, closure, depth);
                self.walk_expr(then_branch, module, env, owner, closure, depth);
                self.walk_expr(else_branch, module, env, owner, closure, depth);
            }
            ExprKind::Member {
                object, property, ..
            } => {
                self.walk_expr(object, module, env, owner, closure, depth);
                self.add_accessor_edge(
                    object,
                    property,
                    AccessorKind::Getter,
                    expr.id,
                    expr.span,
                    module,
                    env,
                    owner,
                    closure,
                );
            }
            ExprKind::Index { object, index, .. } => {
                self.walk_expr(object, module, env, owner, closure, depth);
                self.walk_expr(index, module, env, owner, closure, depth);
            }
            ExprKind::Array(elements) => {
                for element in elements.iter().flatten() {
                    self.walk_expr(&element.expr, module, env, owner, closure, depth);
                }
            }
            ExprKind::Match(matched) => {
                self.walk_expr(&matched.scrutinee, module, env, owner, closure, depth);
                for arm in &matched.arms {
                    match &arm.body {
                        tsp_syntax::ast::MatchArmBody::Expr(expr) => {
                            self.walk_expr(expr, module, env, owner, closure, depth);
                        }
                        tsp_syntax::ast::MatchArmBody::Block(block) => {
                            self.walk_block(block, module, env, owner, closure, depth + 1);
                        }
                    }
                }
            }
            ExprKind::Yield { value, .. } => {
                if let Some(tsp_syntax::ast::YieldValue::Expr(value)) = value {
                    self.walk_expr(value, module, env, owner, closure, depth);
                }
            }
            ExprKind::Template(template) => {
                for part in &template.parts {
                    if let tsp_syntax::ast::TemplatePart::Interpolation(part) = part {
                        self.walk_expr(&part.expr, module, env, owner, closure, depth);
                    }
                }
            }
            ExprKind::Try(try_expr) => {
                self.walk_try_parts(
                    &try_expr.body,
                    &try_expr.catches,
                    try_expr.finally.as_ref(),
                    module,
                    env,
                    owner,
                    closure,
                    depth,
                );
            }
            ExprKind::Literal(_)
            | ExprKind::Ident(_)
            | ExprKind::This
            | ExprKind::Super
            | ExprKind::Import(_)
            | ExprKind::Quote(_) => {}
        }
    }

    /// Walks a `try`/`catch`/`finally` group for `TryStatement` and
    /// `TryExpression`.
    ///
    /// The `try` body is analyzed in the current owner. Handler bodies run
    /// outside their own `try`: an operation performed inside a handler
    /// propagates to the enclosing scope rather than to the handler itself.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn walk_try_parts(
        &mut self,
        body: &BlockStmt,
        catches: &[tsp_syntax::ast::CatchClause],
        finally: Option<&BlockStmt>,
        module: crate::ModuleId,
        env: &LexicalEnv,
        owner: Option<&EffectNode>,
        closure: bool,
        depth: usize,
    ) {
        // Operations caught by an unguarded handler in this `try` group are
        // eliminated from the `try` body's requirements. A guarded handler
        // alone does not eliminate anything unless an unguarded fallback for
        // the same operation exists in the same group.
        let mut handled: std::collections::BTreeSet<crate::ty::CapabilityKey> =
            std::collections::BTreeSet::new();
        for catch in catches {
            if let Some(tsp_syntax::ast::CatchBinding::Effect(effect)) = &catch.binding {
                if catch.guard.is_none() {
                    if let Some(info) = self.checked.effect_catches.get(&effect.span) {
                        handled.insert(crate::ty::CapabilityKey::effect(
                            info.effect_type,
                            &info.operation,
                        ));
                    }
                }
            }
        }
        let pushed = !handled.is_empty();
        if pushed {
            self.handled_effects.push(handled);
        }
        self.walk_block(body, module, env, owner, closure, depth + 1);
        if pushed {
            self.handled_effects.pop();
        }
        // Handler bodies run outside their own `try`: an operation performed
        // inside a handler propagates outward rather than recursively back
        // into this handler.
        for catch in catches {
            if let Some(guard) = &catch.guard {
                self.walk_expr(guard, module, env, owner, closure, depth);
            }
            self.walk_block(&catch.body, module, env, owner, closure, depth + 1);
        }
        if let Some(finally) = finally {
            self.walk_block(finally, module, env, owner, closure, depth + 1);
        }
    }

    /// Walks an assignment target. A plain `obj.prop = value` property write
    /// resolves the setter only; compound assignments and updates read the
    /// getter and write the setter.
    #[allow(clippy::too_many_arguments)]
    fn walk_assign_target(
        &mut self,
        target: &Expr,
        op: AssignOp,
        node: tsp_syntax::ast::NodeId,
        span: tsp_diagnostics::Span,
        module: crate::ModuleId,
        env: &LexicalEnv,
        owner: Option<&EffectNode>,
        closure: bool,
        depth: usize,
    ) {
        match &target.kind {
            ExprKind::Member {
                object, property, ..
            } => {
                self.walk_expr(object, module, env, owner, closure, depth);
                self.add_accessor_edge(
                    object,
                    property,
                    AccessorKind::Setter,
                    node,
                    span,
                    module,
                    env,
                    owner,
                    closure,
                );
                if op != AssignOp::Assign {
                    self.add_accessor_edge(
                        object,
                        property,
                        AccessorKind::Getter,
                        node,
                        span,
                        module,
                        env,
                        owner,
                        closure,
                    );
                }
            }
            ExprKind::Paren(inner) | ExprKind::As { expr: inner, .. } => {
                self.walk_assign_target(inner, op, node, span, module, env, owner, closure, depth);
            }
            _ => self.walk_expr(target, module, env, owner, closure, depth),
        }
    }

    /// Adds a capability edge from the current owner to the getter or setter
    /// effect node resolved for `object.property`.
    #[allow(clippy::too_many_arguments)]
    fn add_accessor_edge(
        &mut self,
        object: &Expr,
        property: &Ident,
        kind: AccessorKind,
        node: tsp_syntax::ast::NodeId,
        span: tsp_diagnostics::Span,
        module: crate::ModuleId,
        env: &LexicalEnv,
        owner: Option<&EffectNode>,
        closure: bool,
    ) {
        let Some(owner) = owner else {
            return;
        };
        let receiver_ty = self
            .checked
            .expr_types
            .get(&(module, object.id))
            .copied()
            .unwrap_or(TypeId::UNKNOWN);
        let Some(target) = self.accessor_effect_node(receiver_ty, &property.name, kind) else {
            return;
        };
        self.add_edge(owner, target, env, module, node, span, closure);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn analyze_call(
        &mut self,
        expr: &Expr,
        callee: &Expr,
        args: &[Argument],
        trailing_closure: Option<&BlockStmt>,
        module: crate::ModuleId,
        env: &LexicalEnv,
        owner: Option<&EffectNode>,
        closure: bool,
        depth: usize,
    ) {
        let key = (module, expr.id);
        let callee_ty = self
            .checked
            .expr_types
            .get(&(module, callee.id))
            .copied()
            .unwrap_or(TypeId::UNKNOWN);
        let resolved = self.checked.resolved_calls.get(&key).cloned();
        let mut overload = None;
        let mut target_symbol = None;
        match resolved.clone() {
            Some(ResolvedCall::Function {
                symbol,
                overload_index,
            }) => {
                overload = Some(overload_index);
                target_symbol = Some(symbol);
            }
            Some(ResolvedCall::Method {
                owner: class,
                name,
                overload_index,
            }) => {
                overload = Some(overload_index);
                target_symbol = self
                    .analysis
                    .symbols
                    .lookup_member_in_namespace(class, &name);
            }
            Some(ResolvedCall::Constructor {
                class_symbol,
                overload_index,
            }) => {
                overload = Some(overload_index);
                target_symbol = Some(class_symbol);
            }
            Some(ResolvedCall::ConstructValue { targets }) => {
                if let Some(owner) = owner {
                    for (class, index) in targets {
                        if let Some(ctor) = self
                            .world
                            .registry
                            .class(class)
                            .and_then(|info| info.constructors.get(index))
                        {
                            for capability in &ctor.injects {
                                self.add_requirement(
                                    owner,
                                    capability.clone(),
                                    env,
                                    module,
                                    expr.id,
                                    expr.span,
                                    closure,
                                    true,
                                );
                            }
                        }
                        self.add_edge(
                            owner,
                            EffectNode::Symbol(class),
                            env,
                            module,
                            expr.id,
                            expr.span,
                            closure,
                        );
                    }
                }
            }
            Some(ResolvedCall::OverloadValue { index }) => overload = Some(index),
            Some(ResolvedCall::OperatorProtocol { .. })
            | Some(ResolvedCall::CallableValue)
            | None => {}
        }

        if let Some(owner) = owner {
            if let Some(symbol) = target_symbol {
                self.add_edge(
                    owner,
                    EffectNode::Symbol(symbol),
                    env,
                    module,
                    expr.id,
                    expr.span,
                    closure,
                );
            }
            // Calling a forwarded `@Forward` parameter consumes a callback
            // supplied by our caller. Its concrete capability requirements are
            // checked at the instantiation site outside this body.
            let forwarded_inject_param = self.is_owner_inject_param(module, Some(owner), callee);
            for capability in
                callable_injects_in(self.arena(), &self.world.registry, callee_ty, overload)
            {
                // Invoking a forwarded `@Forward` callback consumes a
                // callback supplied by our caller. It does not add the
                // callback's contract to our own requirements, but a provider
                // supplied by this lexical scope (for example the local
                // `@Provide` in `withClock`) must still be recorded so the
                // callback can be invoked with the handler's capability bag.
                if forwarded_inject_param && !env.offers.contains_key(&capability) {
                    continue;
                }
                self.add_requirement(
                    owner, capability, env, module, expr.id, expr.span, closure, true,
                );
            }
        }

        // Invoking an operation on an `effect` handle requires that
        // operation; an enclosing unguarded handler for it eliminates the
        // requirement inside the `try` body. Operation members are registry
        // callables rather than AST methods, so their ordinary call resolution
        // is `CallableValue`; identify the receiver's nominal effect directly.
        if let Some(owner) = owner {
            if let ExprKind::Member {
                object, property, ..
            } = &callee.kind
            {
                let receiver_ty = self
                    .checked
                    .expr_types
                    .get(&(module, object.id))
                    .copied()
                    .unwrap_or(TypeId::UNKNOWN);
                let is_effect = matches!(
                    self.arena().get(receiver_ty),
                    crate::ty::Type::Nominal { symbol, .. }
                        if self.world.registry.is_effect(*symbol)
                );
                if is_effect {
                    let key = crate::ty::CapabilityKey::effect(receiver_ty, &property.name);
                    self.add_requirement(
                        owner, key, env, module, expr.id, expr.span, closure, true,
                    );
                }
            }
        }

        // Instantiate parameter-level `@Forward` slots at this call site.
        // A callback expression contributes both its concrete requirements and
        // (for an inline closure) an edge to its effect node, so requirements
        // inferred from the closure body follow the same forwarding path.
        let inject_params = self.call_inject_params(callee_ty, resolved.as_ref(), overload);
        if !inject_params.is_empty() {
            if let Some(slots) = self.checked.call_argument_slots.get(&key) {
                for slot in slots {
                    if !inject_params.contains(&slot.param_index) {
                        continue;
                    }
                    // Requirements declared by the parameter's own callable
                    // type (`@Inject(Eff)` on the parameter type) are handled
                    // by the callee; only the difference is forwarded to the
                    // caller: `injects(arg) \ injects(param_type)`.
                    let handled: std::collections::BTreeSet<_> = self
                        .call_param_injects(
                            callee_ty,
                            resolved.as_ref(),
                            overload,
                            slot.param_index,
                        )
                        .into_iter()
                        .collect();
                    match slot.argument {
                        CallArgument::Expr(node) => {
                            if let Some(argument) = args.iter().find(|arg| arg.expr.id == node) {
                                // Forwarding an `@Forward` parameter to another
                                // `@Forward` slot preserves the caller-supplied
                                // capability rather than making it a requirement
                                // of this body.
                                if self.is_owner_inject_param(module, owner, &argument.expr) {
                                    continue;
                                }
                                self.propagate_callback_requirement(
                                    &argument.expr,
                                    module,
                                    env,
                                    owner,
                                    closure,
                                    expr.id,
                                    expr.span,
                                    &handled,
                                );
                            }
                        }
                        CallArgument::TrailingClosure(span) => {
                            if let (Some(owner), Some(body)) = (owner, trailing_closure) {
                                if body.span == span {
                                    self.add_edge_subtracted(
                                        owner,
                                        EffectNode::Span(body.span),
                                        handled.clone(),
                                        env,
                                        module,
                                        expr.id,
                                        expr.span,
                                        closure,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        let _ = depth;
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn propagate_callback_requirement(
        &mut self,
        callback: &Expr,
        module: crate::ModuleId,
        env: &LexicalEnv,
        owner: Option<&EffectNode>,
        closure: bool,
        call_node: tsp_syntax::ast::NodeId,
        call_span: tsp_diagnostics::Span,
        handled: &std::collections::BTreeSet<crate::ty::CapabilityKey>,
    ) {
        let Some(owner) = owner else {
            return;
        };
        if matches!(
            callback.kind,
            ExprKind::ArrowFunction(_) | ExprKind::GeneratorFunction(_)
        ) {
            self.add_edge_subtracted(
                owner,
                EffectNode::Span(callback.span),
                handled.clone(),
                env,
                module,
                call_node,
                call_span,
                closure,
            );
        }
        let ty = self
            .checked
            .expr_types
            .get(&(module, callback.id))
            .copied()
            .unwrap_or(TypeId::UNKNOWN);
        for capability in callable_injects_in(self.arena(), &self.world.registry, ty, None) {
            if self.key_subtracted(&capability, handled) {
                continue;
            }
            self.add_requirement(
                owner, capability, env, module, call_node, call_span, closure, true,
            );
        }
    }

    pub(super) fn analyze_arrow(
        &mut self,
        arrow: &ArrowFnExpr,
        node_id: tsp_syntax::ast::NodeId,
        module: crate::ModuleId,
        env: &LexicalEnv,
        depth: usize,
    ) {
        let ty = self
            .checked
            .expr_types
            .get(&(module, node_id))
            .copied()
            .unwrap_or(TypeId::UNKNOWN);
        let explicit = callable_injects_in(self.arena(), &self.world.registry, ty, None);
        let node = EffectNode::Span(arrow.span);
        self.register_callable(node.clone(), None, explicit, false);
        self.without_handled_effects(|analyzer| match &arrow.body {
            ArrowBody::Block(block) => {
                analyzer.walk_block(block, module, env, Some(&node), true, depth + 1);
            }
            ArrowBody::Expr(expr) => {
                analyzer.walk_expr(expr, module, env, Some(&node), true, depth);
            }
        });
    }

    pub(super) fn analyze_generator(
        &mut self,
        generator: &GeneratorFnExpr,
        node_id: tsp_syntax::ast::NodeId,
        module: crate::ModuleId,
        env: &LexicalEnv,
        depth: usize,
    ) {
        let ty = self
            .checked
            .expr_types
            .get(&(module, node_id))
            .copied()
            .unwrap_or(TypeId::UNKNOWN);
        let explicit = callable_injects_in(self.arena(), &self.world.registry, ty, None);
        let node = EffectNode::Span(generator.span);
        self.register_callable(node.clone(), None, explicit, false);
        self.without_handled_effects(|analyzer| {
            analyzer.walk_block(&generator.body, module, env, Some(&node), true, depth + 1);
        });
    }
}
