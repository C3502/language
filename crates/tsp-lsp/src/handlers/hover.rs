//! `textDocument/hover` backed by the semantic model and syntax indexes.
//!
//! Hover output follows the TypeScript language server style: a `tsp` code
//! block containing the declaration signature, optionally followed by a
//! `---` separator and the declaration's rendered JSDoc comment.

use serde_json::{json, Value};
use tsp_diagnostics::{SourceId, Span};
use tsp_sema::ty::{CallableType, Type, TypeId};
use tsp_sema::{ModuleId, ResolvedCall, SemanticModel};
use tsp_syntax::ast::{ClassMember, ExprKind};

use crate::handlers::ast_index::DeclKind;
use crate::handlers::format;
use crate::handlers::jsdoc;
use crate::handlers::members::{self, cursor_word, word_bytes, ResolvedDecl};
use crate::handlers::semantic_position::{
    unquote, EditorModels, EntityKind, QueryDocument, SemanticPosition,
};
use crate::handlers::{position_param, uri_param};
use crate::position::{LineIndex, Range};
use crate::workspace::Workspace;

/// Handles `textDocument/hover`.
pub fn hover(workspace: &mut Workspace, params: &Value) -> Value {
    let (Some(uri), Some(position)) = (uri_param(params), position_param(params)) else {
        return Value::Null;
    };
    let Some(document) = QueryDocument::open(workspace, uri) else {
        return Value::Null;
    };
    let offset = document.offset(position);
    let (resolved, fallback_target) = {
        let Some(semantic) = workspace
            .editor_models(uri)
            .and_then(|models| SemanticPosition::new(&document, models))
        else {
            return Value::Null;
        };
        let fallback_target =
            super::navigation::inactive_target_at(&semantic.raw_module.inactive_regions, offset);
        (hover_at(&semantic, offset), fallback_target)
    };
    let resolved = resolved.or_else(|| {
        let model = workspace.analysis_for_target(uri, fallback_target?)?;
        let semantic = SemanticPosition::new(&document, EditorModels::raw_only(model))?;
        hover_at(&semantic, offset)
    });
    let Some((markdown, range)) = resolved else {
        return Value::Null;
    };
    let mut response = json!({
        "contents": { "kind": "markdown", "value": markdown },
    });
    if let Some(range) = range {
        response["range"] = range.to_json();
    }
    response
}

/// Hovering the `try` keyword of a `TryExpression` shows the inferred result
/// type (the union of the `try` and `catch` block tails).
fn try_expression_hover(
    semantic: &SemanticPosition<'_>,
    offset: u32,
) -> Option<(String, Option<Range>)> {
    let text = semantic.document.text.as_ref();
    let bytes = word_bytes(text, offset);
    if &text[bytes.start as usize..bytes.end as usize] != "try" {
        return None;
    }
    let module = semantic.raw_module;
    let mut scanner = TryExpressionAt {
        start: bytes.start,
        found: None,
    };
    tsp_syntax::visit::Visitor::visit_source_file(&mut scanner, &module.ast);
    let id = scanner.found?;
    let model = semantic.raw_model();
    let ty = model.type_of_expr(module.id, id)?;
    let display = model.display_type(ty);
    Some((
        format!("```tsp\ntry expression: {display}\n```"),
        Some(semantic.document.range(bytes.start..bytes.end)),
    ))
}

struct TryExpressionAt {
    start: u32,
    found: Option<tsp_syntax::ast::NodeId>,
}

impl<'a> tsp_syntax::visit::Visitor<'a> for TryExpressionAt {
    fn visit_expr(&mut self, expr: &'a tsp_syntax::ast::Expr) {
        if expr.span.start == self.start && matches!(expr.kind, ExprKind::Try(_)) {
            self.found = Some(expr.id);
        }
        tsp_syntax::visit::walk_expr(self, expr);
    }
}

