use std::collections::BTreeMap;

use super::*;

fn parse(text: &str) -> Result<PackageManifest, Vec<ManifestError>> {
    PackageManifest::parse_json(text)
}

fn assert_error(result: Result<PackageManifest, Vec<ManifestError>>, needle: &str) {
    let errors = match result {
        Ok(manifest) => panic!("expected an error containing `{needle}`, parsed: {manifest:?}"),
        Err(errors) => errors,
    };
    assert!(
        errors
            .iter()
            .any(|error| error.message.contains(needle) || error.to_string().contains(needle)),
        "expected an error containing `{needle}`, got: {errors:#?}"
    );
}

const FULL_MANIFEST: &str = r##"{
      "name": "@acme/http",
      "version": "1.2.0",
      "private": false,
      "description": "HTTP client and formatter",
      "license": "MIT",
      "tsp": ">=0.1.66 <0.2.0",
      "exports": {
        ".": {
          "types": "./dist/index.d.tsp",
          "source": "./src/index.tsp"
        },
        "./format": "./src/format.tsp",
        "./utils/*": "./src/utils/*.tsp"
      },
      "imports": {
        "#internal/*": "./src/internal/*.tsp"
      },
      "bin": {
        "http-cli": "./src/cli.tsp"
      },
      "build": {
        "entry": {
          "index": "./src/index.tsp",
          "cli": "./src/cli.tsp"
        },
        "dtsp": true,
        "outDir": "dist",
        "target": ["js", "native"]
      },
      "dependencies": {
        "@acme/core": "^1.0.0",
        "@acme/local": { "path": "../local" },
        "@acme/shared": { "workspace": true },
        "@acme/codec": {
          "git": "https://git.example.com/acme/codec.git",
          "rev": "3f2c9a1"
        }
      },
      "devDependencies": {
        "@acme/test-kit": "^1.0.0"
      }
    }"##;

#[test]
fn parses_full_manifest() {
    let manifest = parse(FULL_MANIFEST).expect("valid manifest");
    assert_eq!(manifest.name.as_deref(), Some("@acme/http"));
    assert_eq!(manifest.version.as_deref(), Some("1.2.0"));
    assert!(!manifest.private);
    assert_eq!(
        manifest.description.as_deref(),
        Some("HTTP client and formatter")
    );
    assert_eq!(manifest.license.as_deref(), Some("MIT"));
    assert_eq!(manifest.tsp.as_deref(), Some(">=0.1.66 <0.2.0"));
    assert_eq!(
        manifest.exports.get("."),
        Some(&ExportEntry::Layered {
            types: Some("./dist/index.d.tsp".to_string()),
            source: Some("./src/index.tsp".to_string()),
        })
    );
    assert_eq!(
        manifest.exports.get("./format"),
        Some(&ExportEntry::Simple("./src/format.tsp".to_string()))
    );
    assert_eq!(
        manifest.exports.get("./utils/*"),
        Some(&ExportEntry::Simple("./src/utils/*.tsp".to_string()))
    );
    assert_eq!(
        manifest.imports.get("#internal/*").map(String::as_str),
        Some("./src/internal/*.tsp")
    );
    assert_eq!(
        manifest.bin.get("http-cli").map(String::as_str),
        Some("./src/cli.tsp")
    );
    let build = manifest.build.as_ref().expect("build").as_slice();
    assert_eq!(build.len(), 1);
    assert!(build[0].dtsp);
    assert_eq!(build[0].out_dir, "dist");
    assert_eq!(build[0].target, vec![BuildTarget::Js, BuildTarget::Native]);
    assert_eq!(
        build[0].entry,
        BuildEntry::Named(BTreeMap::from([
            ("index".to_string(), "./src/index.tsp".to_string()),
            ("cli".to_string(), "./src/cli.tsp".to_string()),
        ]))
    );
    assert_eq!(
        manifest.dependencies.get("@acme/core"),
        Some(&DependencySpec::Registry("^1.0.0".to_string()))
    );
    assert_eq!(
        manifest.dependencies.get("@acme/local"),
        Some(&DependencySpec::Path {
            path: "../local".to_string()
        })
    );
    assert_eq!(
        manifest.dependencies.get("@acme/shared"),
        Some(&DependencySpec::Workspace)
    );
    assert_eq!(
        manifest.dependencies.get("@acme/codec"),
        Some(&DependencySpec::Git {
            git: "https://git.example.com/acme/codec.git".to_string(),
            rev: Some("3f2c9a1".to_string()),
            tag: None,
            branch: None,
        })
    );
    assert_eq!(
        manifest.dev_dependencies.get("@acme/test-kit"),
        Some(&DependencySpec::Registry("^1.0.0".to_string()))
    );
}

