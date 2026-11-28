use tsp::resolve_source;

fn resolve_ok(source: &str) {
    resolve_source(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected resolution to pass, diagnostics: {}",
            diagnostics
                .iter()
                .map(|diagnostic| diagnostic.message.as_str())
                .collect::<Vec<_>>()
                .join("; ")
        )
    });
}

fn error_codes(source: &str) -> Vec<String> {
    resolve_source(source)
        .expect_err("expected resolution to fail")
        .into_iter()
        .filter_map(|diagnostic| diagnostic.code)
        .collect()
}

#[test]
fn accepts_implemented_optional_default_and_inherited_members() {
    resolve_ok(
        r#"
interface Entity {
  id: Number
  label?: String
  describe(): String {
    return this.label ?? "none"
  }
}

interface Entity {
  name: String
}

class Base {
  name: String = "base"
}

class User extends Base implements Entity {
  constructor(public id: Number) {}
}
"#,
    );
}

#[test]
fn skips_unknown_and_structurally_unsupported_interfaces() {
    resolve_ok(
        r#"
import { External } from "./external"
import { Dictionary } from "./dictionary"

class First implements External {}
class Second implements Dictionary {}
"#,
    );
    resolve_ok(
        r#"
interface Dictionary {
  [key: String]: Number
}

class Values implements Dictionary {}
"#,
    );
}

#[test]
fn rejects_missing_and_non_public_interface_members() {
    let codes = error_codes(
        r#"
interface Entity {
  id: Number
}

class User implements Entity {}
"#,
    );
    assert!(codes.iter().any(|code| code == "implements-member-missing"));

    let codes = error_codes(
        r#"
interface Entity {
  id: Number
}

class User implements Entity {
  constructor(private id: Number) {}
}
"#,
    );
    assert!(codes
        .iter()
        .any(|code| code == "implements-member-not-public"));
}
