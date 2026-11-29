use tsp::check;

fn assert_ok(source: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.is_empty(),
        "expected source to check:\n{source}\ndiagnostics: {diagnostics:#?}"
    );
}

fn assert_message(source: &str, message: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.diagnostic.message.contains(message)),
        "expected `{message}` for:\n{source}\ngot {diagnostics:#?}"
    );
}

#[test]
fn resolves_retention_policy_through_std_identity_and_aliases() {
    assert_ok(
        r#"
import { RetentionPolicy } from "std"

@Retention(RetentionPolicy.Source)
annotation SourceOnly {}

@Retention(RetentionPolicy.Binary)
annotation BinaryOnly {}

@Retention(RetentionPolicy.Runtime)
annotation RuntimeOnly {}
"#,
    );

    assert_ok(
        r#"
import { RetentionPolicy as Policy } from "std"

@Retention(Policy.Runtime)
annotation RuntimeOnly {}
"#,
    );

    assert_ok(
        r#"
import * as Std from "std"

@Retention(Std.RetentionPolicy.Runtime)
annotation RuntimeOnly {}
"#,
    );
}

#[test]
fn rejects_non_std_retention_policy_names_and_members() {
    assert_message(
        r#"
enum RetentionPolicy { Runtime }

@Retention(RetentionPolicy.Runtime)
annotation RuntimeOnly {}
"#,
        "`@Retention` requires RetentionPolicy",
    );

    assert_message(
        r#"
import { RetentionPolicy } from "std"

@Retention(RetentionPolicy.CompileTime)
annotation RuntimeOnly {}
"#,
        "`@Retention` requires RetentionPolicy",
    );
}
