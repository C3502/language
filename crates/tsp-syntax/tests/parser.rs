//! Integration tests for the recursive-descent + Pratt parser.
//!
//! The positive cases bind each grammar production to concrete AST shapes,
//! while the negative cases make sure deleted syntax, forbidden trailing
//! commas, non-loop labels, and type-block misuse all report diagnostics
//! without panicking.

use tsp_diagnostics::SourceId;
use tsp_syntax::ast::*;
use tsp_syntax::{parse, parse_declaration, ParseResult};

const SOURCE: SourceId = SourceId(0);

fn parse_raw(source: &str) -> ParseResult {
    parse(SOURCE, source)
}

fn parse_declaration_raw(source: &str) -> ParseResult {
    parse_declaration(SOURCE, source)
}

fn render_messages(result: &ParseResult) -> String {
    result
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_ok(source: &str) -> SourceFile {
    let result = parse_raw(source);
    assert!(
        !result.diagnostics.has_errors(),
        "unexpected diagnostics for {source:?}:\n{}",
        render_messages(&result)
    );
    assert_spans_within(&result.file, source.len());
    result.file
}

fn parse_declaration_ok(source: &str) -> SourceFile {
    let result = parse_declaration_raw(source);
    assert!(
        !result.diagnostics.has_errors(),
        "unexpected diagnostics for {source:?}:\n{}",
        render_messages(&result)
    );
    assert_spans_within(&result.file, source.len());
    result.file
}

fn parse_err(source: &str, needle: &str) -> ParseResult {
    let result = parse_raw(source);
    assert!(
        result.diagnostics.has_errors(),
        "expected diagnostics for {source:?}, but parsing succeeded"
    );
    let messages = render_messages(&result);
    assert!(
        messages.contains(needle),
        "expected a diagnostic containing {needle:?} for {source:?}, got:\n{messages}"
    );
    result
}

fn parse_err_any(source: &str) -> ParseResult {
    let result = parse_raw(source);
    assert!(
        result.diagnostics.has_errors(),
        "expected diagnostics for {source:?}, but parsing succeeded"
    );
    result
}

fn assert_spans_within(file: &SourceFile, len: usize) {
    assert_eq!(file.source, SOURCE);
    assert!(file.span.start <= file.span.end);
    assert!(file.span.end as usize <= len);
    for item in &file.items {
        if let ModuleItem::Statement(statement) = item {
            assert_eq!(statement.span.source, SOURCE);
            assert!(statement.span.start <= statement.span.end);
            assert!(statement.span.end as usize <= len);
        }
    }
}

fn only_statement(source: &str) -> Statement {
    let mut file = parse_ok(source);
    assert_eq!(
        file.items.len(),
        1,
        "expected one statement in {source:?}, got {}",
        file.items.len()
    );
    match file.items.remove(0) {
        ModuleItem::Statement(statement) => statement,
        other => panic!("expected a statement, got {other:?}"),
    }
}

fn only_expr(source: &str) -> Expr {
    let statement = only_statement(source);
    match statement.kind {
        StmtKind::Expr { expr, .. } => expr,
        other => panic!("expected an expression statement, got {other:?}"),
    }
}

fn ident_name(ident: &Ident) -> &str {
    ident.name.as_str()
}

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

// ----------------------------------------------------------------------
// Statements (4.5)
// ----------------------------------------------------------------------

#[test]
fn parses_variable_statements_and_exports() {
    let file = parse_ok(
        r#"
        let simple = 1;
        const typed: Int = 1;
        using resource = open();
        await using asyncResource = open();
        export let exported = 1;
        export await using exportedAsync = open();
        const [a, , b, ...rest] = rows;
        let [, second] = pair;
        "#,
    );
    assert_eq!(file.items.len(), 8);
    match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Variable(variable),
            ..
        }) => {
            assert_eq!(variable.kind, VariableKind::Let);
            assert!(!variable.is_export);
            assert!(!variable.is_await);
            assert!(matches!(variable.pattern, BindingPattern::Ident { .. }));
            assert!(variable.ty.is_none());
            assert!(variable.default.is_some());
        }
        other => panic!("expected variable, got {other:?}"),
    }
    assert!(matches!(
        &file.items[2],
        ModuleItem::Statement(Statement { kind: StmtKind::Variable(v), .. })
            if v.kind == VariableKind::Using
    ));
    assert!(matches!(
        &file.items[3],
        ModuleItem::Statement(Statement { kind: StmtKind::Variable(v), .. })
            if v.kind == VariableKind::Using && v.is_await
    ));
    assert!(matches!(
        &file.items[4],
        ModuleItem::Statement(Statement { kind: StmtKind::Variable(v), .. })
            if v.is_export
    ));
    assert!(matches!(
        &file.items[5],
        ModuleItem::Statement(Statement { kind: StmtKind::Variable(v), .. })
            if v.is_export && v.is_await && v.kind == VariableKind::Using
    ));
    match &file.items[6] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Variable(variable),
            ..
        }) => match &variable.pattern {
            BindingPattern::Array { elements, rest, .. } => {
                assert_eq!(elements.len(), 3);
                assert!(elements[0].is_some());
                assert!(elements[1].is_none());
                assert!(elements[2].is_some());
                assert!(rest.is_some());
            }
            other => panic!("expected array binding pattern, got {other:?}"),
        },
        other => panic!("expected variable item, got {other:?}"),
    }
    match &file.items[7] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Variable(variable),
            ..
        }) => match &variable.pattern {
            BindingPattern::Array { elements, rest, .. } => {
                assert_eq!(elements.len(), 2);
                assert!(elements[0].is_none());
                assert!(elements[1].is_some());
                assert!(rest.is_none());
            }
            other => panic!("expected array binding pattern, got {other:?}"),
        },
        other => panic!("expected variable item, got {other:?}"),
    }
}

#[test]
fn parses_control_flow_statements() {
    let file = parse_ok(
        r#"
        if (a) b(); else { c(); }
        outer: while (true) { break outer; continue outer; }
        inner: do { x--; } while (x > 0);
        for (let i = 0; i < 10; i++) { }
        for (; ; ) { }
        for (k in obj) { }
        for (let j: Int of xs) { }
        for await (const item of stream) { }
        while (flag) x = y;
        do x++; while (x < 10);
        "#,
    );
    assert_eq!(file.items.len(), 10);
    assert!(matches!(
        &file.items[0],
        ModuleItem::Statement(Statement {
            kind: StmtKind::If(IfStmt {
                else_branch: Some(_),
                ..
            }),
            ..
        })
    ));
    match &file.items[1] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::While(WhileStmt {
                label: Some(label), ..
            }),
            ..
        }) => {
            assert_eq!(ident_name(label), "outer");
        }
        other => panic!("expected labeled while, got {other:?}"),
    }
    match &file.items[2] {
        ModuleItem::Statement(Statement {
            kind:
                StmtKind::DoWhile(DoWhileStmt {
                    label: Some(label), ..
                }),
            ..
        }) => {
            assert_eq!(ident_name(label), "inner");
        }
        other => panic!("expected labeled do-while, got {other:?}"),
    }
    assert!(matches!(
        &file.items[3],
        ModuleItem::Statement(Statement {
            kind: StmtKind::For(ForStmt { init: Some(_), .. }),
            ..
        })
    ));
    assert!(matches!(
        &file.items[4],
        ModuleItem::Statement(Statement {
            kind: StmtKind::For(ForStmt {
                init: None,
                condition: None,
                update: None,
                ..
            }),
            ..
        })
    ));
    assert!(matches!(
        &file.items[5],
        ModuleItem::Statement(Statement {
            kind: StmtKind::ForIn(_),
            ..
        })
    ));
    assert!(matches!(
        &file.items[6],
        ModuleItem::Statement(Statement {
            kind: StmtKind::ForOf(ForOfStmt {
                is_await: false,
                ..
            }),
            ..
        })
    ));
    assert!(matches!(
        &file.items[7],
        ModuleItem::Statement(Statement {
            kind: StmtKind::ForOf(ForOfStmt { is_await: true, .. }),
            ..
        })
    ));
}

