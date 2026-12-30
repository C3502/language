// Higher-order functions, captured closures, and trailing closures -----
// `makeCounter` returns a closure that captures the mutable `current`
// binding. `applyTwice` receives a callback, and `applyWithSeed` uses
// trailing-closure syntax.

import { Console } from "std/process"

interface IntSupplier {
  (): Int
}

interface IntTransform {
  (value: Int): Int
}

/**
 * Creates a stateful counter closure.
 * @param start The initial counter value.
 * @param step The amount added on each call.
 * @returns A callable closure returning the next counter value.
 */
function makeCounter(start: Int, step: Int): IntSupplier {
  let current = start
  return (): Int => {
    current = current + step
    return current
  }
}

function applyTwice(value: Int, transform: IntTransform): Int {
  return transform(transform(value))
}

function applyWithSeed(seed: Int, supplier: IntSupplier): Int {
  return seed + supplier()
}

function main(): void {
  const next = makeCounter(3, 4)
  Console.info("counter=" + next().toString() + "," + next().toString())

  const double: IntTransform = (value: Int): Int => value * 2
  Console.info("applyTwice=" + applyTwice(5, double).toString())

  let captured = 1
  const total = applyWithSeed(10) {
    captured = captured + 2
    captured
  }
  Console.info("trailing=" + total.toString() + " captured=" + captured.toString())
}

main()
