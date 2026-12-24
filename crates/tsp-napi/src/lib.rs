use napi::bindgen_prelude::Function;
use napi_derive::napi;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use tsp::ast::{Identifier, Statement, StatementKind};
use tsp::project::{build_module_graph_with_target, normalize_project_path, ProjectSource};
use tsp::resolve::EditorTypes;
use tsp::{
    check::check_editor_source, filter_source_file, parse as parse_tsp, parse_syntax_for_path,
    Architecture, CheckPhase, CompilationTarget, Diagnostic, EvaluationPhase, Platform, Span,
};
use tsp_lsp::analysis::{self, Declaration, ExportBinding, OutlineSymbol, SemanticTokenType};
use tsp_lsp::Server;

#[napi]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

#[napi]
pub struct LspSession {
    server: Server,
}

impl Default for LspSession {
    fn default() -> Self {
        Self::new()
    }
}

#[napi]
impl LspSession {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self {
            server: Server::new(),
        }
    }

    #[napi]
    pub fn handle_message(&mut self, message: String) -> napi::Result<Vec<String>> {
        let message = serde_json::from_str::<Value>(&message)
            .map_err(|error| napi::Error::from_reason(error.to_string()))?;
        self.server
            .handle_message(message)
            .into_iter()
            .map(|response| {
                serde_json::to_string(&response)
                    .map_err(|error| napi::Error::from_reason(error.to_string()))
            })
            .collect()
    }

    #[napi]
    pub fn set_virtual_file(&mut self, uri: String, source: String) -> bool {
        self.server.set_virtual_file(&uri, source)
    }

    #[napi]
    pub fn remove_virtual_file(&mut self, uri: String) -> bool {
        self.server.remove_virtual_file(&uri)
    }
}

#[napi]
pub fn parse(source: String) -> String {
    let offsets = Utf16Offsets::new(&source);
    let value = match parse_tsp(&source) {
        Ok(source_file) => json!({
            "ok": true,
            "diagnostics": [],
            "statements": source_file
                .statements
                .iter()
                .map(|statement| statement_summary(&offsets, statement))
                .collect::<Vec<_>>(),
        }),
        Err(diagnostics) => json!({
            "ok": false,
            "diagnostics": diagnostics_json(&offsets, &diagnostics, CheckPhase::Parse),
            "statements": [],
        }),
    };
    value.to_string()
}

#[napi]
pub fn analyze(
    source: String,
    platform: Option<String>,
    architecture: Option<String>,
    evaluation: Option<String>,
    source_path: Option<String>,
) -> String {
    let offsets = Utf16Offsets::new(&source);
    let path = Path::new(source_path.as_deref().unwrap_or_default());
    let target = compilation_target(
        platform.as_deref(),
        architecture.as_deref(),
        evaluation.as_deref(),
    );
    let value = match parse_syntax_for_path(&source, path) {
        Ok(source_file) => {
            let filtered = filter_source_file(&source_file, target);
            let analysis_source = filtered.masked_source(&source);
            let mut types = EditorTypes::new();
            let diagnostics = if !filtered.diagnostics.is_empty() {
                diagnostics_json(&offsets, &filtered.diagnostics, CheckPhase::Validate)
            } else {
                let result = check_editor_source(&source_file, &source, target, &mut types);
                result
                    .diagnostics
                    .into_iter()
                    .map(|diagnostic| {
                        json!({
                            "message": diagnostic.diagnostic.message,
                            "span": span_json(&offsets, diagnostic.diagnostic.span),
                            "code": diagnostic.code(),
                            "phase": diagnostic.phase.label(),
                        })
                    })
                    .collect()
            };
            let analysis =
                analysis::Analysis::with_types(&analysis_source, &filtered.source_file, &types);
            analysis_json(
                &offsets,
                &analysis_source,
                &analysis,
                &source_file,
                target,
                true,
                false,
                diagnostics,
            )
        }
        Err(diagnostics) => {
            if let Some((recovered, source_file)) =
                analysis::parse_recovering_for_path(&source, source.len(), path)
            {
                let filtered = filter_source_file(&source_file, target);
                let analysis_source = filtered.masked_source(&recovered);
                let mut types = EditorTypes::new();
                check_editor_source(&source_file, &recovered, target, &mut types);
                let analysis =
                    analysis::Analysis::with_types(&analysis_source, &filtered.source_file, &types);
                analysis_json(
                    &offsets,
                    &analysis_source,
                    &analysis,
                    &source_file,
                    target,
                    true,
                    true,
                    diagnostics_json(&offsets, &diagnostics, CheckPhase::Parse),
                )
            } else {
                json!({
                    "ok": false,
                    "diagnostics": diagnostics_json(&offsets, &diagnostics, CheckPhase::Parse),
                    "declarations": [],
                    "exports": [],
                    "outline": [],
                    "foldingRanges": [],
                    "moduleReferences": [],
                    "words": [],
                    "operators": [],
                    "memberReceivers": [],
                    "arrowReturns": [],
                    "macroReturns": [],
                    "moduleDocComment": null,
                    "unusedImports": [],
                    "inactiveTargetSpans": [],
                })
            }
        }
    };
    value.to_string()
}

#[napi]
pub fn index_exports(
    source: String,
    platform: Option<String>,
    architecture: Option<String>,
    evaluation: Option<String>,
    source_path: Option<String>,
) -> String {
    let path = Path::new(source_path.as_deref().unwrap_or_default());
    let Ok(file) = parse_syntax_for_path(&source, path) else {
        return "[]".to_owned();
    };
    let target = compilation_target(
        platform.as_deref(),
        architecture.as_deref(),
        evaluation.as_deref(),
    );
    let filtered = filter_source_file(&file, target);
    let analysis = analysis::Analysis::new(&filtered.masked_source(&source), &filtered.source_file);
    let mut exports = Vec::new();
    for binding in &analysis.exports {
        let Some(decl) = binding
            .declaration_index
            .and_then(|index| analysis.declarations.get(index))
        else {
            return "null".to_owned();
        };
        if decl.import_kind.is_some() {
            return "null".to_owned();
        }
        let is_default = binding.name == "default";
        exports.push(json!({
            "label": if is_default { &decl.name } else { &binding.name },
            "detail": decl.detail,
            "kind": decl.kind.completion_kind(),
            "hasType": analysis::is_type_declaration_kind(decl.kind) || decl.kind == analysis::SymbolKind::Namespace,
            "typeOnly": binding.is_type_only || matches!(decl.kind, analysis::SymbolKind::Interface | analysis::SymbolKind::TypeAlias),
            "isAnnotation": matches!(decl.kind, analysis::SymbolKind::Macro | analysis::SymbolKind::Annotation),
            "isDefault": is_default,
        }));
    }
    Value::Array(exports).to_string()
}

