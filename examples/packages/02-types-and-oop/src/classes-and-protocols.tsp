// Classes, interfaces, inheritance, and operator protocols -----------
// Constructor parameter properties declare and initialize fields. `Labeled`
// has a `default` interface method, and `Vec2` takes part in the `Addition`
// protocol so `left + right` dispatches to `Vec2.add`.

import { Addition } from "std/operator"
import { Console } from "std/process"

interface Labeled {
  label(): String

  describe(): String {
    return "labeled(" + this.label() + ")"
  }
}

class Vec2 implements Addition<Vec2, Vec2>, Labeled {
  constructor(public x: Int, public y: Int) {}

  add(other: Vec2): Vec2 {
    return Vec2(this.x + other.x, this.y + other.y)
  }

  label(): String {
    return "Vec2(" + this.x.toString() + "," + this.y.toString() + ")"
  }
}

class TaggedVec2 extends Vec2 {
  constructor(x: Int, y: Int, public tag: String) {
    super(x, y)
  }

  label(): String {
    return this.tag + ":" + "Vec2(" + this.x.toString() + "," + this.y.toString() + ")"
  }
}

function main(): void {
  const left = Vec2(1, 2)
  const right = new Vec2(3, 4)
  const sum = left + right
  Console.info("addition=" + sum.label() + " default=" + sum.describe())

  const tagged = new TaggedVec2(10, 20, "origin")
  Console.info("inheritance=" + tagged.label() + " coords=" + (tagged.x + tagged.y).toString())

  const isVec2 = tagged instanceof Vec2
  const isTaggedVec2 = tagged instanceof TaggedVec2
  Console.info("instanceof=" + isVec2.toString() + "/" + isTaggedVec2.toString())
}

main()