#[test]
fn parses_try_catch_finally() {
    let file = parse_ok(
        r#"
        try { a(); } catch (e) { b(); } catch { c(); } catch (err) if (retry) { d(); } finally { e(); }
        try { a(); } finally { b(); }
        "#,
    );
    assert_eq!(file.items.len(), 2);
    match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Try(TryStmt {
                catches, finally, ..
            }),
            ..
        }) => {
            assert_eq!(catches.len(), 3);
            assert!(catches[0].pattern.is_some());
            assert!(catches[0].guard.is_none());
            assert!(catches[1].pattern.is_none());
            assert!(catches[2].pattern.is_some());
            assert!(catches[2].guard.is_some());
            assert!(finally.is_some());
        }
        other => panic!("expected try statement, got {other:?}"),
    }
    assert!(matches!(
        &file.items[1],
        ModuleItem::Statement(Statement { kind: StmtKind::Try(TryStmt { catches, finally: Some(_), .. }), .. })
            if catches.is_empty()
    ));
}

#[test]
fn parses_return_break_continue_and_asi() {
    let file = parse_ok(
        r#"
        function f(x: Int): Int {
          if (x > 0) return
          x
          return x
        }
        loop: while (true) {
          break
          continue loop
        }
        "#,
    );
    let function = match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(decl),
            ..
        }) => match decl.as_ref() {
            Declaration::Function(function) => function,
            other => panic!("expected function, got {other:?}"),
        },
        other => panic!("expected function item, got {other:?}"),
    };
    let body = function.body.as_ref().expect("body");
    assert!(matches!(body.statements[0].kind, StmtKind::If(_)));
    match &body.statements[0].kind {
        StmtKind::If(if_stmt) => match &if_stmt.then_branch.kind {
            StmtKind::Return(ReturnStmt { value: None, .. }) => {}
            other => panic!("expected ASI return, got {other:?}"),
        },
        _ => unreachable!(),
    }
    assert!(matches!(body.statements[1].kind, StmtKind::Expr { .. }));
    assert!(matches!(
        body.statements[2].kind,
        StmtKind::Return(ReturnStmt {
            value: Some(ReturnValue::Expr(_)),
            ..
        })
    ));

    match &file.items[1] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::While(while_stmt),
            ..
        }) => {
            assert!(matches!(while_stmt.body.kind, StmtKind::Block(_)));
            match &while_stmt.body.kind {
                StmtKind::Block(block) => match &block.statements[0].kind {
                    StmtKind::Break(BreakStmt { label: None, .. }) => {}
                    other => panic!("expected label-less break after newline, got {other:?}"),
                },
                _ => unreachable!(),
            }
        }
        other => panic!("expected while, got {other:?}"),
    }
}

#[test]
fn parses_type_statements_at_statement_level() {
    let file = parse_ok(
        r#"
        type Local = Int;
        export type Exported<T> = Array<T>;
        "#,
    );
    assert_eq!(file.items.len(), 2);
    assert!(matches!(
        &file.items[0],
        ModuleItem::Statement(Statement {
            kind: StmtKind::TypeAlias(TypeAliasStmt {
                is_export: false,
                ..
            }),
            ..
        })
    ));
    assert!(matches!(
        &file.items[1],
        ModuleItem::Statement(Statement {
            kind: StmtKind::TypeAlias(TypeAliasStmt {
                is_export: true,
                ..
            }),
            ..
        })
    ));
}

// ----------------------------------------------------------------------
// Expressions and Pratt precedence (4.6)
// ----------------------------------------------------------------------

fn binary(expr: &Expr) -> (&BinaryOp, &Expr, &Expr) {
    match &expr.kind {
        ExprKind::Binary { op, left, right } => (op, left, right),
        other => panic!("expected binary expression, got {other:?}"),
    }
}

#[test]
fn pratt_precedence_and_associativity() {
    let expr = only_expr("a + b * c;");
    let (op, left, right) = binary(&expr);
    assert_eq!(*op, BinaryOp::Add);
    assert!(matches!(&left.kind, ExprKind::Ident(ident) if ident.name == "a"));
    let (op, _, _) = binary(right);
    assert_eq!(*op, BinaryOp::Multiply);

    let expr = only_expr("a ** b ** c;");
    let (op, left, right) = binary(&expr);
    assert_eq!(*op, BinaryOp::Exponent);
    assert!(matches!(&left.kind, ExprKind::Ident(_)));
    assert!(matches!(
        &right.kind,
        ExprKind::Binary {
            op: BinaryOp::Exponent,
            ..
        }
    ));

    let expr = only_expr("a - b - c;");
    let (op, left, _) = binary(&expr);
    assert_eq!(*op, BinaryOp::Subtract);
    assert!(matches!(
        &left.kind,
        ExprKind::Binary {
            op: BinaryOp::Subtract,
            ..
        }
    ));

    let expr = only_expr("a = b = c;");
    match &expr.kind {
        ExprKind::Assign {
            op: AssignOp::Assign,
            left,
            right,
        } => {
            assert!(matches!(&left.kind, ExprKind::Ident(_)));
            assert!(matches!(
                &right.kind,
                ExprKind::Assign {
                    op: AssignOp::Assign,
                    ..
                }
            ));
        }
        other => panic!("expected assignment, got {other:?}"),
    }

    let expr = only_expr("a ? b : c ? d : e;");
    match &expr.kind {
        ExprKind::Conditional {
            then_branch,
            else_branch,
            ..
        } => {
            assert!(matches!(&then_branch.kind, ExprKind::Ident(_)));
            assert!(matches!(&else_branch.kind, ExprKind::Conditional { .. }));
        }
        other => panic!("expected conditional, got {other:?}"),
    }

    // Precedence layers: ?? < || < && < | < ^ < & < equality < relational
    // < shift < additive < multiplicative < **.
    let expr = only_expr("a || b ?? c;");
    let (op, left, _) = binary(&expr);
    assert_eq!(*op, BinaryOp::NullishCoalescing);
    assert!(matches!(
        &left.kind,
        ExprKind::Binary {
            op: BinaryOp::LogicalOr,
            ..
        }
    ));

    let expr = only_expr("a ?? b || c;");
    let (op, _, right) = binary(&expr);
    assert_eq!(*op, BinaryOp::NullishCoalescing);
    assert!(matches!(
        &right.kind,
        ExprKind::Binary {
            op: BinaryOp::LogicalOr,
            ..
        }
    ));

    let expr = only_expr("a + b < c * d;");
    let (op, left, right) = binary(&expr);
    assert_eq!(*op, BinaryOp::LessThan);
    assert!(matches!(
        &left.kind,
        ExprKind::Binary {
            op: BinaryOp::Add,
            ..
        }
    ));
    assert!(matches!(
        &right.kind,
        ExprKind::Binary {
            op: BinaryOp::Multiply,
            ..
        }
    ));

    let expr = only_expr("a << b + c;");
    let (op, _, right) = binary(&expr);
    assert_eq!(*op, BinaryOp::ShiftLeft);
    assert!(matches!(
        &right.kind,
        ExprKind::Binary {
            op: BinaryOp::Add,
            ..
        }
    ));

    let expr = only_expr("a & b == c;");
    let (op, _, right) = binary(&expr);
    assert_eq!(*op, BinaryOp::BitwiseAnd);
    assert!(matches!(
        &right.kind,
        ExprKind::Binary {
            op: BinaryOp::Equal,
            ..
        }
    ));
}