#[napi]
pub fn semantic_tokens(
    source: String,
    platform: Option<String>,
    architecture: Option<String>,
    evaluation: Option<String>,
    source_path: Option<String>,
) -> String {
    let offsets = Utf16Offsets::new(&source);
    let path = Path::new(source_path.as_deref().unwrap_or_default());
    let target = compilation_target(
        platform.as_deref(),
        architecture.as_deref(),
        evaluation.as_deref(),
    );
    let value = match semantic_token_source(&source, path) {
        Some((analysis_input, source_file)) => {
            let filtered = filter_source_file(&source_file, target);
            let analysis_source = filtered.masked_source(&analysis_input);
            let analysis = analysis::Analysis::new(&analysis_source, &filtered.source_file);
            json!(analysis
                .semantic_tokens(&analysis_source)
                .into_iter()
                .filter_map(|token| {
                    source.get(token.span.start..token.span.end)?;
                    Some(json!({
                        "span": span_json(&offsets, token.span),
                        "tokenType": semantic_token_type_name(token.token_type),
                    }))
                })
                .collect::<Vec<_>>())
        }
        None => json!([]),
    };
    value.to_string()
}

fn semantic_token_source(source: &str, path: &Path) -> Option<(String, tsp::ast::SourceFile)> {
    if let Ok(source_file) = parse_syntax_for_path(source, path) {
        return Some((source.to_owned(), source_file));
    }

    analysis::parse_recovering_for_path(source, source.len(), path)
}

#[napi]
pub fn semantic_token_types() -> String {
    json!(analysis::SEMANTIC_TOKEN_TYPES).to_string()
}

#[napi]
pub fn check_project(
    sources_json: String,
    platform: Option<String>,
    architecture: Option<String>,
    evaluation: Option<String>,
) -> String {
    let sources = project_sources(&sources_json);
    let target = compilation_target(
        platform.as_deref(),
        architecture.as_deref(),
        evaluation.as_deref(),
    );
    let graph = build_module_graph_with_target(&sources, target);
    project_diagnostics_json(&sources, graph.diagnostics_with_phase()).to_string()
}

#[napi]
pub fn check_editor_project(
    sources_json: String,
    read_source: Function<'_, String, Option<String>>,
    platform: Option<String>,
    architecture: Option<String>,
    evaluation: Option<String>,
    include_analysis: Option<bool>,
) -> napi::Result<String> {
    let mut sources = project_sources(&sources_json);
    let target = compilation_target(
        platform.as_deref(),
        architecture.as_deref(),
        evaluation.as_deref(),
    );
    let open_count = sources.len();
    let mut editor_types = include_analysis.unwrap_or(false).then(|| {
        sources
            .iter()
            .map(|source| (source.path.clone(), EditorTypes::new()))
            .collect::<HashMap<_, _>>()
    });
    let project = tsp::check::analyze_editor_project(
        &mut sources,
        target,
        |path| read_source.call(path.to_string_lossy().into_owned()),
        editor_types.as_mut(),
    )?;
    let diagnostics = project_diagnostics_json(
        &sources,
        project
            .diagnostics
            .iter()
            .map(|issue| (issue.path.as_path(), issue.phase, &issue.diagnostic)),
    );
    let Some(types) = editor_types else {
        return Ok(diagnostics.to_string());
    };
    let mut analyses = Vec::new();
    for source in &sources[..open_count] {
        let Some(types) = types.get(&source.path).filter(|types| !types.is_empty()) else {
            continue;
        };
        let Ok(file) = parse_syntax_for_path(&source.source, &source.path) else {
            continue;
        };
        let filtered = filter_source_file(&file, target);
        let text = filtered.masked_source(&source.source);
        let analysis = analysis::Analysis::with_types(&text, &filtered.source_file, types);
        let data = analysis_json(
            &Utf16Offsets::new(&source.source),
            &text,
            &analysis,
            &file,
            target,
            true,
            false,
            Vec::new(),
        );
        analyses.push(json!({ "path": source.path, "analysis": data }));
    }
    Ok(json!({ "diagnostics": diagnostics, "analyses": analyses }).to_string())
}

fn project_sources(sources_json: &str) -> Vec<ProjectSource> {
    let Ok(Value::Array(inputs)) = serde_json::from_str::<Value>(sources_json) else {
        return Vec::new();
    };
    inputs
        .iter()
        .filter_map(|input| {
            let path = input.get("path")?.as_str()?;
            let source = input.get("source")?.as_str()?;
            Some(ProjectSource::new(
                normalize_project_path(Path::new(path)),
                source,
            ))
        })
        .collect()
}

fn project_diagnostics_json<'a>(
    sources: &[ProjectSource],
    diagnostics: impl Iterator<Item = (&'a Path, CheckPhase, &'a Diagnostic)>,
) -> Value {
    let source_texts: HashMap<_, _> = sources
        .iter()
        .map(|source| (source.path.as_path(), source.source.as_str()))
        .collect();
    let mut indices = HashMap::new();
    let diagnostics = diagnostics.map(|(path, phase, diagnostic)| {
            let source = indices.entry(path).or_insert_with(|| Utf16Offsets::new(source_texts.get(path).copied().unwrap_or_default()));
            json!({
                "path": path.to_string_lossy(),
                "message": diagnostic.message,
                "span": span_json(source, diagnostic.span),
                "code": diagnostic.code.as_deref().unwrap_or_else(|| {
                    if phase == CheckPhase::Project { "module-error" } else { phase.fallback_code() }
                }),
                "phase": phase.label(),
            })
        })
        .collect::<Vec<_>>();
    Value::Array(diagnostics)
}

