//! Token, taint, and obligation bookkeeping for scoped promises.
//!
//! Every promise derived from a scoped resource is represented by a unique
//! token. Tokens flow through [`Taint`] values so that `await` can consume
//! them, while [`Obligation`] records are kept independently of any binding's
//! current value so overwriting a variable cannot erase an earlier promise.

use std::collections::HashSet;

use tsp_diagnostics::Span;

use super::super::{CapabilityKey, EffectNode, LexicalEnv};
use super::{BlockId, ScopedPromisePass};
use crate::check::ResolvedCall;
use crate::module_graph::ModuleId;
use crate::symbol::SymbolId;
use tsp_syntax::ast::{Expr, ExprKind};

/// A token carried by a tainted expression.
///
/// `definite` is `true` when the token flows into the value on every path
/// that produces the value. A token that is only carried by one arm of a
/// conditional (or one arm of a `match`) is conditional: awaiting the merged
/// value does not definitely await that token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct TokenRef {
    pub(super) id: u32,
    pub(super) definite: bool,
}

impl TokenRef {
    pub(super) fn definite(id: u32) -> Self {
        Self { id, definite: true }
    }
}

/// Taint carried by an expression that evaluates to (or wraps) a `Promise`
/// derived from one or more scoped resources.
#[derive(Clone, Debug)]
pub(super) struct Taint {
    /// Innermost using-block depth involved; used for ordering.
    pub(super) depth: usize,
    /// Block of the scoped resource at `depth`.
    pub(super) origin: BlockId,
    /// Declaration span of that scoped resource.
    pub(super) resource: Span,
    /// Promise identities still pending.
    pub(super) tokens: Vec<TokenRef>,
}

/// The place a token must be awaited before leaving its owning block.
///
/// Obligations are keyed by token id and never replaced when a binding is
/// reassigned, so an overwritten promise stays outstanding.
#[derive(Clone, Debug)]
pub(super) struct Obligation {
    pub(super) block: BlockId,
    pub(super) span: Span,
    pub(super) resource: Span,
}

impl<'a, 'b> ScopedPromisePass<'a, 'b> {
    pub(super) fn fresh_token(&mut self) -> u32 {
        self.next_token += 1;
        let id = self.next_token;
        self.pending.insert(id);
        id
    }

    pub(super) fn is_live(&self, taint: &Taint) -> bool {
        taint
            .tokens
            .iter()
            .any(|token| self.pending.contains(&token.id))
    }

    pub(super) fn live_taint(&self, taint: &Taint) -> Option<Taint> {
        if !self.is_live(taint) {
            return None;
        }
        let mut taint = taint.clone();
        taint
            .tokens
            .retain(|token| self.pending.contains(&token.id));
        Some(taint)
    }

    /// `await` only definitely consumes tokens that flow into the awaited
    /// value on every path. Conditional tokens stay pending until awaited on
    /// all paths.
    pub(super) fn consume(&mut self, taint: &Taint) {
        for token in &taint.tokens {
            if token.definite {
                self.pending.remove(&token.id);
            }
        }
    }

    pub(super) fn record_closure_return(&mut self, taint: &Taint) {
        let live = self.live_taint(taint);
        let Some(slot) = self.return_taints.last_mut() else {
            return;
        };
        *slot = Self::merge(slot.take(), live);
    }

