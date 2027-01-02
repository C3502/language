// Generators, delegation, and early-break cleanup ----------------------
// Generators are lazy. `yield*` delegates and forwards the completion value,
// and `for...of` disposes a generator on `break`, which runs its `finally`
// block.

import { Console } from "std/process"
import { Generator, IteratorResult } from "std/collections"

/**
 * Yields integers in [start, end) and returns `end`.
 * @param start The inclusive start value.
 * @param end The exclusive upper bound and final return value.
 * @returns A generator of ascending integers.
 */
function* range(start: Int, end: Int): Generator<Int, Int> {
  let current = start
  while (current < end) {
    yield current
    current = current + 1
  }
  return end
}

function* delegatedSequence(): Generator<Int> {
  yield 0
  const completion = yield* range(1, 4)
  yield completion
  yield* [10, 20]
}

function* guardedSequence(tag: String): Generator<Int> {
  try {
    yield 1
    yield 2
    yield 3
  } finally {
    Console.info("finally " + tag)
  }
}

/**
 * Renders one generator step by exhaustively matching IteratorResult.
 * @param step The Yield or Done result returned by next().
 * @returns A readable description of the step.
 */
function describeStep(step: IteratorResult<Int, Int>): String {
  return match (step) {
    IteratorResult.Yield(value) => "yield:" + value.toString(),
    IteratorResult.Done(value) => "done:" + (value === undefined ? "undefined" : value.toString())
  }
}

function main(): void {
  let sequence = ""
  for (const value of delegatedSequence()) {
    if (sequence.length > 0) {
      sequence = sequence + " "
    }
    sequence = sequence + value.toString()
  }
  Console.info("delegated=" + sequence)

  const steps = range(2, 5)
  Console.info(describeStep(steps.next()))
  Console.info(describeStep(steps.next()))
  Console.info(describeStep(steps.next()))
  Console.info(describeStep(steps.next()))
  Console.info(describeStep(steps.next()))

  for (const value of guardedSequence("break")) {
    Console.info("take " + value.toString())
    if (value === 2) {
      break
    }
  }
}

main()
