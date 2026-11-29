use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn temporary_project() -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock is after the Unix epoch")
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "tsp-cli-project-check-{}-{unique}",
        std::process::id()
    ));
    fs::create_dir_all(&root).expect("create temporary project");
    root
}

#[test]
fn directory_check_uses_project_linked_types() {
    let root = temporary_project();
    fs::write(
        root.join("lib.tsp"),
        r#"
export const count: Number = 1
export function make(value: Number): String {
  return "ok"
}
"#,
    )
    .expect("write lib module");
    fs::write(
        root.join("main.tsp"),
        r#"
import { count, make } from "./lib"
const badCount: String = count
const badArg: String = make("wrong")
"#,
    )
    .expect("write entry module");

    let output = Command::new(env!("CARGO_BIN_EXE_tsp"))
        .arg("check")
        .arg(&root)
        .arg("--json")
        .output()
        .expect("run tsp check");
    let _ = fs::remove_dir_all(&root);

    assert!(!output.status.success(), "{output:?}");
    let value: Value =
        serde_json::from_slice(&output.stdout).expect("check output should be valid JSON");
    let codes = value["files"]
        .as_array()
        .expect("files array")
        .iter()
        .flat_map(|file| {
            file["diagnostics"]
                .as_array()
                .expect("diagnostics array")
                .iter()
                .filter_map(|diagnostic| diagnostic["code"].as_str())
        })
        .collect::<Vec<_>>();
    assert!(codes.contains(&"initializer-type-mismatch"), "{value:#}");
    assert!(codes.contains(&"argument-type"), "{value:#}");
    assert!(!codes.contains(&"unknown-name"), "{value:#}");
    assert!(!codes.contains(&"unknown-type"), "{value:#}");
}

#[test]
fn directory_check_reports_module_tdz_with_project_phase() {
    let root = temporary_project();
    fs::write(
        root.join("a.tsp"),
        r#"
import { b } from "./b"
export const a = b
"#,
    )
    .expect("write a module");
    fs::write(
        root.join("b.tsp"),
        r#"
import { a } from "./a"
export const b = a
"#,
    )
    .expect("write b module");

    let output = Command::new(env!("CARGO_BIN_EXE_tsp"))
        .arg("check")
        .arg(&root)
        .arg("--json")
        .output()
        .expect("run tsp check");
    let _ = fs::remove_dir_all(&root);

    assert!(!output.status.success(), "{output:?}");
    let value: Value =
        serde_json::from_slice(&output.stdout).expect("check output should be valid JSON");
    let diagnostics = value["files"]
        .as_array()
        .expect("files array")
        .iter()
        .flat_map(|file| {
            file["diagnostics"]
                .as_array()
                .expect("diagnostics array")
                .iter()
        })
        .collect::<Vec<_>>();
    let tdz = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["code"] == "module-tdz")
        .expect("module-tdz diagnostic");
    assert_eq!(tdz["phase"], "project", "{value:#}");
    assert!(
        tdz["message"]
            .as_str()
            .is_some_and(|message| message.contains("temporal dead zone")),
        "{value:#}"
    );
}
