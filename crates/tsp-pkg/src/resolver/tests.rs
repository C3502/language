use super::*;

use crate::fs::{path_to_string, DiskPackageFs, MemoryPackageFs};
use crate::lockfile::LockedSource;

fn manifest(text: &str) -> String {
    text.to_string()
}

fn workspace_fs() -> MemoryPackageFs {
    let mut fs = MemoryPackageFs::new();
    fs.add(
        "/ws/tsp.json",
        r#"{ "private": true, "workspace": { "members": ["packages/*"] } }"#,
    );
    fs.add(
        "/ws/packages/app/tsp.json",
        manifest(
            r#"{
                  "name": "@acme/app",
                  "version": "1.0.0",
                  "dependencies": {
                    "@acme/a": "^1.0.0",
                    "@acme/b": "^1.0.0"
                  }
                }"#,
        ),
    );
    fs.add(
        "/ws/packages/a/tsp.json",
        manifest(
            r#"{
                  "name": "@acme/a",
                  "version": "1.0.0",
                  "exports": { ".": "./src/index.tsp" },
                  "dependencies": { "@acme/shared": { "workspace": true } }
                }"#,
        ),
    );
    fs.add(
        "/ws/packages/b/tsp.json",
        manifest(
            r#"{
                  "name": "@acme/b",
                  "version": "1.0.0",
                  "exports": { ".": "./src/index.tsp" },
                  "dependencies": { "@acme/shared": { "workspace": true } }
                }"#,
        ),
    );
    fs.add(
        "/ws/packages/shared/tsp.json",
        manifest(
            r#"{
                  "name": "@acme/shared",
                  "version": "1.4.0",
                  "exports": { ".": "./src/index.tsp" }
                }"#,
        ),
    );
    fs
}

#[test]
fn discovers_workspace_members_and_self_reference() {
    let fs = workspace_fs();
    let graph = analyze_packages("/ws/packages/app/src/main.tsp", &fs);
    assert!(
        graph.errors.is_empty(),
        "unexpected package errors: {:?}",
        graph.errors
    );
    assert_eq!(graph.workspace_root.as_deref(), Some("/ws"));
    assert_eq!(graph.entry_package.as_deref(), Some("/ws/packages/app"));
    assert_eq!(graph.workspace_members.len(), 4);
    assert!(graph.packages.contains_key("/ws/packages/shared"));

    let package = graph
        .package_for_path("/ws/packages/shared/src/internal/x.tsp")
        .expect("package contains nested module");
    assert_eq!(package.root, "/ws/packages/shared");
    assert_eq!(
        graph.identity_for_path("/ws/packages/shared/src/internal/x.tsp"),
        Some(PackageIdentity::new("@acme/shared", "1.4.0"))
    );
    assert_eq!(
        graph.dependency_root("/ws/packages/app", "@acme/a"),
        Some("/ws/packages/a")
    );
    assert_eq!(
        graph.dependency_root("/ws/packages/a", "@acme/shared"),
        Some("/ws/packages/shared")
    );
}

#[test]
fn expands_simple_member_globs() {
    let mut fs = MemoryPackageFs::new();
    fs.add(
        "/root/tsp.json",
        r#"{ "private": true, "workspace": { "members": ["packages/*", "tools/cli"] } }"#,
    );
    fs.add(
        "/root/packages/alpha/tsp.json",
        r#"{ "name": "@acme/alpha", "version": "1.0.0" }"#,
    );
    fs.add(
        "/root/packages/beta/tsp.json",
        r#"{ "name": "@acme/beta", "version": "1.0.0" }"#,
    );
    fs.add(
        "/root/tools/cli/tsp.json",
        r#"{ "name": "@acme/cli", "version": "1.0.0" }"#,
    );
    let graph = analyze_packages("/root/packages/alpha/src/main.tsp", &fs);
    assert!(graph.errors.is_empty(), "{:?}", graph.errors);
    assert_eq!(
        graph.workspace_members.iter().cloned().collect::<Vec<_>>(),
        vec![
            "/root/packages/alpha",
            "/root/packages/beta",
            "/root/tools/cli"
        ]
    );
}

