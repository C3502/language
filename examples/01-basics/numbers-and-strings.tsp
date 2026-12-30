// Numbers and strings ------------------------------------------------
// Int and Float never convert implicitly: every mixed-type operation must
// convert explicitly. Template interpolation and `.toString()` are the two
// ways to turn a number into text.

import { Console } from "std/process"

function main(): void {
  const count: Int = 42
  const scale: Float = 2.5
  const total: Float = scale + 0.25

  // Int arithmetic stays Int, Int division truncates toward zero, and `%`
  // keeps the remainder.
  const quotient: Int = count / 5
  const remainder: Int = count % 5
  const difference: Int = count - 2

  // Float arithmetic stays Float. There is no implicit Int <-> Float
  // conversion, so the two families are kept in separate bindings.
  const doubled: Float = scale * 2.0

  // Template interpolation embeds values in a string.
  Console.info(`count=${count} quotient=${quotient} remainder=${remainder}`)
  Console.info(`scale=${scale} total=${total}`)
  Console.info(`difference=${difference} doubled=${doubled}`)

  // `.toString()` performs an explicit conversion for concatenation.
  Console.info("toString: " + count.toString() + " / " + total.toString())
}

main()