fn compilation_target(
    platform: Option<&str>,
    architecture: Option<&str>,
    evaluation: Option<&str>,
) -> CompilationTarget {
    let mut target = CompilationTarget::host();
    if let Some(platform) = platform.and_then(|value| Platform::parse(value.trim())) {
        target.platform = platform;
    }
    if let Some(architecture) = architecture.and_then(|value| Architecture::parse(value.trim())) {
        target.architecture = architecture;
    }
    if let Some(evaluation) = evaluation.and_then(|value| EvaluationPhase::parse(value.trim())) {
        target.evaluation = evaluation;
    }
    target
}

fn semantic_token_type_name(token_type: SemanticTokenType) -> &'static str {
    analysis::SEMANTIC_TOKEN_TYPES[token_type.index() as usize]
}

#[allow(clippy::too_many_arguments)]
fn analysis_json(
    source: &Utf16Offsets<'_>,
    analysis_source: &str,
    analysis: &analysis::Analysis,
    source_file: &tsp::ast::SourceFile,
    target: CompilationTarget,
    ok: bool,
    recovered: bool,
    diagnostics: Vec<Value>,
) -> Value {
    let unused_imports = tsp::find_unused_imports(source_file)
        .into_iter()
        .map(|item| {
            json!({
                "name": item.name,
                "span": span_json(source, item.span),
            })
        })
        .collect::<Vec<_>>();
    let inactive_target_spans = tsp::find_inactive_target_spans(source_file, target)
        .into_iter()
        .map(|item| {
            json!({
                "span": span_json(source, item.span),
                "reason": item.reason,
            })
        })
        .collect::<Vec<_>>();
    json!({
        "ok": ok,
        "recovered": recovered,
        "diagnostics": diagnostics,
        "declarations": analysis
            .declarations
            .iter()
            .map(|declaration| declaration_json(source, declaration))
            .collect::<Vec<_>>(),
        "exports": analysis
            .exports
            .iter()
            .map(|binding| export_json(source, binding))
            .collect::<Vec<_>>(),
        "namespaceMembers": analysis
            .namespace_members
            .iter()
            .map(|member| json!({
                "namespace": member.namespace,
                "name": member.name,
                "declarationIndex": member.declaration_index,
                "exported": member.exported,
            }))
            .collect::<Vec<_>>(),
        "outline": analysis
            .outline
            .iter()
            .map(|symbol| outline_json(source, symbol))
            .collect::<Vec<_>>(),
        "foldingRanges": analysis
            .folding_ranges
            .iter()
            .map(|range| json!({
                "span": span_json(source, range.span),
            }))
            .collect::<Vec<_>>(),
        "moduleReferences": analysis
            .module_references
            .iter()
            .map(|reference| json!({
                "span": span_json(source, reference.span),
                "source": reference.source,
                "isTypeOnly": reference.is_type_only,
                "isDynamic": reference.is_dynamic,
            }))
            .collect::<Vec<_>>(),
        "arrowReturns": analysis.arrow_returns.iter().map(|(end, ty)| json!({
            "offset": source.offset(*end), "type": ty,
        })).collect::<Vec<_>>(),
        "macroReturns": analysis.macro_returns.iter().map(|(end, ty)| json!({
            "offset": source.offset(*end), "type": ty,
        })).collect::<Vec<_>>(),
        "operators": analysis.operators.iter().map(|(span, protocol)| json!({
            "span": span_json(source, *span), "protocol": protocol.name(),
        })).collect::<Vec<_>>(),
        "memberReceivers": analysis.member_receivers.iter().map(|site| json!({
            "span": span_json(source, site.property), "expression": span_json(source, site.expression), "type": site.type_name, "isPath": site.is_path,
        })).collect::<Vec<_>>(),
        "quoteScopes": analysis
            .quote_scopes()
            .iter()
            .map(|scope| json!({
                "span": span_json(source, scope.span),
                "interpolations": scope
                    .interpolations
                    .iter()
                    .map(|interpolation| span_json(source, *interpolation))
                    .collect::<Vec<_>>(),
            }))
            .collect::<Vec<_>>(),
        "moduleDocComment": tsp::extract_module_doc_comment(source.source),
        "unusedImports": unused_imports,
        "inactiveTargetSpans": inactive_target_spans,
        "words": analysis.navigation_words(analysis_source)
            .into_iter()
            .map(|word| json!({
                "text": word.text,
                "span": span_json(source, word.span),
                "member": word.member,
                "receiver": word.receiver,
                "quoteScope": word.quote_scope.map(|span| span_json(source, span)),
            }))
            .collect::<Vec<_>>(),
    })
}

#[napi]
pub fn signature_help(source: String, offset: u32, source_path: Option<String>) -> String {
    let path = Path::new(source_path.as_deref().unwrap_or_default());
    let offset = byte_offset_for_utf16(&source, offset as usize);
    let value = match analysis::parse_recovering_for_path(&source, offset, path) {
        Some((parsed_source, source_file)) => {
            let analysis = analysis::Analysis::new(&parsed_source, &source_file);
            match analysis.signature_help(&parsed_source, offset) {
                Some(help) => json!({
                    "signatures": help
                        .signatures
                        .iter()
                        .map(|signature| json!({
                            "label": signature.label,
                            "parameters": signature
                                .parameters
                                .iter()
                                .map(|parameter| json!({
                                    "label": parameter.label,
                                    "optional": parameter.optional,
                                    "isRest": parameter.is_rest,
                                }))
                                .collect::<Vec<_>>(),
                            "returnType": signature.return_type,
                            "isConstructor": signature.is_constructor,
                        }))
                        .collect::<Vec<_>>(),
                    "activeSignature": help.active_signature,
                    "activeParameter": help.active_parameter,
                }),
                None => Value::Null,
            }
        }
        None => Value::Null,
    };
    value.to_string()
}

fn diagnostics_json(
    source: &Utf16Offsets<'_>,
    diagnostics: &[Diagnostic],
    phase: CheckPhase,
) -> Vec<Value> {
    diagnostics
        .iter()
        .map(|diagnostic| {
            json!({
                "message": diagnostic.message,
                "span": span_json(source, diagnostic.span),
                "code": diagnostic
                    .code
                    .as_deref()
                    .unwrap_or_else(|| phase.fallback_code()),
                "phase": phase.label(),
            })
        })
        .collect()
}

