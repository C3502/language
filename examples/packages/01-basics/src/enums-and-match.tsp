// Tagged enums and exhaustive match ----------------------------------
// Variants carry typed payloads. A guarded arm does not prove
// exhaustiveness, so the unguarded `Shape.Circle` arm is still required.
// The Int match below shows OR patterns and the `_` wildcard, and `bucket`
// omits its return annotation so the type is inferred from the match.

import { Console } from "std/process"

enum Shape {
  Circle(radius: Float),
  Rectangle(width: Float, height: Float),
  Empty()
}

function rectangleArea(width: Float, height: Float): Float {
  return width * height
}

/**
 * Describes a shape by matching every tagged variant.
 * @param shape The shape value to inspect.
 * @returns A human-readable description of the matched variant.
 */
function describeShape(shape: Shape) {
  return match (shape) {
    Shape.Circle(radius) if (radius > 10.0) => "big-circle:" + radius.toString(),
    Shape.Circle(radius) => "circle:" + radius.toString(),
    Shape.Rectangle(width, height) => "rect:" + rectangleArea(width, height).toString(),
    Shape.Empty => "empty"
  }
}

function bucket(score: Int) {
  return match (score) {
    (0 || 1) => "low",
    (2 || 3) => "mid",
    _ => "high"
  }
}

function main(): void {
  Console.info(describeShape(Shape.Circle(12.5)))
  Console.info(describeShape(Shape.Circle(3.5)))
  Console.info(describeShape(Shape.Rectangle(2.0, 4.5)))
  Console.info(describeShape(Shape.Empty()))
  Console.info("bucket=" + bucket(0) + "," + bucket(3) + "," + bucket(9))
}

main()
