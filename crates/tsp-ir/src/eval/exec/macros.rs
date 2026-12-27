//! Compile-time `std/ast` builtins and macro host bridging.
//!
//! Input: the active evaluator state, macro runtime arguments, and the
//! optional [`MacroHost`] installed for the current expansion.
//! Output: quote fragments, AST helper objects, or real diagnostics reported
//! through the macro context.

use super::*;
use crate::eval::value::RenderedOrigin;
use crate::expand::hygiene::{RAW_END, RAW_START, SPLICE_END, SPLICE_START};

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
            "__tsp_quote" => Ok(self.quote_fragment(&args, &[])),
            "useMacroContext" => self.use_macro_context(),
            other => Err(Signal::Error(EvalError::Trap(format!(
                "unknown std/ast builtin `{other}`"
            )))),
        }
    }

    /// The lowered quote builtin supplies raw argument spans. Track only
    /// literal copies, never spelling inferred from an interpolated value.
    pub(super) fn quote_fragment(&self, parts: &[RuntimeValue], args: &[CoreExpr]) -> RuntimeValue {
        let mut text = String::new();
        let mut origins = Vec::new();
        for (index, part) in parts.iter().enumerate() {
            let rendered = render_quote_part(part);
            if self.macro_host.is_none() {
                text.push_str(&rendered);
            } else if let Some(raw) = rendered
                .strip_prefix(RAW_START)
                .and_then(|text| text.strip_suffix(RAW_END))
            {
                text.push(RAW_START);
                if let Some(arg) = args.get(index).filter(|arg| {
                    matches!(&arg.kind, CoreExprKind::Const(CoreConst::String(_)))
                        && arg.span.len() as usize == raw.len()
                }) {
                    origins.push(RenderedOrigin {
                        offset: text.len() as u32,
                        span: arg.span,
                    });
                }
                text.push_str(raw);
                text.push(RAW_END);
            } else {
                text.push(SPLICE_START);
                text.push_str(&rendered);
                text.push(SPLICE_END);
            }
        }
        let object = RuntimeValue::with_internal(
            None,
            InternalState::Ast(AstMeta {
                kind: "QuoteFragment".to_string(),
                rendered_origins: origins,
                ..AstMeta::default()
            }),
        );
        object.set_field("text", RuntimeValue::String(text));
        object
    }

    /// Dispatches methods on `std/ast` builtin and AST helper objects.
    pub(super) fn call_std_ast_method(
        &mut self,
        receiver: &RuntimeValue,
        name: &str,
        method: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        match name {
            "Diagnostic" => self.diagnostic_method(receiver, method, args),
            "Identifier" => self.identifier_method(receiver, method, args),
            "MacroContext" => self.macro_context_method(method, args),
            other => Err(Signal::Error(EvalError::Trap(format!(
                "unknown std/ast type `{other}`"
            )))),
        }
    }

    fn use_macro_context(&mut self) -> EvalResult<RuntimeValue> {
        if self.macro_host.is_none() {
            return Err(Signal::Error(EvalError::Trap(
                "useMacroContext() is only available during macro expansion".to_string(),
            )));
        }
        Ok(RuntimeValue::builtin("std/ast", "MacroContext"))
    }

    fn macro_context_method(
        &mut self,
        method: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        match method {
            "getPlatformTarget" => {
                let Some(host) = self.macro_host.as_ref() else {
                    return Err(Signal::Error(EvalError::Trap(
                        "useMacroContext() is only available during macro expansion".to_string(),
                    )));
                };
                Ok(RuntimeValue::Int(host.platform_target()))
            }
            "getArchitectureTarget" => {
                let Some(host) = self.macro_host.as_ref() else {
                    return Err(Signal::Error(EvalError::Trap(
                        "useMacroContext() is only available during macro expansion".to_string(),
                    )));
                };
                Ok(RuntimeValue::Int(host.architecture_target()))
            }
            "report" => {
                let diagnostic = args.first().cloned().unwrap_or(RuntimeValue::Undefined);
                self.report_macro_diagnostic(&diagnostic)
            }
            other => Err(Signal::Error(EvalError::Trap(format!(
                "unknown MacroContext method `{other}`"
            )))),
        }
    }

    fn report_macro_diagnostic(&mut self, diagnostic: &RuntimeValue) -> EvalResult<RuntimeValue> {
        let Some(call_span) = self.macro_host.as_ref().map(|host| host.call_span) else {
            return Err(Signal::Error(EvalError::Trap(
                "useMacroContext() is only available during macro expansion".to_string(),
            )));
        };
        let message = match diagnostic.get_field("message") {
            Some(RuntimeValue::String(message)) => message,
            Some(other) => other.stringify(),
            None => String::new(),
        };
        let severity = match diagnostic.get_field("severity") {
            Some(RuntimeValue::Int(0)) => Severity::Info,
            Some(RuntimeValue::Int(2)) => Severity::Warning,
            _ => Severity::Error,
        };
        let code = match diagnostic.get_field("code") {
            Some(RuntimeValue::String(code)) if !code.is_empty() => {
                Some(std::borrow::Cow::Owned(code))
            }
            _ => None,
        };
        let span = diagnostic
            .get_field("node")
            .as_ref()
            .map(|node| diagnostic_span(node, call_span))
            .unwrap_or(call_span);
        let compiled = Diagnostic {
            severity,
            code,
            message: message.clone(),
            labels: vec![Label {
                span,
                message: Some(message),
                is_primary: true,
            }],
            notes: Vec::new(),
        };
        let Some(host) = self.macro_host.as_mut() else {
            return Err(Signal::Error(EvalError::Trap(
                "useMacroContext() is only available during macro expansion".to_string(),
            )));
        };
        host.report(compiled);
        Ok(RuntimeValue::Undefined)
    }

    fn diagnostic_method(
        &mut self,
        receiver: &RuntimeValue,
        method: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        match method {
            "create" => Ok(create_diagnostic(&args)),
            "getMessage" => Ok(RuntimeValue::String(string_field(receiver, "message"))),
            "setMessage" => {
                let message = args
                    .first()
                    .map(RuntimeValue::stringify)
                    .unwrap_or_default();
                set_receiver_field(receiver, "message", RuntimeValue::String(message))?;
                Ok(receiver.clone())
            }
            "getSeverity" => Ok(RuntimeValue::Int(match receiver.get_field("severity") {
                Some(RuntimeValue::Int(value)) => value,
                _ => 1,
            })),
            "setSeverity" => {
                let severity = match args.first() {
                    Some(RuntimeValue::Int(value)) => *value,
                    _ => 1,
                };
                set_receiver_field(receiver, "severity", RuntimeValue::Int(severity))?;
                Ok(receiver.clone())
            }
            "getCode" => Ok(receiver
                .get_field("code")
                .unwrap_or(RuntimeValue::Undefined)),
            "setCode" => {
                let code = match args.first() {
                    Some(RuntimeValue::Undefined) | Some(RuntimeValue::Null) | None => {
                        RuntimeValue::Undefined
                    }
                    Some(value) => RuntimeValue::String(value.stringify()),
                };
                set_receiver_field(receiver, "code", code)?;
                Ok(receiver.clone())
            }
            "getNode" => Ok(receiver
                .get_field("node")
                .unwrap_or(RuntimeValue::Undefined)),
            "setNode" => {
                let node = match args.first() {
                    Some(RuntimeValue::Undefined) | Some(RuntimeValue::Null) | None => {
                        RuntimeValue::Undefined
                    }
                    Some(value) => value.clone(),
                };
                set_receiver_field(receiver, "node", node)?;
                Ok(receiver.clone())
            }
            other => Err(Signal::Error(EvalError::Trap(format!(
                "unknown Diagnostic method `{other}`"
            )))),
        }
    }

    fn identifier_method(
        &mut self,
        receiver: &RuntimeValue,
        method: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        match method {
            "create" => Ok(self.create_identifier_call(&args)),
            "getText" | "getName" => Ok(RuntimeValue::String(identifier_text(receiver))),
            "setText" | "setName" => {
                let text = args
                    .first()
                    .map(RuntimeValue::stringify)
                    .unwrap_or_default();
                set_receiver_field(receiver, "text", RuntimeValue::String(text.clone()))?;
                set_receiver_field(receiver, "name", RuntimeValue::String(text))?;
                Ok(receiver.clone())
            }
            "toString" => Ok(RuntimeValue::String(identifier_text(receiver))),
            other => Err(Signal::Error(EvalError::Trap(format!(
                "unknown Identifier method `{other}`"
            )))),
        }
    }

    fn create_identifier_call(&mut self, args: &[RuntimeValue]) -> RuntimeValue {
        let text = args
            .first()
            .map(RuntimeValue::stringify)
            .unwrap_or_default();
        let unique = args.get(1).is_some_and(RuntimeValue::is_truthy);
        if !unique {
            return create_identifier_text(text);
        }
        let suffix = self.hygiene_counter;
        self.hygiene_counter = self.hygiene_counter.wrapping_add(1);
        create_identifier_text(format!("{text}__hyg{suffix}"))
    }
}

