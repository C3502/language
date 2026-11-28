use tsp::ast::*;
use tsp::{parse, resolve};

fn parse_ok(source: &str) -> SourceFile {
    parse(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected source to parse:\n{source}\ndiagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    })
}

fn assert_rejected(source: &str) {
    assert!(
        parse(source).is_err(),
        "expected source to be rejected:\n{source}"
    );
}

fn variable_type(source_file: &SourceFile, index: usize) -> &TypeNode {
    let StatementKind::Variable(variable) = &source_file.statements[index].kind else {
        panic!("expected a variable statement at index {index}");
    };
    variable.declarations[0]
        .type_node
        .as_ref()
        .expect("expected a type annotation")
}

#[test]
fn parses_index_signatures_in_object_interfaces_and_classes() {
    let source_file = parse_ok(
        r#"
const value: { readonly [key: String]: Number; [index: Number]: String } = input
interface MapLike { readonly [key: String]: Number; [index: Number]: String }
class MapLikeClass { readonly [key: String]: Number; [index: Number]: String }
"#,
    );

    let TypeNodeKind::Object(object) = &variable_type(&source_file, 0).kind else {
        panic!("expected an object type");
    };
    let TypeMemberKind::IndexSignature(first) = &object.members[0].kind else {
        panic!("expected the first object index signature");
    };
    assert!(first.readonly);
    assert_eq!(first.parameter_name.name, "key");
    assert!(matches!(
        first.parameter_type.kind,
        TypeNodeKind::Named { .. }
    ));
    let TypeMemberKind::IndexSignature(second) = &object.members[1].kind else {
        panic!("expected the second object index signature");
    };
    assert!(!second.readonly);
    assert_eq!(second.parameter_name.name, "index");

    let StatementKind::Interface(interface) = &source_file.statements[1].kind else {
        panic!("expected an interface declaration");
    };
    let InterfaceMemberKind::IndexSignature(first) = &interface.members[0].kind else {
        panic!("expected the first interface index signature");
    };
    assert!(first.readonly);
    assert_eq!(first.parameter_name.name, "key");
    let InterfaceMemberKind::IndexSignature(second) = &interface.members[1].kind else {
        panic!("expected the second interface index signature");
    };
    assert!(!second.readonly);
    assert_eq!(second.parameter_name.name, "index");

    let StatementKind::Class(class) = &source_file.statements[2].kind else {
        panic!("expected a class declaration");
    };
    let ClassMemberKind::IndexSignature(first) = &class.members[0].kind else {
        panic!("expected the first class index signature");
    };
    assert!(first.readonly);
    assert_eq!(first.parameter_name.name, "key");
    let ClassMemberKind::IndexSignature(second) = &class.members[1].kind else {
        panic!("expected the second class index signature");
    };
    assert!(!second.readonly);
    assert_eq!(second.parameter_name.name, "index");
}

#[test]
fn parses_indexed_access_types_with_array_and_nested_postfixes() {
    let source_file = parse_ok(
        r#"
const name: Person["name"] = input
const item: Box<T>[Key] = input
const list: Box<T>[Key][] = input
const nested: (Box<T>)[Key][Subkey] = input
"#,
    );

    let TypeNodeKind::IndexedAccess {
        object_type,
        index_type,
    } = &variable_type(&source_file, 0).kind
    else {
        panic!("expected a direct indexed access type");
    };
    assert!(matches!(object_type.kind, TypeNodeKind::Named { .. }));
    assert!(matches!(
        index_type.kind,
        TypeNodeKind::Literal(TypeLiteral::String(_))
    ));

    let TypeNodeKind::IndexedAccess {
        object_type,
        index_type,
    } = &variable_type(&source_file, 1).kind
    else {
        panic!("expected an indexed generic type");
    };
    assert!(matches!(
        object_type.kind,
        TypeNodeKind::Named {
            ref arguments, ..
        } if arguments.len() == 1
    ));
    assert!(matches!(index_type.kind, TypeNodeKind::Named { .. }));

    let TypeNodeKind::Array(inner) = &variable_type(&source_file, 2).kind else {
        panic!("expected an array of the indexed access type");
    };
    assert!(matches!(inner.kind, TypeNodeKind::IndexedAccess { .. }));

    let TypeNodeKind::IndexedAccess {
        object_type,
        index_type,
    } = &variable_type(&source_file, 3).kind
    else {
        panic!("expected a nested indexed access type");
    };
    assert!(matches!(
        object_type.kind,
        TypeNodeKind::IndexedAccess { .. }
    ));
    assert!(matches!(index_type.kind, TypeNodeKind::Named { .. }));
}

#[test]
fn parses_mapped_type_key_remapping() {
    let source_file = parse_ok(
        r#"
const getters: { [K in Keys as `get${K}`]: Number } = input
const plain: { readonly [K in Keys]?: Box<K> } = input
"#,
    );

    let TypeNodeKind::Mapped(mapped) = &variable_type(&source_file, 0).kind else {
        panic!("expected a mapped type");
    };
    assert_eq!(mapped.type_parameter.name, "K");
    let Some(name_type) = &mapped.name_type else {
        panic!("expected a remapped key type");
    };
    let TypeNodeKind::TemplateLiteral(template) = &name_type.kind else {
        panic!("expected a template literal key type");
    };
    assert_eq!(template.types.len(), 1);
    assert!(matches!(template.types[0].kind, TypeNodeKind::Named { .. }));

    let TypeNodeKind::Mapped(mapped) = &variable_type(&source_file, 1).kind else {
        panic!("expected a mapped type");
    };
    assert!(mapped.name_type.is_none());
}

