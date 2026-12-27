interface StringFn { (x: String): Int; }
function run(callback: StringFn): Int { return callback("hi"); }
function pick(x: Int): Int { return 1; }
function pick(x: String): Int { return 2; }
function generic(x: Boolean): Boolean { return x; }
function generic<T>(x: T): T { return x; }
interface Identity { (x: String): String; }

class StaticIntFirst {
  static pick(x: Int): Int { return 3; }
  static pick(x: String): Int { return 4; }
}
class StaticStringFirst {
  static pick(x: String): Int { return 5; }
  static pick(x: Int): Int { return 6; }
}
class Base {
  constructor(public value: Int) {}
  pick(x: Int): Int { return this.value + x; }
  pick(x: String): Int { return this.value + x.length * 2; }
}
class Sub extends Base {
  constructor(value: Int) { super(value); new Base(99); }
  pick(x: String): Int { return this.value + x.length * 3; }
}
class InstanceStringFirst {
  constructor(public value: Int) {}
  pick(x: String): Int { return this.value + x.length; }
  pick(x: Int): Int { return this.value + x; }
}
interface Choice {
  choose(x: Int): Int { return x + 1; }
  choose(x: String): Int { return x.length + 2; }
}
class DefaultChoice implements Choice {}

function pass<T>(f: T): T { return f; }
function main(): String {
  const full = pick;
  const passed = pass(full);

  const narrowed: StringFn = pick;
  const genericNarrowed: Identity = generic;
  const a = StaticIntFirst.pick;
  const b = StaticStringFirst.pick;
  const again = a;
  const fromSet: StringFn = again;
  const staticNarrowed: StringFn = StaticStringFirst.pick;
  const receiver = new Base(10);
  const i = receiver.pick;
  const j = new InstanceStringFirst(20).pick;
  const sub = new Sub(30);
  const base: Base = sub;
  const throughBase = base.pick;
  const throughSub = sub.pick;
  const instanceNarrowed: StringFn = new Sub(40).pick;
  const d: Choice = new DefaultChoice();
  const def = d.choose;
  const defNarrowed: StringFn = d.choose;
  return `${passed(0) * 10 + passed("hi")},${narrowed("hi")},${run(pick)},${genericNarrowed("ok")},${a(0)},${again("hi")},${fromSet("hi")},${b(0)},${b("hi")},${staticNarrowed("hi")},${run(StaticIntFirst.pick)},${i(1)},${i("hi")},${j(1)},${j("hi")},${throughBase(1)},${throughBase("hi")},${throughSub(2)},${throughSub("hi")},${instanceNarrowed("hi")},${run(new Sub(50).pick)},${def(2)},${def("hi")},${defNarrowed("hi")},${i === receiver.pick}`;
}
