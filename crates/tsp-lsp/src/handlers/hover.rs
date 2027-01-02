//! `textDocument/hover` backed by the semantic model and syntax indexes.
//!
//! Hover output follows the TypeScript language server style: a `tsp` code
//! block containing the declaration signature, optionally followed by a
//! `---` separator and the declaration's rendered JSDoc comment.

use serde_json::{json, Value};
use tsp_diagnostics::{SourceId, Span};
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
            EntityKind::Reference(Some(symbol)) => render_use_site_target(
                model,
                symbol,
                &target,
                entity.use_span.source,
                entity.offset,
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

/// Renders a use-site hover using the flow-narrowed expression type when it
/// is more specific than the declared binding type. Declaration-site hovers
/// continue to use [`render_target`] and therefore show the declared type.
fn render_use_site_target(
    model: &SemanticModel,
    symbol: tsp_sema::SymbolId,
    target: &ResolvedDecl,
    source_id: SourceId,
    offset: u32,
) -> String {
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
                    let signature = target.signature.replacen(&declared_text, &narrowed_text, 1);
                    return render_signature(model, target, &signature);
                }
            }
        }
    }
    render_target(model, target)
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