fn hover_at(semantic: &SemanticPosition<'_>, offset: u32) -> Option<(String, Option<Range>)> {
    if let Some((markdown, word)) = constructor_hover(semantic, offset) {
        return Some((
            markdown,
            Some(semantic.document.range(word.start..word.end)),
        ));
    }
    if let Some((specifier, span)) = semantic.raw_index.module_specifier_at(offset) {
        let markdown = module_hover(semantic.raw_model(), semantic.raw_module.id, specifier);
        return Some((
            markdown,
            Some(semantic.document.range(span.start..span.end)),
        ));
    }
    if let Some(hover) = try_expression_hover(semantic, offset) {
        return Some(hover);
    }
    if let Some(entity) = semantic.resolve(offset) {
        let model = entity.model;
        let target =
            members::declaration_from_target(model, &semantic.document.cache, entity.target)?;
        let mut markdown = match entity.kind {
            EntityKind::This => {
                let source = model.sources().get(target.source_id).text();
                let name = &source[target.name_span.start as usize..target.name_span.end as usize];
                format!("`this: {name}`\n\n{}", render_target(model, &target))
            }
            EntityKind::Reference(symbol) => render_use_site_target(
                model,
                symbol,
                &target,
                entity.use_span.source,
                entity.offset,
                call_site_at(
                    model,
                    &semantic.document.cache,
                    entity.use_span.source,
                    entity.offset,
                ),
            ),
            _ => render_target(model, &target),
        };
        if semantic.generated(&entity) {
            markdown.push_str("\n\n*(Generated by compile-time macro)*");
        }
        return Some((markdown, semantic.hover_range(&entity)));
    }

    None
}

/// Resolves the call expression whose callee covers `offset` in `model`.
fn call_site_at(
    model: &SemanticModel,
    cache: &crate::handlers::ast_index::ModuleIndexCache,
    source_id: SourceId,
    offset: u32,
) -> Option<(ModuleId, tsp_syntax::ast::NodeId)> {
    let module = model
        .modules()
        .iter()
        .find(|module| module.source_id == source_id)?;
    let index = cache.get(module.source_id, &module.ast);
    let site = index.call_at(offset)?;
    Some((module.id, site.call.id))
}

