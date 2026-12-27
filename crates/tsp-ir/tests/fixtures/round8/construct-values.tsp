class C {
  value: Int = 0
  constructor(x: String) { this.value = x.length + 100 }
  constructor(x: Int) { this.value = x + 10 }
}
class D extends C {
  bonus: Int = this.value + 1
  constructor(x: Int) { super(x + 1); this.value += this.bonus }
  constructor(x: String) { super(x); this.value += this.bonus }
}
interface IntCtor { new (x: Int): C }
interface Both {
  new (x: Int): C
  new (x: String): C
}
function make(ctor: Both): String {
  return new ctor(5).value.toString() + "," + new ctor("ok").value.toString()
}
function pick(ctor: IntCtor): IntCtor { return ctor }
class DefaultBase { constructor(public value: Int = 40) {} }
class DefaultDerived extends DefaultBase { result: Int = this.value + 2 }
interface DefaultCtor { new (ignored: Int): DefaultDerived }
function withDefault(ctor: DefaultCtor): Int { return new ctor(123).result }
function main(): String {
  const ci: IntCtor = C
  return new ci(5).value.toString() + "," + make(C) + "," + make(D) + "," + new (pick(D))(9).value.toString() + "," + withDefault(DefaultDerived).toString()
}