fn declaration_json(source: &Utf16Offsets<'_>, declaration: &Declaration) -> Value {
    json!({
        "name": declaration.name,
        "span": span_json(source, declaration.span),
        "fullSpan": span_json(source, declaration.full_span),
        "kind": declaration.kind.label(),
        "lspKind": declaration.kind.lsp_kind(),
        "completionKind": declaration.kind.completion_kind(),
        "detail": declaration.detail,
        "scope": span_json(source, declaration.scope),
        "lexical": declaration.lexical,
        "member": declaration.member,
        "access": match declaration.visibility() {
            tsp::ast::AccessModifier::Public => "public",
            tsp::ast::AccessModifier::Protected => "protected",
            tsp::ast::AccessModifier::Private => "private",
        },
        "isStatic": declaration.is_static,
        "quoteScope": declaration
            .quote_scope
            .map(|span| span_json(source, span)),
        "container": declaration.container,
        "containerSpan": declaration
            .container_span
            .map(|span| span_json(source, span)),
        "typeName": declaration.type_name,
        "importSource": declaration.import_source,
        "importedName": declaration.imported_name,
        "importKind": declaration
            .import_kind
            .map(|kind| kind.label()),
    })
}

fn export_json(source: &Utf16Offsets<'_>, binding: &ExportBinding) -> Value {
    json!({
        "name": binding.name,
        "span": span_json(source, binding.span),
        "declarationIndex": binding.declaration_index,
        "moduleSource": binding.module_source,
        "importedName": binding.imported_name,
        "isTypeOnly": binding.is_type_only,
    })
}

fn outline_json(source: &Utf16Offsets<'_>, symbol: &OutlineSymbol) -> Value {
    json!({
        "name": symbol.name,
        "detail": symbol.detail,
        "lspKind": symbol.kind.lsp_kind(),
        "span": span_json(source, symbol.span),
        "selectionSpan": span_json(source, symbol.selection_span),
        "children": symbol
            .children
            .iter()
            .map(|child| outline_json(source, child))
            .collect::<Vec<_>>(),
    })
}

fn statement_summary(source: &Utf16Offsets<'_>, statement: &Statement) -> Value {
    let mut value = json!({
        "kind": statement_kind(&statement.kind),
        "span": span_json(source, statement.span),
    });
    if let Some(name) = statement_name(&statement.kind) {
        value["name"] = json!(name);
    }
    value
}

fn statement_kind(statement: &StatementKind) -> &'static str {
    match statement {
        StatementKind::Import(_) => "ImportDeclaration",
        StatementKind::Export(_) => "ExportDeclaration",
        StatementKind::Function(_) => "FunctionDeclaration",
        StatementKind::Class(_) => "ClassDeclaration",
        StatementKind::Interface(_) => "InterfaceDeclaration",
        StatementKind::TypeAlias(_) => "TypeAliasDeclaration",
        StatementKind::Enum(_) => "EnumDeclaration",
        StatementKind::Namespace(_) => "NamespaceDeclaration",
        StatementKind::Annotation(_) => "AnnotationDeclaration",
        StatementKind::Macro(_) => "MacroDeclaration",
        StatementKind::DeclareGlobal(_) => "DeclareGlobalDeclaration",
        StatementKind::Variable(_) => "VariableStatement",
        StatementKind::Using(_) => "UsingStatement",
        StatementKind::Block(_) => "BlockStatement",
        StatementKind::Return(_) => "ReturnStatement",
        StatementKind::If(_) => "IfStatement",
        StatementKind::While(_) => "WhileStatement",
        StatementKind::DoWhile(_) => "DoWhileStatement",
        StatementKind::For(_) => "ForStatement",
        StatementKind::ForIn(_) => "ForInStatement",
        StatementKind::ForOf(_) => "ForOfStatement",
        StatementKind::Break(_) => "BreakStatement",
        StatementKind::Continue(_) => "ContinueStatement",
        StatementKind::Try(_) => "TryStatement",
        StatementKind::Expression(_) => "ExpressionStatement",
        StatementKind::Empty => "EmptyStatement",
    }
}

fn statement_name(statement: &StatementKind) -> Option<&str> {
    match statement {
        StatementKind::Function(declaration) => Some(&declaration.name.name),
        StatementKind::Class(declaration) => Some(&declaration.name.name),
        StatementKind::Interface(declaration) => Some(&declaration.name.name),
        StatementKind::TypeAlias(declaration) => Some(&declaration.name.name),
        StatementKind::Enum(declaration) => Some(&declaration.name.name),
        StatementKind::Namespace(declaration) => declaration
            .name
            .segments
            .last()
            .map(|segment| segment.name.as_str()),
        StatementKind::Annotation(declaration) => Some(&declaration.name.name),
        StatementKind::Macro(declaration) => Some(&declaration.name.name),
        StatementKind::Variable(declaration) => first_variable_name(declaration),
        StatementKind::Using(declaration) => declaration
            .declarations
            .first()
            .map(|binding| binding.name.name.as_str()),
        _ => None,
    }
}

fn first_variable_name(declaration: &tsp::ast::VariableStatement) -> Option<&str> {
    declaration
        .declarations
        .first()
        .and_then(|binding| binding.pattern.as_identifier())
        .map(|identifier: &Identifier| identifier.name.as_str())
}

struct Utf16Offsets<'a> {
    source: &'a str,
    corrections: Vec<(usize, usize)>,
}

impl<'a> Utf16Offsets<'a> {
    fn new(source: &'a str) -> Self {
        let mut corrections = Vec::new();
        let mut difference = 0;
        for (byte, character) in source.char_indices().filter(|(_, ch)| !ch.is_ascii()) {
            difference += character.len_utf8() - character.len_utf16();
            corrections.push((byte + character.len_utf8(), difference));
        }
        Self {
            source,
            corrections,
        }
    }

    fn offset(&self, byte: usize) -> usize {
        let mut byte = byte.min(self.source.len());
        while !self.source.is_char_boundary(byte) {
            byte -= 1;
        }
        let count = self.corrections.partition_point(|(end, _)| *end <= byte);
        self.corrections[..count]
            .last()
            .map_or(byte, |(_, difference)| byte - difference)
    }
}

fn span_json(source: &Utf16Offsets<'_>, span: Span) -> Value {
    json!({
        "start": source.offset(span.start),
        "end": source.offset(span.end),
    })
}

