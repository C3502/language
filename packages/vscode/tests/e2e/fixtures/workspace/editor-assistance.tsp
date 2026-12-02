class Box { count: Number = 0 }

function choose(flag: Boolean) {
  if (flag) { return new Box() }
  return new Box()
}

const count = choose(true).count
const marker = CrossFileWorkspaceSymbol()
