// Deterministic resource disposal -------------------------------------
// `using` registers Disposable values and releases them in LIFO order when
// the scope exits, including on an early return. `Resource.dispose` is
// idempotent so a double release never happens.

import { Console } from "std/process"
import { type Disposable } from "std/types"

class Resource implements Disposable<void> {
  private released: Boolean = false

  constructor(public readonly label: String) {}

  dispose(): void {
    if (!this.released) {
      this.released = true
      Console.info("dispose " + this.label)
    }
  }
}

function releaseOnReturn(): void {
  using first = Resource("early-first")
  using second = Resource("early-second")
  Console.info("early return")
  return
}

function main(): void {
  {
    using first = Resource("scope-first")
    using second = Resource("scope-second")
    Console.info("leaving block")
  }
  releaseOnReturn()
}

main()
