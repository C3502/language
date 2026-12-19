use tsp::resolve_source;

fn resolve_ok(source: &str) {
    resolve_source(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected resolution to pass, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    });
}

fn assert_resolve_error_contains(source: &str, expected: &str) {
    let diagnostics = resolve_source(source).expect_err("expected resolution to fail");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains(expected)),
        "expected an error containing {expected:?}, got {diagnostics:?}"
    );
}

#[test]
fn merges_interfaces_and_class_instance_contracts() {
    resolve_ok(
        r#"
interface Box {
  value: Int
}

interface Box {
  label: String
}

class User {}
interface User {
  name: String
}
"#,
    );
}

#[test]
fn merges_namespaces_with_classes_functions_and_enums() {
    resolve_ok(
        r#"
class HttpClient {}
namespace HttpClient {
  export const timeout = 5000
}

function configure(): void {}
namespace configure {
  export const enabled = true
}

enum Mode { Fast = 0, Safe }
namespace Mode {
  export const Default = Mode.Fast
}

namespace Utilities {}
namespace Utilities {
  export const version = "1"
}
"#,
    );
}

#[test]
fn parses_exported_value_and_namespace_merges() {
    tsp::parse_for_path(
        r#"
export class HttpClient {}
export namespace HttpClient {
  export interface Config {
    timeout: Int
  }
}

export function configure(): void {}
export namespace configure {
  export const enabled = true
}
"#,
        "src/http.tsp",
    )
    .expect("exported value/namespace merges must pass single-file validation");
}

#[test]
fn rejects_non_mergeable_or_conflicting_declarations() {
    assert_resolve_error_contains(
        "class Value {}\nclass Value {}",
        "duplicate binding `Value`",
    );
    assert_resolve_error_contains(
        "type Value = Int\ninterface Value {}",
        "duplicate type declaration `Value`",
    );
    assert_resolve_error_contains(
        "const Value = 1\nnamespace Value {}",
        "duplicate binding `Value`",
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn merges_interfaces_and_namespaces_in_either_order_and_repeatedly() {
    resolve_ok(
        r#"
export interface Identifier {
  getName(): String
}
export namespace Identifier {
  export function create(name: String, unique?: Boolean): Identifier {
    return Identifier.create(name)
  }
}

class IdentifierImpl implements Identifier {
  name: String = ""
  getName(): String {
    return this.name
  }
}

function Identifier.create(name: String): Identifier {
  const value = new IdentifierImpl()
  value.name = name
  return value
}

const identifier: Identifier = Identifier.create("User")
const name: String = identifier.getName()
"#,
    );

    resolve_ok(
        r#"
namespace Described {
  export function describe(value: Described): String {
    return value.label
  }
}
interface Described {
  label: String
}
class Item implements Described {
  label: String = "item"
}
const item: Described = new Item()
const description: String = Described.describe(item)
"#,
    );

    resolve_ok(
        r#"
interface Merged {
  first: Int
}
namespace Merged {
  export const one: Int = 1
}
interface Merged {
  second: String
}
namespace Merged {
  export const two: Int = 2
}

class MergedImpl implements Merged {
  first: Int = 1
  second: String = "two"
}

const merged: Merged = new MergedImpl()
const total: Int = Merged.one + Merged.two
"#,
    );
}

#[test]
fn merges_associated_types_exported_from_a_namespace() {
    resolve_ok(
        r#"
export interface Type {
  toString(): String
}
export namespace Type {
  export interface Class extends Type {
    getMembers(): String[]
  }
}

class ClassImpl implements Type.Class {
  toString(): String {
    return "class"
  }
  getMembers(): String[] {
    return []
  }
}

const value: Type = new ClassImpl()
const associated: Type.Class = new ClassImpl()
const members: String[] = associated.getMembers()
"#,
    );
}

#[test]
fn parses_exported_interface_and_namespace_merges() {
    tsp::parse_for_path(
        r#"
export interface Identifier {
  getName(): String
}
export namespace Identifier {
  export function create(name: String, unique?: Boolean): Identifier {
    return Identifier.create(name)
  }
}

export interface Type {
  toString(): String
}
export namespace Type {
  export interface Class extends Type {
    getMembers(): String[]
  }
}
"#,
        "src/model.tsp",
    )
    .expect("exported interface/namespace merges must pass single-file validation");
}

#[test]
fn merges_interfaces_and_namespaces_in_declaration_files() {
    tsp::parse_for_path(
        r#"
export interface Identifier {
  getName(): String
}
export namespace Identifier {
  export function create(name: String, unique?: Boolean): Identifier
}

export interface Type {
  toString(): String
}
export namespace Type {
  export interface Class extends Type {
    getMembers(): String[]
  }
}
"#,
        "src/model.d.tsp",
    )
    .expect("declaration file interface/namespace merges must pass validation");

    let diagnostics = tsp::check_project_sources(&[
        tsp::project::ProjectSource::new(
            "src/model.d.tsp",
            r#"
export interface Identifier {
  getName(): String
}
export namespace Identifier {
  export function create(name: String, unique?: Boolean): Identifier
}

export interface Type {
  toString(): String
}
export namespace Type {
  export interface Class extends Type {
    getMembers(): String[]
  }
}
"#,
        ),
        tsp::project::ProjectSource::new(
            "src/main.tsp",
            r#"
import { Identifier } from "./model"
import type { Type } from "./model"

const identifier: Identifier = Identifier.create("User")
const name: String = identifier.getName()
declare const associated: Type.Class
const members: String[] = associated.getMembers()
const text: String = associated.toString()
"#,
        ),
    ]);
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn cross_module_imports_use_merged_interface_and_namespace_as_type_and_value() {
    let diagnostics = tsp::check_project_sources(&[
        tsp::project::ProjectSource::new(
            "src/model.tsp",
            r#"
export interface Identifier {
  getName(): String
}
export namespace Identifier {
  export function create(name: String, unique?: Boolean): Identifier {
    return Identifier.create(name)
  }
}

class IdentifierImpl implements Identifier {
  name: String = ""
  getName(): String {
    return this.name
  }
}

function Identifier.create(name: String): Identifier {
  const value = new IdentifierImpl()
  value.name = name
  return value
}

export interface Type {
  toString(): String
}
export namespace Type {
  export interface Class extends Type {
    getMembers(): String[]
  }
}
"#,
        ),
        tsp::project::ProjectSource::new(
            "src/main.tsp",
            r#"
import { Identifier } from "./model"
import type { Type } from "./model"

const identifier: Identifier = Identifier.create("User")
const name: String = identifier.getName()
declare const associated: Type.Class
const members: String[] = associated.getMembers()
const text: String = associated.toString()
"#,
        ),
    ]);
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

#[test]
fn rejects_illegal_interface_namespace_and_type_alias_merges() {
    assert_resolve_error_contains(
        "type Value = Int\nnamespace Value {}",
        "duplicate type declaration `Value`",
    );
    assert_resolve_error_contains(
        "interface Value {}\nnamespace Value {}\nconst Value = 1",
        "duplicate binding `Value`",
    );
}
