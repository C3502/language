// SYNTAX TEST "source.tsp" "TSP v0.1.57 keywords, types, metaprogramming and operators"

  // Keywords and declarations
  annotation Marker {}
//^^^^^^^^^^ storage.type.tsp
//           ^^^^^^ entity.name.type.tsp
  macro Build(declaration: ClassDeclaration): ClassDeclaration {
//^^^^^ storage.type.function.tsp
//      ^^^^^ entity.name.function.tsp
//                                            ^^^^^^^^^^^^^^^^ support.type.primitive.tsp
  namespace Models {
//^^^^^^^^^ storage.type.tsp
//          ^^^^^^ entity.name.type.tsp
  interface Entity<T> extends Base<T> {
//^^^^^^^^^ storage.type.tsp
//          ^^^^^^ entity.name.type.tsp
//                    ^^^^^^^ storage.modifier.tsp
//                            ^^^^ entity.name.type.tsp
  enum Result<T, E> { Some(value: T), None() }
//^^^^ storage.type.tsp
//     ^^^^^^ entity.name.type.tsp
//                    ^^^^ entity.name.type.tsp
//                         ^^^^^ variable.other.readwrite.tsp
//                                ^ entity.name.type.tsp
  type Pair<T> = [first: T, second: T]
//^^^^ storage.type.type.tsp
//     ^^^^ entity.name.type.tsp
  declare global { interface Number { isEven(): Boolean { return this % 2 == 0 } } }
//^^^^^^^ storage.modifier.tsp
//        ^^^^^^ keyword.other.tsp
//                                                        ^^^^^^ keyword.control.tsp
//                                              ^^^^^^^ entity.name.type.tsp
//                                                               ^^^^ variable.language.tsp
  class User implements Entity<User> {
//^^^^^ storage.type.tsp
//      ^^^^ entity.name.type.tsp
//           ^^^^^^^^^^ storage.modifier.tsp
//                      ^^^^^^ entity.name.type.tsp
  using resource = open()
//^^^^^ storage.type.variable.tsp
//      ^^^^^^^^ variable.other.declaration.tsp
//                 ^^^^ entity.name.function.tsp
  await using asyncResource = openAsync()
//^^^^^ keyword.control.tsp
//      ^^^^^ storage.type.variable.tsp
//            ^^^^^^^^^^^^^ variable.other.declaration.tsp
//                            ^^^^^^^^^ entity.name.function.tsp
  const matched = match (input) { 0 => "zero", _ => "other" }
//                ^^^^^ keyword.control.tsp
//                                  ^^ keyword.operator.arrow.tsp
  const type: TypeNode = quote {
//      ^^^^ variable.other.declaration.tsp
//            ^^^^^^^^ support.type.primitive.tsp
//                       ^^^^^ keyword.other.tsp
//                       ^^^^^ meta.quote.tsp
    class ${name} {}
//  ^^^^^ storage.type.tsp
//        ^^ punctuation.section.interpolation.begin.tsp
//          ^^^^ variable.other.readwrite.tsp
    ${...members}
//  ^^ punctuation.section.interpolation.begin.tsp
//  ^^ meta.interpolation.spread.tsp
//    ^^^ keyword.operator.spread.tsp
//       ^^^^^^^ variable.other.readwrite.tsp
    Array<Some(value: T)>
//  ^^^^^ support.type.primitive.tsp
//        ^^^^ entity.name.type.tsp
//             ^^^^^ variable.other.readwrite.tsp
//                    ^ entity.name.type.tsp
  }

  // Removed statement words are reserved identifiers, never highlighted keywords
  const checked = value satisfies Type
//                      ^^^^^^^^^ variable.other.readwrite.tsp -keyword.control.tsp -storage.type.tsp -keyword.other.tsp -keyword.operator.tsp -invalid.deprecated.tsp
  registry.throw
//         ^^^^^ variable.other.property.tsp -keyword.control.tsp -storage.type.variable.tsp -invalid.deprecated.tsp
  registry.switch
//         ^^^^^^ variable.other.property.tsp -keyword.control.tsp -storage.type.variable.tsp -invalid.deprecated.tsp
  registry.with
//         ^^^^ variable.other.property.tsp -keyword.control.tsp -storage.type.variable.tsp -invalid.deprecated.tsp
  registry.var
//         ^^^ variable.other.property.tsp -keyword.control.tsp -storage.type.variable.tsp -invalid.deprecated.tsp
  keyof any
//^^^^^ variable.other.readwrite.tsp -keyword.control.tsp -keyword.other.tsp -invalid.deprecated.tsp
//      ^^^ variable.other.readwrite.tsp -keyword.control.tsp -storage.type.tsp -invalid.deprecated.tsp
  type Module = typeof import("./module")
//              ^^^^^^ keyword.operator.type.tsp -keyword.operator.expression.tsp
  const invalid = typeof value
//                ^^^^^^ -keyword.operator.expression.tsp -invalid.deprecated.tsp
  const valid = value instanceof Model
//                    ^^^^^^^^^^ keyword.operator.expression.tsp
  registry.typeof
//         ^^^^^^ variable.other.property.tsp -keyword.operator.type.tsp

  // Language and standard-library types
  let primitives: [Number, String, Boolean, BigInt, Symbol, Object]
//                 ^^^^^^ entity.name.type.tsp
//                         ^^^^^^ entity.name.type.tsp
//                                 ^^^^^^^ entity.name.type.tsp
//                                          ^^^^^^ entity.name.type.tsp
//                                                  ^^^^^^ entity.name.type.tsp
//                                                          ^^^^^^ entity.name.type.tsp
  let absent: null = null
//            ^^^^ support.type.primitive.tsp
//                   ^^^^ constant.language.tsp
  let missing: undefined = undefined
//             ^^^^^^^^^ support.type.primitive.tsp
//                         ^^^^^^^^^ constant.language.tsp
  let unknownValue: unknown, neverValue: never, empty: void
//                  ^^^^^^^ support.type.primitive.tsp
//                                       ^^^^^ support.type.primitive.tsp
//                                                     ^^^^ support.type.primitive.tsp
  let protocols: [Addition<Number>, Comparable<Number>]
//                ^^^^^^^^ support.type.primitive.tsp
//                                  ^^^^^^^^^^ support.type.primitive.tsp
  let values: ReadonlyArray<Promise<Number>>
//            ^^^^^^^^^^^^^ support.type.primitive.tsp
//                          ^^^^^^^ support.type.primitive.tsp
  interface Equatable<Operand> { return Operand }
//                               ^^^^^^ keyword.control.tsp
//                                      ^^^^^^^ entity.name.type.tsp
  let astIdentity: Identifier = name
//                 ^^^^^^^^^^ support.type.primitive.tsp
  let astAnnotations: [Annotation, InterfaceDeclaration]
//                     ^^^^^^^^^^ support.type.primitive.tsp
//                                 ^^^^^^^^^^^^^^^^^^^^ support.type.primitive.tsp

  // Annotations, macro invocations, and trailing closures
  @Transparent
//^ punctuation.decorator.tsp
// ^^^^^^^^^^^ entity.name.function.decorator.tsp
//^ meta.annotation.tsp
  @Route("/users", @Header("content-type"))
//^ punctuation.decorator.tsp
// ^^^^^ entity.name.function.decorator.tsp
//                 ^ punctuation.decorator.tsp
//                  ^^^^^^ entity.name.function.decorator.tsp
  @Build(Number)
//^ punctuation.decorator.tsp
// ^^^^^ entity.name.function.decorator.tsp
//       ^^^^^^ entity.name.type.tsp
  Column {
//^^^^^^ entity.name.function.tsp
//^^^^^^ -entity.name.type.tsp
    Button("Continue").onClick {
//  ^^^^^^ entity.name.function.tsp
//                     ^^^^^^^ entity.name.function.tsp
      navigate()
//    ^^^^^^^^ entity.name.function.tsp
    }
  }

  // Optional chains, nullish operators, match arrows, and tagged enums
  const chained = object?.property ?? fallback
//                ^^^^^^ variable.other.readwrite.tsp
//                      ^^ punctuation.accessor.optional.tsp
//                        ^^^^^^^^ variable.other.property.tsp
//                                 ^^ keyword.operator.tsp
  value ??= fallback
//      ^^^ keyword.operator.tsp
  const result = match (input) { Result.Some(value: T) => value, _ => null }
//               ^^^^^ keyword.control.tsp
//                               ^^^^^^ entity.name.type.tsp
//                                      ^^^^ entity.name.type.tsp
//                                           ^^^^^ variable.other.readwrite.tsp
//                                                  ^ entity.name.type.tsp
//                                                     ^^ keyword.operator.arrow.tsp
//                                                                    ^^^^ constant.language.tsp
  interface Select<T> { return match (T) { Array<infer V> => V, _ => never } }
//                      ^^^^^^ keyword.control.tsp
//                             ^^^^^ keyword.control.tsp
//                                               ^^^^^ keyword.other.tsp
//                                                                   ^^^^^ support.type.primitive.tsp
  const box = Box<Number> { value = 1 }
//            ^^^ entity.name.function.tsp
//                ^^^^^^ entity.name.type.tsp
  const optional = callable?.(argument) { run() }
//                 ^^^^^^^^ variable.other.readwrite.tsp
//                         ^^ punctuation.accessor.optional.tsp
//                            ^^^^^^^^ variable.other.readwrite.tsp
//                                        ^^^ entity.name.function.tsp
  const constructed = new Widget { render() }
//                    ^^^ keyword.operator.new.tsp
//                        ^^^^^^ entity.name.type.tsp
//                                 ^^^^^^ entity.name.function.tsp
  const casted = input as Entity<Number>
//                     ^^ keyword.control.import.tsp
//                        ^^^^^^ entity.name.type.tsp
//                               ^^^^^^ entity.name.type.tsp
  const instance = input instanceof Entity<Number>
//                       ^^^^^^^^^^ keyword.operator.expression.tsp
  const nested: TypeNode = quote {
//              ^^^^^^^^ support.type.primitive.tsp
//                         ^^^^^ meta.quote.tsp
    class ${name} { ${...members} }
//  ^^^^^ storage.type.tsp
//        ^^ punctuation.section.interpolation.begin.tsp
//          ^^^^ variable.other.readwrite.tsp
//                  ^^ meta.interpolation.spread.tsp
//                    ^^^ keyword.operator.spread.tsp
//                       ^^^^^^^ variable.other.readwrite.tsp
  }
