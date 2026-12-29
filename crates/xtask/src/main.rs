mod ast_contract;
mod ast_nodes;
mod release_contract;
mod yaml;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process,
};

enum Command {
    VerifyVersions {
        tag: Option<String>,
        print_version: bool,
    },
    CheckTestLayout {
        check_baseline: Option<PathBuf>,
        write_baseline: Option<PathBuf>,
        json: bool,
    },
    VerifyReleaseContract,
    ExtractAstContract {
        check: bool,
    },
    GenerateAstNodes {
        check: bool,
    },
}
fn cli() -> Command {
    use clap::{Arg, ArgAction, Command as C};
    let m = C::new("xtask")
        .subcommand_required(true)
        .subcommand(
            C::new("verify-versions")
                .arg(Arg::new("tag").long("tag").num_args(1))
                .arg(
                    Arg::new("print-version")
                        .long("print-version")
                        .action(ArgAction::SetTrue),
                ),
        )
        .subcommand(
            C::new("check-test-layout")
                .arg(
                    Arg::new("check-baseline")
                        .long("check-baseline")
                        .num_args(1),
                )
                .arg(
                    Arg::new("write-baseline")
                        .long("write-baseline")
                        .num_args(1),
                )
                .arg(Arg::new("json").long("json").action(ArgAction::SetTrue)),
        )
        .subcommand(C::new("verify-release-contract"))
        .subcommand(
            C::new("extract-ast-contract")
                .arg(Arg::new("check").long("check").action(ArgAction::SetTrue)),
        )
        .subcommand(
            C::new("generate-ast-nodes")
                .arg(Arg::new("check").long("check").action(ArgAction::SetTrue)),
        )
        .get_matches();
    match m.subcommand() {
        Some(("verify-versions", x)) => Command::VerifyVersions {
            tag: x.get_one::<String>("tag").cloned(),
            print_version: x.get_flag("print-version"),
        },
        Some(("check-test-layout", x)) => Command::CheckTestLayout {
            check_baseline: x.get_one::<String>("check-baseline").map(PathBuf::from),
            write_baseline: x.get_one::<String>("write-baseline").map(PathBuf::from),
            json: x.get_flag("json"),
        },
        Some(("verify-release-contract", _)) => Command::VerifyReleaseContract,
        Some(("extract-ast-contract", x)) => Command::ExtractAstContract {
            check: x.get_flag("check"),
        },
        Some(("generate-ast-nodes", x)) => Command::GenerateAstNodes {
            check: x.get_flag("check"),
        },
        _ => unreachable!(),
    }
}
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}
fn read(p: &Path) -> Result<String, String> {
    fs::read_to_string(p).map_err(|e| format!("Cannot read {}: {e}", p.display()))
}
fn versions(tag: Option<String>, print: bool) -> Result<(), String> {
    let r = root();
    let cargo = read(&r.join("Cargo.toml"))?;
    let ws = cargo
        .split("[workspace.package]")
        .nth(1)
        .and_then(|x| x.split("\n[").next())
        .unwrap_or("");
    let version = ws
        .lines()
        .find_map(|l| {
            let l = l.trim();
            l.strip_prefix("version = \"")
                .and_then(|x| x.strip_suffix('"'))
        })
        .ok_or("Cargo.toml must declare [workspace.package].version")?;
    let (expected, source) = if let Some(t) = tag {
        let t = t.trim();
        let v = t
            .strip_prefix('v')
            .filter(|v| valid_semver(v))
            .ok_or_else(|| format!("Release tag must look like v<semver>, got: {t:?}"))?;
        (v.to_string(), format!("tag {t}"))
    } else {
        (version.to_string(), "Cargo workspace".into())
    };
    let mut errors = Vec::new();
    if version != expected {
        errors.push(format!("Cargo workspace: {version:?}"));
    }
    for p in [
        "package.json",
        "packages/language-server/package.json",
        "packages/vscode/package.json",
    ] {
        let v: Value = serde_json::from_str(&read(&r.join(p)).map_err(|e| e.to_string())?)
            .map_err(|e| format!("{p}: cannot read: {e}"))?;
        if v.get("version").and_then(Value::as_str) != Some(&expected) {
            errors.push(format!("{p}: {:?}", v.get("version")));
        }
    }
    if !errors.is_empty() {
        return Err(format!(
            "{source} requires version {expected:?} in every manifest:\n  {}",
            errors.join("\n  ")
        ));
    }
    if print {
        println!("{expected}")
    } else {
        println!("All manifests match {source} version {expected}.")
    };
    Ok(())
}
fn valid_semver(v: &str) -> bool {
    let (core, build) = v.split_once('+').unwrap_or((v, ""));
    if !build.is_empty()
        && !build
            .split('.')
            .all(|x| !x.is_empty() && x.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
    {
        return false;
    };
    let (nums, pre) = core.split_once('-').unwrap_or((core, ""));
    nums.split('.').count() == 3
        && nums
            .split('.')
            .all(|x| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit()))
        && (pre.is_empty()
            || pre
                .split('.')
                .all(|x| !x.is_empty() && x.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')))
}
fn inventory(r: &Path) -> Value {
    let crates = r.join("crates");
    let mut packages = serde_json::Map::new();
    let mut all = Vec::new();
    let mut funcs = 0;
    let mut ignored = 0;
    for ent in fs::read_dir(crates)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .collect::<Vec<_>>()
    {
        let name = ent.file_name().to_string_lossy().to_string();
        let mut p = serde_json::Map::new();
        let mut tf = 0;
        let mut ig = 0;
        let mut files = 0;
        let mut external = 0;
        let mut inline = 0;
        let mut lines_total = 0;
        let mut max = 0;
        let mut targets = Vec::new();
        let mut hist = Vec::new();
        let mut stack = vec![ent.path()];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(d).unwrap().filter_map(Result::ok) {
                let path = e.path();
                if path.is_dir() {
                    stack.push(path)
                } else if path.extension().and_then(|x| x.to_str()) == Some("rs") {
                    let rel = path
                        .strip_prefix(ent.path())
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    let text = fs::read_to_string(&path).unwrap_or_default();
                    let ext = rel.split('/').any(|x| x == "tests");
                    let is_inline = rel.ends_with("tests.rs") || text.contains("#[cfg(test)]");
                    if !ext && !is_inline {
                        continue;
                    }
                    let n = if text.is_empty() {
                        0
                    } else if text.ends_with('\n') {
                        text.matches('\n').count()
                    } else {
                        text.lines().count()
                    };
                    let f = text
                        .lines()
                        .filter(|l| l.trim() == "#[test]" || l.trim() == "#[tokio::test]")
                        .count();
                    let igc = text
                        .lines()
                        .filter(|l| l.trim_start().starts_with("#[ignore"))
                        .count();
                    files += 1;
                    external += ext as usize;
                    inline += is_inline as usize;
                    tf += f;
                    ig += igc;
                    lines_total += n;
                    max = max.max(n);
                    all.push((path.clone(), n));
                    if ext && rel.starts_with("tests/") {
                        targets.push(rel.clone())
                    }
                    if rel.to_ascii_lowercase().ends_with(".rs")
                        && ["round", "wave", "remediation", "track"]
                            .iter()
                            .any(|x| rel.to_ascii_lowercase().contains(x))
                    {
                        hist.push(rel)
                    }
                }
            }
        }
        targets.sort();
        hist.sort();
        for (k, v) in [
            ("test_functions", tf),
            ("ignored_tests", ig),
            ("test_files", files),
            ("external_test_files", external),
            ("inline_test_files", inline),
            ("test_source_lines", lines_total),
            ("max_test_file_lines", max),
        ]
        .iter()
        {
            p.insert((*k).into(), (*v).into());
        }
        p.insert("max_test_file".into(), Value::Null);
        p.insert("historical_files".into(), hist.into());
        p.insert("test_targets".into(), targets.into());
        funcs += tf;
        ignored += ig;
        packages.insert(name, Value::Object(p));
    }
    let maxpair = all.iter().max_by_key(|x| x.1);
    let mut historical = Vec::new();
    for (path, _) in &all {
        let rel = path
            .strip_prefix(r)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let lower = rel.to_ascii_lowercase();
        if rel.contains("/tests/")
            && ["round", "wave", "remediation", "track"]
                .iter()
                .any(|part| lower.contains(part))
        {
            historical.push(rel);
        }
    }
    historical.sort();
    let inline_total: usize = packages
        .values()
        .map(|package| package["inline_test_files"].as_u64().unwrap_or(0) as usize)
        .sum();
    let metrics = serde_json::json!({
        "test_functions": funcs,
        "ignored_tests": ignored,
        "test_files": all.len(),
        "external_test_files": all.iter().filter(|(p, _)| p.to_string_lossy().contains("/tests/")).count(),
        "inline_test_files": inline_total,
        "test_source_lines": all.iter().map(|x| x.1).sum::<usize>(),
        "max_test_file_lines": maxpair.map(|x| x.1).unwrap_or(0),
        "max_test_file": maxpair.map(|x| x.0.strip_prefix(r).unwrap().to_string_lossy().replace('\\', "/")),
        "historical_files": historical
    });
    serde_json::json!({"schema_version":1,"source_revision":git_revision(r),"metrics":metrics,"packages":packages})
}
fn git_revision(r: &Path) -> Option<String> {
    process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(r)
        .output()
        .ok()
        .filter(|x| x.status.success())
        .map(|x| String::from_utf8_lossy(&x.stdout).trim().into())
}
fn layout(check: Option<PathBuf>, write: Option<PathBuf>, json: bool) -> Result<(), String> {
    let r = root();
    let data = inventory(&r);
    let m = &data["metrics"];
    println!("Rust test inventory: {} test functions, {} test files, {} inline test files, {} source lines",m["test_functions"],m["test_files"],m["inline_test_files"],m["test_source_lines"]);
    println!(
        "Largest test file: {} lines ({})",
        m["max_test_file_lines"],
        m["max_test_file"].as_str().unwrap_or("none")
    );
    if json {
        println!("{}", serde_json::to_string_pretty(&data).unwrap())
    }
    if let Some(p) = write {
        let p = if p.is_absolute() { p } else { r.join(p) };
        fs::write(&p, serde_json::to_string_pretty(&data).unwrap() + "\n")
            .map_err(|e| e.to_string())?;
        println!("Wrote baseline: {}", p.display())
    }
    if let Some(p) = check {
        let p = if p.is_absolute() { p } else { r.join(p) };
        let b: Value = serde_json::from_str(&read(&p)?).map_err(|e| e.to_string())?;
        let mut errs = Vec::new();
        for k in ["test_functions", "external_test_files"] {
            if m[k].as_u64() < b["metrics"][k].as_u64() {
                errs.push(format!(
                    "{k} decreased from {} to {}",
                    b["metrics"][k], m[k]
                ))
            }
        }
        if m["ignored_tests"].as_u64() > b["metrics"]["ignored_tests"].as_u64() {
            errs.push("ignored_tests increased".into())
        }
        for (n, o) in b["packages"].as_object().unwrap() {
            if let Some(c) = data["packages"].get(n) {
                if c["test_functions"].as_u64() < o["test_functions"].as_u64() {
                    errs.push(format!("{n} test_functions decreased"))
                }
                if c["ignored_tests"].as_u64() > o["ignored_tests"].as_u64() {
                    errs.push(format!("{n} ignored_tests increased"))
                }
            } else {
                errs.push(format!("crate disappeared from inventory: {n}"))
            }
        }
        if !errs.is_empty() {
            return Err(format!(
                "Rust test layout check failed:\n- {}",
                errs.join("\n- ")
            ));
        }
        println!(
            "Rust test layout check passed: {} test functions retained, largest file {} lines",
            m["test_functions"], m["max_test_file_lines"]
        )
    }
    Ok(())
}
fn main() {
    let c = cli();
    let result = match c {
        Command::VerifyVersions { tag, print_version } => versions(tag, print_version),
        Command::CheckTestLayout {
            check_baseline,
            write_baseline,
            json,
        } => layout(check_baseline, write_baseline, json),
        Command::VerifyReleaseContract => release_contract::verify(&root()),
        Command::ExtractAstContract { check } => ast_contract::run(&root(), check),
        Command::GenerateAstNodes { check } => ast_nodes::run(&root(), check),
    };
    if let Err(e) = result {
        eprintln!("{e}");
        process::exit(1)
    }
}
