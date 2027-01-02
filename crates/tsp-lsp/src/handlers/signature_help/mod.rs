//! `textDocument/signatureHelp` for functions, methods, and constructors.
//!
//! The handler locates the call under the cursor, resolves the callee through
//! the semantic model, and returns every overload with JSDoc parameter
//! documentation in TypeScript LSP shape.

mod scan;
mod signatures;

use std::sync::Arc;

use serde_json::{json, Value};
use tsp_diagnostics::SourceId;
use tsp_macro::ExpandedModel;
use tsp_sema::{ModuleId, ResolvedCall, SemanticModel};
use tsp_syntax::ast::{Expr, ExprKind};

use crate::handlers::ast_index::{ModuleIndex, ModuleIndexCache};
use crate::handlers::{macro_symbols, members, position_param, uri_param};
use crate::position::LineIndex;
use crate::workspace::Workspace;

use scan::locate_call;
use signatures::{
    signatures_for_annotation_symbol, signatures_for_constructor, signatures_for_member_summary,
    signatures_for_method, signatures_for_resolved, signatures_for_symbol, ParamInfo,
    SignatureInfo,
};

/// Handles `textDocument/signatureHelp`.
pub fn signature_help(workspace: &mut Workspace, params: &Value) -> Value {
    let Some(uri) = uri_param(params) else {
        return Value::Null;
    };
    let Some(position) = position_param(params) else {
        return Value::Null;
    };
    let Some(path) = workspace.path(uri).map(str::to_string) else {
        return Value::Null;
    };
    let text = workspace.text_arc(uri).unwrap_or_else(|| Arc::from(""));
    let line_index = workspace
        .line_index_arc(uri)
        .unwrap_or_else(|| Arc::new(LineIndex::new(&text)));
    let offset = line_index.offset(&text, position);
    let Some(context) = locate_call(&text, offset) else {
        return Value::Null;
    };
    let cache = workspace.index_cache(uri);
    let Some((model, expanded)) = workspace.analysis_with_expanded(uri) else {
        return Value::Null;
    };
    let Some(module) = model.modules().iter().find(|module| module.path == path) else {
        return Value::Null;
    };
    let index = cache.get(module.source_id, &module.ast);
    if index.decl_at(context.callee_offset).is_some() {
        return Value::Null;
    }
    let lookup = Lookup {
        cache: &cache,
        index: &index,
        module_id: module.id,
        source_id: module.source_id,
        path: &path,
        text: &text,
        expanded,
    };
    build_response(model, &lookup, &context).unwrap_or(Value::Null)
}

/// Auxiliary context needed to resolve calls beyond the raw semantic model.
struct Lookup<'a, 'c> {
    cache: &'c ModuleIndexCache,
    index: &'c ModuleIndex<'a>,
    module_id: ModuleId,
    source_id: SourceId,
    path: &'a str,
    text: &'a str,
    expanded: Option<&'a ExpandedModel>,
}

