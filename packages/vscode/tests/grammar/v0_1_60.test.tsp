// SYNTAX TEST "source.tsp" "TSP v0.1.60 enum categories and operator module"

  import { Ordering } from "std/operator"
//         ^^^^^^^^ entity.name.type.tsp
//                          ^^^^^^^^^^^^ string.quoted.double.tsp

  import { Transparent } from "std"
  @Transparent
  enum Scalar { Number, String }
//              ^^^^^^ entity.name.type.tsp -meta.enum.member.tsp
//                      ^^^^^^ entity.name.type.tsp -meta.enum.member.tsp

  enum Code { Ready = 1, Done }
//                    ^ constant.numeric.tsp

  enum Reply { Empty(), Ok(value: Number) }
//             ^^^^^ meta.enum.member.tsp
//                      ^^ meta.enum.member.tsp

  const missing = Scalar.Number
//                       ^^^^^^ -meta.enum.member.tsp
