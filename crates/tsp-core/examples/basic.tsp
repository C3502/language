import { JSON } from "std/utils"
import { Console } from "std/process"

type A<N extends Number> {
  return match (N) {
    1 => "Current number is 110",
    _ => "Current number is not 1",
  }
}

const hello: A<1> = "Current number is 110"
Console.log(hello)