fn byte_offset_for_utf16(source: &str, utf16_offset: usize) -> usize {
    let mut units = 0usize;
    for (index, character) in source.char_indices() {
        if units >= utf16_offset {
            return index;
        }
        units += character.len_utf16();
    }
    source.len()
}

#[cfg(test)]
mod tests {
    use super::{
        analyze, check_project, parse, semantic_token_types, semantic_tokens, signature_help,
        Utf16Offsets,
    };
    use serde_json::Value;

    fn utf16_offset(source: &str, byte_offset: usize) -> usize {
        source[..byte_offset].encode_utf16().count()
    }

    #[test]
    fn indexes_ascii_bmp_and_supplementary_offsets() {
        let source = "x\r\n中😀e\u{301}";
        let index = Utf16Offsets::new(source);
        for byte in 0..=source.len() + 2 {
            let boundary = (0..=byte.min(source.len()))
                .rev()
                .find(|at| source.is_char_boundary(*at))
                .unwrap();
            assert_eq!(index.offset(byte), utf16_offset(source, boundary));
        }
    }

    #[test]
    fn returns_statement_summaries() {
        let result: Value = serde_json::from_str(&parse("const answer = 42;".to_owned()))
            .expect("parse result should be JSON");
        assert_eq!(result["ok"], true);
        assert_eq!(result["statements"][0]["kind"], "VariableStatement");
        assert_eq!(result["statements"][0]["name"], "answer");
    }

    #[test]
    fn returns_type_alias_summaries() {
        let result: Value =
            serde_json::from_str(&parse("export type Value<T> = Array<T>;".to_owned()))
                .expect("parse result should be JSON");
        assert_eq!(result["ok"], true);
        assert_eq!(result["statements"][0]["kind"], "ExportDeclaration");
        let exported = &result["statements"][0];
        assert_eq!(exported["name"], Value::Null);

        let result: Value = serde_json::from_str(&parse("type Value<T> = Array<T>;".to_owned()))
            .expect("parse result should be JSON");
        assert_eq!(result["statements"][0]["kind"], "TypeAliasDeclaration");
        assert_eq!(result["statements"][0]["name"], "Value");
    }

    #[test]
    fn returns_folding_ranges_and_module_references() {
        let source = concat!(
            "import { Value } from \"./types\";\n",
            "class Box {\n",
            "  value: Value = 1;\n",
            "}\n",
        );
        let result: Value =
            serde_json::from_str(&analyze(source.to_owned(), None, None, None, None))
                .expect("analysis should be JSON");
        assert!(result["foldingRanges"][0]["span"]["start"]
            .as_u64()
            .is_some());
        assert_eq!(result["moduleReferences"][0]["source"], "./types");
        assert_eq!(result["moduleReferences"][0]["isTypeOnly"], false);
        assert_eq!(result["moduleReferences"][0]["isDynamic"], false);
    }

    #[test]
    fn returns_utf16_analysis_spans() {
        let source = "const emoji = \"😀\";\nconst copy = emoji;\n";
        let result: Value =
            serde_json::from_str(&analyze(source.to_owned(), None, None, None, None))
                .expect("analysis should be JSON");
        assert_eq!(result["ok"], true);
        let declarations = result["declarations"]
            .as_array()
            .expect("declarations array");
        let emoji = declarations
            .iter()
            .find(|declaration| declaration["name"] == "emoji")
            .expect("emoji declaration");
        assert_eq!(emoji["span"]["start"], 6);
        assert_eq!(emoji["span"]["end"], 11);
    }

    #[test]
    fn keeps_analysis_available_around_parse_errors() {
        let source = concat!(
            "const before = 1;\n",
            "const broken = ;\n",
            "const after = 2;\n",
        );
        let result: Value =
            serde_json::from_str(&analyze(source.to_owned(), None, None, None, None))
                .expect("analysis should be JSON");
        assert_eq!(result["ok"], true);
        assert_eq!(result["recovered"], true);
        assert_eq!(result["diagnostics"][0]["phase"], "parse");
        let declarations = result["declarations"]
            .as_array()
            .expect("declarations array");
        assert!(declarations
            .iter()
            .any(|declaration| declaration["name"] == "before"));
        assert!(declarations
            .iter()
            .any(|declaration| declaration["name"] == "after"));
        assert!(!declarations
            .iter()
            .any(|declaration| declaration["name"] == "broken"));
    }

    #[test]
    fn keeps_analysis_after_an_invalid_open_construct() {
        let source = concat!(
            "const before = 1;\n",
            "class Broken {\n",
            "  value: Number;\n",
            "const after = 2;\n",
        );
        let result: Value =
            serde_json::from_str(&analyze(source.to_owned(), None, None, None, None))
                .expect("analysis should be JSON");
        let declarations = result["declarations"]
            .as_array()
            .expect("declarations array");
        assert!(declarations
            .iter()
            .any(|declaration| declaration["name"] == "before"));
        assert!(declarations
            .iter()
            .any(|declaration| declaration["name"] == "after"));
    }

    #[test]
    fn recovers_error_lines_with_all_supported_line_separators() {
        for separator in ["\r", "\u{2028}", "\u{2029}"] {
            let source = format!(
                "const before = 1;{separator}const broken = ;{separator}const after = 2;{separator}"
            );
            let result: Value = serde_json::from_str(&analyze(source, None, None, None, None))
                .expect("analysis should be JSON");
            let declarations = result["declarations"]
                .as_array()
                .expect("declarations array");
            assert!(declarations
                .iter()
                .any(|declaration| declaration["name"] == "before"));
            assert!(declarations
                .iter()
                .any(|declaration| declaration["name"] == "after"));
        }
    }

    #[test]
    fn keeps_signature_help_after_an_earlier_parse_error() {
        let source = concat!(
            "function format(value: Number): String { return \"\" }\n",
            "const broken = ;\n",
            "format(",
        );
        let result: Value = serde_json::from_str(&signature_help(
            source.to_owned(),
            source.len() as u32,
            None,
        ))
        .expect("signature help should be JSON");
        assert_eq!(result["activeParameter"], 0);
        assert_eq!(
            result["signatures"][0]["label"],
            "function format(value: Number): String"
        );
    }

