use std::process::Command;

fn xtask(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn verify_versions_prints_version() {
    let out = xtask(&["verify-versions", "--print-version"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "0.2.0");
}

#[test]
fn verify_versions_rejects_invalid_tag() {
    let out = xtask(&["verify-versions", "--tag", "not-a-tag"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("v<semver>"));
}

#[test]
fn workflows_and_layout_pass() {
    for args in [
        &["verify-release-contract"][..],
        &[
            "check-test-layout",
            "--check-baseline",
            ".github/rust-test-baseline.json",
        ][..],
    ] {
        let out = xtask(args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn ast_contract_commands_pass() {
    for args in [
        &["extract-ast-contract", "--check"][..],
        &["generate-ast-nodes", "--check"][..],
    ] {
        let out = xtask(args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
