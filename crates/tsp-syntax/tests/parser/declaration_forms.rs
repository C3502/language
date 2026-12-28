use super::common::*;

#[test]
fn parses_reserved_keyword_member_names_and_member_access() {
    let file = parse_declaration_ok(
        r#"
        class C {
          catch(): Int { return 0; }
          finally<U = never>(): Unit { }
          implements: Int = 0;
          extends: Bool = false;
          default(): Int { return 0; }
          readonly implements: Int = 0;
          readonly extends: Int = 0;
          static(): Unit { }
          abstract(): Unit { }
          readonly(): Unit { }
          async(): Unit { }
          get catch(): Int { return 0; }
          set finally(value: Int) { }
          get default(): Int { return 0; }
          static catch(): Int { return 0; }
        }
        interface I {
          catch(): Int;
          finally<U = never>(): Unit;
          implements: Int;
          extends: Bool;
          default(): Int;
          readonly implements: Int;
          readonly extends: Int;
          get catch(): Int;
          set finally(value: Int);
          default catch(): Int;
        }
        const p = promise.catch(fn).finally(done);
        const q = obj?.default?.catch;
        "#,
    );

    let class = match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(declaration),
            ..
        }) => match declaration.as_ref() {
            Declaration::Class(class) => class,
            other => panic!("expected class, got {other:?}"),
        },
        other => panic!("expected class item, got {other:?}"),
    };
    let class_names: Vec<_> = class
        .members
        .iter()
        .map(|member| match member {
            ClassMember::Field { name, .. }
            | ClassMember::Method { name, .. }
            | ClassMember::Getter { name, .. }
            | ClassMember::Setter { name, .. } => ident_name(name),
            other => panic!("unexpected class member {other:?}"),
        })
        .collect();
    assert_eq!(
        class_names,
        [
            "catch",
            "finally",
            "implements",
            "extends",
            "default",
            "implements",
            "extends",
            "static",
            "abstract",
            "readonly",
            "async",
            "catch",
            "finally",
            "default",
            "catch",
        ]
    );
    assert!(matches!(
        &class.members[5],
        ClassMember::Field {
            is_readonly: true,
            name,
            ..
        } if ident_name(name) == "implements"
    ));
    assert!(matches!(
        &class.members[11],
        ClassMember::Getter { name, .. } if ident_name(name) == "catch"
    ));
    assert!(matches!(
        &class.members[12],
        ClassMember::Setter { name, .. } if ident_name(name) == "finally"
    ));

    let interface = match &file.items[1] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(declaration),
            ..
        }) => match declaration.as_ref() {
            Declaration::Interface(interface) => interface,
            other => panic!("expected interface, got {other:?}"),
        },
        other => panic!("expected interface item, got {other:?}"),
    };
    let interface_names: Vec<_> = interface
        .members
        .iter()
        .map(|member| match member {
            InterfaceMember::Field { name, .. }
            | InterfaceMember::Method { name, .. }
            | InterfaceMember::Getter { name, .. }
            | InterfaceMember::Setter { name, .. } => ident_name(name),
            other => panic!("unexpected interface member {other:?}"),
        })
        .collect();
    assert_eq!(
        interface_names,
        [
            "catch",
            "finally",
            "implements",
            "extends",
            "default",
            "implements",
            "extends",
            "catch",
            "finally",
            "catch",
        ]
    );
    assert!(matches!(
        &interface.members[7],
        InterfaceMember::Getter { name, .. } if ident_name(name) == "catch"
    ));
    assert!(matches!(
        &interface.members[8],
        InterfaceMember::Setter { name, .. } if ident_name(name) == "finally"
    ));
    assert!(matches!(
        &interface.members[9],
        InterfaceMember::Method {
            is_default: true,
            name,
            ..
        } if ident_name(name) == "catch"
    ));

    fn collect_member_access(expr: &Expr, out: &mut Vec<(String, bool)>) {
        match &expr.kind {
            ExprKind::Member {
                object,
                property,
                optional,
            } => {
                out.push((ident_name(property).to_string(), *optional));
                collect_member_access(object, out);
            }
            ExprKind::Call { callee, .. } => collect_member_access(callee, out),
            _ => {}
        }
    }

    let mut accessed = Vec::new();
    match &file.items[2] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Variable(variable),
            ..
        }) => collect_member_access(variable.default.as_ref().expect("default"), &mut accessed),
        other => panic!("expected variable item, got {other:?}"),
    }
    assert_eq!(
        accessed,
        [("finally".to_string(), false), ("catch".to_string(), false)]
    );

    accessed.clear();
    match &file.items[3] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Variable(variable),
            ..
        }) => collect_member_access(variable.default.as_ref().expect("default"), &mut accessed),
        other => panic!("expected variable item, got {other:?}"),
    }
    assert_eq!(
        accessed,
        [("catch".to_string(), true), ("default".to_string(), true)]
    );
}

