import { Console } from "std/process"

const greeting: String = "hello"

function add(left: Int, right: Int): Int {
  return left + right
}

class MyInt extends Int {
  private constructor() {}

  static parse(value: String): MyInt {
    return MyInt.parse(value) as MyInt
  }
}

Console.log(await MyInt.parse("1").add(1).toString())
