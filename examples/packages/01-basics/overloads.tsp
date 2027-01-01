// Static function overloads ------------------------------------------
// Each `describe` overload has its own body, and the call site resolves the
// overload from the static argument type. Complete JSDoc drives Hover and
// SignatureHelp in the language server.

import { Console } from "std/process"

/**
 * Formats an integer for display.
 * @param value The signed integer to format.
 * @returns A label of the form `int:<value>`.
 */
function describe(value: Int): String {
  return "int:" + value.toString()
}

/**
 * Formats a floating-point number for display.
 * @param value The floating-point value to format.
 * @returns A label of the form `float:<value>`.
 */
function describe(value: Float): String {
  return "float:" + value.toString()
}

/**
 * Formats text for display.
 * @param value The text to label.
 * @returns A label of the form `str:<value>`.
 */
function describe(value: String): String {
  return "str:" + value
}

function main(): void {
  Console.info(describe(42))
  Console.info(describe(2.5))
  Console.info(describe("hello"))
}

main()