    #[test]
    fn returns_semantic_tokens_with_utf16_spans() {
        let source = "const emoji = \"😀\";\nconst value = emoji;\n";
        let result: Value = serde_json::from_str(&semantic_tokens(
            source.to_owned(),
            Some("linux".to_owned()),
            Some("x64".to_owned()),
            None,
            None,
        ))
        .expect("semantic tokens should be JSON");
        let tokens = result.as_array().expect("semantic tokens array");
        let value_start = utf16_offset(source, source.find("value").unwrap());
        let value = tokens
            .iter()
            .find(|token| token["span"]["start"] == value_start)
            .expect("value token");
        assert_eq!(value["tokenType"], "variable");
        assert_eq!(value["span"]["end"], value_start + 5);
        assert_eq!(
            tokens[0]["span"]["start"],
            utf16_offset(source, source.find("emoji").unwrap())
        );
        assert_eq!(tokens[0]["tokenType"], "variable");

        let types: Value =
            serde_json::from_str(&semantic_token_types()).expect("token types should be JSON");
        assert_eq!(
            types,
            serde_json::json!([
                "namespace",
                "class",
                "interface",
                "enum",
                "type",
                "typeParameter",
                "function",
                "method",
                "variable",
                "parameter",
                "property",
                "enumMember",
                "decorator",
                "keyword",
                "annotation",
                "macro",
            ])
        );
    }

    #[test]
    fn indexes_quote_words_and_exposes_dynamic_and_extension_metadata() {
        let source = concat!(
            "annotation Marker { constructor() {} }\n",
            "macro Rewrite(declaration: ClassDeclaration): ClassDeclaration {\n",
            "  return declaration\n",
            "}\n",
            "@Marker\n",
            "@Rewrite\n",
            "class PlainOnly {}\n",
            "class Interpolated {}\n",
            "const members = []\n",
            "const plain: TypeNode = quote { PlainOnly }\n",
            "const node: ClassDeclaration = quote { class ${Interpolated} { ${...members} } }\n",
            "const lazy = import(\"./lazy\")\n",
            "const path = \"./lazy\"\n",
            "const dynamic = import(path)\n",
        );
        let result: Value =
            serde_json::from_str(&analyze(source.to_owned(), None, None, None, None))
                .expect("analysis should be JSON");

        let declarations = result["declarations"]
            .as_array()
            .expect("declarations array");
        let marker = declarations
            .iter()
            .find(|declaration| declaration["name"] == "Marker")
            .expect("annotation declaration");
        assert_eq!(marker["kind"], "annotation");
        assert_eq!(marker["lspKind"], 27);
        let rewrite = declarations
            .iter()
            .find(|declaration| declaration["name"] == "Rewrite")
            .expect("macro declaration");
        assert_eq!(rewrite["kind"], "macro");
        assert_eq!(rewrite["lspKind"], 28);

        let outline = result["outline"].as_array().expect("outline array");
        assert!(outline
            .iter()
            .any(|symbol| { symbol["name"] == "Marker" && symbol["lspKind"] == 27 }));
        assert!(outline
            .iter()
            .any(|symbol| { symbol["name"] == "Rewrite" && symbol["lspKind"] == 28 }));

        let quote_plain = source.match_indices("PlainOnly").nth(1).unwrap().0;
        let quote_plain_utf16 = utf16_offset(source, quote_plain);
        let interpolation = source.match_indices("Interpolated").nth(1).unwrap().0;
        let interpolation_utf16 = utf16_offset(source, interpolation);
        let spread = source.match_indices("members").nth(1).unwrap().0;
        let spread_utf16 = utf16_offset(source, spread);
        let words = result["words"].as_array().expect("words array");
        assert_eq!(
            words
                .iter()
                .filter(|word| word["span"]["start"] == quote_plain_utf16)
                .count(),
            1
        );
        assert!(words
            .iter()
            .find(|word| word["span"]["start"] == quote_plain_utf16)
            .and_then(|word| word["quoteScope"].as_object())
            .is_some());
        assert_eq!(
            words
                .iter()
                .filter(|word| word["span"]["start"] == interpolation_utf16)
                .count(),
            1
        );
        assert_eq!(
            words
                .iter()
                .filter(|word| word["span"]["start"] == spread_utf16)
                .count(),
            1
        );

        let references = result["moduleReferences"]
            .as_array()
            .expect("module references");
        assert_eq!(references.len(), 1, "{references:?}");
        assert_eq!(references[0]["source"], "./lazy");
        assert_eq!(references[0]["isDynamic"], true);
        assert_eq!(references[0]["isTypeOnly"], false);

        let tokens: Value =
            serde_json::from_str(&semantic_tokens(source.to_owned(), None, None, None, None))
                .expect("semantic tokens should be JSON");
        let tokens = tokens.as_array().expect("semantic tokens array");
        assert!(tokens
            .iter()
            .any(|token| token["span"]["start"] == quote_plain_utf16));
        let marker_use = utf16_offset(source, source.find("@Marker").unwrap() + 1);
        let rewrite_use = utf16_offset(source, source.find("@Rewrite").unwrap() + 1);
        assert!(tokens.iter().any(|token| {
            token["span"]["start"] == marker_use && token["tokenType"] == "annotation"
        }));
        assert!(tokens.iter().any(|token| {
            token["span"]["start"] == rewrite_use && token["tokenType"] == "macro"
        }));
    }

    #[test]
    fn returns_no_semantic_tokens_for_invalid_sources() {
        let result: Value = serde_json::from_str(&semantic_tokens(
            "const value = ;".to_owned(),
            None,
            None,
            None,
            None,
        ))
        .expect("semantic tokens should be JSON");
        assert_eq!(result, serde_json::json!([]));
    }

    #[test]
    fn keeps_semantic_tokens_for_complete_lines_before_an_invalid_tail() {
        let source = concat!(
            "import { Console } from \"std/process\"\n",
            "const answer = 1\n",
            "const",
        );
        let tokens: Value =
            serde_json::from_str(&semantic_tokens(source.to_owned(), None, None, None, None))
                .expect("semantic tokens should be JSON");
        let tokens = tokens.as_array().expect("semantic tokens array");
        let console_start = utf16_offset(source, source.find("Console").unwrap());
        let answer_start = utf16_offset(source, source.find("answer").unwrap());
        assert!(tokens.iter().any(|token| {
            token["span"]["start"] == console_start && token["tokenType"] == "namespace"
        }));
        assert!(tokens.iter().any(|token| {
            token["span"]["start"] == answer_start && token["tokenType"] == "variable"
        }));
        let trailing_const_start = utf16_offset(source, source.rfind("const").unwrap());
        assert!(!tokens
            .iter()
            .any(|token| token["span"]["start"] == trailing_const_start));
    }

