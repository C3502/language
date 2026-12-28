use super::common::*;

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
