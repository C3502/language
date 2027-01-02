#[cfg(test)]
#[allow(clippy::module_inception)]
mod tests {
    use crate::paths::relative_posix_path;
    use crate::{emit_declaration_file, emit_declaration_graph};
    use std::path::Path;
    use tsp_diagnostics::SourceId;
    use tsp_sema::{MemoryFs, SemanticModel};

    #[test]
    fn relative_paths_are_posix_and_always_relative() {
        assert_eq!(
            relative_posix_path("/app/dist", "/app/src/index.tsp").unwrap(),
            "../src/index.tsp"
        );
        assert_eq!(
            relative_posix_path("/app/dist", "/app/dist/index.tsp").unwrap(),
            "./index.tsp"
        );
        assert_eq!(
            relative_posix_path("/app/a/b", "/app/a/b/c/index.tsp").unwrap(),
            "./c/index.tsp"
        );
        assert!(relative_posix_path("/app", "src/index.tsp").is_err());
    }

    #[test]
    fn emits_parseable_contract_with_resolvable_implementation_links() {
        let source = r#"
import type { Node } from "std/ast"

export interface Counter {
  readonly value: Int
  doubled(): Int { return 0 }
}

export function add(a: Int, b: Int): Int { return a + b }
export function add(a: String, b: String): String { return a + b }
export function add(a: Float, b: Float): Float { return a + b }

export class Box {
  public value: Int
  private scale: Int = 1
  constructor(value: Int) { this.value = value }
  get doubled(): Int { return this.value * 2 }
  set doubled(value: Int) { this.value = value / 2 }
  method(): Int { return this.value }
  static create(value: Int): Box { return new Box(value) }
}

export enum Color {
  Red = 1,
  Green = 2
}

export const answer = 42
export let mutable = "value"
export type Pair<T> = [T, T]
export default function scale(value: Int): Int { return value * 2 }
export macro emit(value: Int): Node {
  return quote { function generated(): Int { return ${value} } }
}
"#;
        let mut fs = MemoryFs::new();
        fs.add("/app/src/index.tsp", source);
        let source_model = SemanticModel::analyze_project("/app/src/index.tsp", &fs);
        assert!(
            !source_model.has_errors(),
            "source must be valid: {:#?}",
            source_model.diagnostics()
        );

        let generated = emit_declaration_file(
            &source_model,
            source_model.modules().entry,
            Path::new("/app/dist/index.d.tsp"),
        )
        .expect("emit declaration file");

        assert!(
            generated.starts_with("import { Implementation } from \"std\";\n"),
            "{generated}"
        );
        assert!(
            generated.contains("@Implementation(\"../src/index.tsp\")"),
            "{generated}"
        );
        assert!(generated.contains("export function add("), "{generated}");
        assert!(
            generated.contains("export type Pair<T> = [T, T];"),
            "{generated}"
        );
        assert!(
            generated.contains("export const answer: 42;"),
            "{generated}"
        );
        assert!(
            generated.contains("export let mutable: String;"),
            "{generated}"
        );
        assert!(!generated.contains("return a + b"), "{generated}");
        assert!(!generated.contains("this.value * 2"), "{generated}");
        assert!(!generated.contains("= 42"), "{generated}");

        let parsed = tsp_syntax::parse_declaration(SourceId(0), &generated);
        assert!(
            !parsed.diagnostics.has_errors(),
            "generated declaration must parse cleanly: {:#?}\n{generated}",
            parsed.diagnostics
        );

        fs.add("/app/dist/index.d.tsp", &generated);
        let declaration_model = SemanticModel::analyze_project("/app/dist/index.d.tsp", &fs);
        assert!(
            !declaration_model.has_errors(),
            "generated declaration must load cleanly: {:#?}\n{generated}",
            declaration_model.diagnostics()
        );
        assert_eq!(
            declaration_model.implementation_links().len(),
            9,
            "links: {:#?}\n{generated}",
            declaration_model.implementation_links()
        );
        assert!(declaration_model.implementation_links().iter().all(|link| {
            link.target_module
                == declaration_model
                    .modules()
                    .module_by_path("/app/src/index.tsp")
                    .unwrap()
                    .id
                && link.decl_module
                    == declaration_model
                        .modules()
                        .module_by_path("/app/dist/index.d.tsp")
                        .unwrap()
                        .id
        }));
    }

    fn emit_and_load(source: &str) -> (String, SemanticModel, MemoryFs) {
        let mut fs = MemoryFs::new();
        fs.add("/app/src/dep.tsp", "export type Dep = Int;");
        fs.add("/app/src/index.tsp", source);
        let source_model = SemanticModel::analyze_project("/app/src/index.tsp", &fs);
        assert!(
            !source_model.has_errors(),
            "source must be valid: {:#?}",
            source_model.diagnostics()
        );
        let generated = emit_declaration_file(
            &source_model,
            source_model.modules().entry,
            Path::new("/app/dist/index.d.tsp"),
        )
        .expect("emit declaration file");
        let parsed = tsp_syntax::parse_declaration(SourceId(0), &generated);
        assert!(
            !parsed.diagnostics.has_errors(),
            "generated declaration must parse cleanly: {:#?}\n{generated}",
            parsed.diagnostics
        );
        fs.add("/app/dist/index.d.tsp", &generated);
        let declaration_model = SemanticModel::analyze_project("/app/dist/index.d.tsp", &fs);
        assert!(
            !declaration_model.has_errors(),
            "generated declaration must load cleanly: {:#?}\n{generated}",
            declaration_model.diagnostics()
        );
        (generated, declaration_model, fs)
    }

    #[test]
    fn emits_all_export_forms_without_runtime_implementation() {
        let source = r#"
import type { Node } from "std/ast"
import type { Dep } from "./dep.tsp"

type Local = String

export interface Greeter {
  readonly name: String
  greet(name: String): String { return name }
  get label(): String { return "x" }
  set label(value: String) { }
}

export class Box<T extends Object> implements Greeter {
  public name: String
  protected value: T
  private scale: Int = 1
  static readonly kind: String = "box"
  constructor(value: T, name: String) {
    this.value = value
    this.name = name
  }
  greet(name: String): String { return name }
  get label(): String { return this.name }
  set label(value: String) { this.name = value }
  get current(): T { return this.value }
  set current(value: T) { this.value = value }
  static create<T extends Object>(value: T): Box<T> { return new Box(value, "box") }
}

export enum Color {
  Red = 1,
  Green = 2
}

export enum Shape {
  Circle(radius: Int),
  Rect(width: Int, height: Int)
}

export type Pair<T> = [T, T]
export type Small: Int { return 42; }
export const inferred = 42
export let mutable: String = "x"
export const fromDep: Dep = 1
export function readLocal(value: Local): Local { return value }

function hidden(value: Int): Int { return value + 1 }
export { hidden as renamed }

export namespace Tools {
  export function double(value: Int): Int { return value * 2 }
  export const BASE: Int = 11
  export enum Mode { On, Off }
  export class Nested {
    constructor(value: Int) { this.value = value }
    value: Int
    read(): Int { return this.value }
  }
}

export annotation Tag {
  constructor(value: String) { }
}

export macro emit(value: Int): Node {
  return quote { function generated(): Int { return ${value} } }
}

export default function scale(value: Int): Int { return value * 3 }
"#;
        let (generated, model, _) = emit_and_load(source);

        assert!(generated.starts_with("import { Implementation } from \"std\";\n"));
        assert!(generated.contains("@Implementation(\"../src/index.tsp\")"));
        assert!(generated.contains("from \"../src/dep.tsp\""));
        assert!(generated.contains("from \"std/ast\""));
        assert!(generated.contains("default greet(name: String): String;"));
        assert!(generated.contains("default get label(): String;"));
        assert!(generated.contains("default set label(value: String);"));
        assert!(generated.contains("static create<T extends Object>"));
        assert!(generated.contains("protected value: T;"));
        assert!(generated.contains("private scale: Int;"));
        assert!(generated.contains("export enum Shape"));
        assert!(generated.contains("Circle(radius: Int)"));
        assert!(generated.contains("export type Pair<T> = [T, T];"));
        assert!(generated.contains("export type Small: Int {"));
        assert!(generated.contains("return 42;"));
        assert!(generated.contains("export const inferred: 42;"));
        assert!(generated.contains("export let mutable: String;"));
        assert!(generated.contains("export function readLocal(value: Local): Local;"));
        assert!(generated.contains("type Local = String;"));
        assert!(generated.contains("export { hidden as renamed };"));
        assert!(generated.contains("export namespace Tools"));
        assert!(generated.contains("export annotation Tag"));
        assert!(generated.contains("export macro emit(value: Int): Node;"));
        assert!(generated.contains("export default function scale(value: Int): Int;"));
        assert!(!generated.contains("value * 2"));
        assert!(!generated.contains("value * 3"));
        assert!(!generated.contains("this.value = value"));
        assert!(!generated.contains("return value + 1"));

        let links = model.implementation_links();
        assert!(!links.is_empty(), "{generated}");
        assert!(links.iter().all(|link| {
            let module = model.modules().module(link.target_module);
            module.path == "/app/src/index.tsp"
        }));
        let names: std::collections::BTreeSet<_> = links
            .iter()
            .map(|link| model.symbols().symbol(link.target_symbol).name.as_str())
            .collect();
        for expected in [
            "Box",
            "Color",
            "Shape",
            "inferred",
            "mutable",
            "fromDep",
            "readLocal",
            "hidden",
            "Tools",
            "emit",
            "scale",
        ] {
            assert!(
                names.contains(expected),
                "missing link for {expected}: {links:#?}"
            );
        }
    }