/// Hovering the `constructor` keyword, or a `new Name()` callee, shows the
/// constructor's resolved capability contract. Classes themselves only show
/// their declaration signature.
fn constructor_hover(
    semantic: &SemanticPosition<'_>,
    offset: u32,
) -> Option<(String, std::ops::Range<u32>)> {
    let text = semantic.document.text.as_ref();
    let word = word_bytes(text, offset);
    let word_text = cursor_word(text, offset);

    if word_text == "constructor" {
        let owner = semantic.raw_index.enclosing_owner_at(offset)?;
        let crate::handlers::ast_index::EnclosingDeclaration::Class(class) = owner.declaration
        else {
            return None;
        };
        let (annotations, type_params, params, span) = class.members.iter().find_map(|member| {
            let ClassMember::Constructor {
                annotations,
                type_params,
                params,
                span,
                ..
            } = member
            else {
                return None;
            };
            (span.start <= offset && offset <= span.end).then_some((
                annotations.as_slice(),
                type_params.as_slice(),
                params.as_slice(),
                *span,
            ))
        })?;
        let model = semantic.raw_model();
        let symbol = model.analysis().span_refs.get(&owner.name_span).copied();
        let inject_lines = symbol
            .map(|symbol| {
                model.inject_annotation_lines(model.effects().class_requirements_of(symbol))
            })
            .unwrap_or_default();
        let source = model
            .sources()
            .try_get(semantic.raw_module.source_id)?
            .text();
        let throws_lines = model.inferred_throws_annotation_lines(span);
        let constructor_index = class
            .members
            .iter()
            .filter(|member| matches!(member, ClassMember::Constructor { .. }))
            .position(|member| {
                matches!(
                    member,
                    ClassMember::Constructor { span: other, .. } if other.start == span.start
                )
            })
            .unwrap_or(0);
        let mut forward_params = symbol
            .and_then(|symbol| model.registry().class(symbol))
            .and_then(|info| info.constructors.get(constructor_index))
            .map(|constructor| {
                let mut forward = constructor.inject_params.clone();
                forward.extend(constructor.throws_params.iter().copied());
                forward
            })
            .unwrap_or_default();
        forward_params.sort_unstable();
        forward_params.dedup();
        let signature = format::constructor_signature(
            owner.name(),
            annotations,
            type_params,
            params,
            source,
            &inject_lines,
            &throws_lines,
            &forward_params,
        );
        let doc = jsdoc::extract(source, span.start);
        return Some((jsdoc::render_hover(&signature, doc.as_ref()), word));
    }

    let call = semantic.raw_index.call_at(offset)?;
    // `super(...)` also resolves to a constructor call but hovers as the base
    // class declaration, so only `new Name(...)` callees use constructor hover.
    let ExprKind::Call { is_new: true, .. } = call.call.kind else {
        return None;
    };
    let model = semantic.raw_model();
    let ResolvedCall::Constructor {
        class_symbol,
        overload_index,
    } = model.resolved_call(semantic.raw_module.id, call.call.id)?
    else {
        return None;
    };
    let symbol = model.symbols().symbol(*class_symbol);
    let module = model.modules().module(symbol.module);
    let source = model.sources().try_get(module.source_id)?.text();
    let index = semantic.document.cache.get(module.source_id, &module.ast);
    let entry = index.decl_by_span(symbol.decl_span)?;
    let DeclKind::Class(class) = entry.kind else {
        return None;
    };
    let owner_name = class.name.as_ref()?.name.as_str();
    let constructor = class.members.iter().filter_map(|member| {
        let member @ ClassMember::Constructor { .. } = member else {
            return None;
        };
        Some(member)
    });
    let selected = constructor
        .enumerate()
        .find_map(|(index, member)| (index == *overload_index).then_some(member))
        .and_then(|member| {
            let ClassMember::Constructor {
                annotations,
                type_params,
                params,
                span,
                ..
            } = member
            else {
                return None;
            };
            Some((
                annotations.as_slice(),
                type_params.as_slice(),
                params.as_slice(),
                Some(*span),
            ))
        });
    let (annotations, type_params, params, constructor_span) =
        selected.unwrap_or((&[], &[], &[], None));
    let inject_lines =
        model.inject_annotation_lines(model.effects().class_requirements_of(*class_symbol));
    let throws_lines =
        model.inferred_throws_annotation_lines(constructor_span.unwrap_or(class.span));
    let mut forward_params = model
        .registry()
        .class(*class_symbol)
        .and_then(|info| info.constructors.get(*overload_index))
        .map(|constructor| {
            let mut forward = constructor.inject_params.clone();
            forward.extend(constructor.throws_params.iter().copied());
            forward
        })
        .unwrap_or_default();
    forward_params.sort_unstable();
    forward_params.dedup();
    let signature = format::constructor_signature(
        owner_name,
        annotations,
        type_params,
        params,
        source,
        &inject_lines,
        &throws_lines,
        &forward_params,
    );
    let doc = constructor_span.and_then(|span| jsdoc::extract(source, span.start));
    Some((jsdoc::render_hover(&signature, doc.as_ref()), word))
}

fn module_hover(model: &SemanticModel, module_id: ModuleId, specifier: &str) -> String {
    let signature = format!("module {specifier}");
    let doc = model
        .modules()
        .resolve_specifier(module_id, unquote(specifier))
        .and_then(|target| model.modules().module(target).source_id.into())
        .and_then(|source_id| model.sources().try_get(source_id))
        .and_then(|source| jsdoc::extract_module(source.text()));
    jsdoc::render_hover(&signature, doc.as_ref())
}

