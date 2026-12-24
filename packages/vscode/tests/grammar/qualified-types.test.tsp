// SYNTAX TEST "source.tsp" "namespace-qualified type references and declarations"

  bytes: ReadonlyArray<Int.UInt8>
//^^^^^ variable.other.readwrite.tsp
//     ^ punctuation.separator.type.tsp
//       ^^^^^^^^^^^^^ entity.name.type.tsp
//                     ^^^ entity.name.type.tsp
//                        ^ punctuation.accessor.tsp -entity.name.type.tsp -variable.other.property.tsp
//                         ^^^^^ entity.name.type.tsp -variable.other.property.tsp

  let n: Int.Int32 = 0
//       ^^^ entity.name.type.tsp
//          ^ punctuation.accessor.tsp -entity.name.type.tsp
//           ^^^^^ entity.name.type.tsp -variable.other.property.tsp

  let o: Iterator.Object<Int> = x
//       ^^^^^^^^ entity.name.type.tsp
//               ^ punctuation.accessor.tsp -entity.name.type.tsp
//                ^^^^^^ entity.name.type.tsp -variable.other.property.tsp

  let s: Promise.SettledResult<Int, Error> = x
//       ^^^^^^^ entity.name.type.tsp
//              ^ punctuation.accessor.tsp -entity.name.type.tsp
//               ^^^^^^^^^^^^^ entity.name.type.tsp -variable.other.property.tsp

  let a: Base64.Alphabet = x
//       ^^^^^^ entity.name.type.tsp
//             ^ punctuation.accessor.tsp -entity.name.type.tsp
//              ^^^^^^^^ entity.name.type.tsp -variable.other.property.tsp

  let deep: A.B.C = x
//          ^ entity.name.type.tsp
//           ^ punctuation.accessor.tsp -entity.name.type.tsp
//            ^ entity.name.type.tsp
//             ^ punctuation.accessor.tsp -entity.name.type.tsp
//              ^ entity.name.type.tsp

  class Int.UInt8 implements Addition, Cloneable {
//^^^^^ storage.type.tsp
//      ^^^ entity.name.type.tsp
//         ^ punctuation.accessor.tsp -entity.name.type.tsp
//          ^^^^^ entity.name.type.tsp
//                ^^^^^^^^^^ storage.modifier.tsp

  interface Iterator.Object<T> extends Base {
//^^^^^^^^^ storage.type.tsp
//          ^^^^^^^^ entity.name.type.tsp
//                  ^ punctuation.accessor.tsp -entity.name.type.tsp
//                   ^^^^^^ entity.name.type.tsp

  enum Base64.Alphabet { Standard }
//^^^^ storage.type.tsp
//     ^^^^^^ entity.name.type.tsp
//           ^ punctuation.accessor.tsp -entity.name.type.tsp
//            ^^^^^^^^ entity.name.type.tsp

  enum Promise.SettledResult<T, E> { Fulfilled }
//^^^^ storage.type.tsp
//     ^^^^^^^ entity.name.type.tsp
//            ^ punctuation.accessor.tsp -entity.name.type.tsp
//             ^^^^^^^^^^^^^ entity.name.type.tsp

  type A.B = Int.UInt8
//^^^^ storage.type.type.tsp
//     ^ entity.name.type.tsp
//      ^ punctuation.accessor.tsp -entity.name.type.tsp
//       ^ entity.name.type.tsp
//           ^^^ entity.name.type.tsp
//              ^ punctuation.accessor.tsp -entity.name.type.tsp
//               ^^^^^ entity.name.type.tsp

  namespace A.B.C { export class D {} }
//^^^^^^^^^ storage.type.tsp
//          ^ entity.name.type.tsp
//           ^ punctuation.accessor.tsp -entity.name.type.tsp
//            ^ entity.name.type.tsp
//             ^ punctuation.accessor.tsp -entity.name.type.tsp
//              ^ entity.name.type.tsp

  const y = value as Foo.Bar
//                ^^ keyword.control.import.tsp
//                   ^^^ entity.name.type.tsp
//                      ^ punctuation.accessor.tsp -entity.name.type.tsp
//                       ^^^ entity.name.type.tsp

  class Child extends Foo.Bar implements A.B {
//^^^^^ storage.type.tsp
//      ^^^^^ entity.name.type.tsp
//            ^^^^^^^ storage.modifier.tsp
//                    ^^^ entity.name.type.tsp
//                       ^ punctuation.accessor.tsp -entity.name.type.tsp
//                        ^^^ entity.name.type.tsp
//                            ^^^^^^^^^^ storage.modifier.tsp
//                                       ^ entity.name.type.tsp
//                                        ^ punctuation.accessor.tsp -entity.name.type.tsp
//                                         ^ entity.name.type.tsp

  let z: ReadonlyArray<Int.UInt8> = new Foo.Bar()
//                                  ^^^ keyword.operator.new.tsp
//                                      ^^^ entity.name.type.tsp
//                                         ^ punctuation.accessor.tsp -entity.name.type.tsp
//                                          ^^^ entity.name.type.tsp

  @Decorator.Name
// ^^^^^^^^^ entity.name.function.decorator.tsp
//          ^ punctuation.accessor.tsp -entity.name.function.decorator.tsp
//           ^^^^ entity.name.function.decorator.tsp
