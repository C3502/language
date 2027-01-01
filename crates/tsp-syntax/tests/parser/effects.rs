use super::common::*;

fn declaration(file: &SourceFile) -> &Declaration {
    match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(declaration),
            ..
        }) => declaration,
        other => panic!("expected declaration, got {other:?}"),
    }
}

fn effect(file: &SourceFile) -> &EffectDeclaration {
    match declaration(file) {
        Declaration::Effect(effect) => effect,
        other => panic!("expected effect declaration, got {other:?}"),
    }
}

fn assignment_expression(source: &str) -> Expr {
    let statement = only_statement(source);
    let StmtKind::Variable(variable) = statement.kind else {
        panic!("expected variable statement");
    };
    *variable.default.expect("assignment expression")
}

#[test]
fn parses_effect_declarations_with_generics_extends_and_operations() {
    let file = parse_ok(
        r#"
        @tracked export effect State<T> extends Base<T>, Other {
          @audit get<U>(key: T): U;
          put(value: T): void
        }
        "#,
    );
    let effect = effect(&file);
    assert!(effect.is_export);
    assert_eq!(effect.annotations.len(), 1);
    assert_eq!(effect.name.name, "State");
    assert_eq!(effect.type_params.len(), 1);
    assert_eq!(effect.extends.len(), 2);
    assert_eq!(effect.operations.len(), 2);
    assert_eq!(effect.operations[0].annotations.len(), 1);
    assert_eq!(effect.operations[0].name.name, "get");
    assert_eq!(effect.operations[0].type_params.len(), 1);
    assert_eq!(effect.operations[0].params.len(), 1);
}

#[test]
fn effect_body_rejects_fields_accessors_default_and_bodies() {
    parse_err("effect E { value: Int }", "fields are not allowed");
    parse_err("effect E { get value(): Int }", "accessors are not allowed");
    parse_err(
        "effect E { default op(): void }",
        "`default` is not allowed",
    );
    parse_err("effect E { op(): void { return; } }", "cannot have a body");
    parse_err("effect E { op(): }", "expected a type");
}

#[test]
fn effect_remains_a_contextual_identifier() {
    parse_ok(
        r#"
        const effect = 1;
        function f(effect: Int): Int { return effect }
        function field(obj: Box): Int { return obj.effect }
        const value = object.effect;
        effect;
        "#,
    );
}

#[test]
fn try_expression_and_statement_keep_positional_precedence() {
    let expression =
        assignment_expression("const value = try { 1 } catch { 2 } finally { cleanup() };");
    match expression.kind {
        ExprKind::Try(item) => {
            assert_eq!(item.catches.len(), 1);
            assert!(item.finally.is_some());
        }
        other => panic!("expected TryExpression, got {other:?}"),
    }

    let statement = only_statement("try { work() } catch { recover() }");
    assert!(matches!(statement.kind, StmtKind::Try(_)));
}

#[test]
fn parses_dual_parameter_effect_catches_with_guards_and_generic_effects() {
    let expression = assignment_expression(
        r#"
        const value = try { run() }
          catch (AskConfirm.confirm(prompt, "extra"), resume) if (prompt == "ok") { resume(true) }
          catch (State<Int>.get(), resume) { resume(0) }
          catch (State.get(), resume) { resume(1) };
        "#,
    );
    let ExprKind::Try(item) = expression.kind else {
        panic!("expected TryExpression");
    };
    assert_eq!(item.catches.len(), 3);
    let first = item.catches[0].effect().expect("effect catch");
    assert_eq!(
        first
            .effect_type
            .name
            .parts
            .last()
            .expect("effect name")
            .name,
        "AskConfirm"
    );
    assert_eq!(first.operation.name, "confirm");
    assert_eq!(first.args.len(), 2);
    assert_eq!(first.resume.name, "resume");
    assert!(item.catches[0].guard.is_some());

    let second = item.catches[1].effect().expect("generic effect catch");
    assert_eq!(
        second
            .effect_type
            .name
            .parts
            .last()
            .expect("effect name")
            .name,
        "State"
    );
    assert_eq!(second.effect_type.type_args.len(), 1);
    assert_eq!(second.operation.name, "get");
    assert!(second.args.is_empty());

    let third = item.catches[2].effect().expect("inferred effect catch");
    assert!(third.effect_type.type_args.is_empty());
    assert_eq!(third.operation.name, "get");
}

#[test]
fn ordinary_pattern_catches_remain_supported() {
    let expression = assignment_expression(
        r#"
        const value = try { run() }
          catch (caught) if (flag) { fallback(caught) }
          catch ((typed: Error)) { recover(typed) }
          catch { report() };
        "#,
    );
    let ExprKind::Try(item) = expression.kind else {
        panic!("expected TryExpression");
    };
    assert_eq!(item.catches.len(), 3);
    assert!(matches!(
        item.catches[0].binding,
        Some(CatchBinding::Pattern(_))
    ));
    assert!(item.catches[0].guard.is_some());
    assert!(matches!(
        item.catches[1].binding,
        Some(CatchBinding::Pattern(_))
    ));
    assert!(item.catches[2].binding.is_none());
}
