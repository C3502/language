use napi_derive::napi;
use serde_json::{json, Value};
use tsp::ast::{Identifier, Statement, StatementKind};
use tsp::{
    parse as parse_tsp, parse_syntax, resolve, validate_source, CheckPhase, Diagnostic, Span,
};
use tsp_lsp::analysis::{self, Declaration, ExportBinding, OutlineSymbol};

#[napi]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

#[napi]
pub fn parse(source: String) -> String {
    let value = match parse_tsp(&source) {
        Ok(source_file) => json!({
            "ok": true,
            "diagnostics": [],
            "statements": source_file
                .statements
                .iter()
                .map(|statement| statement_summary(&source, statement))
                .collect::<Vec<_>>(),
        }),
        Err(diagnostics) => json!({
            "ok": false,
            "diagnostics": diagnostics_json(&source, &diagnostics, CheckPhase::Parse),
            "statements": [],
        }),
    };
    value.to_string()
}

#[napi]
pub fn analyze(source: String) -> String {
    let value = match parse_syntax(&source) {
        Ok(source_file) => {
            let analysis = analysis::Analysis::new(&source, &source_file);
            let mut diagnostics = diagnostics_json(
                &source,
                &validate_source(&source_file),
                CheckPhase::Validate,
            );
            diagnostics.extend(diagnostics_json(
                &source,
                &resolve(&source_file).diagnostics,
                CheckPhase::Resolve,
            ));
            analysis_json(&source, &analysis, true, diagnostics)
        }
        Err(diagnostics) => {
            if let Some((recovered, source_file)) =
                analysis::parse_recovering(&source, source.len())
            {
                let analysis = analysis::Analysis::new(&recovered, &source_file);
                analysis_json(
                    &source,
                    &analysis,
                    true,
                    diagnostics_json(&source, &diagnostics, CheckPhase::Parse),
                )
            } else {
                json!({
                    "ok": false,
                    "diagnostics": diagnostics_json(&source, &diagnostics, CheckPhase::Parse),
                    "declarations": [],
                    "exports": [],
                    "outline": [],
                    "foldingRanges": [],
                    "moduleReferences": [],
                    "words": [],
                })
            }
        }
    };
    value.to_string()
}

fn analysis_json(
    source: &str,
    analysis: &analysis::Analysis,
    ok: bool,
    diagnostics: Vec<Value>,
) -> Value {
    json!({
        "ok": ok,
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
            }))
            .collect::<Vec<_>>(),
        "words": analysis::words(source)
            .into_iter()
            .map(|word| json!({
                "text": word.text,
                "span": span_json(source, word.span),
                "member": word.member,
                "receiver": word.receiver,
            }))
            .collect::<Vec<_>>(),
    })
}

#[napi]
pub fn signature_help(source: String, offset: u32) -> String {
    let offset = byte_offset_for_utf16(&source, offset as usize);
    let value = match analysis::parse_recovering(&source, offset) {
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

fn diagnostics_json(source: &str, diagnostics: &[Diagnostic], phase: CheckPhase) -> Vec<Value> {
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

fn declaration_json(source: &str, declaration: &Declaration) -> Value {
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

fn export_json(source: &str, binding: &ExportBinding) -> Value {
    json!({
        "name": binding.name,
        "span": span_json(source, binding.span),
        "declarationIndex": binding.declaration_index,
        "moduleSource": binding.module_source,
        "importedName": binding.imported_name,
        "isTypeOnly": binding.is_type_only,
    })
}

fn outline_json(source: &str, symbol: &OutlineSymbol) -> Value {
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

fn statement_summary(source: &str, statement: &Statement) -> Value {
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

fn span_json(source: &str, span: Span) -> Value {
    json!({
        "start": utf16_offset(source, span.start),
        "end": utf16_offset(source, span.end),
    })
}

fn utf16_offset(source: &str, byte_offset: usize) -> usize {
    let mut offset = byte_offset.min(source.len());
    while offset > 0 && !source.is_char_boundary(offset) {
        offset -= 1;
    }
    source[..offset].encode_utf16().count()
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
    use super::{analyze, parse, signature_help};
    use serde_json::Value;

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
            serde_json::from_str(&analyze(source.to_owned())).expect("analysis should be JSON");
        assert!(result["foldingRanges"][0]["span"]["start"]
            .as_u64()
            .is_some());
        assert_eq!(result["moduleReferences"][0]["source"], "./types");
        assert_eq!(result["moduleReferences"][0]["isTypeOnly"], false);
    }

    #[test]
    fn returns_utf16_analysis_spans() {
        let source = "const emoji = \"😀\";\nconst copy = emoji;\n";
        let result: Value =
            serde_json::from_str(&analyze(source.to_owned())).expect("analysis should be JSON");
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
            serde_json::from_str(&analyze(source.to_owned())).expect("analysis should be JSON");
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
            serde_json::from_str(&signature_help(source.to_owned(), offset as u32)).unwrap();
        assert_eq!(value["activeParameter"], 0);
        assert_eq!(
            value["signatures"][0]["label"],
            "function greet(name: String): void"
        );
    }
}
