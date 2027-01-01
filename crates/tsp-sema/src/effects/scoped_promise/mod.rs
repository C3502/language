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
//!
//! The implementation is split into focused modules:
//!
//! - [`state`] tracks promise tokens, taint, and per-token obligations;
//! - [`stmts`] walks statements, declarations, and block scopes;
//! - [`expr`] walks expressions, assignments, and calls.

mod expr;
mod state;
mod stmts;

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::{Diagnostic, DiagnosticBag, Span};
use tsp_syntax::ast::{Expr, ExprKind, ModuleItem, NodeId};

use super::{Analyzer, LexicalEnv, Offer};
use crate::module_graph::ModuleId;
use crate::symbol::SymbolId;
use crate::ty::{Type, TypeId};

use state::{Obligation, Taint, TokenRef};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct BlockId(usize);

struct BlockInfo {
    parent: Option<BlockId>,
    depth: usize,
}

struct UsingBinding {
    declaration: Span,
    depth: usize,
    block: BlockId,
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
    binding_taint: HashMap<SymbolId, Taint>,
    binding_block: HashMap<SymbolId, BlockId>,
    binding_span: HashMap<SymbolId, Span>,
    using_bindings: HashMap<SymbolId, UsingBinding>,
    /// Promise tokens that have not been definitely consumed by an `await`.
    /// Branch joins union the pending sets of their arms, so a token is only
    /// dropped once every path consumed it.
    pending: HashSet<u32>,
    /// Every promise token ever bound in a block, keyed by token id. This is
    /// kept independently of the binding's current value so overwriting a
    /// binding does not drop an earlier outstanding obligation.
    obligations: HashMap<u32, Obligation>,
    /// Static array index of tokens stored into a container so an indexed
    /// `await arr[i]` consumes only the selected element.
    token_slots: HashMap<u32, Option<i64>>,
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
            binding_taint: HashMap::new(),
            binding_block: HashMap::new(),
            binding_span: HashMap::new(),
            using_bindings: HashMap::new(),
            pending: HashSet::new(),
            obligations: HashMap::new(),
            token_slots: HashMap::new(),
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
        // Report every token owned by this block that was never definitely
        // consumed. Obligations are keyed by token, not by the binding's
        // current value, so overwritten promises are still reported.
        let mut outstanding: Vec<(Span, Span)> = self
            .obligations
            .iter()
            .filter(|(token, obligation)| obligation.block == id && self.pending.contains(token))
            .map(|(_, obligation)| (obligation.span, obligation.resource))
            .collect();
        outstanding.sort_by_key(|(span, _)| (span.source, span.start, span.end));
        for (span, resource) in outstanding {
            self.report(
                span,
                "`Scoped Promise` binding is not awaited before leaving its lexical block",
                "await this promise (or `Promise.all(...)`) before the block exits",
                Some(resource),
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

    fn expr_type(&self, module: ModuleId, node: NodeId) -> TypeId {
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
}