    /// The promise produced by invoking a closure expression or a binding
    /// holding one. Merely reading the closure itself is not a promise value.
    pub(super) fn closure_taint_of_expr(&self, expr: &Expr, module: ModuleId) -> Option<Taint> {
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
    pub(super) fn invoked_closure_taint_of_expr(
        &mut self,
        expr: &Expr,
        module: ModuleId,
    ) -> Option<Taint> {
        let taint = self.closure_taint_of_expr(expr, module)?;
        let tokens = taint
            .tokens
            .iter()
            .map(|token| TokenRef {
                id: self.fresh_token(),
                definite: token.definite,
            })
            .collect();
        Some(Taint { tokens, ..taint })
    }

    pub(super) fn merge(a: Option<Taint>, b: Option<Taint>) -> Option<Taint> {
        match (a, b) {
            (None, other) | (other, None) => other,
            (Some(mut a), Some(b)) => {
                if b.depth > a.depth {
                    a.depth = b.depth;
                    a.origin = b.origin;
                    a.resource = b.resource;
                }
                for token in b.tokens {
                    if let Some(existing) = a.tokens.iter_mut().find(|t| t.id == token.id) {
                        existing.definite = existing.definite && token.definite;
                    } else {
                        a.tokens.push(token);
                    }
                }
                Some(a)
            }
        }
    }

    /// Merge the result taints of alternative branches (`?:`, `match`),
    /// marking tokens that were already pending before the branch and flow
    /// into the value on only some paths as conditional.
    pub(super) fn merge_alternatives(
        pending_before: &HashSet<u32>,
        taints: &[Option<Taint>],
    ) -> Option<Taint> {
        let mut merged: Option<Taint> = None;
        for taint in taints {
            merged = Self::merge(merged, taint.clone());
        }
        let mut merged = merged?;
        for token in &mut merged.tokens {
            let carried_by_all = taints.iter().all(|taint| {
                taint.as_ref().is_some_and(|taint| {
                    taint
                        .tokens
                        .iter()
                        .any(|candidate| candidate.id == token.id)
                })
            });
            if pending_before.contains(&token.id) && !carried_by_all {
                token.definite = false;
            }
        }
        Some(merged)
    }

    /// Register that `symbol` currently holds `taint`. Obligations are keyed
    /// by token, so reassigning the binding keeps earlier tokens outstanding.
    pub(super) fn register_binding_taint(&mut self, symbol: SymbolId, taint: Taint) {
        if let (Some(block), Some(span)) = (
            self.binding_block.get(&symbol).copied(),
            self.binding_span.get(&symbol).copied(),
        ) {
            for token in &taint.tokens {
                self.obligations.entry(token.id).or_insert(Obligation {
                    block,
                    span,
                    resource: taint.resource,
                });
            }
        }
        self.binding_taint.insert(symbol, taint);
    }

    pub(super) fn is_local_target(&self, target: Option<BlockId>, taint: &Taint) -> bool {
        target.is_some_and(|block| self.is_within(block, taint.origin))
    }

    /// Static integer index of an index expression, when statically known.
    pub(super) fn literal_index(expr: &Expr) -> Option<i64> {
        match &Self::peel(expr).kind {
            ExprKind::Literal(literal) => match &literal.kind {
                tsp_syntax::ast::LiteralKind::Int(text) => text.parse::<i64>().ok(),
                _ => None,
            },
            _ => None,
        }
    }

    /// Restrict a container taint to the element selected by an index
    /// expression. `await arr[0]` therefore only consumes the element stored
    /// at index 0 (or values stored through computed keys), leaving other
    /// elements of `arr` pending.
    pub(super) fn filter_index(&self, taint: Taint, literal: Option<i64>) -> Option<Taint> {
        let mut taint = taint;
        taint
            .tokens
            .retain(|token| match self.token_slots.get(&token.id) {
                Some(Some(slot)) => literal == Some(*slot),
                _ => true,
            });
        if taint.tokens.is_empty() {
            None
        } else {
            Some(taint)
        }
    }

    /// Capability requirements of the call resolved at `expr` (which may be a
    /// function, method, constructor, or function value).
    pub(super) fn call_requirements(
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
                keys.extend(super::super::callable_injects_in(
                    self.analyzer.arena(),
                    &self.analyzer.world.registry,
                    callee_ty,
                    Some(*index),
                ));
            }
            _ => {
                keys.extend(super::super::callable_injects_in(
                    self.analyzer.arena(),
                    &self.analyzer.world.registry,
                    callee_ty,
                    None,
                ));
            }
        }
        keys
    }

    pub(super) fn using_taint_for(&self, binding: &super::UsingBinding) -> Taint {
        Taint {
            depth: binding.depth,
            origin: binding.block,
            resource: binding.declaration,
            tokens: Vec::new(),
        }
    }

    /// A scoped promise dependency introduced by calling a callee whose
    /// required capabilities are offered by a `@Provide using` binding.
    pub(super) fn capability_taint(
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
}
