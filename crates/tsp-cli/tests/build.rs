use std::fs;
use std::path::{Path, PathBuf};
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
        "tsp-cli-build-{}-{unique}-{sequence}",
        std::process::id(),
    ));
    fs::create_dir_all(&root).expect("create temporary project");
    root
}

fn build(root: &Path, arguments: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_tsp"))
        .current_dir(root)
        .arg("build")
        .args(arguments)
        .output()
        .expect("run tsp build")
}

const HELLO: &str = r#"import { Console } from "std/process"

Console.info("Hello, world!")
"#;

#[test]
fn build_emits_a_module_for_a_valid_entry() {
    let root = temporary_project();
    fs::write(root.join("hello.tsp"), HELLO).expect("write entry");

    let output = build(&root, &["hello.tsp", "-o", "hello.mjs"]);
    let generated = fs::read_to_string(root.join("hello.mjs"));
    let _ = fs::remove_dir_all(&root);

    assert!(output.status.success(), "{output:?}");
    let generated = generated.expect("build should write the requested output");
    assert!(generated.contains("Console"), "{generated}");
    assert!(generated.contains("Hello, world!"), "{generated}");
}

#[test]
fn build_fails_without_output_when_the_project_has_semantic_errors() {
    for (name, source) in [
        ("mismatch.tsp", "const value: Int = \"text\"\n"),
        (
            "operator.tsp",
            "import { Console } from \"std/process\"\nConsole.info((1 + true).toString())\n",
        ),
    ] {
        let root = temporary_project();
        fs::write(root.join(name), source).expect("write entry");

        let output = build(&root, &[name, "-o", "out.mjs"]);
        let generated = root.join("out.mjs");
        let exists = generated.exists();
        let _ = fs::remove_dir_all(&root);

        assert!(!output.status.success(), "{name}: {output:?}");
        assert!(!exists, "{name}: build must not write an output file");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("error["), "{name}: {stderr}");
        assert!(stderr.contains("build aborted"), "{name}: {stderr}");
    }
}

#[test]
fn build_fails_when_a_dependency_has_semantic_errors() {
    let root = temporary_project();
    fs::write(root.join("lib.tsp"), "export const count: Int = \"text\"\n")
        .expect("write dependency");
    fs::write(
        root.join("main.tsp"),
        "import { count } from \"./lib\"\nconst value: Int = count\n",
    )
    .expect("write entry");

    let output = build(&root, &["main.tsp", "-o", "out.mjs"]);
    let exists = root.join("out.mjs").exists();
    let _ = fs::remove_dir_all(&root);

    assert!(!output.status.success(), "{output:?}");
    assert!(!exists, "build must not write an output file");
}

#[test]
fn build_refuses_to_overwrite_the_entry_source_file() {
    let root = temporary_project();
    fs::write(root.join("hello.tsp"), HELLO).expect("write entry");

    let output = build(&root, &["hello.tsp", "-o", "hello.tsp"]);
    let source = fs::read_to_string(root.join("hello.tsp"));
    let _ = fs::remove_dir_all(&root);

    assert!(!output.status.success(), "{output:?}");
    assert_eq!(source.expect("entry stays readable"), HELLO);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("refusing to overwrite"), "{stderr}");
}

#[test]
fn build_refuses_to_overwrite_the_entry_through_a_relative_path() {
    let root = temporary_project();
    fs::write(root.join("hello.tsp"), HELLO).expect("write entry");
    fs::create_dir(root.join("nested")).expect("create nested directory");

    let output = build(&root, &["hello.tsp", "-o", "nested/../hello.tsp"]);
    let source = fs::read_to_string(root.join("hello.tsp"));
    let _ = fs::remove_dir_all(&root);

    assert!(!output.status.success(), "{output:?}");
    assert_eq!(source.expect("entry stays readable"), HELLO);
}

#[cfg(unix)]
#[test]
fn build_refuses_to_overwrite_the_entry_through_a_symlink() {
    let root = temporary_project();
    fs::write(root.join("hello.tsp"), HELLO).expect("write entry");
    std::os::unix::fs::symlink(root.join("hello.tsp"), root.join("link.tsp"))
        .expect("create symlink");

    let output = build(&root, &["hello.tsp", "-o", "link.tsp"]);
    let source = fs::read_to_string(root.join("hello.tsp"));
    let _ = fs::remove_dir_all(&root);

    assert!(!output.status.success(), "{output:?}");
    assert_eq!(source.expect("entry stays readable"), HELLO);
}

#[test]
fn build_replaces_an_existing_output_file() {
    let root = temporary_project();
    fs::write(root.join("hello.tsp"), HELLO).expect("write entry");
    fs::write(root.join("hello.mjs"), "stale").expect("write stale output");

    let output = build(&root, &["hello.tsp", "-o", "hello.mjs"]);
    let generated = fs::read_to_string(root.join("hello.mjs"));
    let leftovers = fs::read_dir(&root)
        .expect("read project directory")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with('.'))
        .collect::<Vec<_>>();
    let _ = fs::remove_dir_all(&root);

    assert!(output.status.success(), "{output:?}");
    let generated = generated.expect("output should be readable");
    assert!(!generated.contains("stale"), "{generated}");
    assert!(
        leftovers.is_empty(),
        "temporary files left behind: {leftovers:?}"
    );
}

#[test]
fn build_emits_only_declarations_matching_the_requested_target() {
    let root = temporary_project();
    fs::write(
        root.join("targeted.tsp"),
        r#"import { Console } from "std/process"
import { Platform, PlatformTarget } from "std"

@Platform(PlatformTarget.Windows)
function label(): String {
  return "windows"
}

@Platform(PlatformTarget.Linux)
function label(): String {
  return "linux"
}

Console.info(label())
"#,
    )
    .expect("write target-specific entry");

    let output = build(
        &root,
        &[
            "targeted.tsp",
            "--platform",
            "linux",
            "--architecture",
            "x64",
            "--evaluation",
            "runtime",
            "-o",
            "targeted.mjs",
        ],
    );
    let generated = fs::read_to_string(root.join("targeted.mjs"));
    let _ = fs::remove_dir_all(&root);

    assert!(output.status.success(), "{output:?}");
    let generated = generated.expect("targeted build should write output");
    assert!(generated.contains("\"linux\""), "{generated}");
    assert!(!generated.contains("\"windows\""), "{generated}");
}