    #[test]
    fn keeps_local_exports_and_reexports_without_duplicate_links() {
        let dep = r#"
export function helper(value: Int): Int { return value + 1 }
export const VALUE: Int = 7
"#;
        let source = r#"
import { helper, VALUE } from "./dep.tsp"

const localSecret: Int = 12
function localScale(value: Int): Int { return value * 2 }

export { localSecret, helper as depHelper, VALUE }
export { helper as forwardedHelper } from "./dep.tsp"
export * from "./dep.tsp"
export default localScale
"#;
        let mut fs = MemoryFs::new();
        fs.add("/app/src/dep.tsp", dep);
        fs.add("/app/src/index.tsp", source);
        let source_model = SemanticModel::analyze_project("/app/src/index.tsp", &fs);
        assert!(
            !source_model.has_errors(),
            "source must be valid: {:#?}",
            source_model.diagnostics()
        );
        let generated = emit_declaration_file(
            &source_model,
            source_model.modules().entry,
            Path::new("/app/dist/index.d.tsp"),
        )
        .expect("emit declaration file");
        let parsed = tsp_syntax::parse_declaration(SourceId(0), &generated);
        assert!(
            !parsed.diagnostics.has_errors(),
            "generated declaration must parse cleanly: {:#?}\n{generated}",
            parsed.diagnostics
        );
        assert!(generated.contains("from \"../src/dep.tsp\""), "{generated}");
        assert!(
            generated.contains("export { localSecret, helper as depHelper, VALUE };"),
            "{generated}"
        );
        assert!(
            generated.contains("export default localScale;"),
            "{generated}"
        );
        assert_eq!(
            generated
                .matches("@Implementation(\"../src/index.tsp\", \"default\")")
                .count(),
            0,
            "default local aliases must reuse the local declaration link: {generated}"
        );
        assert_eq!(
            generated
                .matches("@Implementation(\"../src/index.tsp\", \"localScale\")")
                .count(),
            0,
            "default local aliases must reuse the local declaration link: {generated}"
        );
        assert_eq!(
            generated
                .matches("@Implementation(\"../src/index.tsp\")\nfunction localScale")
                .count(),
            1,
            "{generated}"
        );

        fs.add("/app/dist/index.d.tsp", &generated);
        let declaration_model = SemanticModel::analyze_project("/app/dist/index.d.tsp", &fs);
        assert!(
            !declaration_model.has_errors(),
            "generated declaration must load cleanly: {:#?}\n{generated}",
            declaration_model.diagnostics()
        );
        assert!(
            declaration_model
                .implementation_links()
                .iter()
                .all(
                    |link| declaration_model.modules().module(link.target_module).path
                        == "/app/src/index.tsp"
                ),
            "local export links must target the implementation module"
        );
    }

