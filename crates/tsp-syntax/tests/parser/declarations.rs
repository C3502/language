use super::common::*;

// ----------------------------------------------------------------------
// Module items and declarations (4.2 - 4.4)
// ----------------------------------------------------------------------

#[test]
fn parses_imports_and_exports() {
    let file = parse_ok(
        r#"
        import "side-effect";
        import type { A, B as C } from "./a";
        import D, * as ns from "./d";
        import E, { F } from "./e";
        @ann import { G } from "./g";
        export { A, B as C };
        export { D } from "./d";
        export * from "./all";
        export * as everything from "./everything";
        export type { T } from "./t";
        @ann export { X } from "./x";
        "#,
    );
    assert_eq!(file.items.len(), 11);

    match &file.items[0] {
        ModuleItem::Import(import) => {
            assert_eq!(import.source, "\"side-effect\"");
            assert!(import.clause.is_none());
            assert!(!import.is_type_only);
        }
        other => panic!("expected import, got {other:?}"),
    }
    match &file.items[1] {
        ModuleItem::Import(import) => {
            assert!(import.is_type_only);
            let clause = import.clause.as_ref().expect("clause");
            let named = clause.named.as_ref().expect("named imports");
            assert_eq!(named.len(), 2);
            assert_eq!(ident_name(&named[0].name), "A");
            assert_eq!(ident_name(&named[1].name), "B");
            assert_eq!(ident_name(named[1].alias.as_ref().expect("alias")), "C");
            assert_eq!(import.source, "\"./a\"");
        }
        other => panic!("expected import, got {other:?}"),
    }
    match &file.items[2] {
        ModuleItem::Import(import) => {
            let clause = import.clause.as_ref().expect("clause");
            assert_eq!(ident_name(clause.default.as_ref().expect("default")), "D");
            assert_eq!(
                ident_name(clause.namespace.as_ref().expect("namespace")),
                "ns"
            );
        }
        other => panic!("expected import, got {other:?}"),
    }
    match &file.items[3] {
        ModuleItem::Import(import) => {
            let clause = import.clause.as_ref().expect("clause");
            assert!(clause.default.is_some());
            assert_eq!(clause.named.as_ref().expect("named").len(), 1);
        }
        other => panic!("expected import, got {other:?}"),
    }
    match &file.items[4] {
        ModuleItem::Import(import) => assert_eq!(import.annotations.len(), 1),
        other => panic!("expected import, got {other:?}"),
    }
    assert!(matches!(
        &file.items[5],
        ModuleItem::Export(ExportDeclaration {
            kind: ExportKind::Named(specifiers, None),
            ..
        }) if specifiers.len() == 2
    ));
    assert!(matches!(
        &file.items[6],
        ModuleItem::Export(ExportDeclaration {
            kind: ExportKind::Named(_, Some(source)),
            ..
        }) if source == "\"./d\""
    ));
    assert!(matches!(
        &file.items[7],
        ModuleItem::Export(ExportDeclaration {
            kind: ExportKind::All(None, _),
            ..
        })
    ));
    assert!(matches!(
        &file.items[8],
        ModuleItem::Export(ExportDeclaration {
            kind: ExportKind::All(Some(alias), _),
            ..
        }) if ident_name(alias) == "everything"
    ));
    assert!(matches!(
        &file.items[9],
        ModuleItem::Export(ExportDeclaration {
            is_type_only: true,
            kind: ExportKind::Named(_, Some(_)),
            ..
        })
    ));
    assert!(matches!(
        &file.items[10],
        ModuleItem::Export(ExportDeclaration { annotations, .. }) if annotations.len() == 1
    ));
}

