// SYNTAX TEST "source.tsp" "TSP declarations, types, templates and quote interpolation"

  // declaration and module syntax
//^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ comment.line.double-slash.tsp

  /**/
//^^^^ comment.block.tsp
  /** Documentation */
//^^^^^^^^^^^^^^^^^^^^ comment.block.documentation.tsp

  import { User as Person, type Account } from "./models"
//^^^^^^ keyword.control.import.tsp
//         ^^^^ entity.name.type.tsp
//              ^^ keyword.control.import.tsp
//                 ^^^^^^ entity.name.type.tsp
//                         ^^^^ keyword.control.import.tsp
//                              ^^^^^^^ entity.name.type.tsp
//                                        ^^^^ keyword.control.import.tsp
//                                             ^^^^^^^^^^ string.quoted.double.tsp

  import type { Account } from "./models"
//^^^^^^ keyword.control.import.tsp
//       ^^^^ keyword.control.import.tsp
//              ^^^^^^^ entity.name.type.tsp
//                        ^^^^ keyword.control.import.tsp
//                             ^^^^^^^^^^ string.quoted.double.tsp

  import type Foo from "./models"
//^^^^^^ keyword.control.import.tsp
//       ^^^^ keyword.control.import.tsp
//            ^^^ entity.name.type.tsp
//                ^^^^ keyword.control.import.tsp

  import type * as Ns from "./models"
//^^^^^^ keyword.control.import.tsp
//       ^^^^ keyword.control.import.tsp
//              ^^ keyword.control.import.tsp

  import {
//^^^^^^ keyword.control.import.tsp
    type Foo,
//  ^^^^ keyword.control.import.tsp
    Bar as Baz,
//      ^^ keyword.control.import.tsp
    type Qux as Quux
//  ^^^^ keyword.control.import.tsp
  } from "./models"
//^ punctuation.section.tsp
//  ^^^^ keyword.control.import.tsp

  export type { Account } from "./models"
//^^^^^^ keyword.control.import.tsp
//       ^^^^ keyword.control.import.tsp
//              ^^^^^^^ entity.name.type.tsp
//                        ^^^^ keyword.control.import.tsp
//                             ^^^^^^^^^^ string.quoted.double.tsp

  export type * from "./models"
//^^^^^^ keyword.control.import.tsp
//       ^^^^ keyword.control.import.tsp
//            ^ keyword.operator.tsp

  export type * as Ns from "./models"
//^^^^^^ keyword.control.import.tsp
//       ^^^^ keyword.control.import.tsp
//              ^^ keyword.control.import.tsp

  export { type Foo } from "./models"
//^^^^^^ keyword.control.import.tsp
//         ^^^^ keyword.control.import.tsp
//              ^^^ entity.name.type.tsp

  export { type Foo }
//^^^^^^ keyword.control.import.tsp
//         ^^^^ keyword.control.import.tsp
//              ^^^ entity.name.type.tsp

  export type Alias = Int
//^^^^^^ keyword.control.import.tsp
//       ^^^^ storage.type.type.tsp
//            ^^^^^ entity.name.type.tsp

  type Box {
//^^^^ storage.type.type.tsp

  function choose(flag: Boolean): Boolean { return flag }
//^^^^^^^^ storage.type.function.tsp
//         ^^^^^^ entity.name.function.tsp
//                ^^^^ variable.other.readwrite.tsp
//                      ^^^^^^^ entity.name.type.tsp
//                                ^^^^^^^ entity.name.type.tsp
//                                          ^^^^^^ keyword.control.tsp

  let chosen = choose(true)
//^^^ storage.type.variable.tsp
//    ^^^^^^ variable.other.declaration.tsp

  @Transparent
//^ punctuation.decorator.tsp
// ^^^^^^^^^^^ entity.name.function.decorator.tsp

  type Pair<T> = [first: T, second: T]
//^^^^ storage.type.type.tsp
//     ^^^^ entity.name.type.tsp

  export class User implements Entity<User> {
//^^^^^^ keyword.control.import.tsp
//       ^^^^^ storage.type.tsp
//             ^^^^ entity.name.type.tsp
//                  ^^^^^^^^^^ storage.modifier.tsp
//                             ^^^^^^ entity.name.type.tsp
//                                    ^^^^ entity.name.type.tsp

    public name: String = "Zero"
//  ^^^^^^ storage.modifier.tsp
//         ^^^^ variable.other.readwrite.tsp
//               ^^^^^^ entity.name.type.tsp
//                        ^^^^^^ string.quoted.double.tsp

    constructor(id: Number) {}
//  ^^^^^^^^^^^ entity.name.function.constructor.tsp
//              ^^ variable.other.readwrite.tsp
//                  ^^^^^^ entity.name.type.tsp

    greet(other: Number): String {
//  ^^^^^ entity.name.function.tsp
//        ^^^^^ variable.other.readwrite.tsp
//               ^^^^^^ entity.name.type.tsp
//                        ^^^^^^ entity.name.type.tsp

      return `Hello ${this.name}`
//    ^^^^^^ keyword.control.tsp
//           ^^^^^^^^^^^^^^^^^^^^ string.template.tsp
//                  ^^ punctuation.section.interpolation.begin.tsp
//                    ^^^^ variable.language.tsp
//                         ^^^^ variable.other.property.tsp

  const answer: Number = 42n
//      ^^^^^^ variable.other.declaration.tsp
//              ^^^^^^ entity.name.type.tsp
//                       ^^^ constant.numeric.tsp

  const total = (left + right) * 2
//      ^^^^^ variable.other.declaration.tsp
//               ^^^^ variable.other.readwrite.tsp
//                    ^ keyword.operator.tsp
//                      ^^^^^ variable.other.readwrite.tsp
//                             ^ keyword.operator.tsp

  const type: TypeNode = quote {
//      ^^^^ variable.other.declaration.tsp
//            ^^^^^^^^ entity.name.type.tsp
//                       ^^^^^ keyword.other.tsp

    Array<String>
//  ^^^^^ entity.name.type.tsp
//        ^^^^^^ entity.name.type.tsp

  const declaration: ClassDeclaration = quote {
//      ^^^^^^^^^^^ variable.other.declaration.tsp
//                   ^^^^^^^^^^^^^^^^ entity.name.type.tsp
//                                      ^^^^^ keyword.other.tsp

    class ${name} {}
//  ^^^^^ storage.type.tsp
//        ^^ punctuation.section.interpolation.begin.tsp
//          ^^^^ variable.other.readwrite.tsp

  twice(21)
//^^^^^ entity.name.function.tsp
//      ^^ constant.numeric.tsp

  counter.increment()
//^^^^^^^ variable.other.readwrite.tsp
//        ^^^^^^^^^ entity.name.function.tsp