#[test]
fn parses_annotation_constructors_with_empty_or_omitted_bodies() {
    let file = parse_ok(
        r#"
        export annotation Target {
          constructor(target: AnnotationTarget, ...additionalTargets: AnnotationTarget[])
        }
        export annotation Foo {
          constructor(x: Int) {}
        }
        export annotation Empty {}
        "#,
    );
    assert_eq!(file.items.len(), 3);
    for (index, expected_params) in [(0, 2), (1, 1), (2, 0)] {
        match &file.items[index] {
            ModuleItem::Statement(Statement {
                kind: StmtKind::Decl(declaration),
                ..
            }) => match declaration.as_ref() {
                Declaration::Annotation(annotation) => assert_eq!(
                    annotation
                        .constructor_params
                        .as_ref()
                        .map(Vec::len)
                        .unwrap_or(0),
                    expected_params
                ),
                other => panic!("expected annotation, got {other:?}"),
            },
            other => panic!("expected annotation item, got {other:?}"),
        }
    }
    parse_err(
        "annotation Foo { constructor(x: Int) { x; } }",
        "annotation constructor body must be empty",
    );
}

#[test]
fn parses_enums_type_blocks_and_more_declarations() {
    let file = parse_ok(
        r#"
        enum Color { Red, Green = 2, Blue = -3, Name = "x" }
        enum Result<T> { Ok(T), Err(String) }
        enum Empty { }
        export type Depends<T>: T extends String ? A : B {
          type Alias = T[0];
          return Alias;
          match (T) {
            Array<infer U> => U,
            _ => never
          }
        }
        export type Local = Int;
        export default async function* gen<T>(x: T): T { yield x; }
        function later(x: Int): Int;
        export namespace A.B {
          import X from "./x";
          export let y: Int = 1;
          function z() { }
        }
        export annotation Marker {
          constructor(value: String) { }
        }
        export async macro repeat<T>(times: Int = 1): T { return times; }
        declare global {
          let g: Int;
          interface G { }
        }
        "#,
    );
    assert_eq!(file.items.len(), 11);

    match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(decl),
            ..
        }) => match decl.as_ref() {
            Declaration::Enum(declaration) => {
                assert_eq!(ident_name(&declaration.name), "Color");
                match &declaration.body {
                    EnumBody::Constant(members) => {
                        assert_eq!(members.len(), 4);
                        assert_eq!(members[0].value, None);
                        assert_eq!(
                            members[1].value,
                            Some(EnumConstantValue::Int {
                                negative: false,
                                raw: "2".into()
                            })
                        );
                        assert_eq!(
                            members[2].value,
                            Some(EnumConstantValue::Int {
                                negative: true,
                                raw: "3".into()
                            })
                        );
                        assert_eq!(
                            members[3].value,
                            Some(EnumConstantValue::String("\"x\"".into()))
                        );
                    }
                    other => panic!("expected constant enum, got {other:?}"),
                }
            }
            other => panic!("expected enum, got {other:?}"),
        },
        other => panic!("expected enum item, got {other:?}"),
    }
    match &file.items[1] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(decl),
            ..
        }) => match decl.as_ref() {
            Declaration::Enum(declaration) => match &declaration.body {
                EnumBody::Tagged(members) => {
                    assert_eq!(members.len(), 2);
                    assert_eq!(ident_name(&members[0].name), "Ok");
                    assert_eq!(members[0].params.len(), 1);
                    assert_eq!(ident_name(&members[1].name), "Err");
                }
                other => panic!("expected tagged enum, got {other:?}"),
            },
            other => panic!("expected enum, got {other:?}"),
        },
        other => panic!("expected enum item, got {other:?}"),
    }
    match &file.items[2] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(decl),
            ..
        }) => {
            assert!(matches!(
                decl.as_ref(),
                Declaration::Enum(EnumDeclaration { body: EnumBody::Constant(members), .. })
                    if members.is_empty()
            ));
        }
        other => panic!("expected enum item, got {other:?}"),
    }
    match &file.items[3] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(decl),
            ..
        }) => match decl.as_ref() {
            Declaration::TypeBlock(declaration) => {
                assert!(declaration.is_export);
                assert_eq!(ident_name(&declaration.name), "Depends");
                assert!(declaration.ty.is_some());
                assert_eq!(declaration.block.items.len(), 3);
                assert!(matches!(
                    declaration.block.items[0],
                    TypeBlockItem::TypeAlias(_)
                ));
                assert!(matches!(
                    declaration.block.items[1],
                    TypeBlockItem::Return(_)
                ));
                assert!(matches!(
                    declaration.block.items[2],
                    TypeBlockItem::Match(_)
                ));
            }
            other => panic!("expected type block, got {other:?}"),
        },
        other => panic!("expected type block item, got {other:?}"),
    }
    assert!(matches!(
        &file.items[4],
        ModuleItem::Statement(Statement { kind: StmtKind::TypeAlias(alias), .. })
            if alias.is_export && ident_name(&alias.name) == "Local"
    ));
    match &file.items[5] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(decl),
            ..
        }) => match decl.as_ref() {
            Declaration::Function(function) => {
                assert_eq!(function.export, ExportModifier::ExportDefault);
                assert!(function.is_async);
                assert!(function.is_generator);
                assert!(function.name.is_some());
                assert_eq!(function.type_params.len(), 1);
                assert!(function.body.is_some());
            }
            other => panic!("expected function, got {other:?}"),
        },
        other => panic!("expected function item, got {other:?}"),
    }
    assert!(matches!(
        &file.items[6],
        ModuleItem::Statement(Statement { kind: StmtKind::Decl(decl), .. })
            if matches!(decl.as_ref(), Declaration::Function(f) if f.body.is_none())
    ));
    match &file.items[7] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(decl),
            ..
        }) => match decl.as_ref() {
            Declaration::Namespace(namespace) => {
                assert!(namespace.is_export);
                assert_eq!(namespace.name.parts.len(), 2);
                assert_eq!(ident_name(&namespace.name.parts[1]), "B");
                assert_eq!(namespace.items.len(), 3);
                assert!(matches!(namespace.items[0], NamespaceItem::Import(_)));
                assert!(matches!(namespace.items[1], NamespaceItem::Statement(_)));
            }
            other => panic!("expected namespace, got {other:?}"),
        },
        other => panic!("expected namespace item, got {other:?}"),
    }
    match &file.items[8] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(decl),
            ..
        }) => match decl.as_ref() {
            Declaration::Annotation(annotation) => {
                assert!(annotation.is_export);
                assert_eq!(ident_name(&annotation.name), "Marker");
                assert_eq!(
                    annotation.constructor_params.as_ref().map(Vec::len),
                    Some(1)
                );
            }
            other => panic!("expected annotation declaration, got {other:?}"),
        },
        other => panic!("expected annotation item, got {other:?}"),
    }
    match &file.items[9] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(decl),
            ..
        }) => match decl.as_ref() {
            Declaration::Macro(macro_decl) => {
                assert!(macro_decl.is_export);
                assert!(macro_decl.is_async);
                assert_eq!(ident_name(&macro_decl.name), "repeat");
                assert_eq!(macro_decl.type_params.len(), 1);
            }
            other => panic!("expected macro declaration, got {other:?}"),
        },
        other => panic!("expected macro item, got {other:?}"),
    }
    match &file.items[10] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(decl),
            ..
        }) => match decl.as_ref() {
            Declaration::DeclareGlobal(global) => assert_eq!(global.statements.len(), 2),
            other => panic!("expected declare global, got {other:?}"),
        },
        other => panic!("expected declare global item, got {other:?}"),
    }
}