#[test]
fn parses_relational_instanceof_and_as() {
    let expr = only_expr("a instanceof T;");
    match &expr.kind {
        ExprKind::InstanceOf { expr, ty } => {
            assert!(matches!(&expr.kind, ExprKind::Ident(_)));
            assert!(matches!(&ty.kind, TypeKind::Reference(_)));
        }
        other => panic!("expected instanceof, got {other:?}"),
    }

    let expr = only_expr("a + b as Array<Int>;");
    match &expr.kind {
        ExprKind::As { expr, ty } => {
            assert!(matches!(
                &expr.kind,
                ExprKind::Binary {
                    op: BinaryOp::Add,
                    ..
                }
            ));
            match &ty.kind {
                TypeKind::Reference(reference) => {
                    assert_eq!(ident_name(&reference.name.parts[0]), "Array");
                    assert_eq!(reference.type_args.len(), 1);
                }
                other => panic!("expected type reference, got {other:?}"),
            }
        }
        other => panic!("expected as expression, got {other:?}"),
    }

    let expr = only_expr("a as T as U;");
    assert!(matches!(&expr.kind, ExprKind::As { .. }));

    // A tighter binary operator directly after `as Type` is not part of the
    // relational grammar layer and must be rejected instead of silently
    // re-associating.
    parse_err("a as T + b;", "expected `;`");
}

#[test]
fn parses_unary_prefix_and_postfix() {
    let expr = only_expr("-!~+a;");
    let mut current = &expr;
    for _ in 0..4 {
        match &current.kind {
            ExprKind::Unary { operand, .. } => current = operand,
            other => panic!("expected unary, got {other:?}"),
        }
    }
    assert!(matches!(current.kind, ExprKind::Ident(_)));
    assert!(matches!(
        only_expr("++a;").kind,
        ExprKind::Update {
            prefix: true,
            op: UpdateOp::Increment,
            ..
        }
    ));
    assert!(matches!(
        only_expr("a--;").kind,
        ExprKind::Update {
            prefix: false,
            op: UpdateOp::Decrement,
            ..
        }
    ));
    assert!(matches!(
        only_expr("await a + b;").kind,
        ExprKind::Binary {
            op: BinaryOp::Add,
            ..
        }
    ));

    // A newline before `++` prevents the postfix form and starts a new
    // statement instead.
    let top_level = parse_ok("a\n++b");
    assert_eq!(top_level.items.len(), 2);

    let file = parse_ok("{ a\n++b }");
    match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Block(block),
            ..
        }) => {
            assert_eq!(block.statements.len(), 2);
            assert!(matches!(block.statements[0].kind, StmtKind::Expr { .. }));
            assert!(matches!(
                block.statements[1].kind,
                StmtKind::Expr {
                    expr: Expr {
                        kind: ExprKind::Update { prefix: true, .. },
                        ..
                    },
                    ..
                }
            ));
        }
        other => panic!("expected block, got {other:?}"),
    }
}

#[test]
fn parses_postfix_calls_members_and_closures() {
    let expr = only_expr("foo(1) { bar() }");
    match &expr.kind {
        ExprKind::Call {
            args,
            trailing_closure: Some(closure),
            ..
        } => {
            assert_eq!(args.len(), 1);
            assert_eq!(closure.statements.len(), 1);
        }
        other => panic!("expected call with trailing closure, got {other:?}"),
    }

    let expr = only_expr("Column { Text(\"hi\") }.padding(8);");
    match &expr.kind {
        ExprKind::Call { callee, args, .. } => {
            assert_eq!(args.len(), 1);
            match &callee.kind {
                ExprKind::Member {
                    object,
                    property,
                    optional: false,
                } => {
                    assert_eq!(ident_name(property), "padding");
                    assert!(matches!(
                        &object.kind,
                        ExprKind::Call {
                            trailing_closure: Some(_),
                            ..
                        }
                    ));
                }
                other => panic!("expected member call, got {other:?}"),
            }
        }
        other => panic!("expected call, got {other:?}"),
    }

    let expr = only_expr("foo<Int>(1) { }");
    match &expr.kind {
        ExprKind::Call {
            type_args,
            args,
            trailing_closure: Some(_),
            ..
        } => {
            assert_eq!(type_args.len(), 1);
            assert_eq!(args.len(), 1);
        }
        other => panic!("expected generic call, got {other:?}"),
    }

    let expr = only_expr("foo<Int> { }");
    assert!(matches!(
        &expr.kind,
        ExprKind::Call { type_args, args, trailing_closure: Some(_), .. }
            if type_args.len() == 1 && args.is_empty()
    ));

    // A newline before `{` prevents a trailing closure; the block becomes its
    // own statement.
    let file = parse_ok("foo(1)\n{ bar() }");
    assert_eq!(file.items.len(), 2);
    assert!(matches!(
        &file.items[0],
        ModuleItem::Statement(Statement {
            kind: StmtKind::Expr {
                expr: Expr {
                    kind: ExprKind::Call {
                        trailing_closure: None,
                        ..
                    },
                    ..
                },
                ..
            },
            ..
        })
    ));
    assert!(matches!(
        &file.items[1],
        ModuleItem::Statement(Statement {
            kind: StmtKind::Block(_),
            ..
        })
    ));

    let expr = only_expr("a?.b?.[c]?.<Int>(1);");
    match &expr.kind {
        ExprKind::Call {
            callee,
            is_optional,
            type_args,
            ..
        } => {
            assert!(is_optional);
            assert_eq!(type_args.len(), 1);
            match &callee.kind {
                ExprKind::Index { optional: true, .. } => {}
                other => panic!("expected optional index, got {other:?}"),
            }
        }
        other => panic!("expected optional call, got {other:?}"),
    }

    // `<` after an identifier is a comparison unless generic type arguments
    // are followed by a call/template/closure.
    let expr = only_expr("a < b > c;");
    let (op, left, _) = binary(&expr);
    assert_eq!(*op, BinaryOp::GreaterThan);
    assert!(matches!(
        &left.kind,
        ExprKind::Binary {
            op: BinaryOp::LessThan,
            ..
        }
    ));

    let expr = only_expr("new Foo<Int>(1) { init() };");
    match &expr.kind {
        ExprKind::Call {
            is_new,
            type_args,
            args,
            trailing_closure: Some(_),
            ..
        } => {
            assert!(is_new);
            assert_eq!(type_args.len(), 1);
            assert_eq!(args.len(), 1);
        }
        other => panic!("expected new expression, got {other:?}"),
    }
    assert!(matches!(
        only_expr("new Foo;").kind,
        ExprKind::Call { is_new: true, args, .. } if args.is_empty()
    ));
}

