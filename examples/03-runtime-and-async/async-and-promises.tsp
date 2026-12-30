// Async, Promise, and error handling -----------------------------------
// An async function returns Promise. `await` unwraps fulfillment and routes
// rejection into the enclosing try/catch while `finally` always runs.
// `.then()` and `.catch()` chain fulfillment and recovery handlers.

import { Console } from "std/process"
import { Promise } from "std/async"
import { Error } from "std"

async function loadNumber(shouldFail: Boolean): Promise<Int, Error> {
  if (shouldFail) {
    return await Promise.reject(Error("simulated failure"))
  }
  const base: Int = await Promise.resolve(21)
  return base * 2
}

async function main(): Promise<void> {
  try {
    const value = await loadNumber(false)
    Console.info("resolved=" + value.toString())
    const failed = await loadNumber(true)
    Console.info("unreachable=" + failed.toString())
  } catch (error) {
    Console.info("caught=" + error.message)
  } finally {
    Console.info("finally")
  }

  const double: Promise.Handler<Int, Int> = (value: Int): Int => value * 2
  const chained = await Promise.resolve(21).then(double)
  Console.info("chained=" + chained.toString())

  const recover: Promise.Handler<Error, Int> = (error: Error): Int => {
    Console.info("recovered from=" + error.message)
    return 7
  }
  const recovered = await Promise.reject(Error("recoverable")).catch(recover)
  Console.info("recovered=" + recovered.toString())
}

await main()
