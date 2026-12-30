// Compile-time macro ---------------------------------------------------
// The macro receives the annotated function node, inspects its name and the
// line of its first body statement through the FunctionDeclaration AST, reads
// the active target via useMacroContext(), and returns a freshly quoted helper.
// The annotated seed is replaced by `seedValue<line>()`, which main() calls.

import { Console } from "std/process"
import { FunctionDeclaration, Node, useMacroContext } from "std/ast"

macro defineCompileTimeValue(fn: FunctionDeclaration, seed: Int): Node {
  const prefix = "function "
  const context = useMacroContext()
  const platform = context.getArchitectureTarget()

  const line = fn.getBody()
    ?.statements
    ?.[0]
    ?.getSourcePosition()
    ?.getLine()
    ?.toString()

  return quote {
    ${prefix}${fn.getIdentifier()?.getName()}${line}(): Int {
      return ${seed} + ${platform}
    }
  }
}

@defineCompileTimeValue(41)
function seedValue(): Int {
  return 0
}

function main(): void {
  Console.info("generated=" + seedValue31().toString())
}

main()
