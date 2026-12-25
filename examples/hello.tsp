import { Addition } from "std/operator"
import { Console } from "std/process"
import { type Disposable } from "std/types"

// 1. Overloaded functions
function describe(value: Int): String {
  return `int:${value.toString()}`
}

function describe(value: String): String {
  return `str:${value}`
}

// 2. Fixed operator protocol + class
class Vec2 implements Addition<Vec2, Vec2> {
  public x: Int
  public y: Int

  constructor(x: Int, y: Int) {
    this.x = x
    this.y = y
  }

  add(other: Vec2): Vec2 {
    return Vec2(this.x + other.x, this.y + other.y)
  }
}

// 3. Tagged enum + exhaustive match
enum Maybe<T> {
  Some(value: T),
  None()
}

function unwrapOr(input: Maybe<Int>, fallback: Int): Int {
  return match (input) {
    Maybe.Some(value) => value,
    Maybe.None() => fallback
  }
}

// 4. Deterministic resource disposal (`using`)
class ScopeGuard implements Disposable<void> {
  public label: String

  constructor(label: String) {
    this.label = label
  }

  dispose(): void {
    Console.info(`disposed ${this.label}`)
  }
}

function main(): void {
  using _guard = ScopeGuard("main")
  const sum = Vec2(1, 2) + Vec2(3, 4)
  Console.info(describe(sum.x + sum.y))
  Console.info(describe("hello"))
  Console.info(unwrapOr(Maybe.Some(42), 0).toString())
}

main()
