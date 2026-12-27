export namespace Shared {
  export const k: Int = 2;
  export let n: Int = 7;
  export function read(): Int { return n; }
  export namespace Inner { export let value: Int = 5; }
}
export function readShared(): Int { return Shared.n + Shared.Inner.value; }