#[test]
fn parses_literals_arrays_regex_and_templates() {
    let expr = only_expr("[1, , 3, ...rest];");
    match &expr.kind {
        ExprKind::Array(elements) => {
            assert_eq!(elements.len(), 4);
            assert!(elements[0].is_some());
            assert!(elements[1].is_none());
            assert!(elements[2].is_some());
            assert!(elements[3]
                .as_ref()
                .is_some_and(|element| element.is_spread));
        }
        other => panic!("expected array literal, got {other:?}"),
    }

    let file = parse_ok(
        r#"
        let pattern = /ab+c/gi;
        let className = /[/]/;
        let divided = a / b / c;
        a /= 2;
        "#,
    );
    match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Variable(v),
            ..
        }) => match &v.default.as_ref().expect("default").kind {
            ExprKind::Literal(Literal {
                kind: LiteralKind::RegExp { pattern, flags },
                ..
            }) => {
                assert_eq!(pattern, "ab+c");
                assert_eq!(flags, "gi");
            }
            other => panic!("expected regex literal, got {other:?}"),
        },
        other => panic!("expected variable, got {other:?}"),
    }
    match &file.items[1] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Variable(v),
            ..
        }) => {
            assert!(matches!(
                &v.default.as_ref().expect("default").kind,
                ExprKind::Literal(Literal {
                    kind: LiteralKind::RegExp { .. },
                    ..
                })
            ));
        }
        other => panic!("expected variable, got {other:?}"),
    }
    match &file.items[2] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Variable(v),
            ..
        }) => {
            let expr = v.default.as_ref().expect("default");
            let (op, left, _) = binary(expr);
            assert_eq!(*op, BinaryOp::Divide);
            assert!(matches!(
                &left.kind,
                ExprKind::Binary {
                    op: BinaryOp::Divide,
                    ..
                }
            ));
        }
        other => panic!("expected variable, got {other:?}"),
    }
    assert!(matches!(
        &file.items[3],
        ModuleItem::Statement(Statement {
            kind: StmtKind::Expr {
                expr: Expr {
                    kind: ExprKind::Assign {
                        op: AssignOp::DivideAssign,
                        ..
                    },
                    ..
                },
                ..
            },
            ..
        })
    ));

    let template = only_expr("`a${1}b${2}c`;");
    match &template.kind {
        ExprKind::Template(template) => {
            assert!(template.tag.is_none());
            assert_eq!(template.parts.len(), 5);
            assert!(matches!(template.parts[1], TemplatePart::Interpolation(_)));
        }
        other => panic!("expected template, got {other:?}"),
    }

    let template = only_expr("tag<Int>`hello ${name} world`;");
    match &template.kind {
        ExprKind::Template(template) => {
            assert!(template.tag.is_some());
            assert_eq!(template.type_args.len(), 1);
            assert_eq!(template.parts.len(), 3);
            match &template.parts[1] {
                TemplatePart::Interpolation(interpolation) => {
                    assert!(!interpolation.is_spread);
                    assert!(matches!(interpolation.expr.kind, ExprKind::Ident(_)));
                }
                other => panic!("expected interpolation, got {other:?}"),
            }
        }
        other => panic!("expected tagged template, got {other:?}"),
    }

    // Literals of every kind.
    for (source, expected_kind) in [
        ("0x2a;", "int"),
        ("1.5e3;", "float"),
        ("\"text\";", "string"),
        ("true;", "bool"),
        ("null;", "null"),
        ("undefined;", "undefined"),
    ] {
        let expr = only_expr(source);
        match (&expr.kind, expected_kind) {
            (
                ExprKind::Literal(Literal {
                    kind: LiteralKind::Int(_),
                    ..
                }),
                "int",
            ) => {}
            (
                ExprKind::Literal(Literal {
                    kind: LiteralKind::Float(_),
                    ..
                }),
                "float",
            ) => {}
            (
                ExprKind::Literal(Literal {
                    kind: LiteralKind::String(_),
                    ..
                }),
                "string",
            ) => {}
            (
                ExprKind::Literal(Literal {
                    kind: LiteralKind::Boolean(_),
                    ..
                }),
                "bool",
            ) => {}
            (
                ExprKind::Literal(Literal {
                    kind: LiteralKind::Null,
                    ..
                }),
                "null",
            ) => {}
            (
                ExprKind::Literal(Literal {
                    kind: LiteralKind::Undefined,
                    ..
                }),
                "undefined",
            ) => {}
            other => panic!("unexpected literal {other:?} for {expected_kind}"),
        }
    }
}

#[test]
fn parses_arrow_functions_and_generators() {
    let arrow = only_expr("x => x + 1;");
    match &arrow.kind {
        ExprKind::ArrowFunction(arrow) => {
            assert!(!arrow.is_async);
            assert!(matches!(arrow.params, ArrowFnParams::Ident(_)));
            assert!(matches!(arrow.body, ArrowBody::Expr(_)));
        }
        other => panic!("expected arrow, got {other:?}"),
    }

    let arrow = only_expr("async x => await x;");
    match &arrow.kind {
        ExprKind::ArrowFunction(arrow) => {
            assert!(arrow.is_async);
            assert!(matches!(arrow.body, ArrowBody::Expr(_)));
        }
        other => panic!("expected async arrow, got {other:?}"),
    }

    let arrow = only_expr("(x: Int, y: Int): Int => x + y;");
    match &arrow.kind {
        ExprKind::ArrowFunction(arrow) => {
            assert!(arrow.return_type.is_some());
            match &arrow.params {
                ArrowFnParams::List { params, .. } => assert_eq!(params.len(), 2),
                other => panic!("expected parameter list, got {other:?}"),
            }
        }
        other => panic!("expected arrow, got {other:?}"),
    }

    let arrow = only_expr("<T>(x: T) => x;");
    match &arrow.kind {
        ExprKind::ArrowFunction(arrow) => match &arrow.params {
            ArrowFnParams::List { type_params, .. } => assert_eq!(type_params.len(), 1),
            other => panic!("expected parameter list, got {other:?}"),
        },
        other => panic!("expected arrow, got {other:?}"),
    }

    let arrow = only_expr("x => { return x; };");
    assert!(matches!(
        &arrow.kind,
        ExprKind::ArrowFunction(ArrowFnExpr {
            body: ArrowBody::Block(_),
            ..
        })
    ));

    let generator = only_expr("async function* <T>(x: T): T { yield x; };");
    match &generator.kind {
        ExprKind::GeneratorFunction(generator) => {
            assert!(generator.is_async);
            assert_eq!(generator.type_params.len(), 1);
            assert!(generator.return_type.is_some());
        }
        other => panic!("expected generator function expression, got {other:?}"),
    }

    // Newline between parameters and `=>` is rejected by the
    // `[no LineTerminator here]` rule.
    parse_err_any("let f = (x)\n=> x;");
}

#[test]
fn parses_match_expressions_and_patterns() {
    let file = parse_ok(
        r#"
        let out = match (value) {
          0 => "zero",
          -1 => "minus one",
          1 if (flag) => "one",
          _ => { let x = value; x },
          (n: Int) => n,
          (let m: Int) => m,
          (1 || 2) => "or",
          ((x: Int) || (x: String)) => "typed or",
          [a, , ...rest] => "array",
          Color.Red => "enum constant",
          Result.Ok(v) => v,
          Ok(v) => v,
          NaN => 0,
          Infinity => 1,
          -Infinity => 2,
          "text" => 3,
          true => 4,
          null => 5,
          undefined => 6,
          Named => 7
        };
        "#,
    );
    let variable = match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Variable(variable),
            ..
        }) => variable,
        other => panic!("expected variable, got {other:?}"),
    };
    let expr = variable.default.as_ref().expect("default");
    let match_expr = match &expr.kind {
        ExprKind::Match(match_expr) => match_expr,
        other => panic!("expected match expression, got {other:?}"),
    };
    assert_eq!(match_expr.arms.len(), 20);
    assert!(match_expr.arms[2].guard.is_some());
    assert!(matches!(match_expr.arms[3].body, MatchArmBody::Block(_)));
    assert!(matches!(
        match_expr.arms[0].pattern.kind,
        PatternKind::Literal(_)
    ));
    assert!(matches!(
        match_expr.arms[1].pattern.kind,
        PatternKind::Literal(_)
    ));
    assert!(matches!(
        &match_expr.arms[4].pattern.kind,
        PatternKind::Type { is_mutable: false, name, .. } if ident_name(name) == "n"
    ));
    assert!(matches!(
        &match_expr.arms[5].pattern.kind,
        PatternKind::Type { is_mutable: true, name, .. } if ident_name(name) == "m"
    ));
    assert!(matches!(
        &match_expr.arms[6].pattern.kind,
        PatternKind::Or(elements) if elements.len() == 2
    ));
    assert!(matches!(
        &match_expr.arms[7].pattern.kind,
        PatternKind::Or(elements) if elements.len() == 2
    ));
    match &match_expr.arms[8].pattern.kind {
        PatternKind::Array { elements, rest } => {
            assert_eq!(elements.len(), 2);
            assert!(elements[0].is_some());
            assert!(elements[1].is_none());
            assert!(rest.is_some());
        }
        other => panic!("expected array pattern, got {other:?}"),
    }
    match &match_expr.arms[9].pattern.kind {
        PatternKind::Enum { path, args } => {
            assert_eq!(path.parts.len(), 2);
            assert!(args.is_none());
        }
        other => panic!("expected enum pattern, got {other:?}"),
    }
    match &match_expr.arms[10].pattern.kind {
        PatternKind::Enum { path, args } => {
            assert_eq!(path.parts.len(), 2);
            assert_eq!(args.as_ref().map(Vec::len), Some(1));
        }
        other => panic!("expected tagged enum pattern, got {other:?}"),
    }
    match &match_expr.arms[11].pattern.kind {
        PatternKind::Enum { path, args } => {
            assert_eq!(path.parts.len(), 1);
            assert_eq!(args.as_ref().map(Vec::len), Some(1));
        }
        other => panic!("expected tagged enum pattern, got {other:?}"),
    }
    assert!(matches!(
        match_expr.arms[12].pattern.kind,
        PatternKind::FloatConstant(FloatConstant::NaN)
    ));
    assert!(matches!(
        match_expr.arms[13].pattern.kind,
        PatternKind::FloatConstant(FloatConstant::Infinity)
    ));
    assert!(matches!(
        match_expr.arms[14].pattern.kind,
        PatternKind::FloatConstant(FloatConstant::NegInfinity)
    ));
    assert!(matches!(
        match_expr.arms[15].pattern.kind,
        PatternKind::Literal(_)
    ));
    assert!(matches!(
        match_expr.arms[16].pattern.kind,
        PatternKind::Literal(_)
    ));
    assert!(matches!(
        match_expr.arms[17].pattern.kind,
        PatternKind::Literal(_)
    ));
    assert!(matches!(
        match_expr.arms[18].pattern.kind,
        PatternKind::Literal(_)
    ));
    assert!(matches!(
        match_expr.arms[19].pattern.kind,
        PatternKind::Ident {
            is_mutable: false,
            ..
        }
    ));
}