fn quote_spread(value: RuntimeValue) -> RuntimeValue {
    let object = RuntimeValue::with_internal(None, InternalState::QuoteSpread);
    object.set_field("value", value);
    object
}

fn render_quote_part(value: &RuntimeValue) -> String {
    let is_spread = matches!(value.internal_state(), Some(InternalState::QuoteSpread));
    if is_spread {
        let inner = value.get_field("value").unwrap_or(RuntimeValue::Undefined);
        let items = match &inner {
            RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => items.borrow().clone(),
            other => vec![other.clone()],
        };
        return items
            .iter()
            .map(render_quote_value)
            .collect::<Vec<_>>()
            .join("\n");
    }
    render_quote_value(value)
}

fn render_quote_value(value: &RuntimeValue) -> String {
    if let Some(meta) = value.ast_meta() {
        if meta.kind == "Identifier" {
            if let Some(RuntimeValue::String(text)) = value.get_field("text") {
                return text;
            }
            if let Some(RuntimeValue::String(name)) = value.get_field("name") {
                return name;
            }
        } else if let Some(RuntimeValue::String(text)) = value.get_field("text") {
            return apply_ast_name_mutation(value, &text, &meta);
        }
    }
    value.stringify()
}

/// Applies an in-place identifier rename recorded on a bridged AST node.
///
/// Bridged declarations store the original name together with its byte range
/// inside `text`; when a macro replaced `node.name`, interpolating that node in
/// a quote must render the updated spelling instead of the stale source text.
fn apply_ast_name_mutation(value: &RuntimeValue, text: &str, meta: &AstMeta) -> String {
    let Some(original) = meta.original_name.as_deref() else {
        return text.to_string();
    };
    let (Some(rel_start), Some(rel_end)) = (meta.name_rel_start, meta.name_rel_end) else {
        return text.to_string();
    };
    let current = mutated_identifier_name(value.get_field("name"), original);
    if current == original {
        return text.to_string();
    }
    let (start, end) = (rel_start as usize, rel_end as usize);
    if start > end
        || end > text.len()
        || !text.is_char_boundary(start)
        || !text.is_char_boundary(end)
    {
        return text.to_string();
    }
    let mut rendered = String::with_capacity(text.len() - (end - start) + current.len());
    rendered.push_str(&text[..start]);
    rendered.push_str(&current);
    rendered.push_str(&text[end..]);
    rendered
}

