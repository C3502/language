//! Focused position-query tests for [`SemanticModel::symbol_at`].

use tsp_diagnostics::{SourceId, Span};
use tsp_sema::{
    ArchitectureTarget, CompilationTarget, EvaluationPhase, ModuleId, PlatformTarget,
    SemanticModel, SymbolId, SymbolKind,
};

fn host_model(source: &str) -> SemanticModel {
    SemanticModel::analyze_file("/entry.tsp", source)
}

fn macos_model(source: &str) -> SemanticModel {
    let target = CompilationTarget {
        platform: PlatformTarget::MacOS,
        architecture: ArchitectureTarget::X64,
        evaluation: EvaluationPhase::Runtime,
    };
    SemanticModel::analyze_file_with_target("/entry.tsp", source, target)
}

fn entry_source_id(model: &SemanticModel) -> SourceId {
    model.modules().module(model.modules().entry).source_id
}

fn offset_after(source: &str, anchor: &str, needle: &str) -> u32 {
    let start = source
        .find(anchor)
        .unwrap_or_else(|| panic!("missing anchor `{anchor}` in test source"));
    let offset = source[start..]
        .find(needle)
        .unwrap_or_else(|| panic!("missing `{needle}` after `{anchor}` in test source"));
    (start + offset) as u32
}

fn symbol_at(
    model: &SemanticModel,
    source: &str,
    anchor: &str,
    needle: &str,
) -> (SymbolId, SymbolKind) {
    let offset = offset_after(source, anchor, needle);
    let id = model
        .symbol_at(entry_source_id(model), offset)
        .unwrap_or_else(|| panic!("no symbol at `{needle}` after `{anchor}`"));
    (id, model.symbols().symbol(id).kind)
}

#[test]
fn overloaded_function_declarations_both_resolve() {
    let source = r#"
function describe(value: Int): String { return "int"; }
function describe(value: Float): String { return "float"; }
"#;
    let model = host_model(source);

    let (first, first_kind) =
        symbol_at(&model, source, "function describe(value: Int)", "describe");
    let (second, second_kind) = symbol_at(
        &model,
        source,
        "function describe(value: Float)",
        "describe",
    );

    assert_eq!(first_kind, SymbolKind::Function);
    assert_eq!(second_kind, SymbolKind::Function);
    assert_eq!(first, second);
    assert_eq!(model.symbols().symbol(first).name, "describe");
}

#[test]
fn class_extends_reference_resolves() {
    let source = r#"
class Vec2 {
  x: Int = 0;
  y: Int = 0;
}

class TaggedVec2 extends Vec2 {
  tag: String = "";
}
"#;
    let model = host_model(source);

    let offset = offset_after(source, "extends Vec2", "Vec2");
    let id = model
        .symbol_at(entry_source_id(&model), offset)
        .expect("class extends reference symbol");
    let symbol = model.symbols().symbol(id);
    assert_eq!(symbol.name, "Vec2");
    assert_eq!(symbol.kind, SymbolKind::Class);
}

#[test]
fn type_node_query_uses_exact_authored_span_provenance() {
    let source = r#"
class Box { value: Int = 1 }
function read(value: Box): Box { return value }
"#;
    let model = host_model(source);
    let source_id = entry_source_id(&model);
    let parameter = offset_after(source, "function read(value: Box)", "Box");
    let result = offset_after(source, "): Box", "Box");

    let parameter_type = model
        .type_of_type_span(
            model.modules().entry,
            Span::new(source_id, parameter, parameter + 3),
        )
        .expect("parameter type-node provenance");
    let result_type = model
        .type_of_type_span(
            model.modules().entry,
            Span::new(source_id, result, result + 3),
        )
        .expect("result type-node provenance");
    assert_eq!(model.display_type(parameter_type), "Box");
    assert_eq!(result_type, parameter_type);

    assert_eq!(
        model.type_of_type_span(
            ModuleId(u32::MAX),
            Span::new(source_id, parameter, parameter + 3),
        ),
        None
    );
    assert_eq!(
        model.type_of_type_span(model.modules().entry, Span::new(source_id, 0, 5),),
        None
    );
}

#[test]
fn annotation_and_macro_names_resolve() {
    let source = r#"
import { Node } from "std/ast";
import { Platform, PlatformTarget } from "std";

annotation Marker {
  constructor(label: String)
}

macro withSeed(fn: Node): Node;

@Platform(PlatformTarget.MacOS)
@withSeed
@Marker("seed")
function seeded(): Int { return 1; }
"#;
    let model = macos_model(source);
    assert!(
        !model.has_errors(),
        "expected clean analysis: {:?}",
        model.diagnostics()
    );

    let (platform, platform_kind) = symbol_at(
        &model,
        source,
        "@Platform(PlatformTarget.MacOS)",
        "Platform",
    );
    let (with_seed, with_seed_kind) = symbol_at(&model, source, "@withSeed", "withSeed");
    let (marker, marker_kind) = symbol_at(&model, source, "@Marker(\"seed\")", "Marker");

    assert_eq!(platform_kind, SymbolKind::Macro);
    assert_eq!(with_seed_kind, SymbolKind::Macro);
    assert_eq!(marker_kind, SymbolKind::Annotation);
    assert_eq!(model.symbols().symbol(platform).name, "Platform");
    assert_eq!(model.symbols().symbol(with_seed).name, "withSeed");
    assert_eq!(model.symbols().symbol(marker).name, "Marker");
}