#[test]
fn recovers_enum_pattern_after_bare_dot_without_cascading_parser_errors() {
    let file = parse_ok(
        r#"
        let out = match (value) {
          ArchitectureTarget. => "target",
          _ => "other"
        };
        "#,
    );
    let statement = match &file.items[0] {
        ModuleItem::Statement(statement) => statement,
        other => panic!("expected statement, got {other:?}"),
    };
    let StmtKind::Variable(variable) = &statement.kind else {
        panic!("expected variable statement");
    };
    let Some(expr) = variable.default.as_ref() else {
        panic!("expected match initializer");
    };
    let ExprKind::Match(match_expr) = &expr.kind else {
        panic!("expected match initializer");
    };
    let PatternKind::Enum { path, args } = &match_expr.arms[0].pattern.kind else {
        panic!("expected enum pattern");
    };
    assert!(args.is_none());
    assert_eq!(path.parts.len(), 2);
    assert!(path.parts[1].name.is_empty());
    assert!(path.parts[1].span.is_empty());
}

#[test]
fn parses_import_expression_and_quote() {
    let expr = only_expr("import(\"./module\");");
    assert!(matches!(
        expr.kind,
        ExprKind::Import(ref source) if source == "\"./module\""
    ));
    parse_ok("namespace N { import(\"./module\"); }");

    let expr = only_expr(
        r#"
        quote {
          let x = 1;
          if (x) { foo(); }
          ${name}
          ${...rest}
        }
        "#,
    );
    match &expr.kind {
        ExprKind::Quote(quote) => {
            let raw_count = quote
                .parts
                .iter()
                .filter(|part| matches!(part, QuotePart::Raw(_)))
                .count();
            let interpolations: Vec<_> = quote
                .parts
                .iter()
                .filter_map(|part| match part {
                    QuotePart::Interpolation(interpolation) => Some(interpolation),
                    QuotePart::Raw(_) => None,
                })
                .collect();
            assert!(raw_count >= 1);
            assert_eq!(interpolations.len(), 2);
            assert!(!interpolations[0].is_spread);
            assert!(matches!(interpolations[0].expr.kind, ExprKind::Ident(_)));
            assert!(interpolations[1].is_spread);
            assert!(matches!(interpolations[1].expr.kind, ExprKind::Ident(_)));
        }
        other => panic!("expected quote expression, got {other:?}"),
    }
}

#[test]
fn parses_match_expression_with_only_wildcard_and_empty_arms() {
    let expr = only_expr("match (x) { };");
    match &expr.kind {
        ExprKind::Match(match_expr) => assert!(match_expr.arms.is_empty()),
        other => panic!("expected match, got {other:?}"),
    }
    let expr = only_expr("match (x) { _ => 1 };");
    assert!(matches!(
        &expr.kind,
        ExprKind::Match(MatchExpr { arms, .. })
            if arms.len() == 1 && matches!(arms[0].pattern.kind, PatternKind::Wildcard)
    ));
}

// ----------------------------------------------------------------------
// Types (4.7)
// ----------------------------------------------------------------------

fn only_type(source: &str) -> TypeNode {
    let statement = only_statement(source);
    match statement.kind {
        StmtKind::TypeAlias(alias) => alias.ty,
        other => panic!("expected type alias, got {other:?}"),
    }
}

fn paren_type(node: &TypeNode) -> &TypeNode {
    match &node.kind {
        TypeKind::Paren(inner) => inner,
        other => panic!("expected parenthesized type, got {other:?}"),
    }
}

#[test]
fn parses_type_precedence_and_operators() {
    let ty = only_type("type T = A[] & B[K] | C extends D ? E : F;");
    match &ty.kind {
        TypeKind::Conditional {
            check,
            extends,
            true_type,
            false_type,
        } => {
            assert!(matches!(check.kind, TypeKind::Union(_)));
            assert!(matches!(extends.kind, TypeKind::Reference(_)));
            assert!(matches!(true_type.kind, TypeKind::Reference(_)));
            assert!(matches!(false_type.kind, TypeKind::Reference(_)));
        }
        other => panic!("expected conditional type, got {other:?}"),
    }

    let ty = only_type("type T = | A | B;");
    assert!(matches!(&ty.kind, TypeKind::Union(members) if members.len() == 2));

    let ty = only_type("type T = & A & B;");
    assert!(matches!(&ty.kind, TypeKind::Intersection(members) if members.len() == 2));

    let ty = only_type("type T = readonly [Int, String];");
    match &ty.kind {
        TypeKind::Readonly(inner) => assert!(matches!(inner.kind, TypeKind::Tuple(_))),
        other => panic!("expected readonly type, got {other:?}"),
    }

    let ty = only_type("type T = readonly Array<Int>[];");
    match &ty.kind {
        TypeKind::Readonly(inner) => assert!(matches!(inner.kind, TypeKind::Array(_))),
        other => panic!("expected readonly array, got {other:?}"),
    }

    let ty = only_type("type T = Array<Int>[];");
    match &ty.kind {
        TypeKind::Array(element) => match &element.kind {
            TypeKind::Reference(reference) => {
                assert_eq!(ident_name(&reference.name.parts[0]), "Array");
                assert_eq!(reference.type_args.len(), 1);
            }
            other => panic!("expected reference, got {other:?}"),
        },
        other => panic!("expected array type, got {other:?}"),
    }

    let ty = only_type("type T = B[K];");
    match &ty.kind {
        TypeKind::IndexedAccess { object, index } => {
            assert!(matches!(object.kind, TypeKind::Reference(_)));
            assert!(matches!(index.kind, TypeKind::Reference(_)));
        }
        other => panic!("expected indexed access, got {other:?}"),
    }

    let ty = only_type("type T = (A | B)[];");
    assert!(matches!(&ty.kind, TypeKind::Array(inner) if matches!(inner.kind, TypeKind::Paren(_))));
    let ty = only_type("type T = (A);");
    assert!(matches!(paren_type(&ty).kind, TypeKind::Reference(_)));

    let ty = only_type("type T = infer U extends Base;");
    match &ty.kind {
        TypeKind::Infer { name, constraint } => {
            assert_eq!(ident_name(name), "U");
            assert!(constraint.is_some());
        }
        other => panic!("expected infer type, got {other:?}"),
    }

    let ty = only_type("type T = typeof Foo.Bar;");
    match &ty.kind {
        TypeKind::TypeQuery(TypeQuery::QualifiedName(name)) => assert_eq!(name.parts.len(), 2),
        other => panic!("expected type query, got {other:?}"),
    }
    let ty = only_type("type T = typeof import(\"./m\");");
    assert!(matches!(
        &ty.kind,
        TypeKind::TypeQuery(TypeQuery::Import(source)) if source == "\"./m\""
    ));
}