#[test]
fn relative_resolution_follows_extension_order() {
    let candidates = relative_path_candidates("/app/src/main.tsp", "./util");
    assert_eq!(
        candidates,
        vec![
            "/app/src/util.tsp",
            "/app/src/util.d.tsp",
            "/app/src/util/index.tsp",
            "/app/src/util/index.d.tsp",
        ]
    );
    assert_eq!(
        relative_path_candidates("/app/src/main.tsp", "./util.tsp"),
        vec!["/app/src/util.tsp"]
    );
    assert_eq!(
        relative_path_candidates("/app/src/main.tsp", "./util.d.tsp"),
        vec!["/app/src/util.d.tsp"]
    );
}

#[test]
fn private_alias_matches_exact_and_wildcard_but_never_falls_back() {
    let mut fs = MemoryPackageFs::new();
    fs.add(
        "/pkg/tsp.json",
        r##"{
              "name": "@acme/pkg",
              "version": "1.0.0",
              "imports": {
                "#internal/*": "./src/internal/*.tsp",
                "#exact": "./src/exact.tsp"
              }
            }"##,
    );
    let graph = analyze_packages("/pkg/src/main.tsp", &fs);
    assert!(graph.errors.is_empty(), "{:?}", graph.errors);

    assert_eq!(
        graph
            .resolve_private_alias("/pkg/src/main.tsp", "#exact")
            .unwrap(),
        vec!["/pkg/src/exact.tsp"]
    );
    assert_eq!(
        graph
            .resolve_private_alias("/pkg/src/main.tsp", "#internal/foo/bar")
            .unwrap(),
        vec!["/pkg/src/internal/foo/bar.tsp"]
    );
    let error = graph
        .resolve_private_alias("/pkg/src/main.tsp", "#missing")
        .expect_err("unknown alias must not fall back");
    assert!(
        error.message.contains("not defined in `imports`"),
        "{error}"
    );
    // The same specifier relative to the package root is not consulted.
    assert!(graph
        .resolve_specifier("/pkg/src/main.tsp", "#internal/foo")
        .is_ok());
}

#[test]
fn bare_package_resolution_requires_declaration_and_exports() {
    let mut fs = MemoryPackageFs::new();
    fs.add(
        "/pkg/tsp.json",
        r#"{
              "name": "@acme/pkg",
              "version": "1.0.0",
              "exports": {
                ".": "./src/index.tsp",
                "./utils/*": "./src/utils/*.tsp",
                "./typed": { "types": "./dist/typed.d.tsp", "source": "./src/typed.tsp" }
              }
            }"#,
    );
    let graph = analyze_packages("/pkg/src/main.tsp", &fs);
    assert!(graph.errors.is_empty(), "{:?}", graph.errors);

    let self_ref = graph
        .resolve_bare_specifier("/pkg/src/main.tsp", "@acme/pkg")
        .expect("self reference uses own exports");
    assert_eq!(self_ref.candidates, vec!["/pkg/src/index.tsp"]);

    let utils = graph
        .resolve_bare_specifier("/pkg/src/main.tsp", "@acme/pkg/utils/strings")
        .unwrap();
    assert_eq!(utils.candidates, vec!["/pkg/src/utils/strings.tsp"]);

    let typed = graph
        .resolve_bare_specifier("/pkg/src/main.tsp", "@acme/pkg/typed")
        .unwrap();
    assert_eq!(typed.candidates, vec!["/pkg/dist/typed.d.tsp"]);
    assert_eq!(
        typed.implementation_source.as_deref(),
        Some("/pkg/src/typed.tsp")
    );

    let strict = graph
        .resolve_bare_specifier("/pkg/src/main.tsp", "@acme/pkg/src/internal.tsp")
        .expect_err("deep imports must be rejected");
    assert!(strict.message.contains("not exported"), "{strict}");
}