#[test]
fn named_import_bindings_resolve() {
    let source = r#"
import { Console } from "std/process";
Console.info("hello");
"#;
    let model = host_model(source);

    let (console, kind) = symbol_at(&model, source, "import { Console }", "Console");
    assert_eq!(kind, SymbolKind::Namespace);
    assert_eq!(model.symbols().symbol(console).name, "Console");

    let alias_source = r#"
import { Console as Output } from "std/process";
Output.info("hello");
"#;
    let alias_model = host_model(alias_source);

    let (imported, imported_kind) = symbol_at(
        &alias_model,
        alias_source,
        "import { Console as Output }",
        "Console",
    );
    let (local, local_kind) = symbol_at(
        &alias_model,
        alias_source,
        "import { Console as Output }",
        "Output",
    );
    assert_eq!(imported_kind, SymbolKind::Namespace);
    assert_eq!(local_kind, SymbolKind::Namespace);
    assert_eq!(imported, local);
    assert_eq!(alias_model.symbols().symbol(local).name, "Console");
}

#[test]
fn constructor_parameter_and_qualified_enum_members_resolve() {
    let source = r#"
enum Maybe<T> {
  None(),
  Some(value: T)
}

class Seeded {
  count: Int = 0;
  constructor(public x: Int) {}
}

let some = Maybe.Some(1);

function unwrap(maybe: Maybe<Int>): Int {
  return match (maybe) {
    Maybe.Some(value) => value,
    Maybe.None() => 0
  };
}
"#;
    let model = host_model(source);

    let (param, param_kind) = symbol_at(&model, source, "constructor(public x: Int)", "x");
    assert!(matches!(
        param_kind,
        SymbolKind::Parameter | SymbolKind::Variable(_)
    ));
    assert_eq!(model.symbols().symbol(param).name, "x");

    let (field, field_kind) =
        symbol_at(&model, source, "class Seeded {\n  count: Int = 0;", "count");
    assert!(matches!(field_kind, SymbolKind::Variable(_)));
    assert_eq!(model.symbols().symbol(field).name, "count");

    let (maybe, maybe_kind) = symbol_at(&model, source, "let some = Maybe.Some(1);", "Maybe");
    assert_eq!(maybe_kind, SymbolKind::Enum);
    assert_eq!(model.symbols().symbol(maybe).name, "Maybe");

    let (some, some_kind) = symbol_at(&model, source, "let some = Maybe.Some(1);", "Some");
    assert_eq!(some_kind, SymbolKind::EnumMember);
    assert_eq!(model.symbols().symbol(some).name, "Some");

    let (pattern_maybe, pattern_maybe_kind) =
        symbol_at(&model, source, "Maybe.Some(value) => value", "Maybe");
    assert_eq!(pattern_maybe_kind, SymbolKind::Enum);
    assert_eq!(model.symbols().symbol(pattern_maybe).name, "Maybe");

    let (pattern_some, pattern_some_kind) =
        symbol_at(&model, source, "Maybe.Some(value) => value", "Some");
    assert_eq!(pattern_some_kind, SymbolKind::EnumMember);
    assert_eq!(model.symbols().symbol(pattern_some).name, "Some");

    let (declared_some, declared_some_kind) = symbol_at(&model, source, "  Some(value: T)", "Some");
    assert_eq!(declared_some_kind, SymbolKind::EnumMember);
    assert_eq!(declared_some, pattern_some);
}

#[test]
fn interface_members_and_type_parameters_resolve() {
    let source = r#"
interface Shape<T> {
  label: T;
  area(): Float;
  get width(): Float;
  set width(value: Float);
}

class Box<T> {
  value: T;
  constructor(public value: T) {}
}
"#;
    let model = host_model(source);
    assert!(
        !model.has_errors(),
        "expected clean analysis: {:?}",
        model.diagnostics()
    );

    let (label, label_kind) = symbol_at(&model, source, "interface Shape<T> {", "label");
    assert!(matches!(label_kind, SymbolKind::Variable(_)));
    assert_eq!(model.symbols().symbol(label).name, "label");

    let (area, area_kind) = symbol_at(&model, source, "label: T;", "area");
    assert_eq!(area_kind, SymbolKind::Function);
    assert_eq!(model.symbols().symbol(area).name, "area");

    let (getter, getter_kind) = symbol_at(&model, source, "get width(): Float;", "width");
    assert_eq!(getter_kind, SymbolKind::Function);
    assert_eq!(model.symbols().symbol(getter).name, "width");

    let (setter, setter_kind) = symbol_at(&model, source, "set width(value: Float);", "width");
    assert_eq!(setter_kind, SymbolKind::Function);
    assert_eq!(model.symbols().symbol(setter).name, "width");

    let (declared, declared_kind) = symbol_at(&model, source, "interface Shape<T>", "T");
    assert_eq!(declared_kind, SymbolKind::TypeParameter);
    assert_eq!(model.symbols().symbol(declared).name, "T");

    let (used, used_kind) = symbol_at(&model, source, "label: T;", "T");
    assert_eq!(used_kind, SymbolKind::TypeParameter);
    assert_eq!(used, declared);
}

#[test]
fn qualified_annotation_segments_resolve() {
    let source = r#"
namespace Meta {
  export annotation Tag {}
}

@Meta.Tag
function tagged(): Int { return 0 }
"#;
    let model = host_model(source);
    assert!(
        !model.has_errors(),
        "expected clean analysis: {:?}",
        model.diagnostics()
    );

    let (meta, meta_kind) = symbol_at(&model, source, "@Meta.Tag", "Meta");
    assert_eq!(meta_kind, SymbolKind::Namespace);
    assert_eq!(model.symbols().symbol(meta).name, "Meta");

    let (tag, tag_kind) = symbol_at(&model, source, "@Meta.Tag", "Tag");
    assert_eq!(tag_kind, SymbolKind::Annotation);
    assert_eq!(model.symbols().symbol(tag).name, "Tag");
}