    #[test]
    fn preserves_jsdoc_comments_for_module_and_nested_declarations() {
        let source = r#"/**
 * Module documentation.
 *
 * This block is detached from the first declaration.
 * @example `import "./index.tsp"`
 */

import { Repeatable } from "std"

/**
 * Adds integers.
 * @param a left operand
 * @param b right operand
 * @returns sum
 */
export function add(a: Int, b: Int): Int { return a + b }

/**
 * Adds strings.
 * @param a left operand
 * @param b right operand
 * @returns concatenation
 */
export function add(a: String, b: String): String { return a + b }

/**
 * Box class.
 */
export class Box {
  /**
   * Stored value.
   */
  public value: Int

  /** Single-line field. */
  public single: Int

  /**
   * Creates a box.
   * @param value initial value
   */
  constructor(value: Int) {
    this.value = value
    this.single = 0
  }

  /**
   * Reads the value as an integer.
   * @returns current value
   */
  read(): Int { return this.value }

  /**
   * Reads the value as a string.
   * @param asString whether to stringify
   * @returns string value
   */
  read(asString: Boolean): String { return "value" }

  /**
   * Doubled value getter.
   */
  get doubled(): Int { return this.value * 2 }

  /**
   * Doubled value setter.
   * @param value new doubled value
   */
  set doubled(value: Int) { this.value = value / 2 }

  /**
   * A named method.
   */
  named(value: Int): Int { return value }
}

/**
 * Service contract.
 */
export interface Service {
  /**
   * Service name.
   */
  readonly name: String

  /**
   * Default method.
   * @returns service name
   */
  describe(): String { return this.name }

  /**
   * Label getter.
   */
  get label(): String { return this.name }

  /**
   * Label setter.
   * @param value new label
   */
  set label(value: String) { }
}

/**
 * Color choices.
 */
export enum Color {
  /**
   * Red.
   */
  Red = 1,
  /**
   * Green.
   */
  Green = 2
}

/**
 * Shape variants.
 */
export enum Shape {
  /**
   * Circle.
   * @param radius circle radius
   */
  Circle(radius: Int),
  /**
   * Rectangle.
   * @param width rectangle width
   * @param height rectangle height
   */
  Rect(width: Int, height: Int)
}

/**
 * Constant answer.
 */
export const answer = 42

/**
 * Mutable value.
 */
export let mutable = "value"

/**
 * Pair alias.
 */
export type Pair<T> = [T, T]

/**
 * Small computation.
 */
export type Small: Int { return 42; }

/**
 * Utility namespace.
 */
export namespace Tools {
  /**
   * Double helper.
   */
  export function double(value: Int): Int { return value * 2 }

  /**
   * Base constant.
   */
  export const BASE: Int = 11

  /**
   * Mutable namespace value.
   */
  export let current: Int = 1

  /**
   * Pair alias in namespace.
   */
  export type NamespacePair = [Int, Int]

  /**
   * Mode enum.
   */
  export enum Mode {
    /**
     * On mode.
     */
    On,
    /**
     * Off mode.
     */
    Off
  }

  /**
   * Nested class.
   */
  export class Nested {
    /**
     * Nested constructor.
     */
    constructor(value: Int) { this.value = value }

    /**
     * Nested value.
     */
    value: Int

    /**
     * Read nested value.
     */
    read(): Int { return this.value }
  }

  /**
   * Nested interface.
   */
  export interface Named {
    /**
     * Interface field.
     */
    name: String
  }

  /**
   * Nested namespace.
   */
  export namespace Inner {
    /**
     * Inner function.
     */
    export function one(): Int { return 1 }
  }

  /**
   * Nested annotation.
   */
  export annotation InnerTag {
    /**
     * Nested annotation constructor.
     */
    constructor(value: String) {}
  }

  /**
   * Nested macro.
   */
  export macro passthrough(value: Int): Int { return value }
}

/**
 * Tag declaration.
 */
export annotation Tag {
  /**
   * Creates a tag.
   * @param value tag value
   */
  constructor(value: String) {}
}

/**
 * Repeatable tag.
 */
@Repeatable
export annotation RepeatableTag {}

/**
 * Annotated function.
 * @returns always seven
 */
@Tag("demo")
export function annotated(): Int { return 7 }

/**
 * Multiline annotation.
 * @returns always one
 */
@Tag(
  "multi"
)
export function multilineAnnotated(): Int { return 1 }

/**
 * Emits a value.
 * @param value input value
 * @returns the same value
 */
export macro emit(value: Int): Int { return value }

/**
 * Default scale.
 * @param value input value
 * @returns scaled value
 */
export default function scale(value: Int): Int { return value * 2 }

// line comment marker: should not be copied
/* block comment marker: should not be copied */
/**/
export function noDocs(): Int { return 0 }
"#;
        let (generated, model, _) = emit_and_load(source);

        let module_pos = generated
            .find("Module documentation.")
            .expect("module documentation must be emitted");
        let import_pos = generated
            .find("import { Implementation } from \"std\";")
            .expect("implementation import must be emitted");
        assert!(module_pos < import_pos, "{generated}");
        assert_eq!(generated.matches("Module documentation.").count(), 1);
        assert!(
            generated.starts_with("/**\n * Module documentation."),
            "{generated}"
        );

        assert!(
            generated.contains(
                "/**\n * Adds integers.\n * @param a left operand\n * @param b right operand\n * @returns sum\n */\n@Implementation(\"../src/index.tsp\")\nexport function add(a: Int, b: Int): Int;"
            ),
            "{generated}"
        );
        assert!(
            generated.contains(
                "/**\n * Adds strings.\n * @param a left operand\n * @param b right operand\n * @returns concatenation\n */\n@Implementation(\"../src/index.tsp\")\nexport function add(a: String, b: String): String;"
            ),
            "{generated}"
        );
        assert!(
            generated.contains("  /**\n   * Stored value.\n   */\n  public value: Int;"),
            "{generated}"
        );
        assert!(
            generated.contains("  /** Single-line field. */\n  public single: Int;"),
            "{generated}"
        );
        assert!(
            generated.contains(
                "  /**\n   * Creates a box.\n   * @param value initial value\n   */\n  constructor(value: Int);"
            ),
            "{generated}"
        );
        assert!(
            generated.contains(
                "  /**\n   * Reads the value as a string.\n   * @param asString whether to stringify\n   * @returns string value\n   */\n  read(asString: Boolean): String;"
            ),
            "{generated}"
        );
        assert!(
            generated.contains("  /**\n   * Doubled value getter.\n   */\n  get doubled(): Int;"),
            "{generated}"
        );
        assert!(
            generated.contains(
                "  /**\n   * Doubled value setter.\n   * @param value new doubled value\n   */\n  set doubled(value: Int);"
            ),
            "{generated}"
        );
        assert!(
            generated.contains(
                "  /**\n   * Default method.\n   * @returns service name\n   */\n  default describe(): String;"
            ),
            "{generated}"
        );
        assert!(
            generated.contains("  /**\n   * Red.\n   */\n  Red = 1,"),
            "{generated}"
        );
        assert!(
            generated.contains(
                "  /**\n   * Circle.\n   * @param radius circle radius\n   */\n  Circle(radius: Int),"
            ),
            "{generated}"
        );
        assert!(
            generated.contains(
                "/**\n * Constant answer.\n */\n@Implementation(\"../src/index.tsp\")\nexport const answer: 42;"
            ),
            "{generated}"
        );
        assert!(
            generated.contains(
                "/**\n * Mutable value.\n */\n@Implementation(\"../src/index.tsp\")\nexport let mutable: String;"
            ),
            "{generated}"
        );
        assert!(
            generated.contains(
                "  /**\n   * Double helper.\n   */\n  export function double(value: Int): Int;"
            ),
            "{generated}"
        );
        assert!(
            generated.contains(
                "  /**\n   * Mode enum.\n   */\n  export enum Mode {\n    /**\n     * On mode.\n     */\n    On,\n    /**\n     * Off mode.\n     */\n    Off\n  }"
            ),
            "{generated}"
        );
        assert!(
            generated.contains(
                "  /**\n   * Nested namespace.\n   */\n  export namespace Inner {\n    /**\n     * Inner function.\n     */\n    export function one(): Int;\n  }"
            ),
            "{generated}"
        );
        assert!(
            generated.contains(
                "  /**\n   * Nested annotation.\n   */\n  export annotation InnerTag {\n    /**\n     * Nested annotation constructor.\n     */\n    constructor(value: String);\n  }"
            ),
            "{generated}"
        );
        assert!(
            generated.contains(
                "/**\n * Tag declaration.\n */\nexport annotation Tag {\n  /**\n   * Creates a tag.\n   * @param value tag value\n   */\n  constructor(value: String);\n}"
            ),
            "{generated}"
        );
        assert!(
            generated.contains(
                "/**\n * Annotated function.\n * @returns always seven\n */\n@Tag(\"demo\")\n@Implementation(\"../src/index.tsp\")\nexport function annotated(): Int;"
            ),
            "{generated}"
        );
        assert!(
            generated.contains(
                "/**\n * Multiline annotation.\n * @returns always one\n */\n@Tag(\"multi\")\n@Implementation(\"../src/index.tsp\")\nexport function multilineAnnotated(): Int;"
            ),
            "{generated}"
        );
        assert!(
            generated.contains(
                "/**\n * Emits a value.\n * @param value input value\n * @returns the same value\n */\n@Implementation(\"../src/index.tsp\")\nexport macro emit(value: Int): Int;"
            ),
            "{generated}"
        );
        assert!(
            generated.contains(
                "/**\n * Default scale.\n * @param value input value\n * @returns scaled value\n */\n@Implementation(\"../src/index.tsp\")\nexport default function scale(value: Int): Int;"
            ),
            "{generated}"
        );
        assert!(
            generated
                .contains("@Implementation(\"../src/index.tsp\")\nexport function noDocs(): Int;"),
            "{generated}"
        );
        assert!(!generated.contains("line comment marker"), "{generated}");
        assert!(!generated.contains("block comment marker"), "{generated}");
        assert!(!generated.contains("/**/"), "{generated}");

        let links = model.implementation_links();
        assert!(!links.is_empty(), "{generated}");
        let target_module = model
            .modules()
            .module_by_path("/app/src/index.tsp")
            .unwrap()
            .id;
        let declaration_module = model
            .modules()
            .module_by_path("/app/dist/index.d.tsp")
            .unwrap()
            .id;
        assert!(
            links.iter().all(|link| {
                link.target_module == target_module && link.decl_module == declaration_module
            }),
            "all implementation links must target the implementation module: {links:#?}"
        );
    }
    #[test]
    fn mirrors_package_modules_and_rewrites_reexports_without_leaking_sources() {
        use tsp_sema::{CompilationTarget, LinkMode};

        let format_source = r#"
export function format(value: Int): String { return "value" }
"#;
        let helper_source = r#"
export class Helper {
  value: Int
  constructor(value: Int) { this.value = value }
  read(): Int { return this.value }
}
"#;
        let index_source = r#"
export * from "./format"
export { Helper } from "./utils/helper"
"#;
        let mut fs = MemoryFs::new();
        fs.add("/app/src/index.tsp", index_source);
        fs.add("/app/src/format.tsp", format_source);
        fs.add("/app/src/utils/helper.tsp", helper_source);

        let source_model = SemanticModel::analyze_project("/app/src/index.tsp", &fs);
        assert!(
            !source_model.has_errors(),
            "source must be valid: {:#?}",
            source_model.diagnostics()
        );
        let files = emit_declaration_graph(
            &source_model,
            source_model.modules().entry,
            Path::new("/app/dist/index.d.tsp"),
        )
        .expect("emit declaration graph");

        let output_paths: Vec<_> = files.iter().map(|file| file.output_path.clone()).collect();
        assert_eq!(
            output_paths,
            vec![
                Path::new("/app/dist/index.d.tsp").to_path_buf(),
                Path::new("/app/dist/format.d.tsp").to_path_buf(),
                Path::new("/app/dist/utils/helper.d.tsp").to_path_buf(),
            ]
        );

        let index = &files[0].content;
        assert!(index.contains("from \"./format.d.tsp\""), "{index}");
        assert!(index.contains("from \"./utils/helper.d.tsp\""), "{index}");
        assert!(!index.contains("../src/"), "{index}");

        let format = &files[1].content;
        assert!(
            format.contains("@Implementation(\"../src/format.tsp\")"),
            "{format}"
        );
        let helper = &files[2].content;
        assert!(
            helper.contains("@Implementation(\"../../src/utils/helper.tsp\")"),
            "{helper}"
        );

        for file in &files {
            fs.add(
                file.output_path
                    .to_str()
                    .expect("test output path is UTF-8"),
                &file.content,
            );
        }

        let contract = SemanticModel::analyze_project_with_options(
            "/app/dist/index.d.tsp",
            &fs,
            CompilationTarget::host(),
            LinkMode::ContractOnly,
        );
        assert!(
            !contract.has_errors(),
            "contract-only model must load cleanly: {:#?}\n{}",
            contract.diagnostics(),
            files
                .iter()
                .map(|file| format!("{}\n{}", file.output_path.display(), file.content))
                .collect::<Vec<_>>()
                .join("\n")
        );
        assert!(
            contract
                .modules()
                .iter()
                .all(|module| !module.path.starts_with("/app/src/")),
            "contract-only mode must not load implementation modules"
        );

        let full = SemanticModel::analyze_project_with_options(
            "/app/dist/index.d.tsp",
            &fs,
            CompilationTarget::host(),
            LinkMode::FullImplementation,
        );
        assert!(
            !full.has_errors(),
            "full implementation model must load cleanly: {:#?}\n{}",
            full.diagnostics(),
            files
                .iter()
                .map(|file| format!("{}\n{}", file.output_path.display(), file.content))
                .collect::<Vec<_>>()
                .join("\n")
        );
        let links = full.implementation_links();
        assert!(!links.is_empty());
        let mut targets: Vec<_> = links
            .iter()
            .map(|link| full.modules().module(link.target_module).path.clone())
            .collect();
        targets.sort();
        targets.dedup();
        assert_eq!(
            targets,
            vec![
                "/app/src/format.tsp".to_owned(),
                "/app/src/utils/helper.tsp".to_owned(),
            ]
        );
        assert!(links.iter().all(|link| {
            let module = full.modules().module(link.target_module);
            !module.is_declaration_file && module.path.starts_with("/app/src/")
        }));
    }