#[test]
fn rejects_ghost_dependencies_even_in_the_same_workspace() {
    let fs = workspace_fs();
    let graph = analyze_packages("/ws/packages/app/src/main.tsp", &fs);
    // `@acme/app` does not declare `@acme/shared`, even though a workspace
    // member with that name exists.
    let error = graph
        .resolve_bare_specifier("/ws/packages/app/src/main.tsp", "@acme/shared")
        .expect_err("ghost dependency must be rejected");
    assert!(error.message.contains("ghost dependencies"), "{error}");
}

#[test]
fn converges_compatible_versions_and_isolates_major_versions() {
    let mut fs = MemoryPackageFs::new();
    fs.add(
        "/ws/tsp.json",
        r#"{ "private": true, "workspace": { "members": ["packages/*"] } }"#,
    );
    fs.add(
            "/ws/packages/a/tsp.json",
            r#"{ "name": "@acme/a", "version": "1.0.0", "dependencies": { "@acme/shared": "^1.0.0" } }"#,
        );
    fs.add(
            "/ws/packages/b/tsp.json",
            r#"{ "name": "@acme/b", "version": "1.0.0", "dependencies": { "@acme/shared": "^1.2.0" } }"#,
        );
    fs.add(
            "/ws/packages/c/tsp.json",
            r#"{ "name": "@acme/c", "version": "1.0.0", "dependencies": { "@acme/shared": "^2.0.0" } }"#,
        );
    fs.add(
        "/ws/packages/shared-1-0/tsp.json",
        r#"{ "name": "@acme/shared", "version": "1.0.0" }"#,
    );
    fs.add(
        "/ws/packages/shared-1-2/tsp.json",
        r#"{ "name": "@acme/shared", "version": "1.2.0" }"#,
    );
    fs.add(
        "/ws/packages/shared-2-0/tsp.json",
        r#"{ "name": "@acme/shared", "version": "2.0.0" }"#,
    );

    let graph = analyze_packages("/ws/packages/a/src/main.tsp", &fs);
    assert!(graph.errors.is_empty(), "{:?}", graph.errors);

    // Compatible `^1.0.0` and `^1.2.0` converge onto the same 1.2.0 package.
    assert_eq!(
        graph.dependency_root("/ws/packages/a", "@acme/shared"),
        Some("/ws/packages/shared-1-2")
    );
    assert_eq!(
        graph.dependency_root("/ws/packages/b", "@acme/shared"),
        Some("/ws/packages/shared-1-2")
    );
    // Incompatible `^2.0.0` coexists with its own identity.
    assert_eq!(
        graph.dependency_root("/ws/packages/c", "@acme/shared"),
        Some("/ws/packages/shared-2-0")
    );
    assert_ne!(
        graph.identity_for_path("/ws/packages/shared-1-2/tsp.json"),
        graph.identity_for_path("/ws/packages/shared-2-0/tsp.json")
    );
}

#[test]
fn resolves_path_dependencies_and_lockfile_paths() {
    let mut fs = MemoryPackageFs::new();
    fs.add(
        "/workspace/app/tsp.json",
        r#"{
              "name": "@acme/app",
              "version": "1.0.0",
              "dependencies": { "@acme/local": { "path": "../local" } }
            }"#,
    );
    fs.add(
        "/workspace/local/tsp.json",
        r#"{ "name": "@acme/local", "version": "0.3.0", "exports": { ".": "./src/index.tsp" } }"#,
    );
    let graph = analyze_packages("/workspace/app/src/main.tsp", &fs);
    assert!(graph.errors.is_empty(), "{:?}", graph.errors);
    assert_eq!(
        graph.dependency_root("/workspace/app", "@acme/local"),
        Some("/workspace/local")
    );
    let resolved = graph
        .resolve_bare_specifier("/workspace/app/src/main.tsp", "@acme/local")
        .unwrap();
    assert_eq!(resolved.candidates, vec!["/workspace/local/src/index.tsp"]);
}

