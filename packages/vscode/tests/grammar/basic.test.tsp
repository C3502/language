// SYNTAX TEST "source.tsp" "TSP declarations, types, templates and quote interpolation"

  // declaration and module syntax
//^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ comment.line.double-slash.tsp

  import { User as Person, type Account } from "./models"
//^^^^^^ keyword.control.import.tsp
//         ^^^^ entity.name.type.tsp
//              ^^ keyword.control.import.tsp
//                 ^^^^^^ entity.name.type.tsp
//                         ^^^^ storage.type.type.tsp
//                              ^^^^^^^ entity.name.type.tsp
//                                        ^^^^ keyword.control.import.tsp
//                                             ^^^^^^^^^^ string.quoted.double.tsp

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
//               ^^^^^^ support.type.primitive.tsp
//                        ^^^^^^ string.quoted.double.tsp

    constructor(id: Number) {}
//  ^^^^^^^^^^^ entity.name.function.constructor.tsp
//              ^^ variable.other.readwrite.tsp
//                  ^^^^^^ support.type.primitive.tsp

    greet(other: Number): String {
//  ^^^^^ entity.name.function.tsp
//        ^^^^^ variable.other.readwrite.tsp
//               ^^^^^^ support.type.primitive.tsp
//                        ^^^^^^ support.type.primitive.tsp

      return `Hello ${this.name}`
//    ^^^^^^ keyword.control.tsp
//           ^^^^^^^^^^^^^^^^^^^^ string.template.tsp
//                  ^^ punctuation.section.interpolation.begin.tsp
//                    ^^^^ variable.language.tsp
//                         ^^^^ variable.other.property.tsp

  const answer: Number = 42n
//      ^^^^^^ variable.other.declaration.tsp
//              ^^^^^^ support.type.primitive.tsp
//                       ^^^ constant.numeric.tsp

  const total = (left + right) * 2
//      ^^^^^ variable.other.declaration.tsp
//               ^^^^ variable.other.readwrite.tsp
//                    ^ keyword.operator.tsp
//                      ^^^^^ variable.other.readwrite.tsp
//                             ^ keyword.operator.tsp

  const type: TypeNode = quote {
//      ^^^^ variable.other.declaration.tsp
//            ^^^^^^^^ support.type.primitive.tsp
//                       ^^^^^ keyword.other.tsp

    Array<String>
//  ^^^^^ support.type.primitive.tsp
//        ^^^^^^ support.type.primitive.tsp

  const declaration: ClassDeclaration = quote {
//      ^^^^^^^^^^^ variable.other.declaration.tsp
//                   ^^^^^^^^^^^^^^^^ support.type.primitive.tsp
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
