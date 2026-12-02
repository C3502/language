// SYNTAX TEST "source.tsp" "TSP v0.1.59 removed syntax and standard-library highlighting"

  type Pair<T> = [first: T, second: T]
//^^^^ storage.type.type.tsp
//     ^^^^ entity.name.type.tsp
//          ^ entity.name.type.tsp
//                       ^ entity.name.type.tsp
//                                  ^ entity.name.type.tsp

  type Bad = A | B
//^^^^ storage.type.type.tsp
//     ^^^ entity.name.type.tsp
//             ^ invalid.illegal.type-union.tsp

  type Key = keyof Model
//^^^^ storage.type.type.tsp
//     ^^^ entity.name.type.tsp
//           ^^^^^ invalid.illegal.type-operator.tsp
//                 ^^^^^ entity.name.type.tsp

  type Module = typeof import("./module")
//^^^^ storage.type.type.tsp
//     ^^^^^^ entity.name.type.tsp
//              ^^^^^^ keyword.operator.type.tsp
//                     ^^^^^^ keyword.control.import.tsp

  const runtimeType = typeof value
//                    ^^^^^^ variable.other.readwrite.tsp -keyword.operator.type.tsp

  const modelType: typeof Model = Model
//                 ^^^^^^ keyword.operator.type.tsp
//                        ^^^^^ entity.name.type.tsp

  const lower: number = 1
//             ^^^^^^ variable.other.readwrite.tsp -support.type.primitive.tsp -entity.name.type.tsp

  import { String as Text, Optional } from "std"
//^^^^^^ keyword.control.import.tsp
//         ^^^^^^ entity.name.type.tsp
//                ^^ keyword.control.import.tsp
//                   ^^^^ entity.name.type.tsp
//                         ^^^^^^^^ entity.name.type.tsp

  const value: Optional<Text> = undefined
//             ^^^^^^^^ entity.name.type.tsp
//                      ^^^^ entity.name.type.tsp

  const bad: A | B = fallback
//           ^ entity.name.type.tsp
//             ^ invalid.illegal.type-union.tsp
//               ^ entity.name.type.tsp

  const generic: Map<String, Number> = new Map()
//               ^^^ entity.name.type.tsp
//                  ^ punctuation.definition.typeparameters.tsp
//                   ^^^^^^ entity.name.type.tsp
//                           ^^^^^^ entity.name.type.tsp
//                                 ^ punctuation.definition.typeparameters.tsp

  switch (input) { case 1: break; default: break }
//^^^^^^ variable.other.readwrite.tsp -entity.name.function.tsp -keyword.control.tsp
//                 ^^^^ variable.other.readwrite.tsp -keyword.control.tsp
//                                ^^^^^^^ variable.other.readwrite.tsp -keyword.control.import.tsp

  with (input) {}
//^^^^ variable.other.readwrite.tsp -entity.name.function.tsp -keyword.control.tsp

  throw error
//^^^^^ variable.other.readwrite.tsp -keyword.control.tsp

  var legacy = 1
//^^^ variable.other.readwrite.tsp -storage.type.variable.tsp

  delete value.key
//^^^^^^ variable.other.readwrite.tsp -keyword.control.tsp

  const checked = value satisfies Type
//                      ^^^^^^^^^ invalid.illegal.satisfies.tsp

  const cast = value as const
//                   ^^^^^^^^ invalid.illegal.as-const.tsp

  const forced = value!
//                    ^ invalid.illegal.non-null-assertion.tsp

  const object = { value: 1 }
//               ^ invalid.illegal.object-literal.tsp

  class Secret { #hidden: Number = 1 }
//^^^^^ storage.type.tsp
//      ^^^^^^ entity.name.type.tsp
//               ^^^^^^^ invalid.illegal.private-name.tsp
//                        ^^^^^^ entity.name.type.tsp

  declare module "legacy" {}
//^^^^^^^ storage.modifier.tsp
//        ^^^^^^ invalid.illegal.declare-module.tsp

  enum Result<T, E> { Some(value: T), None() }
//^^^^ storage.type.tsp
//     ^^^^^^ entity.name.type.tsp
//            ^ entity.name.type.tsp
//                    ^^^^ entity.name.type.tsp
//                                ^ entity.name.type.tsp
//                                    ^^^^ entity.name.type.tsp

  import { Transparent as TransparentContract } from "std"
//^^^^^^ keyword.control.import.tsp
//         ^^^^^^^^^^^ entity.name.type.tsp
//                     ^^ keyword.control.import.tsp
//                        ^^^^^^^^^^^^^^^^^ entity.name.type.tsp

  @Transparent
//^ punctuation.decorator.tsp
// ^^^^^^^^^^^ entity.name.function.decorator.tsp

  const quoteValue: TypeNode = quote { Array<String> }
//                  ^^^^^^^^ entity.name.type.tsp
//                             ^^^^^ keyword.other.tsp
//                                     ^^^^^ entity.name.type.tsp
//                                           ^^^^^^ entity.name.type.tsp

  const context = useMacroContext()
//                ^^^^^^^^^^^^^^^ entity.name.function.tsp

  const legacyContext = getMacroContext()
//                      ^^^^^^^^^^^^^^^ invalid.illegal.get-macro-context.tsp