fn render_target(model: &SemanticModel, target: &ResolvedDecl) -> String {
    let doc = model
        .sources()
        .try_get(target.source_id)
        .and_then(|source| jsdoc::extract(source.text(), target.full_span.start));
    jsdoc::render_hover(&target.signature, doc.as_ref())
}

/// Renders a use-site hover using the flow-narrowed binding type or the
/// receiver-instantiated member signature when more specific than the
/// declaration's generic surface. Declaration-site hovers continue to use
/// [`render_target`] and therefore show the declared signature.
fn render_use_site_target(
    model: &SemanticModel,
    symbol: Option<tsp_sema::SymbolId>,
    target: &ResolvedDecl,
    source_id: SourceId,
    offset: u32,
    call: Option<(ModuleId, tsp_syntax::ast::NodeId)>,
) -> String {
    if let Some(symbol) = symbol {
        let kind = model.symbols().symbol(symbol).kind;
        let is_binding = matches!(
            kind,
            tsp_sema::SymbolKind::Variable(_) | tsp_sema::SymbolKind::Parameter
        );
        if is_binding {
            if let (Some(declared), Some(narrowed)) = (
                model.type_of_symbol(symbol),
                model.type_at(source_id, offset),
            ) {
                if declared != narrowed {
                    let declared_text = model.display_type(declared);
                    let narrowed_text = model.display_type(narrowed);
                    if target.signature.contains(&declared_text) {
                        let signature =
                            target.signature.replacen(&declared_text, &narrowed_text, 1);
                        return render_signature(model, target, &signature);
                    }
                }
            }
        } else if matches!(kind, tsp_sema::SymbolKind::Function) {
            if let Some((module, node)) = call {
                if let Some(instantiated) =
                    instantiated_function_signature(model, target, module, node)
                {
                    return render_signature(model, target, &instantiated);
                }
            }
        }
    } else {
        // Bare function calls are member-style cursor targets without a
        // lexical symbol, so the call-site instantiated signature is tried
        // before the receiver-instantiated member fallback.
        if let Some((module, node)) = call {
            if let Some(instantiated) = instantiated_function_signature(model, target, module, node)
            {
                return render_signature(model, target, &instantiated);
            }
        }
        if let Some(instantiated) =
            instantiated_member_signature(model, target, source_id, offset, call)
        {
            return render_signature(model, target, &instantiated);
        }
    }
    render_target(model, target)
}

/// Formats a member-access hover using the receiver-instantiated type recorded
/// at `offset` (for example `CatchContext.resume(value: Boolean): Array<Int>`
/// instead of the uninstantiated generic `ResumeValue` / `Result`).
fn instantiated_member_signature(
    model: &SemanticModel,
    target: &ResolvedDecl,
    source_id: SourceId,
    offset: u32,
    call: Option<(ModuleId, tsp_syntax::ast::NodeId)>,
) -> Option<String> {
    let ty = model.type_at(source_id, offset)?;
    if matches!(ty, TypeId::UNKNOWN | TypeId::ERROR) {
        return None;
    }
    let header = target
        .signature
        .lines()
        .find(|line| !line.trim_start().starts_with('@'))?;
    if let Some(prefix) = header
        .strip_prefix("(method) ")
        .or_else(|| header.strip_prefix("(effect operation) "))
    {
        let kind_label = if header.starts_with("(effect operation) ") {
            "(effect operation) "
        } else {
            "(method) "
        };
        // Prefer the call-site instantiated signature recorded for generic and
        // overloaded calls (it resolves the selected overload and substitutes
        // method-level type arguments). Non-generic calls keep using the
        // receiver-instantiated callee type.
        let callable = match call.and_then(|(module, node)| model.call_signature(module, node)) {
            Some(callable) => callable.clone(),
            None => match model.types().get(ty) {
                Type::Callable(callable) => callable.clone(),
                _ => return None,
            },
        };
        let parts = split_callable_header(prefix)?;
        let type_start = parts.before.find('<').unwrap_or(parts.before.len());
        let qualified_name = &parts.before[..type_start];
        let type_params = &parts.before[type_start..];
        let declared_param_names = extract_declared_param_names(parts.params);
        let mut rendered = format_instantiated_callable(
            model,
            kind_label,
            qualified_name,
            type_params,
            &declared_param_names,
            &callable,
            declared_with_clause(parts.rest),
        );
        // Keep the decl's overload-count marker so an instantiated overload
        // still advertises its sibling overloads, matching non-generic hover.
        if let Some(suffix) = declared_overload_suffix(&target.signature) {
            rendered.push_str(suffix);
        }
        return Some(rendered);
    }
    if let Some(rest) = header.strip_prefix("(property) ") {
        let colon = rest.find(':')?;
        let prop_head = &rest[..colon];
        let mut lines: Vec<String> = target
            .signature
            .lines()
            .take_while(|line| line.trim_start().starts_with('@'))
            .map(str::to_string)
            .collect();
        lines.push(format!(
            "(property) {prop_head}: {}",
            model.display_type(ty)
        ));
        return Some(lines.join("\n"));
    }
    None
}

