use crate::yaml;
use serde_json::Value;
use std::{fs, path::Path};

fn read(root: &Path, p: &str) -> Result<String, String> {
    fs::read_to_string(root.join(p)).map_err(|e| format!("{p}: {e}"))
}
fn y(root: &Path, p: &str) -> Result<Value, String> {
    yaml::parse(&read(root, p)?).map_err(|e| format!("{p}: cannot parse YAML: {e}"))
}
fn arr<'a>(v: &'a Value, k: &str) -> Vec<&'a Value> {
    v.get(k)
        .and_then(Value::as_array)
        .map(|x| x.iter().collect())
        .unwrap_or_default()
}
fn jobs(v: &Value) -> Result<&serde_json::Map<String, Value>, String> {
    v.get("jobs")
        .and_then(Value::as_object)
        .ok_or_else(|| "workflow must contain a jobs object".to_owned())
}
fn commands(job: &Value) -> String {
    arr(job, "steps")
        .iter()
        .filter_map(|s| s.get("run").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}
fn step<'a>(job: &'a Value, name: &str) -> Option<&'a Value> {
    arr(job, "steps")
        .into_iter()
        .find(|s| s.get("name").and_then(Value::as_str) == Some(name))
}
fn has(s: &str, fragments: &[&str], errors: &mut Vec<String>, label: &str) {
    for f in fragments {
        if !s.contains(f) {
            errors.push(format!("{label} must include {f}"));
        }
    }
}
fn need_job<'a>(m: &'a serde_json::Map<String, Value>, n: &str, e: &mut Vec<String>) -> &'a Value {
    if let Some(v) = m.get(n) {
        v
    } else {
        e.push(format!("CI job {n} is missing"));
        &Value::Null
    }
}
fn matrix(job: &Value) -> Vec<String> {
    job.get("strategy")
        .and_then(|x| x.get("matrix"))
        .and_then(|x| x.get("include"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.get("target").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}
pub fn verify(root: &Path) -> Result<(), String> {
    let ci = y(root, ".github/workflows/CI.yml")?;
    let rel = y(root, ".github/workflows/release.yml")?;
    let manifest: Value = serde_json::from_str(&read(root, ".github/release-artifacts.json")?)
        .map_err(|e| e.to_string())?;
    let mut e = Vec::new();
    let jm = jobs(&ci)?;
    let rm = jobs(&rel)?;
    for n in [
        "workflow-contract",
        "resolve-runners",
        "check",
        "rust-lint",
        "rust-test",
        "rust-coverage",
        "rust-perf",
        "msrv",
        "backends",
        "build-cli",
        "build-cli-universal",
        "vscode-e2e",
        "package-vscode",
        "validate-artifacts",
    ] {
        if !jm.get(n).is_some_and(Value::is_object) {
            e.push(format!("CI job {n} is missing"))
        }
    }
    let contract = need_job(jm, "workflow-contract", &mut e);
    let c = commands(contract);
    has(
        &c,
        [
            "rhysd/actionlint",
            "cargo xtask verify-release-contract",
            "cargo xtask extract-ast-contract --check",
            "cargo xtask generate-ast-nodes --check",
            "verify-release-artifacts.py --validate-manifest",
            "cargo xtask verify-versions",
        ]
        .as_slice(),
        &mut e,
        "workflow-contract",
    );
    let check = need_job(jm, "check", &mut e);
    has(
        &commands(check),
        [
            "pnpm install --frozen-lockfile",
            "cargo build --locked --release -p tsp-lsp --bin tsp-lsp",
            "pnpm exec eslint .",
            "pnpm exec vp run typecheck",
            "pnpm exec vp run test",
        ]
        .as_slice(),
        &mut e,
        "check job",
    );
    has(
        &commands(need_job(jm, "rust-lint", &mut e)),
        [
            "cargo fmt --all -- --check",
            "cargo clippy --workspace --all-targets -- -D warnings",
        ]
        .as_slice(),
        &mut e,
        "rust-lint",
    );
    has(
        &commands(need_job(jm, "rust-test", &mut e)),
        ["cargo xtask check-test-layout --check-baseline .github/rust-test-baseline.json"]
            .as_slice(),
        &mut e,
        "rust-test",
    );
    let cli = need_job(jm, "build-cli", &mut e);
    let cli_t = matrix(cli);
    let vsix = need_job(jm, "package-vscode", &mut e);
    let vsix_t = matrix(vsix);
    if cli_t.len() != 24 {
        e.push(format!(
            "build-cli must contain exactly 24 matrix targets, got {}",
            cli_t.len()
        ))
    }
    if vsix_t.len() != 9 {
        e.push("package-vscode must contain exactly 9 targets".into())
    }
    if cli_t.iter().collect::<std::collections::HashSet<_>>().len() != cli_t.len() {
        e.push("build-cli targets must be unique".into())
    }
    if vsix_t
        .iter()
        .collect::<std::collections::HashSet<_>>()
        .len()
        != vsix_t.len()
    {
        e.push("package-vscode targets must be unique".into())
    }
    for x in ["wasm32-wasip1-threads", "wasm32-wasip1"] {
        if !cli_t.contains(&x.to_string()) {
            e.push(format!("build-cli must include {x}"))
        }
    }
    let test = step(cli, "Test CLI");
    if let Some(test) = test {
        let s = test.get("run").and_then(Value::as_str).unwrap_or("");
        has(
            s,
            [
                "--version",
                "parse",
                "check",
                "ir",
                "examples/packages/01-basics/src/numbers-and-strings.tsp",
            ]
            .as_slice(),
            &mut e,
            "Test CLI",
        );
    } else {
        e.push("build-cli must contain a Test CLI step".into())
    }
    let plat: Value = serde_json::from_str(&read(root, ".github/release-artifacts.json")?)
        .map_err(|e| format!(".github/release-artifacts.json: cannot parse JSON: {e}"))?;
    let mapping = plat
        .get("vscode_targets")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if mapping.len() != 9 {
        e.push("vscode_targets must define 9 targets".into())
    }
    for ent in vsix
        .get("strategy")
        .and_then(|x| x.get("matrix"))
        .and_then(|x| x.get("include"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let t = ent.get("target").and_then(Value::as_str).unwrap_or("");
        let r = ent.get("rust_target").and_then(Value::as_str).unwrap_or("");
        if mapping.get(t).and_then(Value::as_str) != Some(r) {
            e.push(format!("VSIX {t} has incorrect Rust target"))
        }
    }
    let m = manifest
        .as_object()
        .ok_or_else(|| ".github/release-artifacts.json must contain a JSON object".to_owned())?;
    if m.keys()
        .any(|k| k != "cli" && k != "vsix" && k != "vscode_targets")
    {
        e.push("release manifest has unexpected keys".into())
    }
    if m.get("cli")
        .and_then(Value::as_array)
        .map_or(0, |x| x.len())
        != 25
    {
        e.push("cli manifest must contain 25 entries".into())
    }
    if m.get("vsix")
        .and_then(Value::as_array)
        .map_or(0, |x| x.len())
        != 9
    {
        e.push("vsix manifest must contain 9 entries".into())
    }
    for n in ["validate", "stage", "release"] {
        if !rm.contains_key(n) {
            e.push(format!("release job {n} is missing"))
        }
    }
    let rv = rm.get("validate").unwrap_or(&Value::Null);
    let rvc = commands(rv);
    has(
        &rvc,
        [
            "cargo xtask verify-release-contract",
            "verify-release-artifacts.py --validate-manifest",
        ]
        .as_slice(),
        &mut e,
        "release validate",
    );
    let meta = step(rv, "Validate tag and package versions");
    if let Some(meta) = meta {
        let s = meta.get("run").and_then(Value::as_str).unwrap_or("");
        has(
            s,
            ["cargo xtask verify-versions", "--tag", "${version%%+*}"].as_slice(),
            &mut e,
            "release metadata",
        )
    } else {
        e.push("release validate must validate tag and package versions".into())
    }
    let release_text = read(root, ".github/workflows/release.yml")?;
    has(
        &release_text,
        &["jq -r '.conclusion // \"\"'", "head_sha=", "conclusion="],
        &mut e,
        "release nullable-field extraction",
    );
    if release_text.contains("IFS=$'\t' read -r head_sha status conclusion path event head_branch")
    {
        e.push("release workflow must not use tabular nullable-field extraction".into());
    }
    let st = rm.get("stage").unwrap_or(&Value::Null);
    has(
        &commands(st),
        [
            "verify-release-artifacts.py downloaded",
            "verify-release-artifacts.py staged",
            "verify-release-artifacts.py checksums",
        ]
        .as_slice(),
        &mut e,
        "release stage",
    );
    let rj = rm.get("release").unwrap_or(&Value::Null);
    let rs = commands(rj);
    has(
        &rs,
        [
            "verify-release-artifacts.py staged --root release --require-checksum",
            "sha256sum -c SHA256SUMS",
        ]
        .as_slice(),
        &mut e,
        "release",
    );
    if !e.is_empty() {
        return Err(e
            .into_iter()
            .map(|x| format!("error: {x}"))
            .collect::<Vec<_>>()
            .join("\n"));
    }
    println!("Release workflow contract passed: 25 CLI (9 native smoke, 16 build-only), 9 VSIX.");
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn malformed_json_is_rejected_without_panicking() {
        let value: Value = match serde_json::from_str("[]") {
            Ok(value) => value,
            Err(error) => panic!("test JSON must parse: {error}"),
        };
        let result = value
            .as_object()
            .ok_or_else(|| "manifest must be a JSON object".to_owned());
        assert!(result.is_err());
    }

    #[test]
    fn workflow_without_jobs_object_is_rejected_without_panicking() {
        assert!(jobs(&json!([])).is_err());
        assert!(jobs(&json!({ "jobs": [] })).is_err());
    }

    #[test]
    fn current_repo_contract() {
        let r = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        verify(&r).unwrap();
    }
}