#[test]
fn parses_class_declaration_and_members() {
    let file = parse_ok(
        r#"
        @tracked
        export abstract class Container<T extends Base = Base> extends BaseClass<T> implements A, B<T> {
          public static readonly count?: Int = 0;
          private abstract flag: Bool;
          constructor(public readonly name: String, @inject private value?: T, ...rest: Int[]) { }
          get size(): Int { return 0; }
          set size(value: Int) { }
          static { let x = 1; }
          @memo async *items<U>(first?: U): Generator<U> { yield first; }
          method(a: Int = 1): Unit { }
          abstract pure(): Int;
          get computed(): Int;
          async run(): Task<void> { }
          *stream(): Iterator<Int> { }
        }
        "#,
    );
    let declaration = match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(declaration),
            ..
        }) => declaration.as_ref(),
        other => panic!("expected class declaration, got {other:?}"),
    };
    let class = match declaration {
        Declaration::Class(class) => class,
        other => panic!("expected class, got {other:?}"),
    };
    assert_eq!(class.annotations.len(), 1);
    assert_eq!(class.export, ExportModifier::Export);
    assert!(class.is_abstract);
    assert_eq!(ident_name(class.name.as_ref().expect("name")), "Container");
    assert_eq!(class.type_params.len(), 1);
    assert!(class.type_params[0].constraint.is_some());
    assert!(class.type_params[0].default.is_some());
    assert!(class.extends.is_some());
    assert_eq!(class.implements.len(), 2);
    assert_eq!(class.members.len(), 12);

    assert!(matches!(
        &class.members[0],
        ClassMember::Field {
            access: Some(AccessModifier::Public),
            is_static: true,
            is_abstract: false,
            is_readonly: true,
            is_optional: true,
            ty: Some(_),
            default: Some(_),
            ..
        }
    ));
    assert!(matches!(
        &class.members[1],
        ClassMember::Field {
            access: Some(AccessModifier::Private),
            is_abstract: true,
            ..
        }
    ));
    match &class.members[2] {
        ClassMember::Constructor {
            access,
            params,
            body,
            ..
        } => {
            assert!(access.is_none());
            assert!(body.is_some());
            assert_eq!(params.len(), 3);
            assert_eq!(params[0].access, Some(AccessModifier::Public));
            assert!(params[0].is_readonly);
            assert_eq!(params[1].annotations.len(), 1);
            assert_eq!(params[1].access, Some(AccessModifier::Private));
            assert!(params[1].is_optional);
            assert!(params[2].is_rest);
        }
        other => panic!("expected constructor, got {other:?}"),
    }
    assert!(matches!(
        &class.members[3],
        ClassMember::Getter { name, return_type: Some(_), body: Some(_), .. }
            if ident_name(name) == "size"
    ));
    assert!(matches!(
        &class.members[4],
        ClassMember::Setter { name, param, body: Some(_), .. }
            if ident_name(name) == "size" && !param.is_rest
    ));
    assert!(matches!(&class.members[5], ClassMember::StaticBlock { .. }));
    match &class.members[6] {
        ClassMember::Method {
            annotations,
            is_async,
            is_generator,
            name,
            type_params,
            params,
            return_type,
            body,
            ..
        } => {
            assert_eq!(annotations.len(), 1);
            assert!(is_async);
            assert!(is_generator);
            assert_eq!(ident_name(name), "items");
            assert_eq!(type_params.len(), 1);
            assert_eq!(params.len(), 1);
            assert!(params[0].is_optional);
            assert!(return_type.is_some());
            assert!(body.is_some());
        }
        other => panic!("expected method, got {other:?}"),
    }
    assert!(matches!(
        &class.members[7],
        ClassMember::Method { name, .. } if ident_name(name) == "method"
    ));
    assert!(matches!(
        &class.members[8],
        ClassMember::Method {
            is_abstract: true,
            body: None,
            ..
        }
    ));
    assert!(matches!(
        &class.members[9],
        ClassMember::Getter { body: None, .. }
    ));
    assert!(matches!(
        &class.members[10],
        ClassMember::Method { is_async: true, .. }
    ));
    assert!(matches!(
        &class.members[11],
        ClassMember::Method { is_generator: true, name, .. }
            if ident_name(name) == "stream"
    ));
}

#[test]
fn parses_interface_declaration_and_members() {
    let file = parse_declaration_ok(
        r#"
        export interface Shape<T> extends I1, I2<T> {
          readonly id: String;
          label?: String;
          area(): Float;
          default scaled(k: Float): Float { return 0.0; }
          get center(): Point;
          default get origin(): Point { return this; }
          set center(value: Point);
          default set target(value: Point);
          <U>(x: U): U;
          new <U>(x: U): Shape<U>;
        }
        "#,
    );
    let declaration = match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(declaration),
            ..
        }) => declaration.as_ref(),
        other => panic!("expected interface, got {other:?}"),
    };
    let interface = match declaration {
        Declaration::Interface(interface) => interface,
        other => panic!("expected interface, got {other:?}"),
    };
    assert!(interface.is_export);
    assert_eq!(ident_name(&interface.name), "Shape");
    assert_eq!(interface.type_params.len(), 1);
    assert_eq!(interface.extends.len(), 2);
    assert_eq!(interface.members.len(), 10);
    assert!(matches!(
        &interface.members[0],
        InterfaceMember::Field { is_readonly: true, name, .. } if ident_name(name) == "id"
    ));
    assert!(matches!(
        &interface.members[1],
        InterfaceMember::Field {
            is_readonly: false,
            is_optional: true,
            ..
        }
    ));
    assert!(matches!(
        &interface.members[2],
        InterfaceMember::Method { body: None, .. }
    ));
    assert!(matches!(
        &interface.members[3],
        InterfaceMember::Method {
            is_default: true,
            body: Some(_),
            ..
        }
    ));
    assert!(matches!(
        &interface.members[4],
        InterfaceMember::Getter {
            body: None,
            is_default: false,
            ..
        }
    ));
    assert!(matches!(
        &interface.members[5],
        InterfaceMember::Getter {
            body: Some(_),
            is_default: true,
            ..
        }
    ));
    assert!(matches!(
        &interface.members[6],
        InterfaceMember::Setter {
            body: None,
            is_default: false,
            ..
        }
    ));
    assert!(matches!(
        &interface.members[7],
        InterfaceMember::Setter {
            body: None,
            is_default: true,
            ..
        }
    ));
    assert!(matches!(
        &interface.members[8],
        InterfaceMember::CallSignature { .. }
    ));
    assert!(matches!(
        &interface.members[9],
        InterfaceMember::ConstructSignature { .. }
    ));
}