fn build_response<'a>(
    model: &'a SemanticModel,
    lookup: &Lookup<'a, '_>,
    context: &scan::CallContext,
) -> Option<Value> {
    let mut signatures = Vec::new();
    let mut preferred = None;
    let annotation_invocation =
        macro_symbols::annotation_at(lookup.text, lookup.source_id, context.callee_offset)
            .is_some();
    if let Some(call) = lookup.index.call_at(context.callee_offset) {
        if let Some(resolved) = model.resolved_call(lookup.module_id, call.call.id) {
            match resolved {
                ResolvedCall::Function {
                    symbol,
                    overload_index,
                } => {
                    signatures = signatures_for_symbol(model, lookup.cache, *symbol);
                    preferred = Some(*overload_index);
                }
                ResolvedCall::Method {
                    owner,
                    name,
                    overload_index,
                } => {
                    signatures = signatures_for_method(model, lookup.cache, *owner, name, 0);
                    preferred = Some(*overload_index);
                }
                ResolvedCall::Constructor {
                    class_symbol,
                    overload_index,
                } => {
                    signatures = signatures_for_constructor(model, lookup.cache, *class_symbol);
                    preferred = Some(*overload_index);
                }
                ResolvedCall::OperatorProtocol { protocol, method } => {
                    signatures = signatures_for_method(model, lookup.cache, *protocol, method, 0);
                }
                ResolvedCall::OverloadValue { .. }
                | ResolvedCall::ConstructValue { .. }
                | ResolvedCall::CallableValue => {}
            }
        }
    }
    if signatures.is_empty() {
        if let Some(call) = lookup.index.call_at(context.callee_offset) {
            if matches!(&call.call.kind, ExprKind::Call { .. }) {
                if let Some(class_symbol) = model.symbol_at(lookup.source_id, context.callee_offset)
                {
                    signatures = signatures_for_constructor(model, lookup.cache, class_symbol);
                }
            }
        }
    }
    if signatures.is_empty() {
        if let Some(member) = members::resolve_member_summary(
            model,
            lookup.index,
            lookup.module_id,
            context.callee_offset,
        ) {
            if member.kind == tsp_sema::MemberKind::EnumMember {
                signatures = signatures_for_member_summary(model, lookup.cache, &member);
            }
        }
    }
    // Error recovery may omit an incomplete call from the syntax index while
    // still retaining the callee's reference span in the semantic model.
    // Resolve that span directly so `foo(1, |` works at EOF and before a
    // closing block brace.
    if signatures.is_empty() {
        if let Some(symbol) = model.symbol_at(lookup.source_id, context.callee_offset) {
            signatures = if annotation_invocation {
                signatures_for_annotation_symbol(model, lookup.cache, symbol)
            } else {
                signatures_for_symbol(model, lookup.cache, symbol)
            };
        }
    }
    if signatures.is_empty() {
        if let Some(target) = members::resolve_member_cached(
            model,
            lookup.cache,
            lookup.index,
            lookup.module_id,
            context.callee_offset,
        ) {
            signatures = signatures_for_resolved(model, lookup.cache, &target);
        }
    }
    if signatures.is_empty() {
        if let Some(annotation) =
            macro_symbols::annotation_at(lookup.text, lookup.source_id, context.callee_offset)
        {
            if let Some(symbol) =
                macro_symbols::annotation_symbol(model, lookup.module_id, annotation.name)
            {
                signatures = signatures_for_annotation_symbol(model, lookup.cache, symbol);
            }
        }
    }
    if signatures.is_empty() {
        if let Some(expanded) = lookup.expanded {
            let word = members::cursor_word(lookup.text, context.callee_offset);
            if let Some(symbol) =
                macro_symbols::expanded_symbol_by_name(expanded, lookup.path, word)
            {
                signatures = signatures_for_symbol(&expanded.model, lookup.cache, symbol);
            }
        }
    }
    if signatures.is_empty() {
        return None;
    }
    Some(render_response(
        &signatures,
        context.active_parameter,
        preferred,
    ))
}

fn render_response(
    signatures: &[SignatureInfo],
    active_parameter: usize,
    preferred: Option<usize>,
) -> Value {
    let active_signature = select_signature(signatures, active_parameter, preferred);
    let selected = &signatures[active_signature];
    let rendered: Vec<Value> = signatures
        .iter()
        .map(|signature| {
            let mut value = json!({
                "label": signature.label,
                "parameters": signature
                    .parameters
                    .iter()
                    .map(parameter_json)
                    .collect::<Vec<_>>(),
            });
            if let Some(documentation) = &signature.documentation {
                value["documentation"] = markdown(documentation);
            }
            value
        })
        .collect();
    let mut response = json!({
        "signatures": rendered,
        "activeSignature": active_signature,
    });
    if !selected.parameters.is_empty() {
        let last_param = (selected.parameters.len() - 1) as u32;
        response["activeParameter"] = json!((active_parameter as u32).min(last_param));
    }
    response
}

fn parameter_json(param: &ParamInfo) -> Value {
    let mut value = json!({ "label": param.label });
    if let Some(documentation) = &param.documentation {
        value["documentation"] = markdown(documentation);
    }
    value
}

fn markdown(text: &str) -> Value {
    json!({ "kind": "markdown", "value": text })
}

fn select_signature(
    signatures: &[SignatureInfo],
    active: usize,
    preferred: Option<usize>,
) -> usize {
    if let Some(index) = preferred.filter(|index| {
        signatures
            .get(*index)
            .is_some_and(|signature| signature.fits(active))
    }) {
        return index;
    }
    if let Some(index) = signatures
        .iter()
        .position(|signature| signature.fits(active))
    {
        return index;
    }
    signatures
        .iter()
        .enumerate()
        .min_by_key(|(_, signature)| signature.distance(active))
        .map(|(index, _)| index)
        .unwrap_or(0)
}

