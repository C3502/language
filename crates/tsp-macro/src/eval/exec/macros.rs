//! Compile-time `std/ast` operations and macro host reporting.

use super::*;
use crate::macro_ast::{self, AstError, RenderedOrigin, RenderedText, RAW_END, RAW_START};

impl Evaluator<'_> {
    /// Dispatches the free `std/ast` compile-time builtins.
    pub(super) fn call_std_ast_builtin(
        &mut self,
        name: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        match name {
            "__tsp_quote_spread" => Ok(quote_spread(
                args.into_iter().next().unwrap_or(RuntimeValue::Undefined),
            )),
            "__tsp_quote" => Ok(Self::quote_fragment(&args, &[])),
            "useMacroContext" if !args.is_empty() => Err(ast_error(AstError::invalid(
                "useMacroContext",
                "expected no arguments",
            ))),
            "useMacroContext" if self.macro_host.is_some() => {
                Ok(RuntimeValue::builtin("std/ast", "MacroContext"))
            }
            "useMacroContext" => Err(missing_macro_host()),
            other => Err(ast_error(AstError::unsupported(format!(
                "std/ast::{other}"
            )))),
        }
    }

    /// Tracks literal copies in raw quote parts and preserves the origin of
    /// nested quotations. Ordinary interpolated strings have no quote origin.
    pub(super) fn quote_fragment(parts: &[RuntimeValue], args: &[CoreExpr]) -> RuntimeValue {
        let mut fragment = RenderedText::default();
        for (index, part) in parts.iter().enumerate() {
            if let Some((raw, span)) = args.get(index).and_then(raw_quote_arg) {
                let offset = fragment.text.len() as u32;
                fragment.text.push_str(raw);
                fragment
                    .raw_ranges
                    .push((offset, fragment.text.len() as u32));
                fragment.origins.push(RenderedOrigin { offset, span });
            } else {
                fragment.append(render_quote_part(part));
            }
        }
        macro_ast::quote_fragment(fragment)
    }

    /// Dispatches an AST namespace or macro-host method; never consults object fields.
    pub(super) fn call_std_ast_method(
        &mut self,
        owner: &str,
        method: &str,
        args: &[RuntimeValue],
    ) -> EvalResult<RuntimeValue> {
        if owner == "MacroContext" {
            let host = self.macro_host.as_mut().ok_or_else(missing_macro_host)?;
            return macro_ast::invoke_macro_context(host, method, args).map_err(ast_error);
        }
        if method == "create" && macro_ast::has_factory(owner) {
            return self.ast_factory.create(owner, args).map_err(ast_error);
        }
        Err(ast_error(AstError::undeclared(owner, method)))
    }

    pub(super) fn get_std_ast_member(
        &self,
        receiver: &RuntimeValue,
        owner: &str,
        member: &str,
    ) -> EvalResult<RuntimeValue> {
        if let Some(value) = macro_ast::enum_member(owner, member) {
            return value.map_err(ast_error);
        }
        if (member == "create" && macro_ast::has_factory(owner))
            || (owner == "MacroContext" && macro_ast::has_context_method(member))
        {
            return Ok(RuntimeValue::bound_method(
                receiver.clone(),
                vec![member.into()],
            ));
        }
        Err(ast_error(AstError::undeclared(owner, member)))
    }
}

pub(super) fn ast_error(error: AstError) -> Signal {
    Signal::Error(EvalError::Trap(error.to_string()))
}

fn missing_macro_host() -> Signal {
    Signal::Error(EvalError::Trap(
        "useMacroContext() is only available during macro expansion".into(),
    ))
}

pub(super) fn reject_ast_index(receiver: &RuntimeValue) -> EvalResult<()> {
    if receiver.ast_handle().is_some() || receiver.builtin_module().as_deref() == Some("std/ast") {
        return Err(ast_error(AstError::invalid(
            "std/ast indexed access",
            "AST values do not declare an index signature",
        )));
    }
    Ok(())
}

fn quote_spread(value: RuntimeValue) -> RuntimeValue {
    RuntimeValue::with_internal(None, InternalState::QuoteSpread(Box::new(value)))
}

fn raw_quote_arg(arg: &CoreExpr) -> Option<(&str, tsp_diagnostics::Span)> {
    let CoreExprKind::Const(CoreConst::String(marked)) = &arg.kind else {
        return None;
    };
    let raw = marked.strip_prefix(RAW_START)?.strip_suffix(RAW_END)?;
    (arg.span.len() as usize == raw.len()).then_some((raw, arg.span))
}

fn render_quote_part(value: &RuntimeValue) -> RenderedText {
    if let Some(InternalState::QuoteSpread(inner)) = value.internal_state() {
        let items = match inner.as_ref() {
            RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => items.borrow(),
            single => return render_quote_value(single),
        };
        return RenderedText::join(items.iter().map(render_quote_value));
    }
    render_quote_value(value)
}

fn render_quote_value(value: &RuntimeValue) -> RenderedText {
    value.ast_handle().map_or_else(
        || value.stringify().into(),
        |node| node.borrow().render_fragment(),
    )
}