    #[test]
    fn classifies_std_namespace_imports_and_uses_as_namespaces() {
        let source = concat!(
            "import { Console } from \"std/process\"\n",
            "import { Json, Base64 } from \"std/encoding\"\n",
            "Console.info(\"hi\")\n",
            "const value = Json\n",
            "const encoded = Base64\n",
        );
        let tokens: Value =
            serde_json::from_str(&semantic_tokens(source.to_owned(), None, None, None, None))
                .expect("semantic tokens should be JSON");
        let tokens = tokens.as_array().expect("semantic tokens array");
        for name in ["Console", "Json", "Base64"] {
            let starts = source
                .match_indices(name)
                .map(|(offset, _)| utf16_offset(source, offset))
                .collect::<Vec<_>>();
            assert_eq!(starts.len(), 2, "expected import and use for {name}");
            for start in starts {
                assert!(
                    tokens.iter().any(|token| {
                        token["span"]["start"] == start && token["tokenType"] == "namespace"
                    }),
                    "missing namespace token for {name}"
                );
            }
        }
    }

    #[test]
    fn handles_multibyte_invalid_tails_without_panicking() {
        let source = "const answer = 1\nconst 😀";
        let tokens: Value =
            serde_json::from_str(&semantic_tokens(source.to_owned(), None, None, None, None))
                .expect("semantic tokens should be JSON");
        let tokens = tokens.as_array().expect("semantic tokens array");
        let answer_start = utf16_offset(source, source.find("answer").unwrap());
        assert!(tokens.iter().any(|token| {
            token["span"]["start"] == answer_start && token["tokenType"] == "variable"
        }));
    }

    #[test]
    fn leaves_syntactic_keywords_to_the_editor_grammar() {
        let source = concat!(
            "export function make(value: Number): Number { return value }\n",
            "const answer = make(1)\n",
            "let copy = answer\n",
        );
        let result: Value =
            serde_json::from_str(&semantic_tokens(source.to_owned(), None, None, None, None))
                .expect("semantic tokens should be JSON");
        let tokens = result.as_array().expect("semantic tokens array");
        assert!(tokens.iter().all(|token| token["tokenType"] != "keyword"));
        for word in ["export", "function", "return", "const", "let"] {
            let start = utf16_offset(source, source.find(word).unwrap());
            assert!(
                tokens.iter().all(|token| token["span"]["start"] != start),
                "syntactic keyword `{word}` should be left to the editor grammar",
            );
        }
        let make_start = utf16_offset(source, source.find("make").unwrap());
        assert!(tokens.iter().any(|token| {
            token["span"]["start"] == make_start && token["tokenType"] == "function"
        }));
    }

    #[test]
    fn returns_namespace_member_index() {
        let source = concat!(
            "namespace Models {\n",
            "  export class User {}\n",
            "  class Hidden {}\n",
            "}\n",
        );
        let result: Value =
            serde_json::from_str(&analyze(source.to_owned(), None, None, None, None))
                .expect("analysis should be JSON");
        let members = result["namespaceMembers"]
            .as_array()
            .expect("namespace members array");
        assert!(members.iter().any(|member| {
            member["namespace"] == "Models"
                && member["name"] == "User"
                && member["exported"] == true
        }));
        assert!(members.iter().any(|member| {
            member["namespace"] == "Models"
                && member["name"] == "Hidden"
                && member["exported"] == false
        }));
    }

    #[test]
    fn returns_parse_diagnostics() {
        let result: Value = serde_json::from_str(&parse("const value = ;".to_owned()))
            .expect("parse result should be JSON");
        assert_eq!(result["ok"], false);
        assert!(!result["diagnostics"]
            .as_array()
            .expect("diagnostics array")
            .is_empty());
        assert_eq!(result["diagnostics"][0]["code"], "parse-error");
        assert_eq!(result["diagnostics"][0]["phase"], "parse");
    }

    #[test]
    fn keeps_analysis_available_for_validation_diagnostics() {
        let source = "class Box {\n  value: Number;\n  value: String;\n}\n";
        let result: Value =
            serde_json::from_str(&analyze(source.to_owned(), None, None, None, None))
                .expect("analysis should be JSON");
        assert_eq!(result["ok"], true);
        assert_eq!(result["declarations"][0]["name"], "Box");
        let diagnostics = result["diagnostics"].as_array().expect("diagnostics array");
        assert!(diagnostics
            .iter()
            .any(|diagnostic| diagnostic["code"] == "duplicate-member"));
        assert!(diagnostics
            .iter()
            .all(|diagnostic| diagnostic["phase"] == "validate"));
    }

    #[test]
    fn returns_signature_help_with_utf16_offsets() {
        let source = "const prefix = \"😀\"\nfunction greet(name: String): void {}\ngreet(";
        let offset = source.encode_utf16().count();
        let value: Value =
            serde_json::from_str(&signature_help(source.to_owned(), offset as u32, None)).unwrap();
        assert_eq!(value["activeParameter"], 0);
        assert_eq!(
            value["signatures"][0]["label"],
            "function greet(name: String): void"
        );
    }