#[test]
fn parses_tuple_literal_and_keyword_types() {
    let ty = only_type("type T = [Int, label: String, ...rest: Bool[]];");
    match &ty.kind {
        TypeKind::Tuple(elements) => {
            assert_eq!(elements.len(), 3);
            assert!(!elements[0].is_rest);
            assert!(elements[0].label.is_none());
            assert_eq!(
                ident_name(elements[1].label.as_ref().expect("label")),
                "label"
            );
            assert!(elements[2].is_rest);
            assert_eq!(
                ident_name(elements[2].label.as_ref().expect("label")),
                "rest"
            );
        }
        other => panic!("expected tuple type, got {other:?}"),
    }

    let ty = only_type(
        "type T = -1 | 1.5 | \"s\" | true | false | null | undefined | unknown | never | void | this;",
    );
    match &ty.kind {
        TypeKind::Union(members) => {
            assert_eq!(members.len(), 11);
            assert!(matches!(
                members[0].kind,
                TypeKind::Literal(LiteralType::Int { negative: true, .. })
            ));
            assert!(matches!(
                members[1].kind,
                TypeKind::Literal(LiteralType::Float { .. })
            ));
            assert!(matches!(
                members[2].kind,
                TypeKind::Literal(LiteralType::String { .. })
            ));
            assert!(matches!(
                members[3].kind,
                TypeKind::Literal(LiteralType::Boolean { value: true, .. })
            ));
            assert!(matches!(
                members[4].kind,
                TypeKind::Literal(LiteralType::Boolean { value: false, .. })
            ));
            assert!(matches!(
                members[5].kind,
                TypeKind::Literal(LiteralType::Null(_))
            ));
            assert!(matches!(
                members[6].kind,
                TypeKind::Literal(LiteralType::Undefined(_))
            ));
            assert!(matches!(
                members[7].kind,
                TypeKind::Keyword(KeywordType::Unknown)
            ));
            assert!(matches!(
                members[8].kind,
                TypeKind::Keyword(KeywordType::Never)
            ));
            assert!(matches!(
                members[9].kind,
                TypeKind::Keyword(KeywordType::Void)
            ));
            assert!(matches!(
                members[10].kind,
                TypeKind::Keyword(KeywordType::This)
            ));
        }
        other => panic!("expected union type, got {other:?}"),
    }
}

#[test]
fn parses_nested_generics_and_gt_splitting() {
    let ty = only_type("type T = Array<Array<Array<Int>>>;");
    let mut current = &ty;
    for _ in 0..3 {
        current = match &current.kind {
            TypeKind::Reference(reference) => {
                assert_eq!(reference.type_args.len(), 1);
                &reference.type_args[0]
            }
            other => panic!("expected nested reference, got {other:?}"),
        };
    }
    assert!(matches!(
        &current.kind,
        TypeKind::Reference(reference) if ident_name(&reference.name.parts[0]) == "Int"
    ));

    let ty = only_type("type T = Map<String, Array<Map<Int, Array<Bool>>>>;");
    match &ty.kind {
        TypeKind::Reference(reference) => assert_eq!(reference.type_args.len(), 2),
        other => panic!("expected reference, got {other:?}"),
    }

    let expr = only_expr("f<Array<Array<Int>>>(x);");
    match &expr.kind {
        ExprKind::Call { type_args, .. } => assert_eq!(type_args.len(), 1),
        other => panic!("expected generic call, got {other:?}"),
    }

    let file = parse_ok(
        "function f(x: Array<Array<Map<String, Array<Int>>>>): Result<Array<Int>, Error> { }",
    );
    assert_eq!(file.items.len(), 1);
}

#[test]
fn parses_type_match_and_type_match_blocks() {
    let ty = only_type(
        r#"
        type T = match (Input) {
          Array<infer U> => {
            type Elem = U;
            return Elem;
            yield U;
            U
          },
          _ => never
        };
        "#,
    );
    match &ty.kind {
        TypeKind::Match(type_match) => {
            assert_eq!(type_match.arms.len(), 2);
            match &type_match.arms[0].body {
                TypeMatchArmBody::Block(block) => {
                    assert_eq!(block.items.len(), 3);
                    assert!(matches!(block.items[0], TypeMatchBlockItem::TypeAlias(_)));
                    assert!(matches!(block.items[1], TypeMatchBlockItem::Return(_)));
                    assert!(matches!(block.items[2], TypeMatchBlockItem::Yield { .. }));
                    assert!(block.tail.is_some());
                }
                other => panic!("expected type match block, got {other:?}"),
            }
            assert!(matches!(
                type_match.arms[1].pattern,
                TypeMatchPattern::Wildcard(_)
            ));
        }
        other => panic!("expected type match, got {other:?}"),
    }

    let ty = only_type("type T = match (Input) { _ => match (Input) { _ => Int } };");
    match &ty.kind {
        TypeKind::Match(type_match) => match &type_match.arms[0].body {
            TypeMatchArmBody::Type(inner) => assert!(matches!(inner.kind, TypeKind::Match(_))),
            other => panic!("expected nested type match, got {other:?}"),
        },
        other => panic!("expected type match, got {other:?}"),
    }
}

#[test]
fn parses_type_block_forms() {
    let file = parse_ok(
        r#"
        type Calc<T>: T {
          type Alias = T[0];
          return Alias;
          match (T) {
            Array<infer U> => U,
            _ => never
          }
        }
        "#,
    );
    match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(decl),
            ..
        }) => match decl.as_ref() {
            Declaration::TypeBlock(declaration) => {
                assert_eq!(declaration.block.items.len(), 3);
                match &declaration.block.items[1] {
                    TypeBlockItem::Return(ret) => {
                        assert!(matches!(ret.value, Some(ReturnValue::Type(_))))
                    }
                    other => panic!("expected type return, got {other:?}"),
                }
            }
            other => panic!("expected type block, got {other:?}"),
        },
        other => panic!("expected type block item, got {other:?}"),
    }
}

// ----------------------------------------------------------------------
// Patterns (4.8)
// ----------------------------------------------------------------------

#[test]
fn parses_type_patterns_in_let_and_parameters() {
    let file = parse_ok(
        r#"
        function f(@inject public readonly x?: Int, ...rest: String[]): Unit { }
        let g = (x: Int): Int => x;
        "#,
    );
    match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(decl),
            ..
        }) => match decl.as_ref() {
            Declaration::Function(function) => {
                let params = &function.params;
                assert_eq!(params.len(), 2);
                assert_eq!(params[0].annotations.len(), 1);
                assert_eq!(params[0].access, Some(AccessModifier::Public));
                assert!(params[0].is_readonly);
                assert!(params[0].is_optional);
                assert!(params[1].is_rest);
            }
            other => panic!("expected function, got {other:?}"),
        },
        other => panic!("expected function item, got {other:?}"),
    }
}

#[test]
fn parses_array_binding_and_catch_patterns() {
    let file = parse_ok(
        r#"
        try { a(); } catch ([code, , ...rest]) { }
        try { a(); } catch ((e: Error)) { }
        "#,
    );
    assert_eq!(file.items.len(), 2);
    match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Try(try_stmt),
            ..
        }) => {
            match try_stmt.catches[0]
                .pattern
                .as_ref()
                .expect("pattern")
                .kind
                .clone()
            {
                PatternKind::Array { elements, rest } => {
                    assert_eq!(elements.len(), 2);
                    assert!(elements[1].is_none());
                    assert!(rest.is_some());
                }
                other => panic!("expected array pattern, got {other:?}"),
            }
        }
        other => panic!("expected try, got {other:?}"),
    }
    match &file.items[1] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Try(try_stmt),
            ..
        }) => {
            assert!(matches!(
                try_stmt.catches[0].pattern.as_ref().expect("pattern").kind,
                PatternKind::Type { .. }
            ));
        }
        other => panic!("expected try, got {other:?}"),
    }
}

