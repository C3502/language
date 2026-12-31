//! Arrow function, generator, and trailing-closure lowering.
//!
//! Input: the active lowering state and surface AST nodes.
//! Output: typed Core IR expressions or statements for this responsibility.

use crate::lower::prelude::*;
use crate::lower::{FnCtx, Lowerer, TailMode};
use crate::CoreLexicalReceiver;

impl Lowerer<'_> {
    // ------------------------------------------------------------------
    // Closures: arrow functions, generators, and trailing blocks
    // ------------------------------------------------------------------

    pub(crate) fn alloc_closure_function(
        &mut self,
        module: ModuleId,
        prefix: &str,
        span: &Span,
    ) -> FuncId {
        let ordinal = self.new_lambda_id();
        let name = format!("{prefix}{ordinal}");
        let id = self.alloc_function(name.clone(), name, *span);
        if let Some(index) = self.module_index(module) {
            self.program.modules[index].functions.push(id);
        }
        id
    }

    pub(crate) fn lower_arrow(
        &mut self,
        ctx: &mut FnCtx,
        arrow: &ArrowFnExpr,
        ty: TypeId,
        span: &Span,
    ) -> CoreExpr {
        let func_id = self.alloc_closure_function(ctx.module, "$arrow", &arrow.span);
        self.set_span_capabilities(func_id, arrow.span);
        let outer = ctx.snapshot_outer();
        let mut clo = FnCtx::new(ctx.module, outer.class);
        clo.is_static = ctx.is_static;
        clo.func = Some(func_id);
        clo.outer = Some(outer);
        let mut params = Vec::new();
        let mut prologue = self.install_capability_slots(&mut clo, func_id);
        match &arrow.params {
            ArrowFnParams::Ident(ident) => {
                let param = self.lower_single_param(&mut clo, ident);
                params.push(param);
            }
            ArrowFnParams::List { params: list, .. } => {
                let (core_params, prelude) = self.lower_params(&mut clo, list);
                params = core_params;
                prologue.extend(prelude);
            }
        }
        let body = match &arrow.body {
            ArrowBody::Block(block) => self.lower_block(&mut clo, block, TailMode::Return),
            ArrowBody::Expr(inner) => {
                let value = self.lower_expr(&mut clo, inner);
                vec![CoreStmt::Return(Some(value))]
            }
        };
        prologue.extend(body);
        let core = &mut self.program.functions[func_id.0 as usize];
        core.lexical_receiver = lexical_receiver(ctx, &clo);
        core.params = params;
        core.captures = clo.captures;
        core.body = prologue;
        core.is_async = arrow.is_async;
        core.return_type = ty;
        CoreExpr {
            kind: CoreExprKind::MakeClosure {
                func: func_id,
                captures: clo.capture_outer,
            },
            ty,
            span: *span,
        }
    }

    pub(crate) fn lower_generator(
        &mut self,
        ctx: &mut FnCtx,
        generator: &GeneratorFnExpr,
        ty: TypeId,
        span: &Span,
    ) -> CoreExpr {
        let func_id = self.alloc_closure_function(ctx.module, "$generator", &generator.span);
        self.set_span_capabilities(func_id, generator.span);
        let outer = ctx.snapshot_outer();
        let mut clo = FnCtx::new(ctx.module, None);
        clo.func = Some(func_id);
        clo.outer = Some(outer);
        let (params, mut prologue) = self.lower_params(&mut clo, &generator.params);
        let mut capability_prologue = self.install_capability_slots(&mut clo, func_id);
        capability_prologue.append(&mut prologue);
        let mut prologue = capability_prologue;
        let mut body = self.lower_block(&mut clo, &generator.body, TailMode::Discard);
        prologue.append(&mut body);
        let core = &mut self.program.functions[func_id.0 as usize];
        core.params = params;
        core.captures = clo.captures;
        core.body = prologue;
        core.is_async = generator.is_async;
        core.is_generator = true;
        core.return_type = ty;
        CoreExpr {
            kind: CoreExprKind::MakeClosure {
                func: func_id,
                captures: clo.capture_outer,
            },
            ty,
            span: *span,
        }
    }

    /// Lowers a trailing closure block into a synthetic zero-parameter
    /// function whose block tail implicitly returns.
    pub(crate) fn lower_trailing_closure(
        &mut self,
        ctx: &mut FnCtx,
        block: &BlockStmt,
        span: &Span,
    ) -> CoreExpr {
        let func_id = self.alloc_closure_function(ctx.module, "$trailing", &block.span);
        self.set_span_capabilities(func_id, block.span);
        let outer = ctx.snapshot_outer();
        let mut clo = FnCtx::new(ctx.module, outer.class);
        clo.is_static = ctx.is_static;
        clo.func = Some(func_id);
        clo.outer = Some(outer);
        clo.in_trailing_closure = true;
        let mut body = self.install_capability_slots(&mut clo, func_id);
        let mut lowered = self.lower_block(&mut clo, block, TailMode::Return);
        body.append(&mut lowered);
        let core = &mut self.program.functions[func_id.0 as usize];
        core.lexical_receiver = lexical_receiver(ctx, &clo);
        core.captures = clo.captures;
        core.body = body;
        CoreExpr {
            kind: CoreExprKind::MakeClosure {
                func: func_id,
                captures: clo.capture_outer,
            },
            ty: TypeId::UNKNOWN,
            span: *span,
        }
    }

    pub(crate) fn lower_single_param(&mut self, ctx: &mut FnCtx, ident: &Ident) -> CoreParam {
        let symbol = self.symbol_at_span(ctx.module, ident.span);
        let (local, ty) = match symbol {
            Some(symbol) => {
                let local = ctx.alloc_symbol_local(symbol);
                ctx.bind_name(ident.name.clone(), symbol);
                let ty = self.model.type_of_symbol(symbol).unwrap_or(TypeId::UNKNOWN);
                (local, ty)
            }
            None => (ctx.new_local(), TypeId::UNKNOWN),
        };
        CoreParam {
            local,
            name: ident.name.clone(),
            ty,
            is_optional: false,
            is_rest: false,
            default: None,
        }
    }
}

fn lexical_receiver(parent: &mut FnCtx, closure: &FnCtx) -> Option<CoreLexicalReceiver> {
    if !closure.uses_receiver {
        return None;
    }
    let class = closure.class?;
    parent.uses_receiver = true;
    Some(CoreLexicalReceiver {
        class,
        is_static: closure.is_static,
    })
}
