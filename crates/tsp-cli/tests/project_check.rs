use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn temporary_project() -> PathBuf {
    static NEXT_PROJECT: AtomicU64 = AtomicU64::new(0);
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock is after the Unix epoch")
        .as_nanos();
    let sequence = NEXT_PROJECT.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "tsp-cli-project-check-{}-{unique}-{sequence}",
        std::process::id(),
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

#[test]
fn check_loads_transitive_files_outside_the_requested_directory_once() {
    let root = temporary_project();
    fs::create_dir(root.join("app")).unwrap();
    fs::create_dir(root.join("shared")).unwrap();
    fs::write(
        root.join("app/main.tsp"),
        "import { n } from \"../shared/lib\"\nconst value: Number = n",
    )
    .unwrap();
    fs::write(root.join("shared/lib.tsp"), "export { n } from \"./value\"").unwrap();
    let leaf = root.join("shared/value.tsp");
    fs::write(&leaf, "export const n: Number = 1").unwrap();

    for entry in ["app/main.tsp", "app"] {
        let output = Command::new(env!("CARGO_BIN_EXE_tsp"))
            .current_dir(&root)
            .args(["check", "--json", entry])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["summary"]["files"], 3, "{report}");
        assert_eq!(report["summary"]["errors"], 0, "{report}");
        assert_eq!(report["ioErrors"], serde_json::json!([]));
    }

    fs::write(&leaf, "\nexport const n: Number = \"invalid\"").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tsp"))
        .current_dir(&root)
        .args(["check", "--json", "app", "app/main.tsp"])
        .arg(root.join("shared/lib.tsp"))
        .output()
        .unwrap();
    fs::remove_dir_all(&root).unwrap();

    assert!(!output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["summary"]["files"], 3, "{report}");
    assert_eq!(report["summary"]["errors"], 1, "{report}");
    let file = report["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| {
            std::path::Path::new(file["path"].as_str().unwrap()).ends_with("shared/value.tsp")
        })
        .expect("report includes the transitive dependency");
    let error = &file["diagnostics"][0];
    assert_eq!(error["code"], "initializer-type-mismatch", "{report}");
    assert_eq!(error["phase"], "resolve");
    assert_eq!(error["range"]["start"]["line"], 2);
    assert_eq!(error["range"]["start"]["column"], 26);
}

#[test]
fn single_file_check_discovers_computed_dynamic_imports_from_disk() {
    let root = temporary_project();
    fs::write(root.join("paths.tsp"), r#"export const stem = "dep""#).unwrap();
    fs::write(root.join("dep.tsp"), "export const n: Number = 1").unwrap();
    fs::write(root.join("unused.tsp"), "export const n: Number = false").unwrap();

    for (source, expected) in [
        (
            r#"const m = await import(true ? "./dep" : "./unused")"#,
            vec!["dep.tsp", "main.tsp"],
        ),
        (
            "import { stem } from \"./paths\"\nconst m = await import(\"./\" + stem)",
            vec!["dep.tsp", "main.tsp", "paths.tsp"],
        ),
    ] {
        fs::write(
            root.join("main.tsp"),
            format!("{source}\nconst n: Number = m.n"),
        )
        .unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_tsp"))
            .current_dir(&root)
            .args(["check", "main.tsp", "--json"])
            .output()
            .unwrap();
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(output.status.success(), "{report}");
        let mut files = report["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| {
                std::path::Path::new(file["path"].as_str().unwrap())
                    .file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
            })
            .collect::<Vec<_>>();
        files.sort_unstable();
        assert_eq!(files, expected, "{report}");
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn resolve_observes_the_declaration_file_suffix() {
    let root = temporary_project();
    let declaration = root.join("api.d.tsp");
    let ordinary = root.join("api.tsp");
    let signature = "export function count(): Number";
    fs::write(&declaration, signature).unwrap();
    fs::write(&ordinary, signature).unwrap();
    let resolve = |path: &std::path::Path| {
        Command::new(env!("CARGO_BIN_EXE_tsp"))
            .arg("resolve")
            .arg(path)
            .output()
            .unwrap()
    };

    let result = resolve(&declaration);
    assert!(result.status.success(), "{result:?}");
    assert_eq!(
        String::from_utf8_lossy(&result.stdout).trim(),
        "name resolution passed"
    );
    assert!(!resolve(&ordinary).status.success());

    fs::write(&declaration, "export function count(): Number { return 1 }").unwrap();
    let result = resolve(&declaration);
    fs::remove_dir_all(&root).unwrap();
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("declaration-context-implementation"),
        "{result:?}"
    );
}
