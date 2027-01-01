//! `Scoped Promise` escape, discard, and unawaited-binding checks.
//!
//! Inside a lexical block that declares a `using` / `await using` resource,
//! a `Promise` derived from that resource is tied to the resource's block.
//! Such a promise must be awaited (directly or through a `Promise` combinator)
//! before it leaves the block, is discarded as a bare expression statement,
//! or the local binding holding it goes out of scope.
//!
//! The pass re-walks the AST after capability requirements have been
//! aggregated, so calling a function whose (possibly inferred) requirements
//! intersect a `@Provide using` binding in scope is recognized regardless of
//! declaration order.

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::{Diagnostic, DiagnosticBag, Span};
use tsp_syntax::ast::{
    ArrowBody, BlockStmt, ClassDeclaration, ClassMember, Declaration, Expr, ExprKind, ForTarget,
    FunctionDeclaration, ModuleItem, NamespaceItem, NodeId, ReturnValue, Statement, StmtKind,
    VariableKind,
};

use super::walk_support::is_container_mutator;
use super::walk_symbols::binding_symbol;
use super::{Analyzer, CapabilityKey, EffectNode, LexicalEnv, Offer};
use crate::check::{CapabilityAnnotation, ResolvedCall};
use crate::module_graph::ModuleId;
use crate::symbol::SymbolId;
use crate::ty::{Type, TypeId};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct BlockId(usize);

struct BlockInfo {
    parent: Option<BlockId>,
    depth: usize,
}

#[derive(Clone, Debug)]
struct UsingBinding {
    declaration: Span,
    depth: usize,
    block: BlockId,
}

/// Taint carried by an expression that evaluates to (or wraps) a `Promise`
/// derived from one or more scoped resources.
#[derive(Clone, Debug)]
struct Taint {
    /// Innermost using-block depth involved; used for ordering.
    depth: usize,
    /// Block of the scoped resource at `depth`.
    origin: BlockId,
    /// Declaration span of that scoped resource.
    resource: Span,
    /// Promise identities still pending. A taint is live while any token is
    /// not consumed by an `await`.
    tokens: Vec<u32>,
}

pub(super) fn check(analyzer: &Analyzer<'_>) -> DiagnosticBag {
    let mut pass = ScopedPromisePass::new(analyzer);
    pass.run();
    pass.diagnostics
}

struct ScopedPromisePass<'a, 'b> {
    analyzer: &'a Analyzer<'b>,
    diagnostics: DiagnosticBag,
    reported: HashSet<Span>,
    blocks: Vec<BlockInfo>,
    block_stack: Vec<BlockId>,
    /// Number of lexically enclosing `using` bindings before each block was
    /// entered. Restored on exit so sibling blocks start with the same count.
    block_active_using: Vec<usize>,
    active_using: usize,
    fn_boundaries: Vec<BlockId>,
    /// Pending promise taint returned by the innermost function-like body.
    /// Only resources declared outside that body reach this accumulator: a
    /// resource declared inside must be awaited before returning.
    return_taints: Vec<Option<Taint>>,
    /// Promise taint produced when calling an arrow/function expression.
    closure_expr_taints: HashMap<NodeId, Taint>,
    /// Promise taint produced when calling a binding initialized with a
    /// closure (or with another tainted closure binding).
    closure_binding_taints: HashMap<SymbolId, Taint>,
    block_tainted: Vec<Vec<SymbolId>>,
    binding_taint: HashMap<SymbolId, Taint>,
    binding_block: HashMap<SymbolId, BlockId>,
    binding_span: HashMap<SymbolId, Span>,
    using_bindings: HashMap<SymbolId, UsingBinding>,
    consumed: HashSet<u32>,
    next_token: u32,
}

impl<'a, 'b> ScopedPromisePass<'a, 'b> {
    fn new(analyzer: &'a Analyzer<'b>) -> Self {
        Self {
            analyzer,
            diagnostics: DiagnosticBag::new(),
            reported: HashSet::new(),
            blocks: Vec::new(),
            block_stack: Vec::new(),
            block_active_using: Vec::new(),
            active_using: 0,
            fn_boundaries: Vec::new(),
            return_taints: Vec::new(),
            closure_expr_taints: HashMap::new(),
            closure_binding_taints: HashMap::new(),
            block_tainted: Vec::new(),
            binding_taint: HashMap::new(),
            binding_block: HashMap::new(),
            binding_span: HashMap::new(),
            using_bindings: HashMap::new(),
            consumed: HashSet::new(),
            next_token: 0,
        }
    }