fn mutated_identifier_name(name: Option<RuntimeValue>, original: &str) -> String {
    let Some(value) = name else {
        return original.to_string();
    };
    let text = match value.get_field("text") {
        Some(RuntimeValue::String(text)) => Some(text),
        _ => None,
    };
    let field_name = match value.get_field("name") {
        Some(RuntimeValue::String(name)) => Some(name),
        _ => None,
    };
    match (text, field_name) {
        (Some(text), Some(name)) => {
            if text == original && name != original {
                name
            } else {
                text
            }
        }
        (Some(text), None) => text,
        (None, Some(name)) => name,
        (None, None) => match value {
            RuntimeValue::String(text) => text,
            other => other.stringify(),
        },
    }
}

fn create_diagnostic(args: &[RuntimeValue]) -> RuntimeValue {
    let message = args
        .first()
        .map(RuntimeValue::stringify)
        .unwrap_or_default();
    let severity = match args.get(1) {
        Some(RuntimeValue::Int(value)) => *value,
        _ => 1,
    };
    let code = match args.get(2) {
        Some(RuntimeValue::Undefined) | Some(RuntimeValue::Null) | None => RuntimeValue::Undefined,
        Some(value) => RuntimeValue::String(value.stringify()),
    };
    let node = match args.get(3) {
        Some(RuntimeValue::Undefined) | Some(RuntimeValue::Null) | None => RuntimeValue::Undefined,
        Some(value) => value.clone(),
    };
    let object = RuntimeValue::builtin_with_ast(
        "std/ast",
        "Diagnostic",
        Some(AstMeta {
            kind: "Diagnostic".to_string(),
            ..AstMeta::default()
        }),
    );
    object.set_field("message", RuntimeValue::String(message));
    object.set_field("severity", RuntimeValue::Int(severity));
    object.set_field("code", code);
    object.set_field("node", node);
    object
}

fn create_identifier_text(text: String) -> RuntimeValue {
    let object = RuntimeValue::builtin_with_ast(
        "std/ast",
        "Identifier",
        Some(AstMeta {
            kind: "Identifier".to_string(),
            ..AstMeta::default()
        }),
    );
    object.set_field("text", RuntimeValue::String(text.clone()));
    object.set_field("name", RuntimeValue::String(text));
    object
}

fn identifier_text(identifier: &RuntimeValue) -> String {
    match identifier.get_field("text") {
        Some(RuntimeValue::String(text)) => text,
        _ => string_field(identifier, "name"),
    }
}

fn string_field(value: &RuntimeValue, name: &str) -> String {
    match value.get_field(name) {
        Some(RuntimeValue::String(text)) => text,
        Some(other) => other.stringify(),
        None => String::new(),
    }
}

fn set_receiver_field(receiver: &RuntimeValue, name: &str, value: RuntimeValue) -> EvalResult<()> {
    if !receiver.set_field(name, value) {
        return Err(Signal::Error(EvalError::Trap(format!(
            "cannot set field `{name}` on {}",
            receiver.type_name()
        ))));
    }
    Ok(())
}

fn diagnostic_span(node: &RuntimeValue, fallback: Span) -> Span {
    let meta = node.ast_meta().unwrap_or_default();
    let source = meta.span_source.map(SourceId).unwrap_or(fallback.source);
    let start = meta.span_start.unwrap_or(fallback.start);
    let end = meta.span_end.unwrap_or(fallback.end);
    Span::new(source, start, end)
}