    #[test]
    fn exports_throws_annotations_and_function_types() {
        let source = r#"
import { Throws, Error } from "std"
export class ParseError extends Error {}
@Throws(ParseError)
export function parse(value: Int): Int { throw new ParseError() }
export class Box {
  @Throws(ParseError)
  constructor() { throw new ParseError() }
  @Throws(ParseError)
  method(): Int { throw new ParseError() }
  @Throws(ParseError)
  get value(): Int { throw new ParseError() }
  @Throws(ParseError)
  set value(next: Int) { throw new ParseError() }
}
@Throws(ParseError)
export interface ParseCallback {
  (value: Int): Int
}
export const callback: ParseCallback = parse
"#;
        let mut fs = MemoryFs::new();
        fs.add("/app/src/index.tsp", source);
        let model = SemanticModel::analyze_project("/app/src/index.tsp", &fs);
        assert!(
            !model.has_errors(),
            "source must be valid: {:#?}",
            model.diagnostics()
        );
        let generated = emit_declaration_file(
            &model,
            model.modules().entry,
            Path::new("/app/dist/index.d.tsp"),
        )
        .expect("emit declaration file");
        assert!(generated.contains("@Throws(ParseError)"), "{generated}");
        assert!(
            generated.contains(
                "@Throws(ParseError)\nexport interface ParseCallback {\n  (value: Int): Int;\n}"
            ),
            "{generated}"
        );
        assert!(
            generated.contains("export const callback: ParseCallback;"),
            "{generated}"
        );
    }
}

#[cfg(test)]
mod capability_contracts {
    use crate::emit_declaration_file;
    use std::path::Path;
    use tsp_diagnostics::SourceId;
    use tsp_sema::{CompilationTarget, LinkMode, MemoryFs, SemanticModel};

    fn emit_and_load(source: &str) -> (String, SemanticModel, MemoryFs) {
        let mut fs = MemoryFs::new();
        fs.add("/app/src/index.tsp", source);
        let source_model = SemanticModel::analyze_project("/app/src/index.tsp", &fs);
        assert!(
            !source_model.has_errors(),
            "source must be valid: {:#?}",
            source_model.diagnostics()
        );
        let generated = emit_declaration_file(
            &source_model,
            source_model.modules().entry,
            Path::new("/app/dist/index.d.tsp"),
        )
        .expect("emit declaration file");
        let parsed = tsp_syntax::parse_declaration(SourceId(0), &generated);
        assert!(
            !parsed.diagnostics.has_errors(),
            "generated declaration must parse cleanly: {:#?}\n{generated}",
            parsed.diagnostics
        );
        fs.add("/app/dist/index.d.tsp", &generated);
        let declaration_model = SemanticModel::analyze_project("/app/dist/index.d.tsp", &fs);
        assert!(
            !declaration_model.has_errors(),
            "generated declaration must load cleanly: {:#?}\n{generated}",
            declaration_model.diagnostics()
        );
        (generated, declaration_model, fs)
    }

    #[test]
    fn exports_inject_annotations_and_function_types() {
        let source = r#"
import { Inject } from "std"
export interface Logger { log(): Int }
export interface Clock { now(): Int }
export class L implements Logger { log(): Int { return 1 } }
export class Worker {
  @Inject(Logger, Clock)
  constructor() {}
  @Inject(Logger)
  work(): Int { return 1 }
  @Inject(Logger, "primary")
  tagged(): Int { return 2 }
}
export interface Service {
  @Inject(Logger) serve(): Int
}
@Inject(Logger)
export function run(): Int { @Inject const logger: Logger; return logger.log() }
@Inject(Logger, "primary")
export function runTagged(): Int { @Inject("primary") const logger: Logger; return logger.log() }
@Inject(Logger, Clock)
export interface IntCallback {
  (): Int
}
export const callback: IntCallback = run
@Inject(Logger)
export interface Handler {
  (value: Int): Int
}
"#;
        let mut fs = MemoryFs::new();
        fs.add("/app/src/index.tsp", source);
        let model = SemanticModel::analyze_project("/app/src/index.tsp", &fs);
        assert!(!model.has_errors(), "{:#?}", model.diagnostics());
        let generated = emit_declaration_file(
            &model,
            model.modules().entry,
            Path::new("/app/dist/index.d.tsp"),
        )
        .expect("emit declaration file");
        assert!(
            generated.contains("@Implementation(\"../src/index.tsp\")\nexport class Worker"),
            "{generated}"
        );
        assert!(
            !generated.contains(
                "@Inject(Clock)\n@Implementation(\"../src/index.tsp\")\nexport class Worker"
            ),
            "class declarations must not carry @Inject: {generated}"
        );
        assert!(
            generated.contains("  @Inject(Logger, Clock)\n  constructor();"),
            "{generated}"
        );
        assert!(
            generated.contains("  @Inject(Logger)\n  work(): Int;"),
            "{generated}"
        );
        assert!(
            generated.contains("  @Inject(Logger, \"primary\")\n  tagged(): Int;"),
            "{generated}"
        );
        assert!(
            generated.contains("export interface Service {\n  @Inject(Logger)\n  serve(): Int;\n}"),
            "{generated}"
        );
        assert!(
            generated.contains("@Inject(Logger)\n@Implementation(\"../src/index.tsp\")\nexport function run(): Int;"),
            "{generated}"
        );
        assert!(
            generated.contains("@Inject(Logger, \"primary\")"),
            "{generated}"
        );
        assert!(
            generated
                .contains("@Inject(Logger, Clock)\nexport interface IntCallback {\n  (): Int;\n}"),
            "{generated}"
        );
        assert!(
            generated.contains("export const callback: IntCallback;"),
            "{generated}"
        );
        assert!(
            generated
                .contains("@Inject(Logger)\nexport interface Handler {\n  (value: Int): Int;\n}"),
            "{generated}"
        );
    }