#[test]
fn serializes_manifest_roundtrip() {
    let manifest = parse(FULL_MANIFEST).expect("valid manifest");
    let json = manifest.to_json_pretty();
    let reparsed = parse(&json).expect("roundtrip manifest");
    assert_eq!(manifest, reparsed);

    let minimal = PackageManifest {
        name: Some("@acme/app".to_string()),
        private: true,
        ..PackageManifest::default()
    };
    assert_eq!(parse(&minimal.to_json_pretty()).unwrap(), minimal);
}

#[test]
fn private_package_may_omit_version_and_exports() {
    let manifest = parse(r#"{ "name": "@acme/app", "private": true }"#).expect("private app");
    assert_eq!(manifest.name.as_deref(), Some("@acme/app"));
    assert!(manifest.version.is_none());
    assert!(manifest.exports.is_empty());
    assert!(manifest.private);
}

#[test]
fn virtual_workspace_may_omit_name_and_version() {
    let manifest =
        parse(r#"{ "workspace": { "members": ["packages/*"] } }"#).expect("virtual workspace");
    assert!(manifest.name.is_none());
    assert!(manifest.version.is_none());
    assert!(!manifest.private);
    assert_eq!(
        manifest.workspace,
        Some(WorkspaceConfig {
            members: vec!["packages/*".to_string()]
        })
    );
}

#[test]
fn non_private_package_requires_name_and_version() {
    assert_error(parse(r#"{ "private": false }"#), "must declare `name`");
    assert_error(
        parse(r#"{ "name": "@acme/app" }"#),
        "must declare `version`",
    );
    assert_error(parse(r#"{ "version": "1.0.0" }"#), "must declare `name`");
}

#[test]
fn validates_package_names() {
    for good in ["@acme/http", "@a/b", "@scope-1/pkg_2.3", "@0test/0name"] {
        assert!(is_valid_package_name(good), "expected `{good}` to be valid");
    }
    for bad in [
        "http",
        "@acme",
        "@acme/",
        "@/name",
        "@Acme/http",
        "@acme/HTTP",
        "@acme/http/client",
        "@acme/-http",
        "@acme/http!",
        "@std/http",
        "@acme/std",
    ] {
        assert!(
            !is_valid_package_name(bad),
            "expected `{bad}` to be invalid"
        );
    }
}

#[test]
fn rejects_invalid_name_version_and_tsp_range() {
    assert_error(
        parse(r#"{ "name": "not-scoped", "version": "1.0.0" }"#),
        "@scope/name",
    );
    assert_error(
        parse(r#"{ "name": "@acme/app", "version": "1.0" }"#),
        "not a valid SemVer version",
    );
    assert_error(
        parse(r#"{ "name": "@acme/app", "version": "1.0.0", "tsp": "=>1" }"#),
        "not a valid SemVer range",
    );
}

#[test]
fn rejects_legacy_targets_field_with_build_hint() {
    assert_error(
        parse(
            r#"{
                  "name": "@acme/app",
                  "version": "1.0.0",
                  "targets": ["js"]
                }"#,
        ),
        "use `build`",
    );
}

#[test]
fn rejects_imports_without_hash_prefix() {
    assert_error(
        parse(
            r##"{
                  "name": "@acme/app",
                  "version": "1.0.0",
                  "imports": { "internal/*": "./src/internal/*.tsp" }
                }"##,
        ),
        "must start with `#`",
    );
    assert_error(
        parse(
            r##"{
                  "name": "@acme/app",
                  "version": "1.0.0",
                  "imports": { "#internal/*": "./src/internal/file.tsp" }
                }"##,
        ),
        "both contain one `*`",
    );
}

#[test]
fn validates_exports() {
    assert_error(
        parse(
            r#"{
                  "name": "@acme/app",
                  "version": "1.0.0",
                  "exports": { "bad": "./src/index.tsp" }
                }"#,
        ),
        "must be `.` or start with `./`",
    );
    assert_error(
        parse(
            r#"{
                  "name": "@acme/app",
                  "version": "1.0.0",
                  "exports": { ".": {} }
                }"#,
        ),
        "at least one of `types` or `source`",
    );
    assert_error(
        parse(
            r#"{
                  "name": "@acme/app",
                  "version": "1.0.0",
                  "exports": { "./utils/*": "./src/utils.tsp" }
                }"#,
        ),
        "requires exactly one `*`",
    );
    assert_error(
        parse(
            r#"{
                  "name": "@acme/app",
                  "version": "1.0.0",
                  "exports": { "./utils/*/*": "./src/utils/*.tsp" }
                }"#,
        ),
        "at most one `*`",
    );
}

#[test]
fn parses_single_object_and_array_build_configs() {
    let single = parse(
        r#"{
              "name": "@acme/app",
              "version": "1.0.0",
              "build": { "entry": "./src/index.tsp" }
            }"#,
    )
    .expect("single build");
    let configs = single.build.expect("build configs");
    assert_eq!(configs.len(), 1);
    assert_eq!(
        configs[0].entry,
        BuildEntry::Single("./src/index.tsp".to_string())
    );
    assert!(!configs[0].dtsp);
    assert_eq!(configs[0].out_dir, "dist");
    assert_eq!(configs[0].target, vec![BuildTarget::Js]);

    let multiple = parse(
        r#"{
              "name": "@acme/app",
              "version": "1.0.0",
              "build": [
                { "entry": ["./src/a.tsp", "./src/b.tsp"], "target": "native" },
                { "entry": "./src/cli.tsp", "dtsp": true, "outDir": "out" }
              ]
            }"#,
    )
    .expect("array build");
    let configs = multiple.build.expect("build configs");
    assert_eq!(configs.len(), 2);
    assert_eq!(
        configs[0].entry,
        BuildEntry::Multiple(vec!["./src/a.tsp".to_string(), "./src/b.tsp".to_string()])
    );
    assert_eq!(configs[0].target, vec![BuildTarget::Native]);
    assert_eq!(configs[1].out_dir, "out");
    assert!(configs[1].dtsp);
}

#[test]
fn rejects_invalid_build_target() {
    assert_error(
        parse(
            r#"{
                  "name": "@acme/app",
                  "version": "1.0.0",
                  "build": { "entry": "./src/index.tsp", "target": "wasm" }
                }"#,
        ),
        "unknown build target `wasm`",
    );
}

#[test]
fn validates_dependency_specs() {
    assert_error(
        parse(
            r#"{
                  "name": "@acme/app",
                  "version": "1.0.0",
                  "dependencies": { "@acme/core": "not a range" }
                }"#,
        ),
        "not a valid SemVer range",
    );
    assert_error(
        parse(
            r#"{
                  "name": "@acme/app",
                  "version": "1.0.0",
                  "dependencies": { "@acme/core": { "workspace": false } }
                }"#,
        ),
        "`workspace` dependency must be `true`",
    );
    assert_error(
        parse(
            r#"{
                  "name": "@acme/app",
                  "version": "1.0.0",
                  "dependencies": { "core": "^1.0.0" }
                }"#,
        ),
        "@scope/name",
    );
}
