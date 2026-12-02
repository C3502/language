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
import { Retention, RetentionPolicy } from "std"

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
import { Retention as Retain, RetentionPolicy as Policy } from "std"

@Retain(Policy.Runtime)
annotation RuntimeOnly {}
"#,
    );

    assert_ok(
        r#"
import * as Std from "std"

@Std.Retention(Std.RetentionPolicy.Runtime)
annotation RuntimeOnly {}
"#,
    );

    assert_ok(
        r#"
import { AnnotationRetention, Retention } from "std"

const binary: AnnotationRetention = AnnotationRetention.Binary

@Retention(AnnotationRetention.Binary)
annotation BinaryOnly {}
"#,
    );
}

#[test]
fn rejects_non_std_retention_policy_names_and_members() {
    assert_message(
        r#"
import { Retention } from "std"

enum RetentionPolicy { Runtime = 0 }

@Retention(RetentionPolicy.Runtime)
annotation RuntimeOnly {}
"#,
        "`@Retention` requires RetentionPolicy",
    );

    assert_message(
        r#"
import { Retention, RetentionPolicy } from "std"

@Retention(RetentionPolicy.CompileTime)
annotation RuntimeOnly {}
"#,
        "`@Retention` requires RetentionPolicy",
    );
}
