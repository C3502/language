import { helper } from "./modern-providers-dep.tsp"
import { Console } from "std/process"

/**
 * Header comment for folding.
 */
interface Shape {
  area(): Int
}

class Circle implements Shape {
  area(): Int { return 1 }
}

class ProviderProbe implements Shape {
  area(): Int { return 2 }
}

let count = 0

function bump(): Int {
  if (count < 10) {
    count = count + 1
  }
  return count
}

function add(left: Int, right: Int): Int {
  return left + right
}

function describe(shape: Shape): Int {
  return shape.area()
}

let total = add(1, 2)
let label = helper()
Console.info(label)
