function add(x: Int = 1, y: Int = x + 1): Int { return y; }
const x: Int = 17;
class Defaults {
  constructor(public a: Int = 2, public b: Int = a + 1) {}
  get(x: Int = 4, y: Int = x + 1): Int { return this.b + y; }
}
class Container {
  x: Int;
  constructor() {
    const pure = (a: Int) => a + 1;
    const read = () => () => this.x;
    this.x = pure(41);
    this.x = read()();
  }
}
async function main(): String {
  const f = (() => 41);
  const same = ((x => x));
  const defaults = (a: Int = 5, b: Int = a + 1) => b;
  const y = x;
  const x = 1;
  return `${f()},${(() => 42)()},${((x: Int) => x + 1)(41)},${same(7)},${await (async () => 42)()},${add()},${y},${x},${new Container().x},${new Defaults().get()},${defaults()}`;
}