// ----------------------------------------------------------------------
// Negative cases: deleted syntax, forbidden commas, invalid placements
// ----------------------------------------------------------------------

#[test]
fn rejects_trailing_commas_everywhere() {
    let cases = [
        "f(1,);",
        "function f(a: Int,) { }",
        "let a = [1,];",
        "type T = [Int,];",
        "type T = Map<Int,>;",
        "function f<T,>() { }",
        "enum E { A, }",
        "enum E { A(Int,), }",
        "import { A, } from \"x\";",
        "export { A, } from \"x\";",
        "let [a,] = xs;",
        "match (x) { [a,] => 1 };",
        "match (x) { 1 => 2, };",
        "let f = (a: Int,) => a;",
        "type T = match (X) { X => Y, };",
    ];
    for source in cases {
        parse_err(source, "trailing comma is not allowed");
    }
}

#[test]
fn rejects_deleted_and_invalid_syntax() {
    parse_err("var x = 1;", "`var` declarations were removed");
    parse_err("switch (x) { case 1: }", "`switch` statements were removed");
    parse_err("case 1:", "`case` clauses");
    parse_err("let x = { a: 1 };", "object literals were removed");
    parse_err(
        "L: if (x) { }",
        "labels are only allowed before loop statements",
    );
    parse_err("delete obj.x;", "`delete` operator was removed");
    parse_err(
        "let x = in y;",
        "the `in` operator is only valid in a `for...in` statement",
    );
    parse_err("let x = a!;", "postfix `!` was removed");
    parse_err("let x = void 0;", "the `void` operator was removed");
    parse_err(
        "let f = function () { };",
        "anonymous `function` expressions were removed",
    );
    parse_err("let C = class { };", "class expressions are not supported");
    parse_err(
        "type T { if (x) { } }",
        "`if`/`else` statements are not allowed in a type block",
    );
    parse_err("type T { { } }", "nested type blocks are not allowed");
    parse_err(
        "type T { export type X = Int; }",
        "`export` is not allowed inside a type block",
    );
    parse_err(
        "enum E { A, B(x: Int) }",
        "cannot mix constant and tagged enum members",
    );
    parse_err(
        "enum E { A(x: Int), B }",
        "cannot mix constant and tagged enum members",
    );
    parse_err(
        "export declare class X { }",
        "`declare` is only allowed before `global`",
    );
    parse_err(
        "declare class X { }",
        "`declare` is only allowed before `global`",
    );
    parse_err(
        "function f(...rest?: Int[]) { }",
        "rest parameter cannot be optional",
    );
    parse_err(
        "function f(...rest: Int[] = []) { }",
        "rest parameter cannot be optional or have a default value",
    );
    parse_err("using [a] = x;", "`using` does not support destructuring");
    parse_err(
        "type T = readonly Int;",
        "`readonly` type modifier must be applied to an array or tuple type",
    );
    parse_err(
        "interface I { default x: Int; }",
        "`default` is only allowed on interface methods and accessors",
    );
    parse_err(
        "@ann class C { @ann static { } }",
        "static blocks cannot carry annotations",
    );
    parse_err(
        "class C { static constructor() { } }",
        "class constructors cannot be static, abstract, or readonly",
    );
}

#[test]
fn rejects_try_without_catch_or_finally() {
    parse_err(
        "try { a(); }",
        "`try` requires at least one `catch` or `finally` clause",
    );
}

#[test]
fn rejects_malformed_generics_and_types_without_panicking() {
    let cases = [
        "type T = Array<>;",
        "let x = f<>(1);",
        "type T = Map<Int, String;",
        "type T = [Int, String;",
        "type T = A extends B;",
        "type T = Array<Int>>;",
        "match (x) { ( || ) => 1 };",
        "quote { ${ } };",
    ];
    for source in cases {
        let _ = parse_err_any(source);
    }
}

#[test]
fn rejects_default_on_non_method_interface_members() {
    parse_err(
        "interface I { default new(): I; }",
        "`default` is only allowed on interface methods and accessors",
    );
    parse_err(
        "interface I { default readonly x: Int; }",
        "`default` is only allowed on interface methods and accessors",
    );
}

// ----------------------------------------------------------------------
// Explicit-semicolon tail markers and `using` loop targets (P1-1, P0-3)
// ----------------------------------------------------------------------

fn expr_statement_has_semicolon(statement: &Statement) -> bool {
    match &statement.kind {
        StmtKind::Expr { has_semicolon, .. } => *has_semicolon,
        other => panic!("expected an expression statement, got {other:?}"),
    }
}

fn block_semicolon_flags(statement: &Statement) -> Vec<bool> {
    match &statement.kind {
        StmtKind::Block(block) => block
            .statements
            .iter()
            .map(expr_statement_has_semicolon)
            .collect(),
        other => panic!("expected a block statement, got {other:?}"),
    }
}

#[test]
fn records_explicit_semicolons_on_expression_statements() {
    assert!(expr_statement_has_semicolon(&only_statement("1;")));
    assert!(expr_statement_has_semicolon(&only_statement(
        "1; // trailing"
    )));
    assert!(!expr_statement_has_semicolon(&only_statement("1")));
    assert!(!expr_statement_has_semicolon(&only_statement("1\n")));

    assert_eq!(block_semicolon_flags(&only_statement("{ 1; }")), [true]);
    assert_eq!(block_semicolon_flags(&only_statement("{ 1 }")), [false]);
    assert_eq!(block_semicolon_flags(&only_statement("{ 1\n }")), [false]);
    // U+2028 (line separator) is trivia that forces ASI, not an explicit `;`.
    assert_eq!(
        block_semicolon_flags(&only_statement("{ 1\u{2028}2 }")),
        [false, false]
    );
    assert_eq!(
        block_semicolon_flags(&only_statement("{ 1\u{00A0}; 2 }")),
        [true, false]
    );
}

fn for_variable_target(source: &str) -> VariableDeclaration {
    match only_statement(source).kind {
        StmtKind::For(for_stmt) => match for_stmt.init.expect("for initializer").as_ref() {
            ForTarget::Variable(declaration) => declaration.clone(),
            other => panic!("expected a variable initializer, got {other:?}"),
        },
        other => panic!("expected a for statement, got {other:?}"),
    }
}

fn for_of_variable_target(source: &str) -> (bool, VariableDeclaration) {
    match only_statement(source).kind {
        StmtKind::ForOf(for_of) => match for_of.target.as_ref() {
            ForTarget::Variable(declaration) => (for_of.is_await, declaration.clone()),
            other => panic!("expected a variable target, got {other:?}"),
        },
        other => panic!("expected a for...of statement, got {other:?}"),
    }
}

#[test]
fn records_using_and_await_using_on_loop_declarations() {
    let classic = for_variable_target("for (using resource = open(); false; ) { }");
    assert_eq!(classic.kind, VariableKind::Using);
    assert!(!classic.is_await);

    let classic_await = for_variable_target("for (await using resource = open(); false; ) { }");
    assert_eq!(classic_await.kind, VariableKind::Using);
    assert!(classic_await.is_await);

    let (loop_await, target) = for_of_variable_target("for (using item of items) { }");
    assert!(!loop_await);
    assert_eq!(target.kind, VariableKind::Using);
    assert!(!target.is_await);

    let (loop_await, target) = for_of_variable_target("for (await using item of items) { }");
    assert!(!loop_await);
    assert_eq!(target.kind, VariableKind::Using);
    assert!(target.is_await);

    let (loop_await, target) = for_of_variable_target("for await (using item of items) { }");
    assert!(loop_await);
    assert_eq!(target.kind, VariableKind::Using);
    assert!(!target.is_await);

    let (loop_await, target) = for_of_variable_target("for await (await using item of items) { }");
    assert!(loop_await);
    assert_eq!(target.kind, VariableKind::Using);
    assert!(target.is_await);

    parse_err(
        "for (using key in object) { }",
        "`using` declarations are only allowed in `for...of`",
    );
}