    #[test]
    fn synthesizes_inject_annotations_for_omitted_function_contracts() {
        let source = r#"
import { Inject } from "std"
export interface Logger { log(): Int }
export interface Clock { now(): Int }
export interface Database { query(): Int }
class L implements Logger { log(): Int { return 1 } }
class C implements Clock { now(): Int { return 2 } }
class D implements Database { query(): Int { return 3 } }
export function saveEndpoint(rawPort: String): Int {
  @Inject const clock: Clock;
  @Inject const logger: Logger;
  @Inject("primary") const database: Database;
  return logger.log();
}
"#;
        let (generated, declaration_model, _fs) = emit_and_load(source);
        assert!(
            generated.contains(
                "@Inject(Clock, Logger)\n@Inject(Database, \"primary\")\n@Implementation(\"../src/index.tsp\")\nexport function saveEndpoint(rawPort: String): Int;"
            ),
            "{generated}"
        );
        assert!(
            !declaration_model.has_errors(),
            "{:#?}\n{generated}",
            declaration_model.diagnostics()
        );
    }

    #[test]
    fn synthesizes_inject_annotations_for_accessor_contracts() {
        let source = r#"
import { Inject } from "std"
export interface Logger { log(): Int }
export interface Clock { now(): Int }
class L implements Logger { log(): Int { return 1 } }
class C implements Clock { now(): Int { return 2 } }
export class Service {
  get time(): Int {
    @Inject const clock: Clock;
    return clock.now();
  }
  set logger(value: Int) {
    @Inject const logger: Logger;
    const logged: Int = logger.log();
  }
}
"#;
        let (generated, declaration_model, _fs) = emit_and_load(source);
        assert!(
            generated.contains("  @Inject(Clock)\n  get time(): Int;"),
            "{generated}"
        );
        assert!(
            generated.contains("  @Inject(Logger)\n  set logger(value: Int);"),
            "{generated}"
        );
        assert!(
            !declaration_model.has_errors(),
            "{:#?}\n{generated}",
            declaration_model.diagnostics()
        );
    }

    #[test]
    fn synthesizes_inject_import_for_cross_module_requirements() {
        let log = r#"
import { Inject } from "std"
export interface Logger { log(): Int }
export function needsLogger(): Int {
  @Inject const logger: Logger;
  return logger.log();
}
"#;
        let index = r#"
import { needsLogger, Logger } from "./log"
export function run(): Int { return needsLogger() }
"#;
        let mut fs = MemoryFs::new();
        fs.add("/app/src/log.tsp", log);
        fs.add("/app/src/index.tsp", index);
        let model = SemanticModel::analyze_project("/app/src/index.tsp", &fs);
        assert!(!model.has_errors(), "{:#?}", model.diagnostics());
        let generated = emit_declaration_file(
            &model,
            model.modules().entry,
            Path::new("/app/dist/index.d.tsp"),
        )
        .expect("emit declaration file");
        assert!(
            generated.contains("import { Inject } from \"std\";"),
            "{generated}"
        );
        assert!(
            generated.contains(
                "@Inject(Logger)\n@Implementation(\"../src/index.tsp\")\nexport function run(): Int;"
            ),
            "{generated}"
        );
        fs.add("/app/dist/index.d.tsp", &generated);
        let declaration_model = SemanticModel::analyze_project("/app/dist/index.d.tsp", &fs);
        assert!(
            !declaration_model.has_errors(),
            "{:#?}\n{generated}",
            declaration_model.diagnostics()
        );
    }

    #[test]
    fn synthesizes_only_extra_class_requirements_beyond_injected_fields() {
        let source = r#"
import { Inject } from "std"
export class Logger { log(): Int { return 1 } }
export class Clock { now(): Int { return 2 } }
export class Database { query(): Int { return 3 } }
export class Service {
  @Inject readonly logger: Logger
  @Inject readonly clock: Clock
  constructor() {
    @Inject const database: Database;
    const value: Int = database.query();
  }
}
"#;
        let (generated, declaration_model, _fs) = emit_and_load(source);
        assert!(
            generated.contains("@Implementation(\"../src/index.tsp\")\nexport class Service"),
            "{generated}"
        );
        assert!(
            generated.contains("  @Inject(Database)\n  constructor();"),
            "{generated}"
        );
        assert!(
            generated.contains("@Inject\n  readonly logger: Logger;"),
            "{generated}"
        );
        assert!(
            generated.contains("@Inject\n  readonly clock: Clock;"),
            "{generated}"
        );
        assert!(
            !generated.contains("@Inject(Clock, Logger, Database)"),
            "{generated}"
        );
        assert!(
            !generated.contains("@Inject(Database)\n@Implementation"),
            "class declarations must not carry @Inject: {generated}"
        );
        assert!(
            !declaration_model.has_errors(),
            "{:#?}\n{generated}",
            declaration_model.diagnostics()
        );
    }

    #[test]
    fn synthesizes_constructor_inject_for_implicit_constructor_field_initializer() {
        let source = r#"
import { Inject } from "std"
export interface Clock { now(): Int }
@Inject(Clock)
function readClock(): Int { @Inject const clock: Clock; return clock.now() }
export class Service {
  private value: Int = readClock()
}
"#;
        let (generated, declaration_model, _fs) = emit_and_load(source);
        assert!(
            generated.contains("  @Inject(Clock)\n  constructor();"),
            "{generated}"
        );
        assert!(
            !generated.contains("@Inject(Clock)\n@Implementation"),
            "class declarations must not carry @Inject: {generated}"
        );
        assert!(
            !declaration_model.has_errors(),
            "{:#?}\n{generated}",
            declaration_model.diagnostics()
        );
    }

    #[test]
    fn synthesizes_constructor_inject_for_constructor_body_capability() {
        let source = r#"
import { Inject } from "std"
export interface Clock { now(): Int }
export class Service {
  constructor() {
    @Inject const clock: Clock;
    const value: Int = clock.now();
  }
}
"#;
        let (generated, declaration_model, _fs) = emit_and_load(source);
        assert!(
            generated.contains("  @Inject(Clock)\n  constructor();"),
            "{generated}"
        );
        assert!(
            !declaration_model.has_errors(),
            "{:#?}\n{generated}",
            declaration_model.diagnostics()
        );
    }

    fn class_requirement_names(model: &SemanticModel) -> Vec<String> {
        let symbol = model
            .symbols()
            .iter_symbols()
            .find(|symbol| symbol.module == model.modules().entry && symbol.name == "Service")
            .expect("missing `Service` symbol");
        let mut names: Vec<String> = model
            .effects()
            .class_requirements_of(symbol.id)
            .iter()
            .map(|key| {
                let ty = model.types().display(key.ty, model.symbols());
                match &key.tag {
                    Some(tag) => format!("{ty}@{tag}"),
                    None => ty,
                }
            })
            .collect();
        names.sort();
        names
    }

