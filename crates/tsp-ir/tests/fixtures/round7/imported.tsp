import { Shared as Remote, readShared } from "./exported.tsp";
import * as Module from "./exported.tsp";
function update(ns: typeof Remote): void { ns.n += Remote.k; }
function main(): Int {
  const ns = Remote;
  const read = ns.read;
  update(ns);
  Module.Shared.Inner.value = 11;
  return read() * 100 + readShared();
}