    #[test]
    fn returns_project_diagnostics_as_json() {
        let sources = serde_json::json!([
            {
                "path": "project/models.tsp",
                "source": "export const answer = 42;"
            },
            {
                "path": "project/main.tsp",
                "source": "import { missing } from \"./models\";"
            }
        ])
        .to_string();
        let result: Value = serde_json::from_str(&check_project(sources, None, None, None))
            .expect("project diagnostics JSON");
        let diagnostics = result.as_array().expect("diagnostics array");
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic["path"] == "project/main.tsp"
                && diagnostic["code"] == "module-export-missing"
                && diagnostic["phase"] == "project"
        }));
    }

    #[test]
    fn returns_project_parse_failures_as_parse_diagnostics() {
        let sources = serde_json::json!([
            {
                "path": "project/broken.tsp",
                "source": "class Broken {"
            },
            {
                "path": "project/implementation.d.tsp",
                "source": "export function create(): Number { return 1 }"
            }
        ])
        .to_string();
        let result: Value = serde_json::from_str(&check_project(sources, None, None, None))
            .expect("project diagnostics JSON");
        let diagnostics = result.as_array().expect("diagnostics array");
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic["path"] == "project/broken.tsp"
                    && diagnostic["code"] == "parse-error"
                    && diagnostic["phase"] == "parse"
            }),
            "{diagnostics:#?}"
        );
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic["path"] == "project/implementation.d.tsp"
                    && diagnostic["code"] == "declaration-context-implementation"
                    && diagnostic["phase"] == "parse"
            }),
            "{diagnostics:#?}"
        );
    }

    #[test]
    fn applies_optional_compilation_targets() {
        let source = r#"
import { Platform } from "std"
import { PlatformTarget } from "std"

@Platform(PlatformTarget.Windows)
function platformName(): Int {
  return "windows"
}

@Platform(PlatformTarget.Linux)
function platformName(): Int {
  return 1
}

platformName()
"#;
        let linux: Value = serde_json::from_str(&analyze(
            source.to_owned(),
            Some("linux".to_owned()),
            Some("x64".to_owned()),
            None,
            None,
        ))
        .expect("analysis should be JSON");
        assert!(linux["diagnostics"]
            .as_array()
            .expect("diagnostics array")
            .is_empty());

        let windows: Value = serde_json::from_str(&analyze(
            source.to_owned(),
            Some("windows".to_owned()),
            Some("x64".to_owned()),
            None,
            None,
        ))
        .expect("analysis should be JSON");
        assert!(windows["diagnostics"]
            .as_array()
            .expect("diagnostics array")
            .iter()
            .any(|diagnostic| diagnostic["code"] == "return-type-mismatch"));

        let sources = serde_json::json!([{
            "path": "project/main.tsp",
            "source": r#"
import { Platform } from "std"
import { PlatformTarget } from "std"

@Platform(PlatformTarget.Windows)
import { open } from "./missing"
"#,
        }])
        .to_string();
        let linux: Value = serde_json::from_str(&check_project(
            sources.clone(),
            Some("linux".to_owned()),
            Some("x64".to_owned()),
            None,
        ))
        .expect("project diagnostics JSON");
        assert!(linux.as_array().expect("diagnostics array").is_empty());

        let windows: Value = serde_json::from_str(&check_project(
            sources,
            Some("windows".to_owned()),
            Some("x64".to_owned()),
            None,
        ))
        .expect("project diagnostics JSON");
        assert!(windows
            .as_array()
            .expect("diagnostics array")
            .iter()
            .any(|diagnostic| diagnostic["code"] == "module-not-found"));
    }

    #[test]
    fn filters_analysis_and_semantic_tokens_for_the_selected_target() {
        let source = r#"
import { Platform } from "std"
import { PlatformTarget } from "std"

@Platform(PlatformTarget.Windows)
function native(): Int {
  const windowsOnly = 1
  return windowsOnly
}

@Platform(PlatformTarget.Linux)
function native(): Int {
  const linuxOnly = 2
  return linuxOnly
}

native()
"#;
        let linux: Value = serde_json::from_str(&analyze(
            source.to_owned(),
            Some("linux".to_owned()),
            Some("x64".to_owned()),
            Some("runtime".to_owned()),
            None,
        ))
        .expect("analysis should be JSON");
        assert!(linux["diagnostics"]
            .as_array()
            .expect("diagnostics array")
            .is_empty());
        let declarations = linux["declarations"]
            .as_array()
            .expect("declarations array");
        assert_eq!(
            declarations
                .iter()
                .filter(|declaration| declaration["name"] == "native")
                .count(),
            1
        );
        assert!(declarations
            .iter()
            .all(|declaration| declaration["name"] != "windowsOnly"));
        assert!(linux["words"]
            .as_array()
            .expect("words array")
            .iter()
            .all(|word| word["text"] != "windowsOnly"));

        let windows_only = utf16_offset(source, source.find("windowsOnly").unwrap());
        let tokens: Value = serde_json::from_str(&semantic_tokens(
            source.to_owned(),
            Some("linux".to_owned()),
            Some("x64".to_owned()),
            Some("runtime".to_owned()),
            None,
        ))
        .expect("semantic tokens should be JSON");
        assert!(tokens
            .as_array()
            .expect("semantic tokens array")
            .iter()
            .all(|token| token["span"]["start"] != windows_only));
    }

    #[test]
    fn applies_evaluation_targets_to_project_imports() {
        let sources = serde_json::json!([{
            "path": "project/main.tsp",
            "source": r#"
import { Evaluation } from "std"
import { EvaluationTarget } from "std"

@Evaluation(EvaluationTarget.CompileTime)
import { compileOnly } from "./compile-only"
"#,
        }])
        .to_string();

        let runtime: Value = serde_json::from_str(&check_project(
            sources.clone(),
            Some("linux".to_owned()),
            Some("x64".to_owned()),
            Some("runtime".to_owned()),
        ))
        .expect("runtime project diagnostics");
        assert!(runtime.as_array().expect("diagnostics array").is_empty());

        let compile_time: Value = serde_json::from_str(&check_project(
            sources,
            Some("linux".to_owned()),
            Some("x64".to_owned()),
            Some("compile-time".to_owned()),
        ))
        .expect("compile-time project diagnostics");
        assert!(compile_time
            .as_array()
            .expect("diagnostics array")
            .iter()
            .any(|diagnostic| diagnostic["code"] == "module-not-found"));
    }

    #[test]
    fn keeps_user_annotations_named_like_target_builtins() {
        let source = r#"
annotation Platform {
  constructor() {}
}

@Platform
function customAnnotated(): Int {
  return 1
}

customAnnotated()
"#;
        let analysis: Value = serde_json::from_str(&analyze(
            source.to_owned(),
            Some("linux".to_owned()),
            Some("x64".to_owned()),
            Some("runtime".to_owned()),
            None,
        ))
        .expect("analysis should be JSON");
        assert!(analysis["diagnostics"]
            .as_array()
            .expect("diagnostics array")
            .is_empty());
        assert!(analysis["declarations"]
            .as_array()
            .expect("declarations array")
            .iter()
            .any(|declaration| declaration["name"] == "customAnnotated"));
    }
}