    fn run(&mut self) {
        let analyzer = self.analyzer;
        for module in analyzer.analysis.modules.iter() {
            if !analyzer.using_modules.contains(&module.id) {
                continue;
            }
            let mut env = LexicalEnv::default();
            self.enter_block(0, false);
            for item in &module.ast.items {
                match item {
                    ModuleItem::Statement(statement) => {
                        self.walk_statement(statement, module.id, &mut env, 0, false);
                    }
                    ModuleItem::ExportDefault(default) => {
                        if self.active_using > 0
                            || self.span_contains_using(default.expr.span, module.id)
                        {
                            let _ = self.walk_expr(&default.expr, module.id, &env);
                        }
                    }
                    ModuleItem::Import(_) | ModuleItem::Export(_) => {}
                }
            }
            let _ = self.exit_block(false);
        }
    }

    // ---------------------------------------------------------------------
    // Block bookkeeping
    // ---------------------------------------------------------------------

    fn enter_block(&mut self, depth: usize, function_body: bool) -> BlockId {
        let parent = self.block_stack.last().copied();
        let id = BlockId(self.blocks.len());
        self.blocks.push(BlockInfo { parent, depth });
        self.block_tainted.push(Vec::new());
        self.block_stack.push(id);
        self.block_active_using.push(self.active_using);
        if function_body {
            self.fn_boundaries.push(id);
            self.return_taints.push(None);
        }
        id
    }

    fn exit_block(&mut self, function_body: bool) -> Option<Taint> {
        let id = self.block_stack.pop().expect("block stack is non-empty");
        self.active_using = self
            .block_active_using
            .pop()
            .expect("block active-use stack is non-empty");
        let tainted = std::mem::take(&mut self.block_tainted[id.0]);
        for symbol in tainted {
            let Some(taint) = self.binding_taint.get(&symbol).cloned() else {
                continue;
            };
            if !self.is_live(&taint) {
                continue;
            }
            let span = self
                .binding_span
                .get(&symbol)
                .copied()
                .unwrap_or_else(|| self.analyzer.analysis.symbols.symbol(symbol).decl_span);
            self.report(
                span,
                "`Scoped Promise` binding is not awaited before leaving its lexical block",
                "await this promise (or `Promise.all(...)`) before the block exits",
                Some(taint.resource),
            );
        }
        if function_body {
            self.fn_boundaries.pop();
        }
        if function_body {
            self.return_taints.pop().flatten()
        } else {
            None
        }
    }

    fn current_block(&self) -> BlockId {
        *self.block_stack.last().expect("block stack is non-empty")
    }

    fn current_depth(&self) -> usize {
        self.blocks[self.current_block().0].depth
    }

    fn span_contains_using(&self, span: Span, module: ModuleId) -> bool {
        self.analyzer
            .using_spans
            .get(&module)
            .is_some_and(|using_spans| {
                using_spans.iter().any(|using| {
                    using.source == span.source
                        && using.start >= span.start
                        && using.end <= span.end
                })
            })
    }

    /// Whether `block` is `ancestor` or lexically nested inside it.
    fn is_within(&self, block: BlockId, ancestor: BlockId) -> bool {
        let mut current = Some(block);
        while let Some(id) = current {
            if id == ancestor {
                return true;
            }
            current = self.blocks[id.0].parent;
        }
        false
    }

    fn origin_inside_current_function(&self, origin: BlockId) -> bool {
        match self.fn_boundaries.last().copied() {
            Some(boundary) => self.is_within(origin, boundary),
            None => false,
        }
    }

    // ---------------------------------------------------------------------
    // Taint bookkeeping
    // ---------------------------------------------------------------------

    fn fresh_token(&mut self) -> u32 {
        self.next_token += 1;
        self.next_token
    }

    fn is_live(&self, taint: &Taint) -> bool {
        taint
            .tokens
            .iter()
            .any(|token| !self.consumed.contains(token))
    }

    fn live_taint(&self, taint: &Taint) -> Option<Taint> {
        if !self.is_live(taint) {
            return None;
        }
        let mut taint = taint.clone();
        taint.tokens.retain(|token| !self.consumed.contains(token));
        Some(taint)
    }

    fn consume(&mut self, taint: &Taint) {
        for token in &taint.tokens {
            self.consumed.insert(*token);
        }
    }

    fn record_closure_return(&mut self, taint: &Taint) {
        let live = self.live_taint(taint);
        let Some(slot) = self.return_taints.last_mut() else {
            return;
        };
        *slot = Self::merge(slot.take(), live);
    }

    /// The promise produced by invoking a closure expression or a binding
    /// holding one. Merely reading the closure itself is not a promise value.
    fn closure_taint_of_expr(&self, expr: &Expr, module: ModuleId) -> Option<Taint> {
        let expr = Self::peel(expr);
        let taint = match &expr.kind {
            ExprKind::Ident(_) => {
                let symbol = self.symbol_of(module, expr)?;
                self.closure_binding_taints.get(&symbol)?
            }
            ExprKind::ArrowFunction(_) | ExprKind::GeneratorFunction(_) => {
                self.closure_expr_taints.get(&expr.id)?
            }
            _ => return None,
        };
        self.live_taint(taint)
    }

