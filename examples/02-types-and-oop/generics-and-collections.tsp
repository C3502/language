// Generic functions and collections ----------------------------------
// Generic functions infer their type arguments. Arrays, Maps, and Sets keep
// insertion order: `for...of` visits values/entries while `for...in` visits
// the string key names of an object or the index positions of an array.

import { Array, Map, Set } from "std/collections"
import { Console } from "std/process"

/**
 * Returns the value unchanged while preserving its static type.
 * @typeParam T The value type.
 * @param value The value to pass through.
 * @returns The same value and type.
 */
function identity<T>(value: T): T {
  return value
}

/**
 * Returns the first array element, or a fallback when the array is empty.
 * @typeParam T The element type.
 * @param items The array to inspect.
 * @param fallback The value returned for an empty array.
 * @returns The first element or the fallback.
 */
function firstOr<T>(items: Array<T>, fallback: T): T {
  for (const item of items) {
    return item
  }
  return fallback
}

function main(): void {
  Console.info("identity=" + identity("tsp") + "," + identity(7).toString())

  const words: Array<String> = ["alpha", "beta"]
  const none: Array<Int> = []
  Console.info("firstOr=" + firstOr(words, "none") + "," + firstOr(none, -1).toString())

  const numbers: Array<Int> = [3, 1, 4, 1, 5]
  let sum = 0
  let indices = ""
  for (const number of numbers) {
    sum = sum + number
  }
  for (const index in numbers) {
    indices = indices + index
  }
  Console.info("array sum=" + sum.toString() + " indices=" + indices)

  const counts: Map<String, Int> = new Map<String, Int>()
  counts.set("alpha", 1).set("beta", 2).set("alpha", 3)
  let mapDump = ""
  for (const entry of counts) {
    if (mapDump.length > 0) {
      mapDump = mapDump + " "
    }
    mapDump = mapDump + entry[0] + ":" + entry[1].toString()
  }
  Console.info("map size=" + counts.size.toString() + " " + mapDump)

  const unique: Set<Int> = new Set<Int>()
  unique.add(3).add(1).add(3).add(5)
  let setDump = ""
  for (const member of unique) {
    if (setDump.length > 0) {
      setDump = setDump + " "
    }
    setDump = setDump + member.toString()
  }
  Console.info("set size=" + unique.size.toString() + " " + setDump)
}

main()
