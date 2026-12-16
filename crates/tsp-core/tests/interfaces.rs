use tsp::ast::*;
use tsp::parse;

fn parse_ok(source: &str) -> SourceFile {
    parse(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected source to parse, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    })
}

#[test]
fn parses_all_confirmed_interface_forms() {
    let source_file = parse_ok(
        r#"
interface Callback {
  (a: Number): String
}

interface Callable<P, R> {
  (...args: P): R
}

interface Constructor<T, P extends unknown[] = []> {
  new (...args: P): T
  create(): this
}

interface BoxConstructor {
  new <T>(value: T): Box<T>
}

type Identity<T> {
  return T
}

type Awaited<T> {
  return match (T) {
    Promise<infer V, infer E> => Awaited<V>,
    _ => T,
  }
}

export type Intersection<A, B> = A & B
"#,
    );

    let StatementKind::Interface(callback) = &source_file.statements[0].kind else {
        panic!("expected a callable interface");
    };
    assert!(matches!(
        callback.members[0].kind,
        InterfaceMemberKind::CallSignature(_)
    ));

    let StatementKind::Interface(interface) = &source_file.statements[2].kind else {
        panic!("expected a constructor interface");
    };
    assert!(matches!(
        interface.members[0].kind,
        InterfaceMemberKind::ConstructSignature(_)
    ));
    assert!(matches!(
        interface.members[1].kind,
        InterfaceMemberKind::Method(_)
    ));

    let StatementKind::TypeAlias(identity) = &source_file.statements[4].kind else {
        panic!("expected a type computation declaration");
    };
    let identity_computation = identity.computation().expect("expected a computation");
    assert!(matches!(
        identity_computation.statements.as_slice(),
        [TypeComputationStatement::Return(_)]
    ));

    let StatementKind::TypeAlias(awaited) = &source_file.statements[5].kind else {
        panic!("expected a type computation declaration");
    };
    let awaited_computation = awaited.computation().expect("expected a computation");
    let [TypeComputationStatement::Return(return_type)] = awaited_computation.statements.as_slice()
    else {
        panic!("expected a type return");
    };
    assert!(matches!(return_type.type_node.kind, TypeNodeKind::Match(_)));

    let StatementKind::Export(export) = &source_file.statements[6].kind else {
        panic!("expected an exported intersection type alias");
    };
    let ExportKind::Declaration(declaration) = &export.kind else {
        panic!("expected an exported declaration");
    };
    let StatementKind::TypeAlias(intersection) = &declaration.kind else {
        panic!("expected a type alias");
    };
    assert!(matches!(
        &intersection.alias_type().expect("expected an alias").kind,
        TypeNodeKind::Intersection(parts) if parts.len() == 2
    ));
}

#[test]
fn parses_interface_members_accessors_and_defaults() {
    let source_file = parse_ok(
        r#"
interface Equatable<Operand> {
  readonly value?: Operand

  equals(operand: Operand): Boolean

  notEquals(operand: Operand): Boolean {
    return !this.equals(operand)
  }

  get current(): Operand
  set current(value: Operand)

  optionalMethod?(): void

  callback(@Inject value: Operand): void
}

annotation Inject {}
"#,
    );

    let StatementKind::Interface(interface) = &source_file.statements[0].kind else {
        panic!("expected an interface");
    };
    assert_eq!(interface.members.len(), 7);

    let InterfaceMemberKind::Field(field) = &interface.members[0].kind else {
        panic!("expected a readonly optional field");
    };
    assert!(field.optional);
    assert!(field.modifiers.is_readonly);

    let InterfaceMemberKind::Method(default_method) = &interface.members[2].kind else {
        panic!("expected a default method");
    };
    assert!(default_method.body.is_some());

    assert!(matches!(
        interface.members[3].kind,
        InterfaceMemberKind::Getter(_)
    ));
    assert!(matches!(
        interface.members[4].kind,
        InterfaceMemberKind::Setter(_)
    ));

    let InterfaceMemberKind::Method(callback) = &interface.members[6].kind else {
        panic!("expected an annotated method");
    };
    assert!(interface.members[6].annotations.is_empty());
    assert_eq!(callback.parameters[0].annotations.len(), 1);
}

#[test]
fn parses_interface_generics_constraints_and_multiple_extends() {
    let source_file = parse_ok(
        r#"
interface Combined<A, B, C extends Awaitable<A, Error> = Awaitable<A>> extends A, B {
  value: C
}
"#,
    );

    let StatementKind::Interface(interface) = &source_file.statements[0].kind else {
        panic!("expected an interface");
    };
    assert_eq!(interface.type_parameters.len(), 3);
    assert!(interface.type_parameters[2].default.is_some());
    assert_eq!(interface.extends.len(), 2);
}