#[test]
fn parses_anonymous_default_function_and_class() {
    let file = parse_ok(
        r#"
        export default class { }
        export default class Named { }
        export default function (x: Int): Int { return x; }
        export default async function* (x: Int) { yield x; }
        export default 1 + 2;
        "#,
    );
    assert_eq!(file.items.len(), 5);
    assert!(matches!(
        &file.items[0],
        ModuleItem::Statement(Statement { kind: StmtKind::Decl(decl), .. })
            if matches!(decl.as_ref(), Declaration::Class(c) if c.export == ExportModifier::ExportDefault && c.name.is_none())
    ));
    assert!(matches!(
        &file.items[1],
        ModuleItem::Statement(Statement { kind: StmtKind::Decl(decl), .. })
            if matches!(decl.as_ref(), Declaration::Class(c) if c.name.is_some())
    ));
    assert!(matches!(
        &file.items[2],
        ModuleItem::Statement(Statement { kind: StmtKind::Decl(decl), .. })
            if matches!(decl.as_ref(), Declaration::Function(f) if f.export == ExportModifier::ExportDefault && f.name.is_none())
    ));
    assert!(matches!(
        &file.items[3],
        ModuleItem::Statement(Statement { kind: StmtKind::Decl(decl), .. })
            if matches!(decl.as_ref(), Declaration::Function(f) if f.is_generator && f.name.is_none())
    ));
    assert!(matches!(&file.items[4], ModuleItem::ExportDefault(_)));
}