    #[test]
    fn round_trips_class_construction_requirements_onto_constructor() {
        let source = r#"
import { Inject } from "std"
export interface Logger { log(): Int }
export interface Database { query(): Int }
export interface Clock { now(): Int }
@Inject(Clock)
function readClock(): Int { @Inject const clock: Clock; return clock.now() }
export class Service {
  @Inject readonly logger: Logger
  @Inject private readonly db: Database
  private value: Int = readClock()
  constructor() {
    @Inject const clock: Clock;
    const total: Int = clock.now() + this.value
  }
}
"#;
        let mut fs = MemoryFs::new();
        fs.add("/app/src/index.tsp", source);
        let source_model = SemanticModel::analyze_project("/app/src/index.tsp", &fs);
        assert!(
            !source_model.has_errors(),
            "{:#?}",
            source_model.diagnostics()
        );
        let generated = emit_declaration_file(
            &source_model,
            source_model.modules().entry,
            Path::new("/app/dist/index.d.tsp"),
        )
        .expect("emit declaration file");
        assert!(
            generated.contains("  @Inject(Clock)\n  constructor();"),
            "{generated}"
        );
        assert!(
            !generated.contains("@Inject(Logger, Database, Clock)\n@Implementation"),
            "class declarations must not carry @Inject: {generated}"
        );
        fs.add("/app/dist/index.d.tsp", &generated);
        let declaration_model = SemanticModel::analyze_project("/app/dist/index.d.tsp", &fs);
        assert!(
            !declaration_model.has_errors(),
            "{:#?}\n{generated}",
            declaration_model.diagnostics()
        );
        assert_eq!(
            class_requirement_names(&source_model),
            class_requirement_names(&declaration_model),
            "constructor contract must preserve construction requirements: {generated}"
        );
    }

    #[test]
    fn contract_only_consumers_check_capabilities_across_packages() {
        let library = r#"
import { Inject } from "std"
export interface Logger { log(): Int }
@Inject(Logger)
export function run(): Int { @Inject const logger: Logger; return logger.log() }
"#;
        let mut fs = MemoryFs::new();
        fs.add("/lib/src/index.tsp", library);
        let library_model = SemanticModel::analyze_project("/lib/src/index.tsp", &fs);
        assert!(
            !library_model.has_errors(),
            "{:#?}",
            library_model.diagnostics()
        );
        let files = crate::emit_declaration_graph(
            &library_model,
            library_model.modules().entry,
            Path::new("/lib/dist/index.d.tsp"),
        )
        .expect("emit declaration graph");
        for file in &files {
            fs.add(
                file.output_path
                    .to_str()
                    .expect("test output path is UTF-8"),
                &file.content,
            );
        }

        let consuming = r#"
import { Inject, Provide } from "std"
import { Logger, run } from "../../lib/dist/index.d.tsp"
class L implements Logger { log(): Int { return 1 } }
function main(): Int {
  @Provide const logger: Logger = new L();
  return run();
}
function bare(): Int {
  return run();
}
main();
"#;
        fs.add("/app/src/index.tsp", consuming);
        let model = SemanticModel::analyze_project_with_options(
            "/app/src/index.tsp",
            &fs,
            CompilationTarget::host(),
            LinkMode::ContractOnly,
        );
        assert!(!model.has_errors(), "{:#?}", model.diagnostics());
        let entry = model.modules().entry;
        let symbol = |name: &str| {
            model
                .symbols()
                .iter_symbols()
                .find(|symbol| symbol.module == entry && symbol.name == name)
                .map(|symbol| symbol.id)
                .unwrap_or_else(|| panic!("missing {name}"))
        };
        let requirement_names = |symbol: tsp_sema::SymbolId| -> Vec<String> {
            model
                .effects()
                .requirements_of(symbol)
                .iter()
                .map(|key| model.types().display(key.ty, model.symbols()))
                .collect()
        };
        assert!(
            requirement_names(symbol("main")).is_empty(),
            "a local `@Provide` must satisfy the imported capability contract"
        );
        assert_eq!(
            requirement_names(symbol("bare")),
            vec!["Logger".to_string()],
            "calling an imported `@Inject` function without a provider leaves the need on the caller"
        );
    }
    #[test]
    fn preserves_callback_effect_parameters_and_synthesizes_inferred_forward() {
        let source = r#"
import { Throws, Inject, Error, Forward } from "std";
export class ParseError extends Error {}
export interface Clock { now(): Int; }
export interface Thunk<T> { (): T }
@Throws(ParseError)
@Inject(Clock)
export function retry<T>(times: Int, @Forward fn: Thunk<T>): T {
  @Inject const clock: Clock;
  if (times < 0) { throw new ParseError(); }
  clock.now();
  return fn();
}
export function withClock(fn: Thunk<Int>): Int { return fn(); }
export class Runner {
  run(fn: Thunk<Int>): Int { return fn(); }
  static twice(@Forward fn: Thunk<Int>): Int { return fn() + fn(); }
}
export interface Service {
  handle(@Forward fn: Thunk<Int>): Int
}
"#;
        let (generated, declaration_model, _) = emit_and_load(source);

        assert!(
            generated.contains("@Throws(ParseError)"),
            "explicit concrete throws must be preserved:\n{generated}"
        );
        assert!(
            generated.contains("@Inject(Clock)"),
            "explicit concrete inject must be preserved:\n{generated}"
        );
        assert!(
            generated.contains("times: Int, @Forward fn: Thunk<T>"),
            "explicit @Forward must be preserved inline:\n{generated}"
        );
        assert!(
            generated.contains("run(@Forward fn: Thunk<Int>)"),
            "inferred forwarding on an exported class method must be synthesized:\n{generated}"
        );
        assert!(
            generated.contains("withClock(@Forward fn: Thunk<Int>)"),
            "inferred forwarding on an exported function must be synthesized:\n{generated}"
        );
        assert!(
            generated.contains("handle(@Forward fn: Thunk<Int>)"),
            "explicit interface forwarding must be preserved:\n{generated}"
        );
        assert!(
            generated.contains("import { Throws, Inject, Error, Forward } from \"std\";"),
            "existing std imports must be preserved:\n{generated}"
        );
        assert!(
            !generated.contains("@Throws(fn)"),
            "parameter names must not be emitted in @Throws:\n{generated}"
        );
        assert!(
            !generated.contains("@Inject(fn)"),
            "parameter names must not be emitted in @Inject:\n{generated}"
        );
        assert!(
            !declaration_model.has_errors(),
            "round-tripped declarations must check cleanly:\n{generated}\n{:#?}",
            declaration_model.diagnostics()
        );
    }

    #[test]
    fn synthesizes_forward_annotations_and_std_import_for_inferred_callbacks() {
        let source = r#"
export interface Thunk { (): Int }
export function call(fn: Thunk): Int { return fn(); }
export class Runner {
  constructor(fn: Thunk) { this.value = fn(); }
  value: Int = 0;
  run(fn: Thunk): Int { return fn(); }
}
"#;
        let (generated, declaration_model, _) = emit_and_load(source);

        assert!(
            generated.contains("import { Forward } from \"std\";"),
            "inferred forwarding must import Forward from std:\n{generated}"
        );
        assert!(
            generated.contains("call(@Forward fn: Thunk): Int"),
            "inferred forwarding on an exported function must be inline:\n{generated}"
        );
        assert!(
            generated.contains("constructor(@Forward fn: Thunk);"),
            "inferred forwarding on an exported constructor must be inline:\n{generated}"
        );
        assert!(
            generated.contains("run(@Forward fn: Thunk): Int;"),
            "inferred forwarding on an exported method must be inline:\n{generated}"
        );
        assert!(
            !generated.contains("@Throws(fn)") && !generated.contains("@Inject(fn)"),
            "declaration emission must not use parameter-name annotations:\n{generated}"
        );
        assert!(
            !declaration_model.has_errors(),
            "generated declaration must round-trip cleanly:\n{generated}\n{:#?}",
            declaration_model.diagnostics()
        );
    }