    /// Each invocation creates a new pending promise; its tokens must not be
    /// shared with earlier or later calls to the same closure.
    fn invoked_closure_taint_of_expr(&mut self, expr: &Expr, module: ModuleId) -> Option<Taint> {
        let taint = self.closure_taint_of_expr(expr, module)?;
        let tokens = taint.tokens.iter().map(|_| self.fresh_token()).collect();
        Some(Taint { tokens, ..taint })
    }

    fn merge(a: Option<Taint>, b: Option<Taint>) -> Option<Taint> {
        match (a, b) {
            (None, other) | (other, None) => other,
            (Some(mut a), Some(b)) => {
                if b.depth > a.depth {
                    a.depth = b.depth;
                    a.origin = b.origin;
                    a.resource = b.resource;
                }
                for token in b.tokens {
                    if !a.tokens.contains(&token) {
                        a.tokens.push(token);
                    }
                }
                Some(a)
            }
        }
    }

    fn register_binding_taint(&mut self, symbol: SymbolId, taint: Taint) {
        self.binding_taint.insert(symbol, taint);
        if let Some(block) = self.binding_block.get(&symbol).copied() {
            let list = &mut self.block_tainted[block.0];
            if !list.contains(&symbol) {
                list.push(symbol);
            }
        }
    }

    fn is_local_target(&self, target: Option<BlockId>, taint: &Taint) -> bool {
        target.is_some_and(|block| self.is_within(block, taint.origin))
    }

    // ---------------------------------------------------------------------
    // Diagnostics
    // ---------------------------------------------------------------------