/// Formats a standalone function call hover using the call-site instantiated
/// signature. The declaration's annotation lines, type parameters, parameter
/// names, and `@Forward` markers are preserved while parameter, return, and
/// effect-row types are replaced with their instantiated forms.
fn instantiated_function_signature(
    model: &SemanticModel,
    target: &ResolvedDecl,
    module: ModuleId,
    node: tsp_syntax::ast::NodeId,
) -> Option<String> {
    let callable = model.call_signature(module, node)?;
    let mut lines: Vec<String> = target
        .signature
        .lines()
        .take_while(|line| line.trim_start().starts_with('@'))
        .map(str::to_string)
        .collect();
    let header = target
        .signature
        .lines()
        .find(|line| !line.trim_start().starts_with('@'))?;
    let parts = split_callable_header(header)?;
    let declared_param_names = extract_declared_param_names(parts.params);
    // Standalone functions live inside a signature line whose leading
    // `function` / `async function` / `function*` prefix is carried by
    // `parts.before`, so the full prefix is reused as the qualified name.
    let mut line = instantiated_callable_line(
        model,
        parts.label,
        parts.before,
        "",
        &declared_param_names,
        callable,
        declared_with_clause(parts.rest),
    );
    if let Some(suffix) = declared_overload_suffix(&target.signature) {
        line.push_str(suffix);
    }
    lines.push(line);
    Some(lines.join("\n"))
}

/// Returns the trailing ` (+N overload)` / ` (+N overloads)` marker rendered
/// for an overloaded declaration signature, if present.
fn declared_overload_suffix(signature: &str) -> Option<&str> {
    let header = signature
        .lines()
        .find(|line| !line.trim_start().starts_with('@'))?;
    let position = header.rfind(" (+")?;
    let suffix = &header[position..];
    (suffix.ends_with(')') && suffix.contains("overload")).then_some(suffix)
}

/// The signature text before a callable's parameter list and the parameter
/// list itself (from `(` through its matching `)`).
struct CallableHeaderParts<'a> {
    /// Leading `(method) ` / `(effect operation) ` label, if present.
    label: &'a str,
    before: &'a str,
    params: &'a str,
    /// Signature text after the parameter list (`: ReturnType with ...`).
    rest: &'a str,
}

