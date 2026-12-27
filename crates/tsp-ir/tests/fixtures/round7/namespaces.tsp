namespace Hidden {
  export const value: Int = 99;
  export function get(): Int { return value - 1; }
}
namespace Counter { export let value: Int = 1; }
namespace Outer {
  export namespace Inner {
    export let n: Int = 5;
    export function inc(): Int { n += 1; return n; }
  }
}
function main(): Int {
  const ns: typeof Hidden = Hidden;
  const get = Hidden.get;
  const inc = Outer.Inner.inc;
  Counter.value = 2;
  Counter.value += 3;
  ++Counter.value;
  Outer.Inner.n += 2;
  const inner = Outer.Inner;
  return ns.value + get() + Counter.value + inc() + inner.n;
}