#[test]
fn rejects_loop_declaration_initializers_in_for_in_and_for_of() {
    for (source, needle) in [
        (
            "for (const x = items of items) { }",
            "`for...of` declarations cannot have an initializer",
        ),
        (
            "for (let x: Int = 1 of items) { }",
            "`for...of` declarations cannot have an initializer",
        ),
        (
            "for (using resource = open() of items) { }",
            "`for...of` declarations cannot have an initializer",
        ),
        (
            "for (const key = \"a\" in object) { }",
            "`for...in` declarations cannot have an initializer",
        ),
        (
            "for (let key: String = \"a\" in object) { }",
            "`for...in` declarations cannot have an initializer",
        ),
    ] {
        let result = parse_err(source, needle);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref() == Some("E1100")),
            "expected an E1100 diagnostic for {source:?}, got: {:?}",
            result
                .diagnostics
                .iter()
                .map(|diagnostic| diagnostic.code.clone())
                .collect::<Vec<_>>()
        );
    }

    parse_ok("for (const x of items) { }");
    parse_ok("for (const key in object) { }");
    parse_ok("for (let index: Int = 0; index < 3; index++) { }");
}

// ----------------------------------------------------------------------
// Modifier validation, declaration files, and nesting depth
// ----------------------------------------------------------------------

fn assert_all_codes_e1xxx(result: &ParseResult, context: &str) {
    let diagnostics: Vec<_> = result.diagnostics.iter().collect();
    assert!(
        !diagnostics.is_empty(),
        "expected diagnostics for {context}"
    );
    for diagnostic in diagnostics {
        let code = diagnostic
            .code
            .as_deref()
            .unwrap_or_else(|| panic!("missing code for {context}: {diagnostic:?}"));
        assert!(
            code.starts_with("E1"),
            "expected E1xxx code for {context}, got {code}"
        );
    }
}

#[test]
fn rejects_readonly_get_and_set_accessors() {
    let getter = parse_err(
        "class C { readonly get x(): Int { return 1; } }",
        "class accessors cannot be readonly",
    );
    assert!(getter
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some("E1101")));

    let setter = parse_err(
        "class C { readonly set x(value: Int) { } }",
        "class accessors cannot be readonly",
    );
    assert!(setter
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some("E1101")));
}

#[test]
fn interface_default_requires_declaration_file() {
    for source in [
        "interface I { default m(): Int; }",
        "interface I { default get x(): Int; }",
        "interface I { default set x(value: Int); }",
        "interface I { default m(): Int { return 1; } }",
    ] {
        let result = parse_raw(source);
        let diagnostics: Vec<_> = result.diagnostics.iter().collect();
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref() == Some("E1102")
                    && diagnostic.message.contains("declaration")),
            "expected E1102 for {source:?}, got {diagnostics:?}"
        );
    }

    for source in [
        "interface I { default m(): Int; }",
        "interface I { default get x(): Int; }",
        "interface I { default set x(value: Int); }",
        "interface I { default m(): Int { return 1; } }",
    ] {
        let result = parse_declaration_raw(source);
        assert!(
            !result.diagnostics.has_errors(),
            "declaration file should accept {source:?}: {}",
            render_messages(&result)
        );
    }
}

#[test]
fn normal_source_interface_default_implied_by_body() {
    let file = parse_ok(
        r#"
interface I {
  withBody(): Int { return 1; }
  withoutBody(): Int;
  get value(): Int { return 1; }
  get abstractValue(): Int;
}
"#,
    );
    let ModuleItem::Statement(Statement {
        kind: StmtKind::Decl(declaration),
        ..
    }) = &file.items[0]
    else {
        panic!("expected interface declaration");
    };
    let Declaration::Interface(interface) = declaration.as_ref() else {
        panic!("expected interface declaration");
    };
    let defaults: Vec<bool> = interface
        .members
        .iter()
        .map(|member| match member {
            InterfaceMember::Method { is_default, .. }
            | InterfaceMember::Getter { is_default, .. }
            | InterfaceMember::Setter { is_default, .. } => *is_default,
            _ => panic!("unexpected interface member"),
        })
        .collect();
    assert_eq!(defaults, vec![true, false, true, false]);
}

#[test]
fn deeply_nested_parenthesized_expressions_report_depth_limit() {
    let depth = 500;
    let source = format!("let x = {}1{};", "(".repeat(depth), ")".repeat(depth));
    let result = parse_raw(&source);
    let diagnostics: Vec<_> = result.diagnostics.iter().collect();
    assert_eq!(
        diagnostics.len(),
        1,
        "expected a single nesting diagnostic, got {diagnostics:?}"
    );
    assert_eq!(diagnostics[0].code.as_deref(), Some("E1103"));
    assert!(diagnostics[0].message.contains("nesting depth"));

    let deeper = format!("let x = {}1{};", "(".repeat(5_000), ")".repeat(5_000));
    let result = parse_raw(&deeper);
    assert_eq!(
        result
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code.as_deref() == Some("E1103"))
            .count(),
        1
    );
}

#[test]
fn deeply_nested_unary_expressions_report_depth_limit() {
    let source = format!("let x = {}1;", "!".repeat(5_000));
    let result = parse_raw(&source);
    assert!(result
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some("E1103")));
}

#[test]
fn deeply_nested_types_report_depth_limit() {
    let source = format!("let x: {}Int{};", "(".repeat(5_000), ")".repeat(5_000));
    let result = parse_raw(&source);
    assert!(result
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some("E1103")));
}

#[test]
fn deeply_nested_blocks_report_depth_limit() {
    let source = format!("{}{}", "{".repeat(5_000), "}".repeat(5_000));
    let result = parse_raw(&source);
    assert!(result
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some("E1103")));
}

#[test]
fn deeply_nested_patterns_report_depth_limit() {
    let source = format!(
        "match (x) {{ {}1{} => 1 }};",
        "[".repeat(5_000),
        "]".repeat(5_000)
    );
    let result = parse_raw(&source);
    assert!(result
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some("E1103")));
}

#[test]
fn every_parser_diagnostic_carries_an_e1xxx_code() {
    let cases = [
        "let x = ;",
        "class C { readonly get x(): Int { return 1; } }",
        "interface I { default m(): Int; }",
        "interface I { default x: Int; }",
        "type T = Array<>;",
        "let x = { a: 1 };",
        "let x = 1 +;",
        "function f( { }",
        "import { from;",
        "let x = /bad;",
        "let x = 1 2;",
        "if (x) {",
    ];
    for case in cases {
        let result = parse_raw(case);
        assert_all_codes_e1xxx(&result, case);
    }
}

#[test]
fn parenthesized_arrows_do_not_commit_outer_parameter_speculation() {
    for source in [
        "(() => 41)",
        "((x: Int) => x)",
        "((x) => x)",
        "((x => x))",
        "(async () => 42)",
    ] {
        let mut expr = only_expr(source);
        let ExprKind::Paren(inner) = expr.kind else {
            panic!("expected outer parentheses: {source}")
        };
        expr = *inner;
        while let ExprKind::Paren(inner) = expr.kind {
            expr = *inner;
        }
        assert!(matches!(expr.kind, ExprKind::ArrowFunction(_)), "{source}");
    }
    for source in [
        "(() => 42)()",
        "((x: Int) => x + 1)(41)",
        "((a: Int, b: Int): Int => a + b)(1, 2)",
        "(async () => 42)()",
    ] {
        let ExprKind::Call { callee, .. } = only_expr(source).kind else {
            panic!("expected call: {source}")
        };
        assert!(
            matches!(callee.kind, ExprKind::Paren(inner) if matches!(inner.kind, ExprKind::ArrowFunction(_))),
            "{source}"
        );
    }
    for source in ["(1 + 2)", "((1))"] {
        assert!(
            matches!(only_expr(source).kind, ExprKind::Paren(_)),
            "{source}"
        );
    }
    parse_err_any("(x: Int) =>");
    parse_err_any("(a, b)");
}