    fn already_reported(&self, span: Span) -> bool {
        self.analyzer.diagnostics.iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E4073")
                && diagnostic
                    .labels
                    .iter()
                    .any(|label| label.is_primary && label.span == span)
        })
    }

    fn report(&mut self, span: Span, message: &str, label: &str, secondary: Option<Span>) {
        if self.reported.contains(&span) || self.already_reported(span) {
            return;
        }
        self.reported.insert(span);
        let mut diagnostic = Diagnostic::error(message.to_owned())
            .with_code("E4073")
            .with_primary(span, label.to_owned());
        if let Some(secondary) = secondary {
            diagnostic = diagnostic.with_secondary(
                secondary,
                "this scoped resource is released when its block exits".to_owned(),
            );
        }
        self.diagnostics.push(diagnostic);
    }

    fn report_escape(&mut self, span: Span, taint: &Taint, label: &str) {
        self.report(
            span,
            "Promise derived from a scoped resource escapes its lexical block without `await`",
            label,
            Some(taint.resource),
        );
    }

    fn report_discard(&mut self, span: Span, taint: &Taint) {
        self.report(
            span,
            "Promise derived from a scoped resource is discarded without `await`",
            "await this promise or bind it so it can be awaited before the block exits",
            Some(taint.resource),
        );
    }

    // ---------------------------------------------------------------------
    // Types and symbols
    // ---------------------------------------------------------------------

    fn expr_type(&self, module: ModuleId, node: tsp_syntax::ast::NodeId) -> TypeId {
        self.analyzer
            .checked
            .expr_types
            .get(&(module, node))
            .copied()
            .unwrap_or(TypeId::UNKNOWN)
    }

    fn type_contains_promise(&self, ty: TypeId, depth: u32) -> bool {
        if depth > 16 {
            return false;
        }
        let arena = &self.analyzer.world.arena;
        match arena.get(ty) {
            Type::Nominal { symbol, args } => {
                if arena.well_known().is_promise(*symbol) {
                    return true;
                }
                args.iter()
                    .any(|arg| self.type_contains_promise(*arg, depth + 1))
            }
            Type::Union(items) | Type::Intersection(items) => items
                .iter()
                .any(|item| self.type_contains_promise(*item, depth + 1)),
            Type::Tuple { elements, .. } => elements
                .iter()
                .any(|element| self.type_contains_promise(element.ty, depth + 1)),
            _ => false,
        }
    }

    fn symbol_of(&self, module: ModuleId, expr: &Expr) -> Option<SymbolId> {
        self.analyzer
            .analysis
            .value_refs
            .get(&(module, expr.id))
            .copied()
    }

    fn peel(expr: &Expr) -> &Expr {
        let mut expr = expr;
        loop {
            match &expr.kind {
                ExprKind::Paren(inner) | ExprKind::As { expr: inner, .. } => expr = inner,
                _ => return expr,
            }
        }
    }

    fn root_symbol(&self, expr: &Expr, module: ModuleId) -> Option<SymbolId> {
        match &Self::peel(expr).kind {
            ExprKind::Ident(_) => self.symbol_of(module, Self::peel(expr)),
            ExprKind::Member { object, .. } | ExprKind::Index { object, .. } => {
                self.root_symbol(object, module)
            }
            _ => None,
        }
    }

    /// The `using` / `await using` binding that `callee` is a direct
    /// member/property call on (`db.query(...)` -> `db`).
    fn direct_using_binding(&self, callee: &Expr, module: ModuleId) -> Option<SymbolId> {
        let object = match &Self::peel(callee).kind {
            ExprKind::Member { object, .. } | ExprKind::Index { object, .. } => object.as_ref(),
            _ => return None,
        };
        let object = Self::peel(object);
        if !matches!(object.kind, ExprKind::Ident(_)) {
            return None;
        }
        let symbol = self.symbol_of(module, object)?;
        self.using_bindings.contains_key(&symbol).then_some(symbol)
    }

    /// Capability requirements of the call resolved at `expr` (which may be a
    /// function, method, constructor, or function value).
    fn call_requirements(
        &self,
        module: ModuleId,
        expr: &Expr,
        callee: &Expr,
    ) -> Vec<CapabilityKey> {
        let resolved = self.analyzer.checked.resolved_calls.get(&(module, expr.id));
        let callee_ty = self.expr_type(module, callee.id);
        let mut keys: Vec<CapabilityKey> = Vec::new();
        match resolved {
            Some(ResolvedCall::Function { symbol, .. }) => {
                keys.extend(
                    self.analyzer
                        .effective_requirements(&EffectNode::Symbol(*symbol)),
                );
            }
            Some(ResolvedCall::Method { owner, name, .. }) => {
                if let Some(symbol) = self
                    .analyzer
                    .analysis
                    .symbols
                    .lookup_member_in_namespace(*owner, name)
                {
                    keys.extend(
                        self.analyzer
                            .effective_requirements(&EffectNode::Symbol(symbol)),
                    );
                }
            }
            Some(ResolvedCall::Constructor { class_symbol, .. }) => {
                keys.extend(
                    self.analyzer
                        .effective_requirements(&EffectNode::Symbol(*class_symbol)),
                );
            }
            Some(ResolvedCall::ConstructValue { targets }) => {
                for (class, _) in targets {
                    keys.extend(
                        self.analyzer
                            .effective_requirements(&EffectNode::Symbol(*class)),
                    );
                }
            }
            Some(ResolvedCall::OverloadValue { index }) => {
                keys.extend(super::callable_injects_in(
                    self.analyzer.arena(),
                    callee_ty,
                    Some(*index),
                ));
            }
            _ => {
                keys.extend(super::callable_injects_in(
                    self.analyzer.arena(),
                    callee_ty,
                    None,
                ));
            }
        }
        keys
    }

    fn using_taint_for(&self, binding: &UsingBinding) -> Taint {
        Taint {
            depth: binding.depth,
            origin: binding.block,
            resource: binding.declaration,
            tokens: Vec::new(),
        }
    }

    /// A scoped promise dependency introduced by calling a callee whose
    /// required capabilities are offered by a `@Provide using` binding.
    fn capability_taint(
        &self,
        module: ModuleId,
        expr: &Expr,
        callee: &Expr,
        env: &LexicalEnv,
    ) -> Option<Taint> {
        let mut best: Option<Taint> = None;
        for key in self.call_requirements(module, expr, callee) {
            let Some(offer) = env.offers.get(&key) else {
                continue;
            };
            let Some(binding) = self.using_bindings.get(&offer.symbol) else {
                continue;
            };
            best = Self::merge(best, Some(self.using_taint_for(binding)));
        }
        best
    }

    // ---------------------------------------------------------------------
    // Assignment and container stores
    // ---------------------------------------------------------------------

    fn handle_assignment(&mut self, left: &Expr, taint: &Taint, module: ModuleId, span: Span) {
        match &Self::peel(left).kind {
            ExprKind::Ident(_) => {
                let Some(symbol) = self.symbol_of(module, left) else {
                    self.report_escape(span, taint, "await this promise before storing it");
                    return;
                };
                let target = self.binding_block.get(&symbol).copied();
                if self.is_local_target(target, taint) {
                    self.register_binding_taint(symbol, taint.clone());
                } else {
                    self.report_escape(
                        span,
                        taint,
                        "this outer binding outlives the scoped block; await the promise first",
                    );
                }
            }
            ExprKind::Member { object, .. } | ExprKind::Index { object, .. } => {
                self.handle_container_store(object, taint, span, module);
            }
            _ => {}
        }
    }

    fn handle_container_store(
        &mut self,
        container: &Expr,
        taint: &Taint,
        span: Span,
        module: ModuleId,
    ) {
        match self.root_symbol(container, module) {
            Some(symbol)
                if self.is_local_target(self.binding_block.get(&symbol).copied(), taint) =>
            {
                let merged = match self.binding_taint.get(&symbol).cloned() {
                    Some(existing) => Self::merge(Some(existing), Some(taint.clone())),
                    None => Some(taint.clone()),
                };
                if let Some(merged) = merged {
                    self.register_binding_taint(symbol, merged);
                }
            }
            _ => {
                self.report_escape(
                    span,
                    taint,
                    "this outer container outlives the scoped block; await the promise first",
                );
            }
        }
    }

    // ---------------------------------------------------------------------
    // Statements
    // ---------------------------------------------------------------------

    fn walk_block(
        &mut self,
        block: &BlockStmt,
        module: ModuleId,
        env: &LexicalEnv,
        depth: usize,
        function_body: bool,
    ) -> Option<Taint> {
        let mut env = env.clone();
        self.enter_block(depth, function_body);
        let statement_count = block.statements.len();
        for (index, statement) in block.statements.iter().enumerate() {
            self.walk_statement(
                statement,
                module,
                &mut env,
                depth,
                function_body && index + 1 == statement_count,
            );
        }
        self.exit_block(function_body)
    }

    fn walk_nested_statement(
        &mut self,
        statement: &Statement,
        module: ModuleId,
        env: &LexicalEnv,
        depth: usize,
    ) {
        let active_using = self.active_using;
        let mut nested = env.clone();
        self.walk_statement(statement, module, &mut nested, depth, false);
        self.active_using = active_using;
    }

    fn walk_statement(
        &mut self,
        statement: &Statement,
        module: ModuleId,
        env: &mut LexicalEnv,
        depth: usize,
        is_tail: bool,
    ) {
        if self.active_using == 0 && !self.span_contains_using(statement.span, module) {
            return;
        }
        match &statement.kind {
            StmtKind::Block(block) => {
                let _ = self.walk_block(block, module, env, depth + 1, false);
            }
            StmtKind::Variable(variable) => {
                let taint = variable
                    .default
                    .as_ref()
                    .and_then(|default| self.walk_expr(default, module, env));
                let closure_taint = variable
                    .default
                    .as_ref()
                    .and_then(|default| self.closure_taint_of_expr(default, module));
                let Some(symbol) = binding_symbol(self.analyzer.analysis, &variable.pattern) else {
                    return;
                };
                let block = self.current_block();
                self.binding_block.insert(symbol, block);
                self.binding_span.insert(symbol, variable.span);
                if variable.kind == VariableKind::Using {
                    self.using_bindings.insert(
                        symbol,
                        UsingBinding {
                            declaration: variable.span,
                            depth: self.blocks[block.0].depth,
                            block,
                        },
                    );
                    self.active_using += 1;
                }
                self.install_provides(statement, symbol, env);
                if let Some(taint) = taint.and_then(|taint| self.live_taint(&taint)) {
                    self.register_binding_taint(symbol, taint);
                }
                if let Some(taint) = closure_taint {
                    self.closure_binding_taints.insert(symbol, taint);
                }
            }
            StmtKind::If(item) => {
                let _ = self.walk_expr(&item.condition, module, env);
                self.walk_nested_statement(&item.then_branch, module, env, depth + 1);
                if let Some(branch) = &item.else_branch {
                    self.walk_nested_statement(branch, module, env, depth + 1);
                }
            }
            StmtKind::While(item) => {
                let _ = self.walk_expr(&item.condition, module, env);
                self.walk_nested_statement(&item.body, module, env, depth + 1);
            }
            StmtKind::DoWhile(item) => {
                self.walk_nested_statement(&item.body, module, env, depth + 1);
                let _ = self.walk_expr(&item.condition, module, env);
            }
            StmtKind::For(item) => {
                let active_using = self.active_using;
                if let Some(target) = &item.init {
                    self.walk_for_target(target, module, env, depth);
                }
                if let Some(condition) = &item.condition {
                    let _ = self.walk_expr(condition, module, env);
                }
                if let Some(update) = &item.update {
                    let _ = self.walk_expr(update, module, env);
                }
                self.walk_nested_statement(&item.body, module, env, depth + 1);
                self.active_using = active_using;
            }
            StmtKind::ForIn(item) => {
                let active_using = self.active_using;
                self.walk_for_target(&item.target, module, env, depth);
                let _ = self.walk_expr(&item.iterable, module, env);
                self.walk_nested_statement(&item.body, module, env, depth + 1);
                self.active_using = active_using;
            }
            StmtKind::ForOf(item) => {
                let active_using = self.active_using;
                self.walk_for_target(&item.target, module, env, depth);
                let _ = self.walk_expr(&item.iterable, module, env);
                self.walk_nested_statement(&item.body, module, env, depth + 1);
                self.active_using = active_using;
            }
            StmtKind::Return(item) => {
                if let Some(ReturnValue::Expr(expr)) = &item.value {
                    let taint = self.walk_expr(expr, module, env);
                    if let Some(taint) = taint.and_then(|taint| self.live_taint(&taint)) {
                        if self.origin_inside_current_function(taint.origin) {
                            self.report_escape(
                                item.span,
                                &taint,
                                "await this promise before returning from the scoped block",
                            );
                        } else {
                            self.record_closure_return(&taint);
                        }
                    }
                }
            }
            StmtKind::Throw(item) => {
                let _ = self.walk_expr(&item.value, module, env);
            }
            StmtKind::Try(item) => {
                let _ = self.walk_block(&item.body, module, env, depth + 1, false);
                for catch in &item.catches {
                    if let Some(guard) = &catch.guard {
                        let _ = self.walk_expr(guard, module, env);
                    }
                    let _ = self.walk_block(&catch.body, module, env, depth + 1, false);
                }
                if let Some(finally) = &item.finally {
                    let _ = self.walk_block(finally, module, env, depth + 1, false);
                }
            }
            StmtKind::Expr {
                expr,
                has_semicolon,
            } => {
                let taint = self.walk_expr(expr, module, env);
                if let Some(taint) = taint.and_then(|taint| self.live_taint(&taint)) {
                    if is_tail && !has_semicolon {
                        if self.origin_inside_current_function(taint.origin) {
                            self.report_escape(
                                expr.span,
                                &taint,
                                "await this promise before returning from the scoped block",
                            );
                        } else {
                            self.record_closure_return(&taint);
                        }
                    } else if !is_assignment_expr(expr) {
                        self.report_discard(expr.span, &taint);
                    }
                }
            }
            StmtKind::Decl(declaration) => self.walk_declaration(declaration, module, env, depth),
            StmtKind::TypeAlias(_) | StmtKind::Break(_) | StmtKind::Continue(_) => {}
        }
    }

    fn walk_for_target(
        &mut self,
        target: &ForTarget,
        module: ModuleId,
        env: &LexicalEnv,
        _depth: usize,
    ) {
        match target {
            ForTarget::Expr(expr) => {
                let _ = self.walk_expr(expr, module, env);
            }
            ForTarget::Variable(variable) if variable.kind == VariableKind::Using => {
                let Some(symbol) = binding_symbol(self.analyzer.analysis, &variable.pattern) else {
                    return;
                };
                let block = self.current_block();
                self.binding_block.insert(symbol, block);
                self.binding_span.insert(symbol, variable.span);
                self.using_bindings.insert(
                    symbol,
                    UsingBinding {
                        declaration: variable.span,
                        depth: self.blocks[block.0].depth,
                        block,
                    },
                );
                self.active_using += 1;
            }
            ForTarget::Variable(_) => {}
        }
    }

    fn install_provides(&self, statement: &Statement, symbol: SymbolId, env: &mut LexicalEnv) {
        for annotation in &statement.annotations {
            if self.analyzer.capability_macro_name(annotation) != Some("Provide") {
                continue;
            }
            let Some(CapabilityAnnotation::Provide { keys }) = self
                .analyzer
                .checked
                .capability_annotations
                .get(&annotation.span)
            else {
                continue;
            };
            for key in keys {
                env.offers.insert(key.clone(), Offer { symbol });
            }
        }
    }

    // ---------------------------------------------------------------------
    // Declarations
    // ---------------------------------------------------------------------

    fn walk_declaration(
        &mut self,
        declaration: &Declaration,
        module: ModuleId,
        env: &mut LexicalEnv,
        depth: usize,
    ) {
        match declaration {
            Declaration::Function(function) => {
                self.walk_function(function, module, env, depth);
            }
            Declaration::Class(class) => self.walk_class(class, module, env, depth),
            Declaration::Namespace(namespace) => {
                for item in &namespace.items {
                    if let NamespaceItem::Statement(statement) = item {
                        let mut nested = env.clone();
                        self.walk_statement(statement, module, &mut nested, depth, false);
                    }
                }
            }
            Declaration::DeclareGlobal(global) => {
                let mut nested = env.clone();
                for statement in &global.statements {
                    self.walk_statement(statement, module, &mut nested, depth, false);
                }
            }
            _ => {}
        }
    }

    fn walk_function(
        &mut self,
        function: &FunctionDeclaration,
        module: ModuleId,
        env: &LexicalEnv,
        depth: usize,
    ) {
        if let Some(body) = &function.body {
            let returned = self.walk_block(body, module, env, depth + 1, true);
            if let (Some(name), Some(taint)) = (&function.name, returned) {
                if let Some(symbol) = self.analyzer.analysis.span_refs.get(&name.span).copied() {
                    self.closure_binding_taints.insert(symbol, taint);
                }
            }
        }
    }

    fn walk_class(
        &mut self,
        class: &ClassDeclaration,
        module: ModuleId,
        env: &LexicalEnv,
        depth: usize,
    ) {
        for member in &class.members {
            match member {
                ClassMember::Field {
                    default: Some(init),
                    ..
                } => {
                    let _ = self.walk_expr(init, module, env);
                }
                ClassMember::Method {
                    body: Some(body), ..
                }
                | ClassMember::Constructor {
                    body: Some(body), ..
                }
                | ClassMember::Getter {
                    body: Some(body), ..
                }
                | ClassMember::Setter {
                    body: Some(body), ..
                } => {
                    let _ = self.walk_block(body, module, env, depth + 1, true);
                }
                ClassMember::StaticBlock { body, .. } => {
                    let _ = self.walk_block(body, module, env, depth + 1, false);
                }
                _ => {}
            }
        }
    }

    // ---------------------------------------------------------------------
    // Expressions
    // ---------------------------------------------------------------------

    fn walk_expr(&mut self, expr: &Expr, module: ModuleId, env: &LexicalEnv) -> Option<Taint> {
        match &expr.kind {
            ExprKind::Literal(_)
            | ExprKind::This
            | ExprKind::Super
            | ExprKind::Import(_)
            | ExprKind::Quote(_) => None,
            ExprKind::Ident(_) => {
                let symbol = self.symbol_of(module, expr)?;
                let taint = self.binding_taint.get(&symbol)?.clone();
                self.live_taint(&taint)
            }
            ExprKind::Paren(inner) | ExprKind::As { expr: inner, .. } => {
                self.walk_expr(inner, module, env)
            }
            ExprKind::Array(elements) => {
                let mut acc: Option<Taint> = None;
                for element in elements.iter().flatten() {
                    let taint = self.walk_expr(&element.expr, module, env);
                    acc = Self::merge(acc, taint);
                }
                acc
            }
            ExprKind::Unary { operand, .. } => self.walk_expr(operand, module, env),
            ExprKind::Update { operand, .. } => {
                let _ = self.walk_expr(operand, module, env);
                None
            }
            ExprKind::Binary { op, left, right } => {
                let left_taint = self.walk_expr(left, module, env);
                let right_taint = self.walk_expr(right, module, env);
                match op {
                    tsp_syntax::ast::BinaryOp::LogicalAnd
                    | tsp_syntax::ast::BinaryOp::LogicalOr
                    | tsp_syntax::ast::BinaryOp::NullishCoalescing => {
                        Self::merge(left_taint, right_taint)
                    }
                    _ => None,
                }
            }
            ExprKind::Assign { left, right, .. } => {
                let taint = self.walk_expr(right, module, env);
                let _ = self.walk_expr(left, module, env);
                if let Some(live) = taint.clone().and_then(|taint| self.live_taint(&taint)) {
                    self.handle_assignment(left, &live, module, left.span);
                }
                taint
            }
            ExprKind::Conditional {
                condition,
                then_branch,
                else_branch,
            } => {
                let _ = self.walk_expr(condition, module, env);
                let then_taint = self.walk_expr(then_branch, module, env);
                let else_taint = self.walk_expr(else_branch, module, env);
                Self::merge(then_taint, else_taint)
            }
            ExprKind::InstanceOf { expr: inner, .. } => {
                let _ = self.walk_expr(inner, module, env);
                None
            }
            ExprKind::Await(inner) => {
                if let Some(taint) = self.walk_expr(inner, module, env) {
                    self.consume(&taint);
                }
                None
            }
            ExprKind::Yield { value, .. } => {
                if let Some(tsp_syntax::ast::YieldValue::Expr(value)) = value {
                    let _ = self.walk_expr(value, module, env);
                }
                None
            }
            ExprKind::Member { object, .. } => self.walk_expr(object, module, env),
            ExprKind::Index { object, index, .. } => {
                let object_taint = self.walk_expr(object, module, env);
                let index_taint = self.walk_expr(index, module, env);
                Self::merge(object_taint, index_taint)
            }
            ExprKind::Template(template) => {
                for part in &template.parts {
                    if let tsp_syntax::ast::TemplatePart::Interpolation(part) = part {
                        let _ = self.walk_expr(&part.expr, module, env);
                    }
                }
                None
            }
            ExprKind::ArrowFunction(arrow) => {
                let returned = match &arrow.body {
                    ArrowBody::Block(block) => {
                        let depth = self.current_depth() + 1;
                        self.walk_block(block, module, env, depth, true)
                    }
                    ArrowBody::Expr(body) => self
                        .walk_expr(body, module, env)
                        .and_then(|taint| self.live_taint(&taint)),
                };
                if let Some(taint) = returned {
                    self.closure_expr_taints.insert(expr.id, taint);
                }
                None
            }
            ExprKind::GeneratorFunction(generator) => {
                let depth = self.current_depth() + 1;
                let _ = self.walk_block(&generator.body, module, env, depth, true);
                None
            }
            ExprKind::Match(matched) => {
                let _ = self.walk_expr(&matched.scrutinee, module, env);
                let mut acc: Option<Taint> = None;
                for arm in &matched.arms {
                    match &arm.body {
                        tsp_syntax::ast::MatchArmBody::Expr(expr) => {
                            let taint = self.walk_expr(expr, module, env);
                            acc = Self::merge(acc, taint);
                        }
                        tsp_syntax::ast::MatchArmBody::Block(block) => {
                            let depth = self.current_depth() + 1;
                            let _ = self.walk_block(block, module, env, depth, false);
                        }
                    }
                }
                acc
            }
            ExprKind::Try(try_expr) => {
                let depth = self.current_depth() + 1;
                let mut acc = self.walk_block(&try_expr.body, module, env, depth, false);
                for catch in &try_expr.catches {
                    if let Some(guard) = &catch.guard {
                        let _ = self.walk_expr(guard, module, env);
                    }
                    let depth = self.current_depth() + 1;
                    let taint = self.walk_block(&catch.body, module, env, depth, false);
                    acc = Self::merge(acc, taint);
                }
                if let Some(finally) = &try_expr.finally {
                    let depth = self.current_depth() + 1;
                    let _ = self.walk_block(finally, module, env, depth, false);
                }
                acc
            }
            ExprKind::Call {
                callee,
                args,
                trailing_closure,
                ..
            } => self.walk_call(expr, callee, args, trailing_closure.as_ref(), module, env),
        }
    }

    fn walk_call(
        &mut self,
        expr: &Expr,
        callee: &Expr,
        args: &[tsp_syntax::ast::Argument],
        trailing_closure: Option<&BlockStmt>,
        module: ModuleId,
        env: &LexicalEnv,
    ) -> Option<Taint> {
        let callee_taint = self.walk_expr(callee, module, env);
        let mut arg_taint: Option<Taint> = None;
        for argument in args {
            let taint = self.walk_expr(&argument.expr, module, env);
            arg_taint = Self::merge(arg_taint, taint);
            arg_taint = Self::merge(
                arg_taint,
                self.invoked_closure_taint_of_expr(&argument.expr, module),
            );
        }
        if let Some(body) = trailing_closure {
            let depth = self.current_depth() + 1;
            let _ = self.walk_block(body, module, env, depth, true);
        }

        // Storing a scoped promise into a container through a mutating method
        // (`outer.push(p)`) escapes unless the container lives in the same
        // (or a nested) block as the scoped resource.
        if let ExprKind::Member {
            object, property, ..
        } = &callee.kind
        {
            if is_container_mutator(&property.name) {
                if let Some(live) = arg_taint.clone().and_then(|taint| self.live_taint(&taint)) {
                    self.handle_container_store(object, &live, expr.span, module);
                }
            }
        }

        if !self.type_contains_promise(self.expr_type(module, expr.id), 0) {
            return None;
        }

        let mut best: Option<Taint> = None;
        if let Some(symbol) = self.direct_using_binding(callee, module) {
            if let Some(binding) = self.using_bindings.get(&symbol) {
                best = Self::merge(best, Some(self.using_taint_for(binding)));
            }
        }
        best = Self::merge(best, self.capability_taint(module, expr, callee, env));
        best = Self::merge(best, self.invoked_closure_taint_of_expr(callee, module));
        if let Some(taint) = callee_taint.and_then(|taint| self.live_taint(&taint)) {
            best = Self::merge(best, Some(taint));
        }
        if let Some(taint) = arg_taint.and_then(|taint| self.live_taint(&taint)) {
            best = Self::merge(best, Some(taint));
        }
        let mut result = best?;
        let fresh = self.fresh_token();
        result.tokens.push(fresh);
        Some(result)
    }
}

fn is_assignment_expr(expr: &Expr) -> bool {
    matches!(ScopedPromisePass::peel(expr).kind, ExprKind::Assign { .. })
}