#[test]
fn parses_static_blocks_definite_fields_and_override_members() {
    let source_file = parse_ok(
        r#"
function initialize(): void {}
class Base { static { initialize() } }
class C extends Base {
  static { this.initialize(); super.initialize() }
  value!: Number
  override method(): void {}
  override get current(): Number { return 1 }
  override set current(value: Number) {}
  override static count: Number = 0
}
"#,
    );

    let StatementKind::Class(base) = &source_file.statements[1].kind else {
        panic!("expected the base class");
    };
    assert!(matches!(
        base.members[0].kind,
        ClassMemberKind::StaticBlock(_)
    ));

    let StatementKind::Class(class) = &source_file.statements[2].kind else {
        panic!("expected the derived class");
    };
    assert!(matches!(
        class.members[0].kind,
        ClassMemberKind::StaticBlock(_)
    ));
    let ClassMemberKind::Field(field) = &class.members[1].kind else {
        panic!("expected a definite field");
    };
    assert!(field.definite);
    assert!(!field.optional);
    assert!(matches!(
        class.members[2].kind,
        ClassMemberKind::Method(ClassMethodDeclaration {
            modifiers: MemberModifiers {
                is_override: true,
                ..
            },
            ..
        })
    ));
    assert!(matches!(
        class.members[3].kind,
        ClassMemberKind::Getter(ClassAccessorDeclaration {
            modifiers: MemberModifiers {
                is_override: true,
                ..
            },
            ..
        })
    ));
    assert!(matches!(
        class.members[4].kind,
        ClassMemberKind::Setter(ClassAccessorDeclaration {
            modifiers: MemberModifiers {
                is_override: true,
                ..
            },
            ..
        })
    ));
    assert!(matches!(
        class.members[5].kind,
        ClassMemberKind::Field(ClassFieldDeclaration {
            modifiers: MemberModifiers {
                is_override: true,
                is_static: true,
                ..
            },
            ..
        })
    ));
}

#[test]
fn keeps_override_available_as_an_ordinary_member_name() {
    let source_file = parse_ok(
        r#"
class MethodC {
  override(): void {}
}
class GenericMethodC {
  override<T>(value: T): T { return value }
}
class FieldC {
  override: Number = 0
}
class OptionalFieldC {
  override?: String
}
class DefiniteFieldC {
  override!: Boolean
}
class StaticFieldC {
  static override = 1
}
"#,
    );

    let classes = source_file
        .statements
        .iter()
        .map(|statement| {
            let StatementKind::Class(class) = &statement.kind else {
                panic!("expected a class declaration");
            };
            class
        })
        .collect::<Vec<_>>();
    let ClassMemberKind::Method(method) = &classes[0].members[0].kind else {
        panic!("expected a method named override");
    };
    assert!(!method.modifiers.is_override);
    assert_eq!(method.name.as_identifier().unwrap().name, "override");
    let ClassMemberKind::Method(method) = &classes[1].members[0].kind else {
        panic!("expected a generic method named override");
    };
    assert!(!method.modifiers.is_override);
    let ClassMemberKind::Field(field) = &classes[2].members[0].kind else {
        panic!("expected a field named override");
    };
    assert!(!field.modifiers.is_override);
    assert_eq!(field.name.as_identifier().unwrap().name, "override");
    let ClassMemberKind::Field(field) = &classes[3].members[0].kind else {
        panic!("expected an optional field named override");
    };
    assert!(!field.modifiers.is_override);
    let ClassMemberKind::Field(field) = &classes[4].members[0].kind else {
        panic!("expected a definite field named override");
    };
    assert!(!field.modifiers.is_override);
    assert!(field.definite);
    let ClassMemberKind::Field(field) = &classes[5].members[0].kind else {
        panic!("expected a static field named override");
    };
    assert!(!field.modifiers.is_override);
    assert!(field.modifiers.is_static);
}

#[test]
fn validates_structural_baseline_constraints() {
    for source in [
        "class C { static [key: String]: Number }",
        "interface I { static [key: String]: Number }",
        "class C { value?!: Number }",
        "class C { value!: Number = 1 }",
        "abstract class C { abstract value!: Number }",
        "class C { override method(): void {} }",
        "class C { override constructor() {} }",
        "class C { async [key: String]: Number }",
        "const value: { [key?: String]: Number } = input",
    ] {
        assert_rejected(source);
    }
}

#[test]
fn resolves_static_block_contexts() {
    let source_file = parse_ok(
        r#"
function initialize(): void {}
class Base {
  static value: Number = 0
}
class C extends Base {
  static value: Number = 1
  static { initialize(); this.value; super.value }
}
"#,
    );
    let resolution = resolve(&source_file);
    assert!(
        resolution.diagnostics.is_empty(),
        "unexpected diagnostics: {}",
        resolution
            .diagnostics
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ")
    );
}