/// Parameter names resolved for one call site, used by inlay hints.
pub(crate) struct CallParameters {
    pub(crate) names: Vec<String>,
    pub(crate) variadic: bool,
}

/// Inputs for resolving the parameter names of a call site.
pub(crate) struct CallParameterRequest<'a, 'index> {
    pub(crate) model: &'a SemanticModel,
    pub(crate) cache: &'a ModuleIndexCache,
    pub(crate) index: &'a ModuleIndex<'index>,
    pub(crate) module_id: ModuleId,
    pub(crate) call: &'a Expr,
    pub(crate) arg_count: usize,
    pub(crate) expanded: Option<&'a ExpandedModel>,
    pub(crate) path: &'a str,
    pub(crate) text: &'a str,
}

/// Resolves the parameter names of the overload selected for `call`.
///
/// The resolution order mirrors [`signature_help`]: semantic resolved call
/// first, then member resolution, annotations, and macro-expanded symbols.
/// The overload is chosen by how many arguments the call supplies.
pub(crate) fn call_parameter_names(
    request: CallParameterRequest<'_, '_>,
) -> Option<CallParameters> {
    let CallParameterRequest {
        model,
        cache,
        index,
        module_id,
        call,
        arg_count,
        expanded,
        path,
        text,
    } = request;
    let ExprKind::Call { callee, .. } = &call.kind else {
        return None;
    };
    let callee_offset = callee.span.start;
    let mut signatures = Vec::new();
    let mut preferred = None;
    if let Some(resolved) = model.resolved_call(module_id, call.id) {
        match resolved {
            ResolvedCall::Function {
                symbol,
                overload_index,
            } => {
                signatures = signatures_for_symbol(model, cache, *symbol);
                preferred = Some(*overload_index);
            }
            ResolvedCall::Method {
                owner,
                name,
                overload_index,
            } => {
                signatures = signatures_for_method(model, cache, *owner, name, 0);
                preferred = Some(*overload_index);
            }
            ResolvedCall::Constructor {
                class_symbol,
                overload_index,
            } => {
                signatures = signatures_for_constructor(model, cache, *class_symbol);
                preferred = Some(*overload_index);
            }
            ResolvedCall::OperatorProtocol { protocol, method } => {
                signatures = signatures_for_method(model, cache, *protocol, method, 0);
            }
            ResolvedCall::OverloadValue { .. }
            | ResolvedCall::ConstructValue { .. }
            | ResolvedCall::CallableValue => {}
        }
    }
    if signatures.is_empty() {
        if let Some(target) =
            members::resolve_member_cached(model, cache, index, module_id, callee_offset)
        {
            signatures = signatures_for_resolved(model, cache, &target);
        }
    }
    if signatures.is_empty() {
        if let Some(annotation) =
            macro_symbols::annotation_at(text, call.span.source, callee_offset)
        {
            if let Some(symbol) =
                macro_symbols::annotation_symbol(model, module_id, annotation.name)
            {
                signatures = signatures_for_annotation_symbol(model, cache, symbol);
            }
        }
    }
    if signatures.is_empty() {
        if let Some(expanded) = expanded {
            let word = members::cursor_word(text, callee_offset);
            if let Some(symbol) = macro_symbols::expanded_symbol_by_name(expanded, path, word) {
                signatures = signatures_for_symbol(&expanded.model, cache, symbol);
            }
        }
    }
    if signatures.is_empty() {
        return None;
    }
    let active = arg_count.saturating_sub(1);
    let chosen = preferred
        .filter(|index| {
            signatures
                .get(*index)
                .is_some_and(|signature| signature.fits(active))
        })
        .or_else(|| {
            signatures
                .iter()
                .position(|signature| signature.fits(active))
        })
        .unwrap_or(0);
    let signature = &signatures[chosen];
    Some(CallParameters {
        names: signature
            .parameters
            .iter()
            .map(|param| param.name.clone())
            .collect(),
        variadic: signature.is_variadic(),
    })
}