    #[test]
    fn synthesizes_callable_interfaces_for_inferred_exported_closures() {
        let source = r#"
export const inc = (x: Int): Int => x + 1;
export function makeAdder(step: Int) {
  return (x: Int): Int => x + step;
}
"#;
        let (generated, declaration_model, _) = emit_and_load(source);
        assert!(
            generated.contains("interface __TspCallable"),
            "inferred callables must become function-signature interfaces:\n{generated}"
        );
        assert!(
            !generated.contains("=>"),
            "generated declaration must not contain inline arrow types:\n{generated}"
        );
        assert!(
            generated.contains("export const inc: __TspCallable"),
            "{generated}"
        );
        assert!(
            generated.contains("interface __TspCallable0 {\n  ("),
            "{generated}"
        );
        assert!(generated.contains("): Int;"), "{generated}");
        assert!(
            !declaration_model.has_errors(),
            "round-tripped declarations must check cleanly:\n{generated}\n{:#?}",
            declaration_model.diagnostics()
        );
    }

    #[test]
    fn synthesizes_annotation_and_overload_callable_interfaces() {
        let source = r#"
import { Throws, Inject, Error, Forward } from "std";
export class ParseError extends Error {}
export interface Logger { log(): Int }
export interface Thunk { (): Int }
@Throws(ParseError)
export function parse(raw: String): Int { throw new ParseError(); }
@Inject(Logger)
export function needsLogger(): Int { return 1; }
export function callThunk(@Forward fn: Thunk): Int { return fn(); }
export const parseFn = parse;
export const needsFn = needsLogger;
export const callFn = callThunk;
"#;
        let (generated, declaration_model, _) = emit_and_load(source);
        assert!(
            generated.contains("@Throws(ParseError)\ninterface __TspCallable"),
            "throws annotation must be emitted on synthesized interface head:\n{generated}"
        );
        assert!(
            generated.contains("@Inject(Logger)\ninterface __TspCallable"),
            "inject annotation must be emitted on synthesized interface head:\n{generated}"
        );
        assert!(
            generated.contains("(@Forward fn: Thunk): Int;"),
            "forwarded parameters must be rendered inline on the synthesized call signature:\n{generated}"
        );
        assert!(
            !generated.contains("@Throws(fn)") && !generated.contains("@Inject(fn)"),
            "synthesized interfaces must not use parameter-name annotations:\n{generated}"
        );
        assert!(
            !declaration_model.has_errors(),
            "round-tripped declarations must check cleanly:\n{generated}\n{:#?}",
            declaration_model.diagnostics()
        );
    }

    #[test]
    fn synthesizes_generic_callable_interfaces_for_inferred_exports() {
        let source = r#"
export const id = <T>(value: T): T => value;
export function identityFactory() {
  return <T>(value: T): T => value;
}
"#;
        let (generated, declaration_model, _) = emit_and_load(source);
        assert!(generated.contains("interface __TspCallable"), "{generated}");
        assert!(
            generated.contains("interface __TspCallable0 {\n  <T>(value: T): T;"),
            "generic callable must synthesize a generic function-signature interface:\n{generated}"
        );
        assert!(
            !generated.contains("=>"),
            "generated declaration must not contain inline arrow types:\n{generated}"
        );
        assert!(
            !declaration_model.has_errors(),
            "round-tripped declarations must check cleanly:\n{generated}\n{:#?}",
            declaration_model.diagnostics()
        );
    }
}

#[cfg(test)]
mod inferred_type_imports {
    use crate::emit_declaration_file;
    use std::path::Path;
    use tsp_sema::{MemoryFs, SemanticModel};

    fn emit_and_load(source: &str) -> (String, SemanticModel, MemoryFs) {
        let mut fs = MemoryFs::new();
        fs.add("/app/src/index.tsp", source);
        let source_model = SemanticModel::analyze_project("/app/src/index.tsp", &fs);
        assert!(
            !source_model.has_errors(),
            "source must be valid: {:#?}",
            source_model.diagnostics()
        );
        let generated = emit_declaration_file(
            &source_model,
            source_model.modules().entry,
            Path::new("/app/dist/index.d.tsp"),
        )
        .expect("emit declaration file");
        let parsed = tsp_syntax::parse_declaration(tsp_diagnostics::SourceId(0), &generated);
        assert!(
            !parsed.diagnostics.has_errors(),
            "generated declaration must parse cleanly: {:#?}\n{generated}",
            parsed.diagnostics
        );
        fs.add("/app/dist/index.d.tsp", &generated);
        let declaration_model = SemanticModel::analyze_project("/app/dist/index.d.tsp", &fs);
        assert!(
            !declaration_model.has_errors(),
            "generated declaration must load cleanly: {:#?}\n{generated}",
            declaration_model.diagnostics()
        );
        (generated, declaration_model, fs)
    }

    #[test]
    fn synthesized_generator_return_imports_generator_and_iterator_result() {
        let mut fs = MemoryFs::new();
        fs.add(
            "/app/src/index.tsp",
            r#"
export async function* streamSnapshots(count: Int) {
  yield "snapshot"
}
"#,
        );
        let source_model = SemanticModel::analyze_project("/app/src/index.tsp", &fs);
        assert!(
            !source_model.has_errors(),
            "source must be valid: {:#?}",
            source_model.diagnostics()
        );
        let generated = emit_declaration_file(
            &source_model,
            source_model.modules().entry,
            Path::new("/app/dist/index.d.tsp"),
        )
        .expect("emit declaration file");
        assert!(
            generated
                .contains("import type { Generator, IteratorResult } from \"std/collections\";"),
            "{generated}"
        );
        fs.add("/app/dist/index.d.tsp", &generated);
        let declaration_model = SemanticModel::analyze_project("/app/dist/index.d.tsp", &fs);
        assert!(
            !declaration_model.has_errors(),
            "generated declaration must check cleanly: {:#?}\n{generated}",
            declaration_model.diagnostics()
        );
    }

    #[test]
    fn value_only_bindings_do_not_suppress_synthesized_type_imports() {
        let mut fs = MemoryFs::new();
        fs.add(
            "/app/src/a.tsp",
            r#"
export class Foo {}
export function makeFoo(): Foo { return new Foo() }
"#,
        );
        fs.add(
            "/app/src/index.tsp",
            r#"
import { makeFoo } from "./a"
const Foo = 1
export const value = makeFoo()
"#,
        );
        let source_model = SemanticModel::analyze_project("/app/src/index.tsp", &fs);
        assert!(
            !source_model.has_errors(),
            "source must be valid: {:#?}",
            source_model.diagnostics()
        );
        let generated = emit_declaration_file(
            &source_model,
            source_model.modules().entry,
            Path::new("/app/dist/index.d.tsp"),
        )
        .expect("emit declaration file");
        assert!(
            generated.contains("import type { Foo } from \"../src/a.tsp\";"),
            "a value-only binding named `Foo` must not shadow the imported type: {generated}"
        );
        assert!(
            generated.contains("export const value: Foo;"),
            "{generated}"
        );
        fs.add("/app/dist/index.d.tsp", &generated);
        let declaration_model = SemanticModel::analyze_project("/app/dist/index.d.tsp", &fs);
        assert!(
            !declaration_model.has_errors(),
            "generated declaration must check cleanly: {:#?}\n{generated}",
            declaration_model.diagnostics()
        );
    }

