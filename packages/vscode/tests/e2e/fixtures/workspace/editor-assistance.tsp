import type { NamespaceDeclaration } from "std/ast"
import { Promise } from "std/async"

class Box { count: Number = 0 }

function choose(flag: Boolean) {
  if (flag) { return new Box() }
  return new Box()
}

const count = choose(true).count
const marker = CrossFileWorkspaceSymbol()

macro Describe(target: NamespaceDeclaration) { return target }
@Describe namespace Example {}

const pending = new Promise().then((value) => {})