/// Splits a rendered callable header at its parameter list, skipping the
/// leading member label and type parameter lists whose constraints may contain
/// parentheses.
fn split_callable_header(header: &str) -> Option<CallableHeaderParts<'_>> {
    let (label, header) = if let Some(rest) = header.strip_prefix("(method) ") {
        ("(method) ", rest)
    } else if let Some(rest) = header.strip_prefix("(effect operation) ") {
        ("(effect operation) ", rest)
    } else {
        ("", header)
    };
    let bytes = header.as_bytes();
    let mut index = 0usize;
    let mut angle = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'<' => angle += 1,
            b'>' => angle = angle.saturating_sub(1),
            b'(' if angle == 0 => {
                let mut depth = 0usize;
                let mut end = index;
                while end < bytes.len() {
                    match bytes[end] {
                        b'(' => depth += 1,
                        b')' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    end += 1;
                }
                if end >= bytes.len() {
                    return None;
                }
                return Some(CallableHeaderParts {
                    label,
                    before: &header[..index],
                    params: &header[index..=end],
                    rest: &header[end + 1..],
                });
            }
            _ => {}
        }
        index += 1;
    }
    None
}

/// Extracts the top-level declared ` with ...` effect-row clause from the
/// signature text following a callable's parameter list, dropping any
/// ` (+N overloads)` suffix.
fn declared_with_clause(rest: &str) -> Option<&str> {
    let rest = match rest.rfind(" (+") {
        Some(position) if rest[position..].contains("overload") && rest.ends_with(')') => {
            &rest[..position]
        }
        _ => rest,
    };
    let bytes = rest.as_bytes();
    let mut paren = 0usize;
    let mut angle = 0usize;
    let mut bracket = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'<' => angle += 1,
            b'>' => angle = angle.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b' ' if paren == 0
                && angle == 0
                && bracket == 0
                && rest[index..].starts_with(" with ") =>
            {
                return Some(&rest[index..]);
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn extract_declared_param_names(params_slice: &str) -> Vec<String> {
    let Some(inner) = params_slice.strip_prefix('(') else {
        return Vec::new();
    };
    let mut depth_paren = 0usize;
    let mut depth_angle = 0usize;
    let mut depth_bracket = 0usize;
    let mut end = inner.len();
    for (idx, ch) in inner.char_indices() {
        match ch {
            '(' => depth_paren += 1,
            ')' => {
                if depth_paren == 0 {
                    end = idx;
                    break;
                }
                depth_paren -= 1;
            }
            '<' => depth_angle += 1,
            '>' => depth_angle = depth_angle.saturating_sub(1),
            '[' => depth_bracket += 1,
            ']' => depth_bracket = depth_bracket.saturating_sub(1),
            _ => {}
        }
    }
    let body = &inner[..end];
    if body.trim().is_empty() {
        return Vec::new();
    }
    let mut parts = Vec::new();
    let mut start = 0usize;
    depth_paren = 0;
    depth_angle = 0;
    depth_bracket = 0;
    for (idx, ch) in body.char_indices() {
        match ch {
            '(' => depth_paren += 1,
            ')' => depth_paren = depth_paren.saturating_sub(1),
            '<' => depth_angle += 1,
            '>' => depth_angle = depth_angle.saturating_sub(1),
            '[' => depth_bracket += 1,
            ']' => depth_bracket = depth_bracket.saturating_sub(1),
            ',' if depth_paren == 0 && depth_angle == 0 && depth_bracket == 0 => {
                parts.push(&body[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    parts.push(&body[start..]);
    parts
        .into_iter()
        .map(|part| {
            let mut s = part.trim();
            while let Some(rest) = s.strip_prefix('@') {
                s = rest.trim_start();
                let ident_end = s
                    .find(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
                    .unwrap_or(s.len());
                s = s[ident_end..].trim_start();
                if s.starts_with('(') {
                    let mut d = 0usize;
                    let mut close = s.len();
                    for (i, c) in s.char_indices() {
                        if c == '(' {
                            d += 1;
                        } else if c == ')' {
                            d -= 1;
                            if d == 0 {
                                close = i + 1;
                                break;
                            }
                        }
                    }
                    s = s[close..].trim_start();
                }
            }
            if let Some(rest) = s.strip_prefix("...") {
                s = rest.trim_start();
            }
            let head = s.split(':').next().unwrap_or("").trim();
            head.trim_end_matches('?').trim().to_string()
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn format_instantiated_callable(
    model: &SemanticModel,
    kind_label: &str,
    qualified_name: &str,
    type_params: &str,
    declared_param_names: &[String],
    callable: &CallableType,
    declared_with: Option<&str>,
) -> String {
    let mut lines = Vec::new();
    if callable.throws != TypeId::NEVER {
        lines.push(format!("@Throws({})", model.display_type(callable.throws)));
    }
    if !callable.injects.is_empty() {
        lines.extend(model.inject_annotation_lines(&callable.injects));
    }
    lines.push(instantiated_callable_line(
        model,
        kind_label,
        qualified_name,
        type_params,
        declared_param_names,
        callable,
        declared_with,
    ));
    lines.join("\n")
}

/// Formats the signature line of an instantiated callable: the declaration
/// head (`qualified_name` plus optional type parameters), the instantiated
/// parameter list (reusing declared parameter names and `@Forward` markers),
/// the instantiated return type, and any remaining `with` row variables.
fn instantiated_callable_line(
    model: &SemanticModel,
    kind_label: &str,
    qualified_name: &str,
    type_params: &str,
    declared_param_names: &[String],
    callable: &CallableType,
    declared_with: Option<&str>,
) -> String {
    let mut params = Vec::with_capacity(callable.params.len());
    for (index, param) in callable.params.iter().enumerate() {
        let mut text = String::new();
        if callable.inject_params.contains(&index) || callable.throws_params.contains(&index) {
            text.push_str("@Forward ");
        }
        if param.is_rest {
            text.push_str("...");
        }
        let name = declared_param_names
            .get(index)
            .map(String::as_str)
            .filter(|name| !name.is_empty())
            .unwrap_or(param.name.as_str());
        if !name.is_empty() {
            text.push_str(name);
            text.push_str(if param.is_optional { "?: " } else { ": " });
        }
        let param_ty = if param.is_optional && !param.is_rest {
            strip_undefined_for_optional(model, param.ty)
        } else {
            model.display_type(param.ty)
        };
        text.push_str(&param_ty);
        params.push(text);
    }
    let mut sig = format!(
        "{kind_label}{qualified_name}{type_params}({}): {}",
        params.join(", "),
        model.display_type(callable.return_type),
    );
    if !callable.with_row_vars.is_empty() {
        let names: Vec<&str> = callable
            .with_row_vars
            .iter()
            .map(|symbol| model.symbols().symbol(*symbol).name.as_str())
            .collect();
        sig.push_str(" with ");
        sig.push_str(&names.join(", "));
    } else if let Some(with) = declared_with {
        sig.push_str(with);
    }
    sig
}

fn strip_undefined_for_optional(model: &SemanticModel, ty: TypeId) -> String {
    if let Type::Union(members) = model.types().get(ty) {
        let filtered: Vec<TypeId> = members
            .iter()
            .copied()
            .filter(|member| *member != TypeId::UNDEFINED)
            .collect();
        if !filtered.is_empty() && filtered.len() < members.len() {
            if filtered.len() == 1 {
                return model.display_type(filtered[0]);
            }
            return filtered
                .iter()
                .map(|member| model.display_type(*member))
                .collect::<Vec<_>>()
                .join(" | ");
        }
    }
    model.display_type(ty)
}

fn render_signature(model: &SemanticModel, target: &ResolvedDecl, signature: &str) -> String {
    let doc = model
        .sources()
        .try_get(target.source_id)
        .and_then(|source| jsdoc::extract(source.text(), target.full_span.start));
    jsdoc::render_hover(signature, doc.as_ref())
}

/// Returns a span covering `word_span` in the current document.
pub fn span_range(text: &str, span: Span) -> Range {
    LineIndex::new(text).span_range(text, span)
}