#[test]
fn package_without_tsp_json_has_empty_graph() {
    let fs = MemoryPackageFs::new().with("/plain/main.tsp", "export const x: Int = 1;");
    let graph = analyze_packages("/plain/main.tsp", &fs);
    assert!(graph.is_empty());
    assert!(graph.errors.is_empty());
    assert_eq!(
        graph.resolve_specifier("/plain/main.tsp", "./other.tsp"),
        Ok(ResolvedSpecifier {
            candidates: vec!["/plain/other.tsp".to_string()],
            implementation_source: None,
        })
    );
    assert!(graph
        .resolve_specifier("/plain/main.tsp", "@acme/x")
        .is_err());
}

#[test]
fn lockfile_convergence_matches_package_graph_resolution() {
    use std::time::{SystemTime, UNIX_EPOCH};

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "tsp-pkg-lock-convergence-{}-{unique}",
        std::process::id()
    ));
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().expect("file parent")).unwrap();
        std::fs::write(path, text).unwrap();
    };

    write(
        "tsp.json",
        r#"{ "private": true, "workspace": { "members": ["packages/*"] } }"#,
    );
    write(
        "packages/app/tsp.json",
        r#"{ "name": "@acme/app", "version": "1.0.0", "dependencies": { "@acme/shared": "^1.0.0" } }"#,
    );
    write(
        "packages/b/tsp.json",
        r#"{ "name": "@acme/b", "version": "1.0.0", "dependencies": { "@acme/shared": "^1.2.0" } }"#,
    );
    write(
        "packages/c/tsp.json",
        r#"{ "name": "@acme/c", "version": "1.0.0", "dependencies": { "@acme/shared": "^2.0.0" } }"#,
    );
    write(
        "packages/shared-1-0/tsp.json",
        r#"{ "name": "@acme/shared", "version": "1.0.0" }"#,
    );
    write(
        "packages/shared-1-2/tsp.json",
        r#"{ "name": "@acme/shared", "version": "1.2.0" }"#,
    );
    write(
        "packages/shared-2-0/tsp.json",
        r#"{ "name": "@acme/shared", "version": "2.0.0" }"#,
    );

    let lockfile = solve_lockfile(&root).expect("solve lockfile");
    assert_eq!(
        lockfile.packages.keys().cloned().collect::<Vec<_>>(),
        vec!["@acme/shared@1.2.0", "@acme/shared@2.0.0"]
    );
    let converged = lockfile.package("@acme/shared", "1.2.0").unwrap();
    assert_eq!(
        converged.source,
        LockedSource::Workspace {
            path: "packages/shared-1-2".to_string()
        }
    );

    let entry = path_to_string(&root.join("packages/app/src/main.tsp"));
    let graph = analyze_packages(&entry, &DiskPackageFs::new());
    assert!(graph.errors.is_empty(), "{:?}", graph.errors);
    let app = path_to_string(&root.join("packages/app"));
    let b = path_to_string(&root.join("packages/b"));
    let c = path_to_string(&root.join("packages/c"));
    let shared_1_2 = path_to_string(&root.join("packages/shared-1-2"));
    let shared_2_0 = path_to_string(&root.join("packages/shared-2-0"));
    assert_eq!(
        graph.dependency_root(&app, "@acme/shared"),
        Some(shared_1_2.as_str())
    );
    assert_eq!(
        graph.dependency_root(&b, "@acme/shared"),
        Some(shared_1_2.as_str())
    );
    assert_eq!(
        graph.dependency_root(&c, "@acme/shared"),
        Some(shared_2_0.as_str())
    );

    let _ = std::fs::remove_dir_all(&root);
}