    #[test]
    fn emits_effect_declarations_and_synthesizes_effect_injects() {
        let source = r#"
import { Error, Inject, Throws } from "std"

class NetworkError extends Error {}

/**
 * Ask the user before continuing.
 */
export effect AskConfirm {
  confirm(prompt: String): Boolean
  @Throws(NetworkError)
  fetch(): String
}

effect Base<T> {
  read(): T
}

export effect State<T> extends Base<T> {
  get(): T
  put(value: T): void
}

export function ask(): Boolean {
  @Inject const ui: AskConfirm
  return ui.confirm("ready")
}

export class Reader {
  read(): Int {
    @Inject const state: State<Int>
    return state.get()
  }
}
"#;
        let mut fs = MemoryFs::new();
        fs.add("/app/src/index.tsp", source);
        let model = SemanticModel::analyze_project("/app/src/index.tsp", &fs);
        assert!(!model.has_errors(), "{:#?}", model.diagnostics());
        let generated = emit_declaration_file(
            &model,
            model.modules().entry,
            Path::new("/app/dist/index.d.tsp"),
        )
        .expect("emit declaration file");

        assert!(
            generated.contains("export effect AskConfirm"),
            "{generated}"
        );
        assert!(
            generated.contains("confirm(prompt: String): Boolean;"),
            "{generated}"
        );
        assert!(
            generated.contains("@Throws(NetworkError)\n  fetch(): String;"),
            "effect operation throws annotation must survive emission: {generated}"
        );
        assert!(generated.contains("effect Base<T>"), "{generated}");
        assert!(
            generated.contains("export effect State<T> extends Base<T>"),
            "{generated}"
        );
        assert!(
            generated.contains("get(): T;") && generated.contains("put(value: T): void;"),
            "{generated}"
        );
        assert!(
            generated.contains("Ask the user before continuing."),
            "effect doc comments must survive emission: {generated}"
        );
        assert!(
            generated.contains(
                "@Inject(AskConfirm)\n@Implementation(\"../src/index.tsp\")\nexport function ask(): Boolean;"
            ),
            "synthesized effect inject on function: {generated}"
        );
        assert!(
            generated.contains("@Inject(State<Int>)\n  read(): Int;"),
            "synthesized effect inject on method: {generated}"
        );

        fs.add("/app/dist/index.d.tsp", &generated);
        let declaration_model = SemanticModel::analyze_project("/app/dist/index.d.tsp", &fs);
        assert!(
            !declaration_model.has_errors(),
            "generated declaration must check cleanly: {:#?}\n{generated}",
            declaration_model.diagnostics()
        );
    }

    #[test]
    fn synthesizes_inferred_throws_for_exported_declarations() {
        let source = r#"
import { Error, Throws } from "std"

export class ParseError extends Error {}
export class IoError extends Error {}

export function run(flag: Boolean): Int {
  if (flag) { throw new ParseError() }
  throw new IoError()
}

@Throws(ParseError)
export function explicit(): Int { throw new ParseError() }

@Throws(never)
export function neverThrows(): Int { return 1 }

export class Service {
  value: Int = 0
  constructor(flag: Boolean) {
    if (flag) { throw new ParseError() }
  }
  method(): Int { throw new IoError() }
  get current(): Int { throw new ParseError() }
  set current(value: Int) {
    if (value < 0) { throw new IoError() }
  }
}

export class Defaults {
  value: Int = run(false)
}
"#;
        let (generated, _, _) = emit_and_load(source);

        assert!(
            generated.contains("import { Error, Throws } from \"std\";")
                && !generated.contains("import { Throws } from \"std\";"),
            "explicit and synthesized contracts must share the existing Throws import: {generated}"
        );
        assert!(
            generated.contains(
                "@Throws(IoError, ParseError)\n@Implementation(\"../src/index.tsp\")\nexport function run"
            ),
            "function throws must be normalized, sorted, and synthesized: {generated}"
        );
        assert!(
            generated.contains(
                "@Throws(ParseError)\n@Implementation(\"../src/index.tsp\")\nexport function explicit"
            ),
            "explicit throws contract must be preserved: {generated}"
        );
        assert!(
            generated.contains(
                "@Throws(never)\n@Implementation(\"../src/index.tsp\")\nexport function neverThrows"
            ),
            "explicit never must be preserved: {generated}"
        );
        assert!(
            generated.contains("@Throws(ParseError)\n  constructor(flag: Boolean);"),
            "constructor throws must be synthesized: {generated}"
        );
        assert!(
            generated.contains("@Throws(IoError)\n  method(): Int;"),
            "method throws must be synthesized: {generated}"
        );
        assert!(
            generated.contains("@Throws(ParseError)\n  get current(): Int;"),
            "getter throws must be synthesized: {generated}"
        );
        assert!(
            generated.contains("@Throws(IoError)\n  set current(value: Int);"),
            "setter throws must be synthesized: {generated}"
        );
        assert!(
            generated.contains("@Throws(IoError, ParseError)\n  constructor();"),
            "implicit default constructor throws must be synthesized: {generated}"
        );
    }

    #[test]
    fn synthesizing_throws_adds_missing_std_import() {
        let source = r#"
import { Error } from "std"
export class ParseError extends Error {}
export function parse(): Int { throw new ParseError() }
"#;
        let (generated, _, _) = emit_and_load(source);
        assert!(
            generated.contains("import { Throws } from \"std\";"),
            "missing synthesized Throws import: {generated}"
        );
        assert!(
            generated.contains(
                "@Throws(ParseError)\n@Implementation(\"../src/index.tsp\")\nexport function parse"
            ),
            "{generated}"
        );
    }

    #[test]
    fn synthesizes_throws_for_imported_error_types() {
        let mut fs = MemoryFs::new();
        fs.add(
            "/app/src/errors.tsp",
            r#"
import { Error } from "std"
export class ImportedError extends Error {}
"#,
        );
        fs.add(
            "/app/src/index.tsp",
            r#"
import { ImportedError } from "./errors.tsp"
export function boom(): Int { throw new ImportedError() }
"#,
        );
        let source_model = SemanticModel::analyze_project("/app/src/index.tsp", &fs);
        assert!(
            !source_model.has_errors(),
            "source must be valid: {:#?}",
            source_model.diagnostics()
        );
        let generated = emit_declaration_file(
            &source_model,
            source_model.modules().entry,
            Path::new("/app/dist/index.d.tsp"),
        )
        .expect("emit declaration file");
        assert!(
            generated.contains("import { Throws } from \"std\";"),
            "{generated}"
        );
        assert!(
            generated.contains("import { ImportedError } from \"../src/errors.tsp\";"),
            "error type import must survive declaration emission: {generated}"
        );
        assert!(
            generated.contains(
                "@Throws(ImportedError)\n@Implementation(\"../src/index.tsp\")\nexport function boom"
            ),
            "{generated}"
        );

        fs.add("/app/dist/index.d.tsp", &generated);
        let declaration_model = SemanticModel::analyze_project("/app/dist/index.d.tsp", &fs);
        assert!(
            !declaration_model.has_errors(),
            "generated declaration must check cleanly: {:#?}\n{generated}",
            declaration_model.diagnostics()
        );
    }

    #[test]
    fn emits_escaping_effect_rows_and_round_trips() {
        let source = r#"
import { Error, Inject, Provide } from "std"
export effect Policy {
  allow(action: String): Boolean
}
export class ParseError extends Error {
  constructor(message: String) { super(message) }
}
export interface Action<T with E> {
  (): T with E
}
export interface Box<T with E> {
  run(): T with E
}
export class LazyBox<T with E> implements Box<T with E> {
  private fn: Action<T with E>
  constructor(fn: Action<T with E>) { this.fn = fn }
  run(): T with E { return this.fn() }
}
export function runBox<T with E>(box: Box<T with E>): T with E {
  return box.run()
}
export function accept(box: Box<Int with Policy, ParseError>): Int {
  return 0
}
export const pureBox: Box<Int> = new LazyBox(() => 42)
export function makePolicyBox(): Box<Int with Policy> {
  return new LazyBox(() => {
    @Inject const policy: Policy
    return policy.allow("save") ? 1 : 0
  })
}
export const policyBox: Box<Int with Policy> = makePolicyBox()
"#;
        let (generated, _model, _fs) = emit_and_load(source);
        assert!(
            generated.contains("interface Action<T with E>"),
            "{generated}"
        );
        assert!(generated.contains("interface Box<T with E>"), "{generated}");
        assert!(
            generated.contains("class LazyBox<T with E> implements Box<T with E>"),
            "{generated}"
        );
        assert!(generated.contains("run(): T with E;"), "{generated}");
        assert!(
            generated.contains("runBox<T with E>(box: Box<T with E>): T with E;"),
            "{generated}"
        );
        assert!(
            generated.contains("accept(box: Box<Int with Policy, ParseError>): Int;"),
            "{generated}"
        );
        assert!(generated.contains("pureBox: Box<Int>;"), "{generated}");
        assert!(
            generated.contains("policyBox: Box<Int with Policy>;"),
            "{generated}"
        );
    }
}
