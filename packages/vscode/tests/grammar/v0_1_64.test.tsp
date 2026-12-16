// SYNTAX TEST "source.tsp" "TSP v0.1.64 type computation blocks and three-form interfaces"
  export type Identity<T> = T
//       ^^^^ storage.type.type.tsp
//            ^^^^^^^^ entity.name.type.tsp
//                    ^ punctuation.definition.typeparameters.tsp
//                     ^ entity.name.type.tsp
//                          ^ entity.name.type.tsp
  type Exclude<T, U> {
//^^^^ storage.type.type.tsp
//     ^^^^^^^ entity.name.type.tsp
//                   ^ punctuation.section.tsp
  export type AwaitedError<T>: Error {
//       ^^^^ storage.type.type.tsp
//            ^^^^^^^^^^^^ entity.name.type.tsp
//                        ^ punctuation.definition.typeparameters.tsp
//                           ^ punctuation.separator.type.tsp
//                   ^^^^^ entity.name.type.tsp
//                                   ^ punctuation.section.tsp
    return match (T) {
//  ^^^^^^ keyword.control.tsp
//         ^^^^^ keyword.control.tsp
//                ^ entity.name.type.tsp
//                   ^ punctuation.section.tsp
      Promise<infer Value, infer Failure> => Union<Failure, AwaitedError<Value>>,
//    ^^^^^^^ entity.name.type.tsp
//            ^^^^^ keyword.other.tsp
//                                        ^^ keyword.operator.arrow.tsp
//                                           ^^^^^ entity.name.type.tsp
//                                                          ^^^^^^^^^^^^ entity.name.type.tsp
      _ => never,
//      ^^ keyword.operator.arrow.tsp
//         ^^^^^ support.type.primitive.tsp
    }
  }
  interface Callback {
//^^^^^^^^^ storage.type.tsp
//          ^^^^^^^^ entity.name.type.tsp
    (a: Number): String
//      ^^^^^^ entity.name.type.tsp
//               ^^^^^^ entity.name.type.tsp
  }
  interface Constructor<T> {
//^^^^^^^^^ storage.type.tsp
//          ^^^^^^^^^^^ entity.name.type.tsp
    new (...args: P): T
//  ^^^ keyword.operator.new.tsp
  }
  type LocalCheck<T> {
//^^^^ storage.type.type.tsp
//     ^^^^^^^^^^ entity.name.type.tsp
    type Local = T
//  ^^^^ storage.type.type.tsp
//       ^^^^^ entity.name.type.tsp
  }
