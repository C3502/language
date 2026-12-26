import { Console } from "std/process";

class A {}
class B extends A {}
class Ops {
  pick(x: A): Int { return 1; }
  pick(x: B): Int { return 2; }
}
class Sub extends Ops {
  pick(x: B): Int { return super.pick(x) * 10; }
}
class Base {
  foo(x: Int): Int { return 3; }
  foo(x: String): Int { return 4; }
}
class Partial extends Base {
  foo(x: Int): Int { return 5; }
}
interface Choice {
  choose(x: Int): Int { return 6; }
  choose(x: String): Int { return 99; }
}
class DefaultUser implements Choice {
  choose(x: String): Int { return 7; }
}
class DefaultChild extends DefaultUser {}
class Statics {
  static pick(x: A): Int { return 8; }
  static pick(x: B): Int { return 9; }
  ordinary(): Int { return 10; }
  static optional(x: String): Int { return 99; }
  static optional(x?: Int): Int { return 11; }
}

const throughBase: Ops = new Sub() as Ops;
const staticA: A = new B();
const throughInterface: Choice = new DefaultChild();
Console.info(new Ops().pick(new B()).toString());
Console.info(new Ops().pick(new A()).toString());
Console.info(new Ops().pick(staticA).toString());
Console.info(throughBase.pick(new B()).toString());
Console.info(throughBase.pick(new A()).toString());
Console.info(new Partial().foo(1).toString());
Console.info(new Partial().foo("hi").toString());
Console.info(throughInterface.choose(1).toString());
Console.info(throughInterface.choose("hi").toString());
Console.info(Statics.pick(staticA).toString());
Console.info(Statics.pick(new B()).toString());
Console.info(new Statics().ordinary().toString());
Console.info(Statics.optional().toString());
