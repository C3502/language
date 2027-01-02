# TSP 语言规范

规范基线 v0.1.69，更新于 2027-01-01。

本轮修订：完善代数效应与能力系统三项细则——引入 `std` 标准接口 `CatchContext`（`ctx.resume` / `ctx.throw` 替代裸 `resume`，`effect` 操作允许声明 `@Throws`）、高阶 Handler 复用的效应差集 `injects(arg) \ injects(param_type)`、以及 `.tsp` 声明允许省略 `@Throws(...)` 并自动聚合与 `.d.tsp` 合成（§1.7.6、§1.13.10、§1.15.4、§4）。

第 1 章定义语言规则，第 2 章列出候选方案，第 3 章记录仍需决定的问题，第 4 章提供形式化语法入口（唯一事实来源为 [grammar.ebnf](grammar.ebnf)）。编辑器行为和当前实现范围见 [项目 README](README.md)。

---

# 1. 语言规则

## 1.1 语言定位与设计原则

- 以 TypeScript 为语法基础，在其基础上增加或删除语法。
- 尽量沿用 TypeScript 熟悉的语法和开发体验；能通过现有语言能力解决的问题，不轻易增加新的关键字或隐式机制。
- 保留 `this`，不引入 `Self` 或 `self`。

## 1.2 变量声明与作用域

- 删除 `var`，普通变量声明仅保留 `let` 和 `const`。
- 变量采用块级作用域；禁止在声明前访问变量；禁止隐式声明全局变量。
- 保留 TypeScript 的变量类型推导、类型标注和数组/元组解构语法；删除对象解构。

```ts
let count = 0
const name = "Hello"
```

## 1.3 类型系统与基础类型

- 删除 `Number` 与 `BigInt`（及小写类型别名 `number`、`string`、`boolean`、`bigint` 与大整数字面量后缀 `n`）；类型标注与类型推导统一使用大写基础类型名称。
- 数值基础类型拆分为 `Int` 与 `Float`：
  - `Int`：固定 64 位有符号整数（`i64`），算术溢出、除以 `0` 或 `MIN_VALUE / -1` 触发 Trap；通过同名 `namespace Int` 合并细分定宽整数类型：`Int.Int8`、`Int.Int16`、`Int.Int32`、`Int.UInt8`、`Int.UInt16`、`Int.UInt32`、`Int.UInt64`。
  - `Float`：IEEE 754 64 位双精度浮点（`f64`），包含 `NaN`、`Infinity`、`-Infinity` 与有符号零；通过同名 `namespace Float` 合并细分定宽浮点类型：`Float.Float32`。
- 数值字面量与运算规则：
  - 整数字面量（如 `42`、`0xff`）默认推导为 `Int`，在显式 `Float`（或目标定宽数值）上下文允许直接适配；带小数点或指数的字面量（如 `1.0`、`1e5`）为 `Float`。
  - `Int` 与 `Float`（及不同定宽数值类型）之间禁止隐式混算，须显式转换。
  - `Int / Int` 执行向零截断的整数除法并返回 `Int`（除以 `0` 或 `MIN_VALUE / -1` 触发 Trap）。
  - 位运算（`&`、`|`、`^`、`~`、`<<`、`>>`、`>>>`）仅整数类型支持，`Float` 不支持。
- `Int`（含 `Int.*`）、`Float`（含 `Float.*`）、`String`、`Boolean` 的构造暂设为 `private constructor()`：既禁止 `new Int(value)` 等包装对象构造，也禁止将任意数据转换为基础类型的函数式调用；显式转换方案留待后续规划。
- 基础类型全部删除 `valueOf()` 与本地化方法（`toLocaleString`、`localeCompare`、`toLocaleLowerCase`、`toLocaleUpperCase` 等留待后续 `std/intl`）。

```ts
let age: Int = 18
let ratio: Float = 3.14
let name: String = "Zero"
let enabled: Boolean = true
```

## 1.3.1 联合类型与枚举

- 联合类型使用 `A | B` 语法，交叉类型使用 `A & B` 语法（支持可选前导 `|` / `&`），配合 `type` 别名命名组合类型；不引入 `@Transparent` 宏。优先级沿用 TypeScript：`[]` / `[K]` 高于 `&`，`&` 高于 `|`，`|` 高于条件类型（`extends ? :`）。
- 联合类型和交叉类型均保留成员原本的运行时表示与值/引用语义，不引入包装或标签。标准库中的 `Optional<T>`、`Nullable<T>`、`Nullish<T>` 与 `Awaitable<T, E>` 均由 `std/types` 以 `export type` 别名定义；不再提供 `Union`、`Intersection` 别名，联合与交叉类型直接使用 `A | B`、`A & B` 语法。
- `enum` 仅支持传统常量枚举和带标签联合枚举两种形式，两者不得在同一 `enum` 声明中混用。常量枚举支持从 `0` 自动编号（如 `enum Fruit { Apple, Orange }`），显式指定数字后后续省略初始化器的成员继续递增，字符串成员后须显式初始化；带标签枚举支持携带数据。
- 带标签枚举的所有成员声明必须带括号，包括无数据成员（如 `None()`）；带数据成员如 `Some(value: T)`。
- 带标签枚举成员可通过模式匹配解构载荷，见 1.10。V1 的带标签枚举不定义实例方法。

```ts
type Value = Int | Float | String | Boolean
enum Result<T, E> { Ok(value: T), Err(error: E) }
enum Direction { Up = 0, Down = 1 }
```

## 1.3.2 类型声明与编译期类型计算

- 恢复 `type` 不可变类型别名声明，删除 `keyof` 类型运算符；不引入 `interface Name = T`。`typeof` 仅保留类型位置的静态类型提取；运行时 typeof 删除。
- `type` 声明分为两种纯编译期形式，均不创建名义身份或运行时实体：
  - 纯类型别名：`type Name<Params> = TypeExpr`，与 TypeScript 严格一致，不允许 `: Bound` 返回约束，也不允许将 object type literal 直接作为别名结果，例如 `type Name = { ... }`；对象契约必须使用 `interface`。
  - 类型计算块：`type Name<Params>[: Bound] { ... }`，取代原类型计算接口；所有类型级控制流均位于类型计算块内，不提供 `= match (...)` 简写。
- 类型计算块直接在块体中使用 `return` 返回类型；每次实例化只返回一个类型，允许不同控制流路径各有 return。所有正常路径必须返回类型，不允许隐式返回；`return never` 合法，不可达代码报错。
- 类型计算块内部仅允许单行局部 `type Local = T` 别名（`TypeStatement`，禁止嵌套类型计算块）、`return TypeNode`、`match (T) { ... }` / `yield` 与条件类型 `T extends U ? X : Y`；禁止类型级循环、异常或异步，不支持类型级 `const`/`let` 和赋值。
- 可选 `: Bound` 为返回值提供类型上界约束，在声明时静态证明：每条返回路径均须满足 `Result instanceof Bound`（依据参数约束、`match` 收窄、`infer` 约束及有界递归）。该约束不拓宽具体求值结果，并为未解析的泛型实例化提供可信上界（例如 `type AwaitedError<T>: Error { ... }` 可用于 `Promise<Awaited<T>, AwaitedError<T>>`）。
- `interface` 声明收敛为三种互斥形式：对象契约接口（名义类型、显式 `implements`、支持默认方法）、函数签名接口（结构兼容、匿名调用签名）与构造签名接口（结构兼容、`new (...)` 及可选静态侧具名成员契约）。接口不再承载编译期类型计算，移除 `return`、局部 `type` 与 `if`。
- 函数签名接口采用匿名调用签名，支持泛型及重载；禁止内联箭头函数类型。
- 类型级 `match` 支持 `infer`，必须穷尽；块分支中的 `yield` 仅交付当前 match 的结果，外层 `return` 结束整个类型计算。infer 绑定仅在对应分支内有效。
- 匹配函数类型必须引用单独声明的具名函数接口，禁止在模式内直接写匿名调用签名或箭头函数类型。
- 类型计算仅在编译期执行，不产生运行时实体，不允许运行时变量访问、副作用、异步或生成器行为；支持递归及联合类型自动分发，见 1.3.4。

```ts
interface Callback {
  (a: Int): String
}

type Identity<T> = T

type Awaited<T> {
  return match (T) {
    Promise<infer V, infer E> => Awaited<V>,
    _ => T,
  }
}
```

```ts
interface Callable<P, R> {
  (...args: P): R
}

type ReturnType<F> {
  return match (F) {
    Callable<infer P, infer R> => R,
    _ => never,
  }
}

type AwaitedError<T>: Error {
  return match (T) {
    Promise<infer Value, infer Failure> => Failure | AwaitedError<Value>,
    _ => never,
  }
}
```

## 1.3.3 泛型 RTTI、类型检查与转换

- 删除 `any`；保留 `unknown`（顶层类型）、`never`（底层类型）及 `void`（无有效返回结果）。外部数据与原生模块须经过类型检查或受控边界，不得以 any 绕过类型系统。
- 泛型保留可观察的运行时类型信息，不采用完全擦除，不强制单态化；允许共享执行代码及不改变可观察行为的按需优化。同一具体类型共享类型描述符；泛型函数可通过隐藏描述符传递实现运行时检查。泛型类型参数不是构造器值，禁止 `new T()` 和 `T()`。
- 运行时 `value instanceof T` 检查值是否满足目标类型，遵守静态型变规则；支持具备可判定运行时信息的泛型类型、联合类型（OR）和交叉类型（AND），不可可靠判定的类型不得假装检查成功。具体描述符布局与反射 API 后续设计。
- 类型计算使用 `match` 模式匹配与条件类型 `T extends U ? X : Y`，不引入 `is` 关键字及类型级 `if`。
- `typeof` 仅在类型位置提取表达式静态类型，包括 `typeof Class` 的构造器类型；删除运行时 typeof，不返回字符串或 TypeInfo。未来反射 API 独立设计。
- `as` 为受检查的类型转换，不创建对象或改变数据；静态安全无需检查，静态不可能时报错。动态检查失败触发 Trap；不产生 CastError；不引入 as?。

## 1.3.4 类型计算、泛型推导与空安全

- `type Name = T` 可在模块、`namespace` 或类型计算块内声明。类型计算块的局部声明使用单行别名，见 1.3.2。
- 类型级 `match (T)` 自动对联合类型的规范化成员分发，分支内 T 收窄为当前成员，不改变原绑定；可提前以 type Original = T 保存整体类型。普通类型、元组、交叉类型、带标签及常量枚举不拆分；never 分发为空并返回 never。结果合并为联合类型，去重、展平并消除 never。禁止 `match (...T)`。可用元组包装避免分发。运行时 match 不变。
- 类型模式按可赋值关系匹配，结构推导使用 infer；支持 infer E extends Constraint（不满足则模式失败）、重复同名 infer 要求类型等价、元组尾部 ...infer Rest。函数模式须引用具名函数接口；重载结果合并全部签名，关联提取细节待定。
- 泛型从实参、接收者、回调、上下文及约束推导；优先显式实参，其次约束求解，最后默认值。普通调用不自动合成联合或退化到 unknown/Object；明确共同类型可推导，否则报错。显式泛型从左向右绑定，省略尾部须有默认值，不引入占位符或可变泛型参数。
- const 基础字面量保留精确类型，let 拓宽；显式标注优先。数组字面量默认推导可变 Array，元素拓宽，异构元素允许内部联合。禁止 as const；精确只读元组通过显式标注。普通 as 仍为受检查转换。
- 元组固定长度，支持具名元素（名称不影响身份）、可变与 readonly 形式；禁止改变长度。可变元组与 Array 不变，只读元组与 ReadonlyArray 协变；允许可变到只读视图。常量索引静态检查，动态索引返回元素联合并运行时检查越界，越界触发 Trap。
- 保留受限索引访问类型 T[K]：类/接口成员遵守访问控制，元组常量索引、数组及元组 Int 索引、联合字面量索引支持；任意 String 索引禁止。联合目标所有成员须支持索引，否则先分发。keyof 不恢复。
- null 与 undefined 严格空检查；`Nullable<T>`、`Optional<T>`、`Nullish<T>` 由标准库 `std/types` 的 `type` 别名表达（`T | null`、`T | undefined`、`T | null | undefined`）。可选参数内部为 `Optional<T>`；默认参数省略或传 undefined 时采用默认值。保留 ?.、??、??=，删除后缀非空断言 !。
- 类、普通对象接口、带标签及常量枚举为名义类型；对象接口须显式 implements；函数接口、构造接口、元组结构兼容。联合类型、交叉类型、`type` 别名及类型计算块结果不引入独立名义身份。
- 类型计算支持递归、缓存、循环检测及实现定义的深度、实例化与分发预算；普通递归名义类型不受类型计算循环规则限制。

```ts
type Exclude<T, U> {
  return match (T) {
    U => never,
    _ => T
  }
}

type Result = Exclude<Int | String, String>
```

## 1.4 类、接口与对象模型

- 类与接口系统整体沿用 TypeScript 规则，另增加 interface 默认方法实现能力。
- 类通过 `implements` 实现接口；接口之间通过 `extends` 继承接口；类之间通过 `extends` 继承类。
- 接口只允许通过 `implements` 由类实现；不引入 `extend Type implements Interface`，也不引入其他为已有类型追加接口实现的机制。
- 删除语言层面的原型链编程模型：不向语言用户暴露 `__proto__`、`Object.prototype`、`Function.prototype`、`Class.prototype` 等原型操作；删除 `Object.create()` 的原型构造能力以及 `Object.setPrototypeOf()`、`Object.getPrototypeOf()`；禁止普通函数作为构造函数。
- 保留类继承、`extends`、`super`、`implements` 和 `instanceof`。底层运行时可以内部使用原型链实现类继承，但不向本语言用户暴露。

```ts
interface Equatable<Operand> {
  equals(operand: Operand): Boolean

  notEquals(operand: Operand): Boolean {
    return !this.equals(operand)
  }
}

class User implements Equatable<User> {
  constructor(public id: Int) {}

  equals(operand: User): Boolean {
    return this.id === operand.id
  }
}
```

- 删除所有对象字面量表达式，包括空对象、属性简写、计算属性名、对象展开及字面量方法；类实例不得对象解构。数组字面量、数组/元组解构及枚举载荷匹配保留。
- interface 内禁止内联箭头函数类型（包括泛型参数及方法参数内）；可调用方法采用标准方法签名，可引用具名函数签名接口。

## 1.4.1 泛型多继承与交叉类型

- 普通对象接口支持固定数量的泛型父接口，例如 `interface Combined<A, B> extends A, B {}`；实例化时检查父类型合法性、循环继承、重复父接口及成员冲突。V1 不支持泛型剩余参数或泛型参数包展开；普通函数剩余参数、注解展开和元组剩余模式不受影响。
- 交叉类型表示同时满足全部类型约束。允许类、对象接口、函数接口、基本类型、字面量、元组、联合类型及泛型参数作为约束。约束顺序无关，嵌套展开、去重、消除冗余父类型，`unknown` 为单位元，`never` 为吸收元。已证明互斥的约束化简为 `never`，其余约束保留。
- 目标为交叉类型时，源类型须满足全部约束；交叉类型可赋值给任一约束。类与接口的组合允许子类满足额外接口；不得仅因基类未实现接口就判为 never。无继承关系的两个单继承类互斥。联合约束按成员分发，可延迟展开以避免组合爆炸。
- 普通类 `implements` 或普通接口 `extends` 交叉类型（或展开为交叉类型的 `type` 别名），仅当其展开后全部为合法普通对象接口时允许，等价于直接列出这些接口；包含类、基本类型等约束时禁止此用法。
- 成员视图合并公开成员，不安装默认实现。不同名称直接合并；同名只读属性取交叉；同名可变属性要求类型等价，否则契约不兼容；只读与可变组合须保证可变契约满足只读契约。不同参数的方法形成重载；相同参数的方法取返回类型的交叉，异步拒绝须同时满足双方 Promise 契约。默认方法冲突由实际实现类解决。
- 函数签名接口组合要求同时满足全部调用签名。固定长度元组可逐元素组合，但不得破坏可变元组的写入安全；不同长度固定元组互斥。
- 泛型型变由编译器自动推导，不新增 in/out 修饰符。只输出协变，只输入逆变，读写兼有不变；Promise<T,E> 在无公开写入口时双协变，Array、Map、Set 不变，ReadonlyArray 协变，Awaitable 及联合/交叉类型对其类型参数协变。复杂递归型变算法待定。
- 交叉类型支持 `instanceof` 和 `match` 类型模式，运行时检查展开为全部约束的合取；只有全部约束可可靠运行时判定时才允许，不得因泛型擦除产生错误结果。

## 1.5 `this` 与实例方法

- `this` 仅允许在 `class` 和 `interface` 的合法成员上下文中使用；普通函数和模块顶层不提供自己的 `this` 绑定。
- 实例方法提取时自动绑定提取时所属的实例和方法；方法可以作为一等函数传递；调用者不得重新指定其 `this`。
- 接口默认方法遵循相同的自动绑定规则。
- 同一实例的同一个方法重复提取时，函数引用稳定且相等：`==`、`===` 均为 `true`，`!=`、`!==` 均为 `false`。不同实例的绑定方法具有不同引用。
- 具体采用缓存还是其他实现方式不作限制。

```ts
import { Console } from "std/process"

class Counter {
  count = 0

  increment(): void {
    this.count++
  }
}

const counter = new Counter()
const a = counter.increment
const b = counter.increment

a()
Console.info(counter.count) // 1
Console.info(a === b)       // true
```

## 1.6 相等运算符

`==` 与 `===` 同义，`!=` 与 `!==` 是其逻辑否定。比较不进行隐式类型转换。协议分派见 1.9，默认比较规则见 1.14.4。

## 1.7 函数相关限制

- 函数不提供隐式 `arguments` 对象，使用剩余参数替代。
- 删除语言内建的 `call()`、`apply()`、`bind()` API；普通用户自行定义同名方法不受限制。
- 普通函数沿用 TypeScript 的显式闭包机制；不增加通用 `@Lazy` 或 `@Evaluation` 参数注解。
- 语言本身不定义全局 `eval` 函数。未来如需动态代码执行，由运行时提供 API，而不是语言规范要求。

```ts
function sum(...values: Int[]): Int {
  return values.reduce((a, b) => a + b, 0)
}

const callback = () => doSomething()
```

## 1.7.1 函数重载

- 采用真正的函数重载：每个具体重载签名必须具有独立实现体，不采用 TS 多个签名共享单一实现体的机制。
- 类方法同样适用；接口抽象契约可仅声明签名，具体实现或接口默认实现须覆盖对应重载。外部声明的规则待定。
- 普通函数、实例方法、静态方法及构造函数均支持重载；支持泛型重载。禁止仅凭返回类型或参数名称区分重载，重复等价参数签名报错。
- 编译期收集候选，检查参数数量、泛型推导与约束、类型兼容性，优先选择更具体的候选；等价匹配时非泛型优先、不需要补充默认参数优先、固定参数优先于剩余参数。无法确定唯一最优候选时报错，不依赖声明顺序。
- 采用静态分派，不自动进行运行时重载选择。联合类型实参必须整体匹配一个签名，或先进行类型收窄。
- 支持通过上下文函数类型选择单个重载，也允许完整重载集合作为一等函数传递；调用仍按静态类型解析。抽象接口调用签名无需实现体。
- 完整实例方法重载集合遵循自动绑定及稳定引用规则；单个重载与集合之间的引用身份待定。

```ts
function format(value: String): String {
  return value.trim()
}
function format(value: Int): String {
  return value.toString()
}
```

## 1.7.2 函数声明、表达式、参数与闭包

- 保留 `function` 声明、泛型、递归、嵌套声明和返回类型推导。函数声明在所属块级词法作用域内提升，允许声明前调用及相互递归；变量声明仍禁止声明前访问。函数声明绑定不可重新赋值，同作用域同名声明按重载规则处理。
- 删除普通匿名及命名 `function` 表达式；保留 TypeScript 风格的箭头函数（表达式体、块体、泛型、上下文类型推导及 async 箭头语法）。匿名 Generator 函数表达式保留，不受本条删除规则约束。
- 普通参数、默认参数、可选参数 `?`、剩余参数、数组/元组解构参数及调用时展开沿用 TS。默认值每次调用按需计算；可选参数可由编译器内部联合类型表示。参数绑定允许重新赋值。
- 普通函数实参从左到右立即求值；延迟求值须显式传递闭包，不引入通用延迟参数注解。
- 闭包沿用 TS 词法作用域，捕获变量绑定而非复制当前值；箭头函数允许捕获合法外层类或接口成员的 `this`。普通函数建立 `this` 隔离边界，不可直接访问外层 `this`，但可捕获显式保存的实例变量。
- 保留 `void`、`never` 等返回类型；函数返回类型推导复用全语言统一公共类型规则。无法确定公共类型时要求显式类型，不自动生成匿名联合结果类型。要求返回值的函数必须检查所有正常结束路径均产生符合要求的返回值。

```ts
interface CounterCallback {
  (): Int
}

function createCounter(): CounterCallback {
  let count = 0
  return () => ++count
}

function greet(name: String = "World"): String {
  return `Hello ${name}`
}
```

## 1.7.3 Generator 与迭代器协议

```ts
export enum IteratorResult<T, R = void> {
  Yield(value: T),
  Done(value: R),
}
export interface Iterator<T, R = void,
  Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>> {
  next(): Output
}
export interface Iterable<T, R = void,
  Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>> {
  iterator(): Iterator<T, R, Output>
}
```

- 使用普通接口及 `iterator()` 作为迭代协议，不采用 JavaScript 的符号迭代协议作为语言内建协议。`for...of` 获取迭代器并调用 `next()`，消费 Yield 值，遇到 Done 结束，不消费最终返回值。
- 保留 `function*` 声明和匿名生成器表达式，不引入生成器箭头语法。调用生成器函数创建对象，函数体在首次 next 时开始执行。
- 支持单向产出、暂停与恢复、最终 return 值、`yield*` 委托及既有 `yield match` 规则。V1 不支持 next(value)、接收 yield 表达式的输入或外部注入异常。
- 禁止生成器重入；结束后不可重新启动。
- V1 不引入 `close()`；Generator 通过 `Disposable<void>` 提供终止与清理能力，详见 1.7.4。
- 支持 async function*；同步与异步共用 Iterator、Iterable、Generator，不引入独立 Async 系列接口。普通迭代器允许混合返回同步结果和 Promise；具体生成器的执行模式固定。

## 1.7.4 统一资源释放协议

```ts
export interface Disposable<R extends Awaitable<void, Error> = Awaitable<void, Error>> {
  dispose(): R
}
```

- `Disposable` 为 `std/types` 导出的标准接口，`dispose()` 为唯一释放协议方法；不引入 `AsyncDisposable`、`disposeAsync()` 或 `close()`。同步返回 `void`，异步返回 `Promise<void>`；允许省略泛型参数，具体类按实际方法签名检查。
- `using` 仅接受静态可确定为同步释放的资源；`await using` 接受同步、异步或两者的联合返回类型，并等待释放完成。允许 `null`、`undefined`，空值不注册释放，非空成员必须满足协议。
- `using` / `await using` 采用块级、不可重新赋值的 const 绑定；必须初始化，不提升，支持类型推导与显式标注，V1 不支持解构。不引入所有权或借用检查，不保证 GC 自动调用 dispose。
- `dispose()` 必须幂等，由具体实现保证；异步释放尚未完成时重复调用应等待同一次释放操作。
- 同步和异步资源共享释放栈，按成功注册的逆序（LIFO）逐个释放；异步释放必须等待完成，不自动并行。初始化失败时释放此前已注册的资源。
- 正常退出、return、未处理的 await 拒绝、离开作用域的 break/continue 及 match 的 yield 均触发相应作用域释放；match yield 先计算结果，再释放，最后交付结果。Generator yield 和 await 仅暂停，不触发释放。
- Iterator 不强制继承 Disposable；for...of 提前退出（break、return、拒绝传播等）时自动释放具备 Disposable 能力的实际迭代器，而非原始 Iterable。正常耗尽不额外释放，continue 当前循环不释放。协议识别机制待定。
- Generator 继承 Disposable<void>。Created 状态释放直接终止而不执行函数体；Running 状态释放报运行时错误（禁止重入）；Suspended 状态释放终止并执行清理（finally 与内部 using）；Completed/Disposed 状态释放无操作。Disposed 不可恢复。
- V1 禁止 Generator 的 finally 中向该生成器产出值（包括委托产出）；属于 match 的 yield 不受影响。
- 释放失败的传播与聚合见 1.14.2；同步 `dispose()` 的 `@Throws(E)` 与异步释放拒绝遵循 1.7.6 的统一错误模型。

## 1.7.5 异步函数与类型安全 Promise

```ts
// Awaitable<T, E extends Error = never> 由 std/types 导出。
export type Awaitable<T, E extends Error = never> = T | Promise<T, E>
// Promise<T, E extends Error = never> 为 std/async 导出的标准库类。
```

- 支持 `async` 函数、箭头函数、方法及生成器。异步函数调用后立即开始执行并返回 `Promise`，异步生成器仍为惰性执行。成功与拒绝类型可推导或显式声明。
- `await` 只展开真正的 `Promise`。等待普通值时，经异步队列恢复并返回该值。`Promise.all` 在 `SettleMode.AllSettled` 模式下使用带标签结果枚举 `Promise.SettledResult`。
- for...of 仅接受确定同步的迭代器；for await...of 支持同步、异步及混合迭代，提前退出时等待释放。异步生成器 next 请求 FIFO 串行处理，dispose 纳入队列，不自动取消正在等待的操作。同步生成器禁止重入。
- 保留协作式 AbortController/AbortSignal；AbortController 可通过 Disposable 释放时发出取消信号。不引入 Promise.cancel；第一版采用单执行上下文协作式并发，运行时与语言规范解耦，多线程和结构化并发后续设计。

## 1.7.6 统一错误模型：`@Throws` 同步错误 + `Promise<T, E>` 异步错误

- 不引入 Result 或额外错误传播运算符。Error 保留为普通错误对象，`Promise<T, E extends Error = never>` 是异步可恢复错误的统一通道；同步可恢复错误由编译器内建宏 `@Throws(E1, E2, ...)` 与 `throw` 语句构成独立的静态检查通道（完整宏规则见 1.13.10）。同步函数可以直接返回 Promise.resolve 或 Promise.reject，不必声明 async。
- 在 `.d.tsp` 声明文件与 `interface` 中，未标注 `@Throws` 的同步声明表示绝不抛出可恢复错误（等价于 `@Throws(never)`）；在 `.tsp` 实现文件中，函数、方法、构造器与 getter/setter 的声明头**允许省略 `@Throws(...)`**（与 `@Inject(...)` 完全对称）：省略时编译器从函数体自动向上聚合所有未捕获的 `throw` 与下游 `@Throws` 错误（LSP Hover 实时展示完整推导结果，`.d.tsp` 生成器自动合成 `@Throws(...)`）；显式写 `@Throws(E1, E2, ...)` 视为契约上限（类型引用实参须为 `Error` 子类型，多个参数取并集，函数体超出声明则报错）；显式写 **`@Throws(never)`** 锁死为绝不抛出，漏写 `try/catch` 当场报错。
- 模块顶层代码中未捕获的 `@Throws` 错误仍为编译期错误（在调用点报错并附根源次要位置）；在 `async` 函数/异步生成器中未捕获的 `@Throws` 自动汇入其 `Promise` 拒绝类型 `E` 并触发同层 `try/catch`。
- `async` 函数内允许 `throw e`，语义等价于 `return await Promise.reject(e)`：触发同层 `try/catch` 的拒绝处理，并与 `return Promise.reject(e)` 直接返回拒绝、不触发同层 `catch` 的语义明确区分。
- await 成功产生 T；拒绝时中止当前路径，查找最近匹配的 catch，执行必要的 finally 与资源清理；未处理的拒绝自动拒绝当前 async 函数的 Promise。推导 E 时合并未处理的 await 拒绝与返回 Promise 的拒绝，消除冗余子类型。显式返回契约必须覆盖这些错误。
- 保留 try/catch/finally、多 catch、类型模式、OR、守卫、推导绑定和末尾无绑定 catch；守卫不保证覆盖，未匹配继续传播，同组后续 catch 不捕获前一处理器产生的拒绝。同步函数允许 try/catch/finally：当 `try` 体存在可抛出的错误源或 `effect` 控制流效应操作时 `catch` 可用，否则沿用原规则不可用。同步 `try/catch`、异步 `await` 拒绝与 `effect` 控制流效应统一共用同一套 `try/catch/finally` 语法（`try` 亦可作为表达式以尾表达式取值，`return` 始终表示从当前外层函数返回，详见 1.13.10）。
- return Promise.reject(e) 直接返回拒绝并由 async 结果吸收，不触发同一 try 的 catch；return await Promise.reject(e) 或 await Promise.reject(e) 则触发正常拒绝处理。finally 保留原控制流覆盖语义；using 的释放失败处理见 1.14.2。
- 保留 `Awaited<T>` 与 `AwaitedError<T>`（由 `std/types` 导出），以类型计算块递归提取成功值与拒绝类型（`AwaitedError<T>: Error` 声明期证明返回上界）；联合类型自动分发。Promise 的 resolve、then 与 async return 吸收真正的 Promise，不吸收 Thenable。
- 不为 Disposable、Iterator 或普通函数接口增加同步异常泛型（同步错误效果由 `@Throws` 宏表达，见 1.13.10）。运行时故障不是可捕获的 Promise 拒绝或 `@Throws` 错误；故障边界、as 失败、索引越界与释放失败见 1.14。

```ts
@Throws(ParseError)
function parsePort(text: String): Int {
  if (text.length == 0) throw ParseError()
  return 0
}

function fallback(text: String): Int {
  try {
    return parsePort(text)
  } catch (e: ParseError) {
    return 0
  }
}

async function load(text: String): Promise<Int, ParseError> {
  return parsePort(text)
}
```

```ts
async function load() {
  try {
    return await request()
  } catch (e: NetworkError) {
    return Promise.reject(e)
  } finally {
    await cleanup()
  }
}
```

## 1.7.7 构造器类型与可选 new

- 类在类型位置表示实例类型，在值位置表示构造器值；类型位置的 `typeof Class` 提取构造器静态类型。普通函数不能作为构造器。
- 类构造器值及构造签名接口类型的值均可使用 `new C(args)` 或 `C(args)` 实例化，两者语义完全相同；静态类型决定调用类别，不引入自定义普通调用行为。禁止 `new T()` 和 `T()`，其中 T 为泛型类型参数。
- 构造签名必须保留 `new`，支持泛型、重载及普通参数规则；允许附带静态侧具名属性和方法契约，不允许默认实现或混合普通匿名调用签名。静态侧契约无需写 static。
- 构造器签名结构化兼容：参数逆变，实例返回协变，覆盖目标全部重载；静态成员满足契约，可变静态属性类型等价。公开可实例化构造签名不接受抽象类或私有/受保护构造器。V1 不引入 abstract new 或 static implements。
- 构造器可声明 `@Throws(E)`，此时 `new C(...)` / `C(...)` 成为可抛出 `E` 的表达式，调用与捕获规则同 1.7.6；类字段默认初始化表达式若调用 `@Throws(E)`，要求构造器声明覆盖性的 `@Throws`。
- 类字段上的 `@Inject`（`@Inject readonly x: T` 或 `@Inject("tag") readonly x: T`）与实例字段初始化表达式的能力需求归入该类的构造需求；构造器也可用 `@Inject(...)` 显式声明契约。子类继承父类时自动合并父类的构造需求（能力宏详见 1.13.10）。
- 构造签名类型匹配必须引用具名接口。固定泛型参数 P 可表达参数元组，不属于泛型剩余参数。
- 标准库 `Constructor`、`InstanceType`、`ConstructorParameters` 由 `std/types` 导出，采用具名构造签名及 `type` 类型计算块；重载提取规则待定。

```ts
interface Constructor<T, P extends unknown[] = []> {
  new (...args: P): T
}
interface BoxConstructor {
  new <T>(value: T): Box<T>
}
function create<T, P extends unknown[]>(ctor: Constructor<T, P>, ...args: P): T {
  return ctor(...args)
}
```

## 1.7.8 尾随闭包与链式调用

- 尾随闭包严格为同步、无参数箭头函数表达式的语法糖，作为最后一个实参；每次调用最多一个。支持普通函数、方法、构造器及返回可调用值的表达式。无其他实参时可省略圆括号。
- 开始的 `{` 必须与调用表达式末尾处于同一行；尾随闭包属于后缀调用表达式，结束后可继续成员访问、索引、调用及跨行链式调用；ASI 不截断以点号继续的链。每次调用可独立携带尾随闭包。
- 实参求值、重载解析和返回类型遵循普通调用。闭包按词法作用域捕获变量及合法的外层 `this`，`return` 退出当前闭包。
- 禁止异步尾随闭包，不支持前置或后置 `async` 修饰尾随闭包，也不根据上下文隐式推断 async。尾随闭包自身禁止 `await` 和 `await using`，外层函数是否异步不影响该规则；内部独立的异步函数或异步箭头函数不受影响。允许调用异步函数或返回 Promise，但闭包自身始终为同步箭头函数。需要异步回调时，必须使用普通异步箭头函数作为实参。

```ts
Column {
  Text("Hello")
  Button("Continue").onClick { navigate() }.width(200)
}
  .padding(24)
execute(async () => { await sleep(1000) })
```

## 1.7.9 闭包尾表达式隐式返回

- 普通箭头函数块体及尾随闭包允许最后一个未带显式分号的表达式隐式返回；显式分号丢弃结果，ASI 不得改变尾表达式语义。显式 return 保留，空闭包或无值结束为 void。
- 明确要求 void 的闭包上下文可丢弃尾表达式结果；无上下文时按正常返回类型推导。异步闭包按 Promise 成功值与异常效果规则处理。
- 普通具名函数、类方法及 `type` 类型计算块仍要求显式 return；match 分支支持尾表达式隐式交付结果，详见 1.11。隐式返回与显式返回采用相同的作用域资源清理与异常传播规则。

## 1.8 注释、分号与其他语法

- `//` 开始行注释，持续到行尾。`/* ... */` 为块注释，以遇到的第一个 `*/` 结束。块注释中的换行参与自动分号插入和其他依赖换行的语法判断。
- `/** ... */` 是文档注释的书写形式，词法上遵循块注释规则。标准库公开声明的文档要求见 1.17。
- 删除 `with` 语句。
- 删除内建 `new Function()` 动态函数构造能力。
- 删除 `delete` 运算符。
- 删除 `void` 运算符，但保留 `void` 类型。
- 保留自动分号插入（ASI），也允许显式分号。
- 暂时保留 `for...in` 与 `for...of`。
- `Reflect` 整体留待后续设计。

## 1.9 固定运算符协议

- 固定 TS 风格语法、优先级与结合性；删除全部六个运算符宏（@Fixity、@Operator、@OperatorPosition、@OperatorFixity、@OperatorReceiver、@OperatorEvaluation）。不允许自定义符号、优先级、结合性、右接收者或延迟求值。普通宏可生成协议实现，但不能修改解析语法。
- 编译器按标准库接口的名义身份识别协议，左操作数为接收者，复用静态方法重载；普通操作数从左到右各求值一次。
- `std/operator` 定义下列 20 个协议接口。接口使用英文全称及大驼峰命名，方法使用小驼峰命名。`Ordering` 的具体数值编码由实现决定。

```ts
export interface Addition<Operand = this, Output = this> {
  add(operand: Operand): Output
}
export interface Subtraction<Operand = this, Output = this> {
  subtract(operand: Operand): Output
}
export interface Multiplication<Operand = this, Output = this> {
  multiply(operand: Operand): Output
}
export interface Division<Operand = this, Output = this> {
  divide(operand: Operand): Output
}
export interface Remainder<Operand = this, Output = this> {
  remainder(operand: Operand): Output
}
export interface Exponentiation<Operand = this, Output = this> {
  exponentiate(operand: Operand): Output
}
export interface BitwiseAnd<Operand = this, Output = this> {
  bitwiseAnd(operand: Operand): Output
}
export interface BitwiseOr<Operand = this, Output = this> {
  bitwiseOr(operand: Operand): Output
}
export interface BitwiseXor<Operand = this, Output = this> {
  bitwiseXor(operand: Operand): Output
}
export interface LeftShift<Operand = Int, Output = this> {
  leftShift(operand: Operand): Output
}
export interface RightShift<Operand = Int, Output = this> {
  rightShift(operand: Operand): Output
}
export interface UnsignedRightShift<Operand = Int, Output = this> {
  unsignedRightShift(operand: Operand): Output
}
export interface Positive<Output = this> { positive(): Output }
export interface Negation<Output = this> { negate(): Output }
export interface LogicalNot { not(): Boolean }
export interface BitwiseNot<Output = this> { bitwiseNot(): Output }
export interface Equatable<Operand = this> { equals(operand: Operand): Boolean }
export enum Ordering { Less = 0, Equal = 1, Greater = 2, Unordered = 3 }
export interface Comparable<Operand = this> { compareTo(operand: Operand): Ordering }
export interface IndexReadable<Index, Output> { get(index: Index): Output }
export interface IndexWritable<Index, Value> { set(index: Index, value: Value): void }
```

- 算术及位运算按对应方法映射；一元 +、-、!、~ 分别映射 positive、negate、not、bitwiseNot。== 与 === 共用 equals，!= 与 !== 取其布尔反值；未实现 Equatable 的引用对象默认身份比较。大小比较调用 compareTo 一次，Unordered 时四种比较均为 false。
- 索引读写分别映射 get/set；只读容器仅实现读取协议。复合赋值由基础运算与写回派生，左值地址只求值一次；++/-- 由加减字面量 1 派生，前缀返回新值，后缀返回旧值。写回须满足存储类型。
- &&、||、?? 及对应赋值固定内建短路，不可重载；&&、|| 要求 Boolean。赋值、成员访问、可选链、条件表达式、as、instanceof、调用、new、await、yield 与展开不属于运算符协议。
- 删除独立 in 表达式，保留 for...in；不引入 satisfies、逗号运算符、as const 或后缀非空断言。

## 1.10 模式匹配的比较与结构语义

- `match (value) { pattern => expression, ... }` 按源码顺序尝试分支，执行首个模式匹配且守卫通过的分支。`match` 是表达式，允许丢弃结果。多分支选择使用 `match`，移除 `switch` 及其 `case`、`default` 和贯穿机制。
- 类型模式写作 `(name: Type)`，条件守卫写作 `pattern if (condition) => expression`。多模式用 `||` 连接并整体加括号，如 `(200 || 201)`。其中的类型模式各自保留括号，如 `((n: Int) || (n: String))`。
- 多模式的每个候选须绑定相同的名称，每个名称在单个候选中只绑定一次。绑定的位置和顺序可以不同。同名绑定须有明确的公共类型，也可提供合法的类型标注。
- 多模式按从左到右的顺序建立首个匹配的绑定，再求值整个分支的守卫。守卫失败时直接尝试下一分支。守卫与分支共享绑定，默认采用 `const` 语义，可显式使用 `let`。
- Pattern 负责声明式匹配，Guard 负责显式可编程判断。模式匹配不调用用户自定义相等运算符；守卫可调用普通函数及运算符。
- 字面量和常量枚举值采用内建 SameValueZero 比较，不进行隐式类型转换；`NaN` 匹配自身，`0` 与 `-0` 匹配，`null` 与 `undefined` 不匹配。
- 支持 `NaN`、`Infinity`、`-Infinity` 特殊内建常量模式；其他普通标识符为变量绑定，外部常量通过条件守卫匹配。特殊常量的名称遮蔽规则待定。
- 联合类型按可判定的运行时类型匹配；标签枚举按枚举身份、成员标签及递归数据模式匹配。
- 删除对象结构模式；类实例不得解构，match 与 catch 均不支持对象解构模式。
- 数组模式默认精确匹配长度；剩余模式最多一个且必须位于末尾。内部模式允许递归组合。

## 1.11 模式匹配的静态语义

- 所有 match 强制穷尽性检查，包括递归子模式；带守卫的分支不计入穷尽性证明。不可达分支及可证明冗余的多模式候选均为编译错误。
- 支持正向及排除式类型收窄；模式绑定自动推导类型，原始变量仅在能证明仍引用被匹配值时同步收窄。守卫失败不能直接排除整个模式覆盖范围。
- 公共类型推导全语言统一：优先检查上下文类型，其次相同类型（按统一字面量拓宽规则），再选择唯一明确的公共类型；无法确定时要求显式标注类型（如 `A | B` 或具名 `type` 别名）。不自动搜索项目中的枚举，不自动合成匿名联合结果，也不为通过检查而退化为 unknown 或 Object。
- 正常产生值的表达式及指向当前 `match` 的 `yield` 参与结果类型推导。分支块末尾未带显式分号的表达式等价于向当前 `match` 交付该值，显式分号丢弃结果。自动分号插入不改变此规则。无正常结果的路径不参与合并。类型级 `match` 同样适用，外层 `type` 类型计算块仍须显式 `return`。
- `yield` 作用于当前函数边界内最近的合法上下文。在 `match` 分支内交付匹配结果，在生成器上下文中暂停生成器。`yield*` 只用于生成器委托，`return` 退出外层函数或类型计算块。生成器可用 `yield match (...) { ... }` 一次产出整个匹配结果。
- 使用 match 结果时，所有可正常结束路径必须产生所需值；不允许隐式补充 undefined。忽略结果的表达式语句允许有值与无值分支混合；纯副作用 match 类型为 void。
- 控制流分析必须检查每条可正常结束路径，而非仅检查是否存在 yield。

---

## 1.12 模块系统与访问控制

### 1.12.1 ESM 与模块身份

- 每个源文件均为独立模块；无全局脚本，不引入 package、子包、module 声明或包级访问权限。目录仅组织文件。
- 保留 TS/ESM 的命名、别名、默认、星号、混合及副作用导入；保留声明导出、列表导出、别名、重新导出、`export *`、`export * as`。星号不包含 default，冲突不按顺序覆盖，显式导出可消歧。
- 完整保留 `export default`，每模块最多一个；支持命名或匿名类/函数声明及表达式。匿名默认函数仍是声明，不恢复普通函数表达式。
- 导入是不可重新赋值的实时绑定；模块内部导出 let 的修改对导入者可见。未导出的顶层声明仅本模块可直接访问。
- 类型专用导入和导出支持 `import type`、`export type`、内联 `type` 修饰及 `export type *`。类型专用导入不触发运行时初始化。
- 相对路径、显式文件路径、包内私有别名与裸模块标识符的解析顺序及包封装规则见 1.19；相同解析身份共享模块实例、绑定及类型身份。不支持 CommonJS。
- 动态 `import()` 仅接受编译期可确定的模块路径；支持顶层 await。`typeof import("./utils")` 是纯类型操作，不执行导入。

### 1.12.2 访问控制

- 类成员、构造器、访问器、静态成员支持 public（默认）、protected、private；protected 遵循 TS 的子类及接收者限制。private 是唯一私有声明方式，删除 # 私有字段，不允许借助索引、转换等普通语言操作绕过。
- 私有构造器仅在所属类合法上下文可调用；protected 构造器允许子类 super 调用，不允许外部直接实例化；有无 new 的权限相同。
- 模块顶层以 export 控制可见性，不允许 public/private 等顶层修饰符；不引入 internal、fileprivate、friend 或 package 权限。
- 接口成员始终公开；类必须以公开成员满足接口契约。默认实现及全局扩展不获得目标类私有或受保护成员访问权。

### 1.12.3 模块初始化、异常与循环依赖

- 采用 ESM 链接、实例化、求值及缓存模型；每个模块实例仅求值一次。允许循环依赖；函数声明遵循既有提升规则。确定必然发生的 TDZ 访问编译报错，否则发生模块初始化故障（具体报告方式待定），不以 undefined 掩盖。
- 顶层 await 使依赖模块等待异步初始化完成；循环依赖本身不是死锁。运行时检测可确定的模块初始化等待环，报告模块初始化死锁（具体报告方式待定）；不保证检测任意用户 Promise 或外部操作形成的间接死锁，不以任意超时判定死锁。
- 推导顶层 await 未处理的拒绝、静态依赖的初始化失败及顶层未捕获的 `@Throws` 错误（后者为编译期错误，见 1.7.6）。具体初始化故障与 Promise 拒绝边界待定。
- 静态依赖初始化失败向导入者传播，阻止其继续求值；静态 import 不可由普通 try/catch 包裹。动态导入返回 `Promise<typeof import("./target"), Error | E>`（E 为目标模块及其依赖的初始化异常集合），保留原始异常类型，不统一包装；加载、链接或运行时依赖解析失败暂以 `Error` 表达。
- 求值失败缓存原异常，不自动重试、不回滚已发生副作用；加载或链接失败的重试策略由加载器后续定义。

### 1.12.4 模块命名空间与 RTTI

- `import * as M` 及动态导入返回同一模块实例的特殊只读命名空间引用；导出成员实时读取，不允许赋值、增删或手动构造。可传参、返回、作为泛型实参，支持 `typeof M`、`typeof import("./m")`；名义身份由模块身份决定。
- 类型导出可通过限定名在类型位置引用，不因此成为运行时普通值；类型描述符由编译器管理。
- 普通导入提供所需运行时值及 RTTI；类型专用导入仅提供静态类型。需要运行时检查的 instanceof、as、构造或泛型实例化不能仅依赖类型专用导入；静态证明安全的 as 可使用类型专用导入。
- 编译器自动分析泛型参数的 RTTI 需求，跨调用传播并写入编译元数据；无需 reified。保留泛型实例 RTTI 的构造需要对应描述符，纯静态 identity 等无需描述符。类型元数据建立与顶层求值分离，但显式运行时 RTTI 操作仍要求普通导入。

### 1.12.5 全局接口扩展

- 支持带默认实现的全局接口扩展。扩展遵循既有冲突规则，独立于运行时执行顺序和原型链。
- 编译依赖图与运行时初始化依赖图分离。静态编译依赖图统一收集、检查全局扩展；动态导入不能改变已编译代码的全局类型环境。
- 类型专用导入参与静态编译图；纯类型增强可参与收集。带默认实现的增强须链接必要运行时代码，不得偷偷执行原模块顶层初始化；若实现依赖必须经初始化获得的值，要求普通导入，否则编译错误。
- 删除 `declare module` 的全部用途（已有模块增强及环境模块声明）；外部模块契约留待 FFI 设计，不恢复该语法。

```ts
declare global {
  interface Int {
    isEven(): Boolean {
      return this % 2 == 0
    }
  }
}
```

### 1.12.6 namespace

- 保留 TS 风格 namespace，仅为名称组织机制，不形成独立模块、包或权限层级。内部以 export 控制外部可见性；支持普通声明（类、函数、接口、枚举、变量、类型别名、`type` 类型计算块等），支持类型与值的限定名访问。
- 支持嵌套 `namespace Network { export namespace Http { ... } }` 及 `namespace Network.Http { ... }`；支持命名空间导出、导入、重新导出及类型专用导入。
- 同一声明作用域同名 namespace 合并，导出成员共享；未导出成员仅原声明块可见。重复成员遵循已有冲突与重载规则；不同模块同名 namespace 不自动合并。
- 类、接口、函数和枚举可与同名 `namespace` 合并，通过限定名访问关联类型及静态成员。合并不改变实例成员或布局。
- namespace 是编译器管理的特殊实体，支持 typeof；不能手动构造、继承、implements、动态添加或删除成员。导出的 let 可经 namespace 修改，const 不可修改；这与 ESM 模块命名空间的只读绑定不同。
- 各声明块运行时代码按出现顺序执行，共享合并后的 namespace；无独立模块生命周期，初始化异常计入所属模块或外围执行上下文。

```ts
export namespace Geometry {
  export class Circle {
    constructor(public radius: Float) {}
  }
}

class HttpClient {
  constructor(config: HttpClient.Config) {}
}
namespace HttpClient {
  export class Config {
    timeout: Int = 5000
  }
}
const client = HttpClient(HttpClient.Config())
```

## 1.13 注解与宏系统

### 1.13.1 注解声明与参数

- 引入 `annotation` 声明；注解是元数据，不是普通类，不可继承普通类或直接实例化。构造器描述参数，不执行任意运行时代码。
- 使用 `@Name` 或 `@Name(args)`；支持普通、默认和剩余参数。参数必须编译期可确定；普通 const 不天然等于编译期常量。
- 支持 Int、Float、String、Boolean、字面量、常量枚举、编译期常量数组与元组及其他注解值；禁止普通类实例、闭包、Promise、运行时变量。普通注解暂不支持直接传递类型引用；类型语法参数由宏处理。
- 普通注解、编译器内建注解、编译期宏均使用 @，但语义独立；不支持普通函数作为运行时 Decorator。

### 1.13.2 注解目标

```ts
enum AnnotationTarget {
  ClassDeclaration,
  ClassMethodDeclaration,
  ClassMethodParameterDeclaration,
  ClassGetterDeclaration,
  ClassSetterDeclaration,
  ClassFieldDeclaration,
  InterfaceDeclaration,
  InterfaceMethodDeclaration,
  InterfaceMethodParameterDeclaration,
  InterfaceGetterDeclaration,
  InterfaceSetterDeclaration,
  InterfaceFieldDeclaration,
  EnumDeclaration,
  FunctionDeclaration,
  FunctionParameterDeclaration
}
```

- 普通注解仅支持上述 15 种目标；未指定 @Target 时允许全部受支持目标。FunctionParameterDeclaration 仅指普通函数声明参数，不包括箭头函数、构造器或方法参数。枚举仅支持声明本身，不支持成员注解；不开放任意表达式、类型使用位置、局部变量、泛型参数等目标。
- 内建 @Target 本身具有 @Repeatable，接受多个目标；多个 @Target 的目标取并集并去重，顺序无关。普通可重复注解仍保留重复实例与源码顺序。

```ts
import { AnnotationTarget, Target } from "std"

@Target(AnnotationTarget.ClassDeclaration)
@Target(AnnotationTarget.ClassMethodDeclaration)
annotation Route {
  constructor(public path: String) {}
}

@Target(AnnotationTarget.FunctionParameterDeclaration)
annotation Inject {}
```

- 内建元注解作用于 annotation 声明，由编译器特殊处理，不扩充 AnnotationTarget；普通用户注解暂不修饰注解声明。既有内置宏的专用目标不受普通目标枚举限制。

### 1.13.3 保留、重复、继承与内建注解

- `AnnotationRetention` 为 Source、Binary、Runtime；默认 Source（仅编译期），Binary 保留于编译产物但不开放运行时读取，Runtime 可由未来反射 API 读取。使用 @Retention 指定。
- 默认禁止重复；@Repeatable 显式允许重复并保留源码顺序。默认不继承；@Inherited 仅沿类继承传播，不沿接口、方法重写或全局扩展传播。
- 内建注解按声明身份识别，而非字符串名称；同名用户声明不能伪造编译器语义。@Target、@Retention、@Repeatable、@Inherited 为内建元注解；@Evaluation、@Platform、@Architecture 为编译器标准库内置宏，@Throws、@Inject、@Provide、@Forward 为编译器内建效果与能力宏，按声明身份识别。内置宏可拥有普通宏不具备的语义权限。

### 1.13.4 编译期宏与 AST

- 引入 `macro`；使用 `@Macro` 修饰已有目标节点调用。首参数恒为被修饰的目标 AST 节点，其类型限定合法目标，其余参数为调用配置。合法调用位置包括声明（class、interface、enum、type、function、namespace、import、export 等）、类成员、接口成员、参数及普通语句；不支持独立表达式宏。宏在编译期执行，不进入最终运行时。
- 宏作为模块成员使用普通 ESM 导入导出，不引入宏包；导入宏本身不触发运行时模块初始化。
- 除首参数外的配置参数按形参静态类型分派：形参类型为 `Node`（或其子类型、节点数组）时，编译器不对调用处实参求值，直接将对应语法解析为 AST 节点传入；形参类型为普通值类型（基础值、常量枚举、数组、元组、注解值等）时，在调用点按编译期常量求值传入。支持默认参数、可选参数 `?` 与剩余参数 `...rest`。
- 返回值语义：返回单个节点时替换目标；返回非空节点数组时按数组顺序替换目标；返回空数组 `[]` 时移除允许省略的目标（仅允许在声明、语句、类/接口成员、参数等列表位置）；返回 `void` 时保留原目标节点，使宏对目标节点的原地修改直接生效。显式返回类型约束节点种类。
- 宏修饰导出的声明时，未显式设置导出标志的替换声明沿用原声明的 `isExported` / `isDefaultExport`；若替换声明已显式设置导出标志，或结果本身为 `ExportDeclaration` / `ExportDefaultDeclaration`，则使用结果自带的导出形式。展开后仍须满足普通 ESM 规则，例如每个模块最多一个默认导出。

```ts
import type { FunctionDeclaration } from "std/ast"
import { Console } from "std/process"

macro Replace(_node: FunctionDeclaration) {
  return quote {
    export function greet() {
      Console.info("Hello")
    }
  }
}

@Replace
export function greet() {}
```

### 1.13.5 统一宏模型、作用域与卫生

- 统一使用 `macro`，不区分语法宏、类型宏或导入宏声明类别；不引入 `MacroPhase` 或 `@MacroPhase`。编译器内部自动调度宏及按需语义分析，允许宏查询语义类型并转换当前声明；最终生成代码必须通过正常类型检查。
- 静态导入可由首参数接受 `ImportDeclaration` 的宏修饰，包括用户宏和内置条件宏。导入宏在目标依赖解析前按需执行，无法解析的宏依赖循环报编译错误。
- 宏在编译期执行，但开放全量运行时能力；支持 `async macro`（返回 `Promise<Node | Node[] | void, Error>`），若返回的 Promise 拒绝，编译器将其转为 `Error` 级编译诊断并中止该宏展开。调用 `MacroContext.report(diagnostic)` 仅记录诊断，不中止宏执行，宏继续运行直至正常返回或结束。
- 支持查询当前模块及静态依赖图（跨模块只读）；禁止修改其他模块及任意源文件；额外源文件生成待讨论。
- 宏展开顺序：条件宏（`@Platform`、`@Architecture`、`@Evaluation`）优先处理并裁剪未选中分支；内外嵌套宏按由外向内（Top-Down）顺序展开；同一目标叠加多个宏时按源码从上到下流水线执行：前一个宏返回 `void` 时保留原目标（含原地修改）传给下一宏，返回单个兼容节点时传给下一宏，返回空数组 `[]` 移除目标时跳过后续宏，返回多节点数组且同目标仍有后续宏时报编译错误；宏展开产出的代码若包含新的宏，继续递归展开直至收敛（受递归深度与计算预算限制，超限报编译错误）。
- 默认宏卫生（通过符号身份防止意外捕获）：自由引用绑定到宏定义所在模块的导入，不要求调用方重复导入；`quote` 生成的顶层导出声明与类/接口成员名保持字面名称（调用方可直接按名访问），代码块内部的局部绑定默认卫生隔离以防止意外捕获或命名冲突。

### 1.13.6 注解参数、类型语法与编译期求值

- 注解仅允许一个描述参数的空体构造器，参数属性隐式 readonly；支持普通、默认、可选、剩余参数及编译期展开，沿用位置参数绑定，不引入命名参数。V1 不支持普通字段、方法、访问器、静态成员、构造器重载、泛型或继承实现。
- 参数允许 Int、Float、String、Boolean、null、undefined、字面量、常量枚举及递归合法的联合类型、交叉类型、类型别名、数组、元组、嵌套注解；禁止 unknown、void、never、普通类实例、函数、Promise 和运行时变量。注解数据深度不可变；嵌套注解使用 `@Header(...)`，仅在合法常量上下文中作为值。
- `TypeReference` 继承 `TypeNode`，包含类型名称及类型实参。宏可通过 `TypeNode` 接收类型语法，通过 `Type` 表示解析后的语义类型。
- 常量求值按上下文触发，不引入 constexpr/comptime；const 不天然是编译期常量。支持基础字面量、内建算术/比较/逻辑/位运算、字符串拼接及模板、三元、match、常量枚举、可求值 const、数组元组构造和索引、确定性基础转换。普通函数和自定义运算符默认不可求值；普通类实例化、异步操作禁止。
- 通过 `@Evaluation(EvaluationTarget.CompileTime)` 允许函数编译期执行；不引入 @CompileTime 或 @ConstEvaluable。允许局部 const/let、局部修改、条件、循环、递归、泛型、其他编译期函数及常量读取；禁止外部可观察副作用、文件系统、网络、系统时间、随机数、异步、默认禁止原生调用。编译期故障转为编译诊断；不存在同步异常捕获。普通函数的编译期常量求值仍维持无外部可观察副作用的纯确定性限制，与开放全量运行时能力的 `macro` / `async macro` 保持区分。
- 跨模块编译期求值使用 ESM，读取实现或编译期 IR，不执行目标模块顶层代码；常量循环依赖报错。设置指令、递归、内存、结果大小预算，超限报错；允许按实现、依赖、泛型及实参缓存。内建宏产生的语义元数据不受普通注解保留策略影响。

### 1.13.7 条件实现与内置宏

```ts
enum EvaluationTarget { CompileTime, Runtime }
enum PlatformTarget {
  Windows, MacOS, Linux, Android,
  IOS, HarmonyOS, OpenHarmony, FreeBSD
}
enum ArchitectureTarget {
  X64, ARM64, X86, ARM,
  RISCV64, WASM32, WASM64
}
```

- `@Evaluation`、`@Platform`、`@Architecture` 是三个独立的编译器标准库内置宏，不是普通 annotation。各接受对应枚举的多个参数，支持重复使用；同维度取并集（OR）并去重，不同维度取交集（AND），顺序无关。未指定 Evaluation 时仅允许运行时执行；同时指定 CompileTime 与 Runtime 可共享实现，仅 CompileTime 的函数不作为普通运行时函数生成。
- 同一签名可具有多个条件实现及至多一个无条件默认实现。先按当前阶段、目标平台与目标架构筛选，再按条件适用集合的严格包含关系选择唯一最具体实现，然后进行普通重载解析。匹配的不可比较或等价竞争实现报错，不按源码顺序或宏数量决定；无匹配实现时该签名不可用。默认实现仅在其适用阶段内作为回退。
- 同一条件实现组的名称、参数类型、泛型及约束、返回类型、同步/异步性质和访问权限一致；函数体可不同。编译期与运行时可分别实现。平台及架构始终指编译目标而非宿主，交叉编译亦然；无运行时分派开销。
- 条件宏在普通宏展开、最终依赖解析及类型检查之前处理；未选中代码仍须词法和语法合法，但不参与名称解析、类型检查、普通宏展开、代码生成或初始化。条件导入不进入不匹配目标的依赖图。公开契约的跨目标验证方式待定。

```ts
import { Architecture, ArchitectureTarget, Evaluation, EvaluationTarget, Platform, PlatformTarget } from "std"

@Evaluation(EvaluationTarget.CompileTime)
@Platform(PlatformTarget.Windows)
@Architecture(ArchitectureTarget.X64)
function calculate(): Int { return 100 }

@Platform(PlatformTarget.Windows)
import { openFile } from "./native/windows"
```

### 1.13.8 AST 公开接口、工厂与 quote

- 总体约定：
  - `std/ast` 不提供 `SyntaxKind` 枚举与 `parseAst()`；节点种类判定直接使用语言的 `match` 类型模式与 `instanceof`。
  - 除 `SourceFile` 和抽象分类接口（`Node`、`Statement`、`Declaration`、`IterationStatement`、`ClassMember`、`InterfaceMember`、`Expression`、`Literal`、`TypeNode`、`Pattern`、`BindingPattern`）外，所有具体 AST 节点及 `Diagnostic` 通过与同名 `interface` 合并的 `namespace` 提供工厂函数 `Xxx.create(...)`。
  - **只读与可变双层接口**：每个 AST 节点接口（包括 `Node`、`SourceFile` 及全部抽象与具体节点）均对应一个同前缀只读基接口 `ReadonlyXxx`，可变接口通过 `Xxx extends ReadonlyXxx` 继承之：
    - `ReadonlyXxx` 仅暴露 `getXxx()`（子节点返回对应 `ReadonlyYyy`）、只读布尔属性 `readonly isXxx: Boolean` 与只读数组 `readonly xxx: ReadonlyArray<ReadonlyYyy>`；
    - `Xxx extends ReadonlyXxx` 在其上追加 `setXxx(...): this`、可写布尔属性 `isXxx: Boolean` 与可变数组 `readonly xxx: Yyy[]`；
    - 跨模块查询与语义类型引用的 AST 节点统一返回 `ReadonlyXxx`，在编译期静态禁止修改其他模块；当前模块节点为可变 `Xxx`，同时也兼容接收 `ReadonlyXxx` 的只读分析函数。
  - 可变接口成员风格统一为三类，且标准库全面使用完整英文单词（不使用缩写），可选参数不额外套 `Optional<T>`：
    1. **节点数组**：`readonly xxx: Yyy[]` 属性，允许直接原地修改数组（声明侧形参统一为 `readonly parameters: Parameter[]`，调用侧实参统一为 `readonly arguments: Expression[]`，不设独立 `Argument` 接口）。
    2. **布尔标志**：可写属性 `isXxx: Boolean`（特例：`BooleanLiteral` 保留 `getValue(): Boolean` / `setValue(value: Boolean): this`）。
    3. **其他单值 / 单节点**：`getXxx()` / `setXxx(...): this` 原地修改并返回 `this`；返回 `String` 名称用 `getName()`，返回 `Identifier` 节点一律用 `getIdentifier()`。
  - 唯一标识符生成：`Identifier.create(name: String, unique?: Boolean): Identifier`（`unique` 默认为 `false`）。
- 节点通过各具体节点命名空间的 `Xxx.create(...)` 或 `quote { ... }` 创建。公开函数签名以 `std/ast` 的声明文件为准。

**基础层与文件**

| 接口 | 成员 |
| --- | --- |
| `Node extends Cloneable` | `getSourcePosition(): Optional<SourcePosition>`、`clone(): this`（深拷贝子树）、`toString(): String`（输出对应源码文本；暂不提供 `getParent()`） |
| `SourcePosition` | `getStart(): Int`、`getEnd(): Int`、`getLine(): Int`、`getColumn(): Int` |
| `SourceFile extends Node` | `getSourcePath(): String`、`getSourceText(): String`、`readonly statements: Statement[]`（无 `create` 工厂） |
| `Identifier extends Expression` | `getName(): String`、`setName(name: String): this`；`Identifier.create(name: String, unique?: Boolean): Identifier` |
| `QualifiedName extends Node` | `getLeft(): Identifier | QualifiedName`、`getRight(): Identifier`（命名空间限定路径，递归成树） |
| `Annotation extends Node` | `getExpression(): Expression`、`readonly arguments: Expression[]` |
| `Interpolation extends Node` | `getExpression(): Expression`、`isSpread: Boolean`（`TemplateLiteral` 与 `QuoteExpression` 共用的插值节点）；工厂：`Interpolation.create(expression: Expression, isSpread?: Boolean): Interpolation` |
| `Parameter extends Node` | `getPattern(): BindingPattern`、`getType(): Optional<TypeNode>`、`getDefaultValue(): Optional<Expression>`、`getAccessModifier(): Optional<AccessModifier>`、`isOptional: Boolean`、`isRest: Boolean`、`isReadonly: Boolean`、`readonly annotations: Annotation[]` |
| `TypeParameter extends Node` | `getIdentifier(): Identifier`、`getConstraint(): Optional<TypeNode>`、`getDefault(): Optional<TypeNode>` |

**声明与模块**（`Declaration extends Statement`；声明导出由 `Declaration` 与 `VariableStatement` 上的 `isExported` / `isDefaultExport` 以及 `TypeStatement` 上的 `isExported` 表达）

| 接口 | 成员 |
| --- | --- |
| `ClassDeclaration` | `getIdentifier()`、`isAbstract`、`getExtends()`、`readonly typeParameters`、`readonly implements`、`readonly members`、`readonly annotations` |
| `InterfaceDeclaration` | `getIdentifier()`、`readonly typeParameters`、`readonly extends`、`readonly members`、`readonly annotations` |
| `EnumDeclaration` | `getIdentifier()`、`isTagged`、`readonly typeParameters`、`readonly members: EnumMember[]`、`readonly annotations` |
| `EnumMember` | `getIdentifier()`、`getInitializer()`、`readonly parameters: Parameter[]` |
| `TypeDeclaration` | `getIdentifier()`、`readonly typeParameters`、`getBound(): Optional<TypeNode>`、`getBody(): BlockStatement`；工厂：`TypeDeclaration.create(identifier: Identifier, body: BlockStatement, bound?: TypeNode): TypeDeclaration` |
| `FunctionDeclaration` | `getIdentifier(): Optional<Identifier>`、`isAsync`、`isGenerator`、`readonly typeParameters`、`readonly parameters`、`getReturnType()`、`getBody()`、`readonly annotations` |
| `NamespaceDeclaration` | `getIdentifier()`、`readonly statements` |
| `AnnotationDeclaration` | `getIdentifier()`、`readonly parameters`、`readonly annotations` |
| `MacroDeclaration` | `getIdentifier()`、`isAsync`、`readonly typeParameters`、`readonly parameters`、`getReturnType()`、`getBody()` |
| `DeclareGlobalDeclaration` | `readonly statements` |
| `ImportDeclaration` | `getFrom(): String`、`isTypeOnly`、`getDefaultImport()`、`getNamespaceImport()`、`readonly specifiers: ImportSpecifier[]`、`readonly annotations` |
| `ImportSpecifier` | `getImported()`、`getLocal()`、`isTypeOnly` |
| `ExportDeclaration` | `isTypeOnly`、`isAllExport`、`getFrom(): Optional<String>`、`getNamespaceExport()`、`readonly specifiers: ExportSpecifier[]` |
| `ExportSpecifier` | `getLocal()`、`getExported()`、`isTypeOnly` |
| `ExportDefaultDeclaration` | `getExpression(): Expression` |

**类与接口成员**（辅助枚举 `AccessModifier { Public, Protected, Private }`）

| 接口 | 成员 |
| --- | --- |
| `ClassMember` | `ClassFieldDeclaration`、`ClassMethodDeclaration`、`ClassGetterDeclaration`、`ClassSetterDeclaration`、`ClassConstructorDeclaration`、`StaticBlockDeclaration` |
| `InterfaceMember` | `InterfaceFieldDeclaration`、`InterfaceMethodDeclaration`、`InterfaceGetterDeclaration`、`InterfaceSetterDeclaration`、`InterfaceCallSignature`、`InterfaceConstructSignature` |

**语句**（辅助枚举 `VariableKind { Let, Const, Using }`）

| 接口 | 成员 |
| --- | --- |
| `BlockStatement` | 语句块 |
| `VariableStatement` | `getVariableKind()`、`isAwait`、`isExported`、`getPattern()`、`getType()`、`getInitializer()` |
| `TypeStatement` | `isExported`、`getIdentifier()`、`readonly typeParameters`、`getType(): TypeNode`；工厂：`TypeStatement.create(identifier: Identifier, type: TypeNode): TypeStatement` |
| `IfStatement` | `getCondition(): Expression`、`getThenBranch()`、`getElseBranch()` |
| `IterationStatement extends Statement` | 抽象基类：`getLabel(): Optional<Identifier>`、`getBody(): Statement`；`LoopStatement` 名称预留给未来语法 |
| `WhileStatement`、`DoWhileStatement` | `create(condition, body)` 参数顺序统一 |
| `ForStatement`、`ForInStatement`、`ForOfStatement` | 迭代语句的具体形式 |
| `ReturnStatement` | `getValue(): Optional<Expression | TypeNode>` |
| `BreakStatement`、`ContinueStatement` | `getLabel()` |
| `TryStatement` | `getBody()`、`readonly catches: CatchClause[]`、`getFinally()` |
| `CatchClause` | `getPattern()`、`getGuard()`、`getBody()` |
| `ExpressionStatement` | 表达式语句 |

**表达式与字面量**

| 接口 | 成员 |
| --- | --- |
| `Literal` | 抽象基类；具体字面量：`IntLiteral`、`FloatLiteral`、`StringLiteral`、`BooleanLiteral`（特例保留 `getValue()` / `setValue()`）、`RegExpLiteral`、`NullLiteral`、`UndefinedLiteral` |
| `ArrayLiteral` | `readonly elements: Optional<Expression>[]` |
| `TemplateLiteral` | `getTag(): Optional<Expression>`、`readonly quasis: String[]`、`readonly interpolations: Interpolation[]` |
| `SpreadExpression`、`ThisExpression`、`SuperExpression`、`ParenthesizedExpression` | 复合与基础表达式 |
| `UnaryExpression` | 辅助枚举 `UnaryOperator { Positive, Negation, LogicalNot, BitwiseNot }` |
| `UpdateExpression` | 辅助枚举 `UpdateOperator { Increment, Decrement }`、`isPrefix` |
| `BinaryExpression` | 辅助枚举 `BinaryOperator` 仅含 `Equal` / `NotEqual`，由 `isStrict: Boolean` 区分 `===` / `!==` 与 `==` / `!=` |
| `AssignmentExpression` | 辅助枚举 `AssignmentOperator` |
| `ConditionalExpression` | `getCondition()`、`getThen()`、`getElse()` |
| `InstanceOfExpression`、`AsExpression` | 类型比较与受检查类型转换 |
| `MemberExpression`、`IndexExpression` | 访问表达式，均从左到右递归嵌套成树 |
| `CallExpression` | `isOptional`、`isNew`、`isTrailingClosure`、`getCallee()`、`readonly typeArguments`、`readonly arguments` |
| `ArrowFunctionExpression`、`GeneratorFunctionExpression` | 箭头函数与匿名生成器函数 |
| `MatchExpression`、`MatchArm` | 模式匹配表达式及其分支 |
| `AwaitExpression`、`YieldExpression` | `AwaitExpression` 含 `getExpression()`；`YieldExpression` 含 `isDelegate` 与 `getValue(): Optional<Expression | TypeNode>`（与 `ReturnStatement` 对齐，同时支持生成器产出与类型计算块 `match` 分支的 `yield Type`） |
| `ImportExpression` | `getFrom()` |
| `QuoteExpression` | `quote` 表达式；`getBody(): Node`，内部插值共用 `Interpolation` 节点 |

**类型节点**（`TypeNode extends Node`）

| 接口 | 成员 |
| --- | --- |
| `TypeReference` | `getTarget(): Identifier | QualifiedName`、`readonly typeArguments` |
| `UnionType`、`IntersectionType` | 联合与交叉类型 |
| `ArrayType` | `isReadonly` |
| `TupleType` | `isReadonly`、`readonly elements: TupleElement[]` |
| `TupleElement` | 元组元素 |
| `LiteralType`、`KeywordType` | `KeywordType` 使用 `KeywordTypeKind { Unknown, Never, Void, This }` |
| `TypeQuery` | `typeof` 静态类型提取 |
| `IndexedAccessType` | 索引访问类型，允许递归嵌套 |
| `InferType` | `getIdentifier()`、`getConstraint()` |
| `TypeMatch`、`TypeMatchArm` | 类型级模式匹配及其分支 |
| `ConditionalType` | 与 TypeScript 条件类型 `T extends U ? X : Y` 一致；成员：`getCheckType()`、`getExtendsType()`、`getThenType()`、`getElseType()` |
| `ParenthesizedType` | 括号类型 |

**模式节点**（`Pattern extends Node`、`BindingPattern extends Pattern`；数组模式统一由 `ArrayPattern` 表达）

| 接口 | 成员 |
| --- | --- |
| `IdentifierPattern` | `isMutable`、`getIdentifier()` |
| `WildcardPattern` | 通配符模式 |
| `LiteralPattern` | 字面量模式 |
| `FloatConstantPattern` | 辅助枚举 `FloatConstantKind { NaN, Infinity, NegativeInfinity }` |
| `TypePattern` | `isMutable`、`getIdentifier()`、`getType()` |
| `OrPattern` | `readonly patterns` |
| `ArrayPattern` | `readonly elements: Optional<Pattern>[]`、`getRest(): Optional<Pattern>` |
| `EnumPattern` | `getEnumExpression()`、`isTagged`、`readonly arguments: Pattern[]` |
- `quote { ... }` 生成所引用语法的 AST。变量的 AST 类型标注和显式返回类型可指定解析类别，写法如 `const node: TypeNode = quote { Int }`。`quote` 没有 `quote<T>` 形式。缺少类型上下文时，解析器根据语法推导类别。
- 首参数类型指向语句或声明、且省略返回类型的宏，在 `return` 中将只含一个普通表达式的 `quote` 解析为 `ExpressionStatement`。此规则也适用于直接返回的数组元素、条件分支，以及括号或 `as` 包裹的引用。比如 `return [quote { Console.info("generated") }]` 返回一个语句节点的序列。独立的无类型标注变量初始化仍按一般规则解析，`const node = quote { Console.info("generated") }` 得到 `CallExpression`。
- `${expression}` 插入单个兼容的 AST 节点，`${...expression}` 在合法的节点列表位置展开节点序列。插值表达式在宏执行时按外层作用域求值，被引用代码的局部声明在其自身词法作用域内绑定。`quote` 主体生成的代码在宏展开后进入正常名称解析和类型检查。

```ts
import { Identifier, type ClassDeclaration, type TypeNode } from "std/ast"
import type { Array } from "std/collections"

const elementType: TypeNode = quote {
  Array<String>
}

const name = Identifier.create("User")
const declaration: ClassDeclaration = quote {
  class ${name} {}
}
```

下面的宏返回两条语句，按顺序生成函数声明和调用语句。

```ts
import type { FunctionDeclaration } from "std/ast"
import { Console } from "std/process"

macro Generate(_node: FunctionDeclaration) {
  return [
    quote { function generated() {} },
    quote { Console.info("generated") }
  ]
}

@Generate
function placeholder() {}
```

### 1.13.9 宏上下文、诊断与类型查询

```ts
export interface MacroContext {
  getTypeChecker(): TypeChecker
  getSourceFile(): SourceFile
  getPlatformTarget(): PlatformTarget
  getArchitectureTarget(): ArchitectureTarget
  report(diagnostic: Diagnostic): void
}
```

在宏执行期间调用 `std/ast` 的 `useMacroContext()` 获取当前上下文。跨模块静态依赖图的只读查询由 `TypeChecker` 负责，不直接暴露在 `MacroContext` 上。

```ts
export enum DiagnosticSeverity {
  Info,
  Error,
  Warning,
}
export interface Diagnostic {
  getMessage(): String
  setMessage(message: String): this
  getSeverity(): DiagnosticSeverity
  setSeverity(severity: DiagnosticSeverity): this
  getCode(): Optional<String>
  setCode(code?: String): this
  getNode(): Optional<Node>
  setNode(node?: Node): this
}
export namespace Diagnostic {
  export function create(
    message: String,
    severity?: DiagnosticSeverity,
    code?: String,
    node?: Node,
  ): Diagnostic
}
```

语义类型 `Type` 与 `TypeChecker` 均为只读查询对象，不提供 `create` 工厂。基础类型（`Int`、`Float`、`String`、`Boolean`、`Object`、`RegExp`）作为标准库类归属 `Type.Class`，`Type.Keyword` 仅覆盖 `unknown`、`never`、`void`、`null`、`undefined`。

```ts
export interface Type extends Equatable<Type>, Comparable<Type> {
  toString(): String
}

export namespace Type {
  export interface Member {
    getName(): String
    getType(): Type
    getAccessModifier(): AccessModifier
    readonly isStatic: Boolean
    readonly isReadonly: Boolean
    readonly isOptional: Boolean
    readonly isMethod: Boolean
    getDeclaration(): Optional<ReadonlyNode>
  }

  export interface Keyword extends Type {
    getName(): String
  }

  export interface Literal extends Type {
    getValue(): Int | Float | String | Boolean
  }

  export interface Class extends Type {
    getDeclaration(): ReadonlyClassDeclaration
    readonly typeArguments: Type[]
    getBaseType(): Optional<Type.Class>
    getInterfaces(): Type.Interface[]
    getMembers(): Type.Member[]
    getMember(name: String): Optional<Type.Member>
  }

  export interface Interface extends Type {
    getDeclaration(): ReadonlyInterfaceDeclaration
    readonly typeArguments: Type[]
    getBaseInterfaces(): Type.Interface[]
    getMembers(): Type.Member[]
    getMember(name: String): Optional<Type.Member>
  }

  export interface Enum extends Type {
    getDeclaration(): ReadonlyEnumDeclaration
    readonly isTagged: Boolean
    readonly typeArguments: Type[]
  }

  export interface Function extends Type {
    readonly isAsync: Boolean
    readonly parameters: Type[]
    getReturnType(): Type
  }

  export interface Union extends Type {
    readonly members: Type[]
  }

  export interface Intersection extends Type {
    readonly members: Type[]
  }

  export interface Tuple extends Type {
    readonly isReadonly: Boolean
    readonly elements: Type[]
  }

  export interface TypeParameter extends Type {
    getName(): String
    getConstraint(): Optional<Type>
  }
}

export interface TypeChecker {
  typeOf(expression: ReadonlyExpression): Optional<Type>
  typeOf(typeNode: ReadonlyTypeNode): Optional<Type>
  typeOf(
    target:
      | ReadonlyDeclaration
      | ReadonlyTypeStatement
      | ReadonlyVariableStatement
      | ReadonlyClassMember
      | ReadonlyInterfaceMember
      | ReadonlyParameter,
  ): Optional<Type>
  resolveDeclaration(identifier: ReadonlyIdentifier): Optional<ReadonlyNode>
  resolveDeclaration(qualifiedName: ReadonlyQualifiedName): Optional<ReadonlyNode>
  resolveDeclaration(typeReference: ReadonlyTypeReference): Optional<ReadonlyNode>
  getImportedSourceFile(
    from: String,
    relativeTo?: ReadonlySourceFile,
  ): Optional<ReadonlySourceFile>
  getAnnotations(
    target:
      | ReadonlyDeclaration
      | ReadonlyClassMember
      | ReadonlyInterfaceMember
      | ReadonlyParameter,
  ): ReadonlyArray<ReadonlyAnnotation>
}
```

`Type` 复用 `std/operator` 协议：

- `==` / `!=` 判断规范化后的类型等价（类型别名展开、联合/交叉成员顺序无关）；
- `<=` 判断可赋值性（`source <= target` 表示 `source` 可赋值给 `target`），`<` 表示严格子类型，`>=` / `>` 表示超类型，无子类型关系时 `compareTo` 返回 `Ordering.Unordered`（四种大小比较均为 `false`）。

`TypeChecker` 语义边界：

- `typeOf` 对 `ClassDeclaration` 返回实例类型 `Type.Class`（非构造器类型）；对无值类型的声明（如 `NamespaceDeclaration`、`MacroDeclaration`、`AnnotationDeclaration`、`DeclareGlobalDeclaration`）、孤立未挂载节点或类型错误节点返回 `undefined`（不触发 Trap）。
- `resolveDeclaration` 穿透 `import` / `export` 链，返回目标定义处的原始只读节点（可能为 `ReadonlyClassDeclaration`、`ReadonlyVariableStatement`、`ReadonlyTypeStatement`、`ReadonlyParameter` 等）；无法解析时返回 `undefined`。
- `getImportedSourceFile` 默认相对当前宏调用所在模块解析 `from`，传入 `relativeTo` 时相对目标模块解析；不在静态依赖图中时返回 `undefined`。
- `getAnnotations` 仅返回目标上生效的普通注解（不含已消费的 `@Macro` 标记），并包含沿类继承链传播的 `@Inherited` 注解。

### 1.13.10 内建效果与能力宏：`@Throws`、`@Inject`、`@Provide` 及 `effect` 控制流效应

- **定位与语法**：`Throws`、`Inject`、`Provide`、`Forward` 均在 `"std"` 中声明为编译器内建 `export macro`，按声明身份识别并拥有普通宏不具备的语义权限；控制流效应通过上下文关键字 **`effect`** 声明（仅在声明头生效，不影响 `effect` 作为普通标识符使用）。`@Throws`、`@Inject`、`@Provide` 使用圆括号 `(...)` 实参，实参支持类型引用（含 `interface`、`effect`、泛型 `Repository<User>`、模块限定名）；`@Inject` / `@Provide` 另支持编译期字符串字面量 Tag。`@Forward` 是**无实参**的参数级注解。`@Throws` 与 `@Inject` 只接受类型实参，**不接受回调参数名**。
- **普通能力与控制流效应严格分界（不做混用语法糖）**：
  - **普通 `interface` → `@Inject` + `@Provide`**：纯值/服务依赖传递，静态直调零状态机开销；禁止用 `try ... catch (Eff.op(...), resume)` 拦截普通 `interface`。
  - **`effect Name<T> { ... }` → `@Inject` + `try ... catch (Eff.op(args...), ctx)`**：可挂起、可中止、可二次包装结果、可向调用点注回可恢复错误、可跨 `await` 恢复的控制流效应声明；支持泛型参数与 `extends`（仅允许继承其他 `effect`，禁止与普通 `interface` 互继承，禁止 `class implements`）；体内仅允许声明纯抽象同步操作签名 `op(args...): ReturnType`（无字段、无 getter/setter、无 `default` 方法体；操作方法允许声明 `@Throws(E)` 以开启处理器中的 `ctx.throw(E)`，未声明时 `ThrowError = never`）。业务函数侧通过局部 `@Inject const h: Eff` 声明并仅限直接调用 `h.op(...)`（禁止类字段 `@Inject`、禁止字符串 Tag、禁止作为一等值返回/存储/传参），处理侧必须通过 `try ... catch (Eff.op(args...), ctx)` 拦截，不支持 `@Provide`。
- **`@Throws`**：同步函数、方法、构造器、getter、setter、同步生成器及 `effect` 操作方法均可声明 `@Throws(E1, E2, ...)`，每个实参必须是 `Error` 子类型 `TypeNode`（多个参数取并集；`@Throws(never)` 显式锁死绝不抛出）；禁止以参数名代替类型。在 `.tsp` 实现文件中可省略 `@Throws(...)` 由编译器自动聚合、LSP Hover 展示并由 `.d.tsp` 自动合成；`.d.tsp` 与 `interface` 中省略仍表示 `@Throws(never)`。错误传播、捕获、顶层检查及 `async` 汇入规则见 1.7.6，构造器与字段初始化规则见 1.7.7。
- **精确键匹配与 Tag 规则**：普通能力匹配键为精确 `(Type, Tag?)`，无隐式子类型自动匹配，以免多实现歧义；需要按接口匹配时须通过 `@Provide(T1, T2, ...)` 显式导出。Tag 为编译期字符串字面量（仅适用于普通能力，禁止用于 `effect`），未标注 Tag 时键为 `(Type)`，标注 Tag 时键为 `(Type, Tag)`。
- **`@Provide`**：无参 `@Provide` 按绑定类型导出；`@Provide("tag")` 按绑定类型加 Tag 导出；`@Provide(T1, T2, ...)` 显式按指定接口导出同一实例，支持多接口无 Tag；`@Provide(T, "tag")` 显式按接口加 Tag 导出。仅适用于普通能力，不适用于 `effect`。
- **`@Inject`**：函数体内无初始化器的 `const x: T` 或类字段 `readonly x: T` 上写 `@Inject`（按绑定类型）或 `@Inject("tag")`（绑定类型加 Tag，仅普通能力）；构造器、函数、方法、getter/setter 的声明头以及函数签名 `interface` 声明头（或其中的单个调用签名）上写 `@Inject(T1, T2, ...)` 或 `@Inject(T, "tag")`，可重复声明，禁止在同一条 `@Inject(...)` 中混写多个类型与字符串 Tag（一条 `@Inject(...)` 仅接受能力 / 效应类型引用，支持纯类型列表 `@Inject(T1, T2, ...)` 或单个普通能力类型加 Tag `@Inject(T, "tag")` 两种形式，不接受参数名）。**`@Inject(...)` 不允许写在 `class` 声明头**；类的构造需求由 `@Inject` 实例字段、实例字段初始化表达式及 `constructor(...)` 共同表达。在 `.tsp` 实现文件中，`export` 构造器、函数与方法的声明头可以省略 `@Inject(...)`：编译器自动从构造器/函数体（含私有/公开下游调用链）、类字段与实例字段初始化表达式（含继承）聚合其完整能力与效应需求；声明头上显式写出的 `@Inject(...)` 视为显式契约上限，若函数体实际需要的能力超出显式声明，仍在具体缺失调用点报 `E4070`（声明头为次要位置）。`.d.tsp` 声明与 `interface` 方法没有函数体，其构造器/函数/方法声明头（以及 `.d.tsp` 中类的 `@Inject readonly` 字段及显式构造器契约）是能力契约来源，须显式注明；`.d.tsp` 通过 `@Implementation` 链接到 `.tsp` 实现时，实现体所需能力必须被 `.d.tsp` 契约覆盖，否则报 `E4070`。
- **一等函数类型与高阶函数效应多态（参数级 `@Forward`）**：
  - TSP **禁止在类型位置书写内联箭头函数类型**（如 `(x: A) => B`、`<T>(x: T) => T`、`@Throws(E) () => void`、`@Inject(C) () => T`）：解析器报错并提示改用函数签名 `interface`。箭头函数 **表达式**（值位置的 `x => x + 1`、`(x: Int): Int => x + 1`）不受影响。所有一等函数类型都必须声明为具名函数签名 `interface`，例如 `interface Callback { (x: A): B }`。
  - 函数签名 `interface` 的**具体、逃逸型固定契约**仍写在 **`interface` 声明头**（如 `@Throws(ParseError) @Inject(Logger) interface Callback<T> { (value: T): Int }`），并自动合并到该接口的每个调用签名；这类声明头契约不会随传入回调变化。需要随回调实参透传的非逃逸效应多态则写在调用签名的可调用参数上：`@Forward` 直接修饰参数，不接受实参，例如 `interface Invoker { invoke(@Forward task: Task): Int }`。接口级 `@Throws` / `@Inject` 仅允许出现在包含调用签名的函数接口上，非可调用接口写 `@Throws` / `@Inject` 或任何接口写 `@Provide` 均报编译错误；`@Forward` 只能放在可调用参数上，写在接口、函数等声明或其他位置报 `E4051`。函数接口遵循协变子类型：更少错误、更少能力需求的函数可赋给更多错误、更多能力需求的位置。
  - 通用高阶函数效应多态通过**可调用参数上的 `@Forward`** 表达，**彻底取代对 `Array.map` / `filter` / `forEach` / `reduce` / `reduceRight` 等内置高阶方法的编译器硬编码特判**：`map<U>(@Forward mapper: Array.Mapper<T, U, ReadonlyArray<T>>): Array<U>`。`@Forward` 只修饰函数、方法、构造器、接口方法或接口调用签名中的可调用参数，无实参；带实参报 `E4045`，修饰非可调用类型报 `E4042`，写在非参数位置报 `E4051`。它把传入回调实参中**未处理**的 `@Throws(...)` 错误与 `@Inject(...)` 需求（普通静态能力与 `effect` 代数效应）一并转发到调用点：调用结果按实参的实际错误与能力实例化，实参纯净时结果保持纯净；`async` 函数中被转发的同步 `@Throws` 仍经 `promise_flow` 合并进 `Promise` 拒绝类型。仅**即时**高阶方法（如 `Array`/`ReadonlyArray` 系列、`Map.forEach`、`Set.forEach`、`Iterator.forEach`/`reduce`）使用 `@Forward`；惰性方法（如 `Iterator.map`/`filter`）不标注。
  - **非逃逸约束、效应差集与调用点实例化**：`@Forward` 参数在实现体内强制非逃逸（non-escaping），仅允许直接调用或转发给另一个 `@Forward` 参数，禁止返回、存入字段 / 外部容器或被逃逸闭包捕获；违反时报 `E4075`（``"`@Forward` parameter `{name}` escapes this call"``）。若形参类型本身（函数签名 `interface`）已声明被该高阶函数内部提供或拦截的能力/效应（例如下面 `@Inject(AskConfirm) interface ConfirmAction<T> { (): T }` 与 `function withAutoConfirm<T>(fn: ConfirmAction<T>): T`），则调用点按**效应差集 `injects(arg) \ injects(param_type)`** 仅向外层透传剩余需求。`.tsp` 实现文件中，未逃逸且被直接调用 / 转发的可调用参数可省略 `@Forward`，编译器自动推断，并同时记入 `inject_params` 与 `throws_params`；`.d.tsp` 输出时为这些参数合成内联 `@Forward`，必要时自动添加 `import { Forward } from "std"`。
- **控制流效应（`effect` + `try ... catch (Eff.op(args...), ctx)`）**：
  - **双参数 `catch` 与 `CatchContext`（0 新增控制流关键字）**：`catch (Eff.op(argPatterns...), ctx)` 支持泛型类型实参 `State<Int>.get()`（`try` 体内无歧义时可简写为 `State.get()` 自动推导），第二个参数 `ctx` 为普通标识符参数名（非关键字，可自由命名），其类型为 `std` 导出的内建接口 `CatchContext<ResumeValue, Result, ThrowError extends Error = never, ResumeError extends Error = never>`（禁止用户 `class implements CatchContext`）：
    - `ctx.resume(value)`：将 `value` 作为 `Eff.op(...)` 的返回值恢复挂起的 `try` 体继续执行；
    - `ctx.throw(error)`：将 `error` 作为可恢复异常注回原 `Eff.op(...)` 调用点并恢复执行（触发调用点内层的局部 `try/catch`）；仅当该 `effect` 操作声明了 `@Throws(E)` 时可用，未声明时 `ThrowError = never` 禁止调用。注意与处理器内直接 `throw err` 的区别：直接 `throw` 中止当前 `try` 向外抛，而 `ctx.throw(err)` 是把错误抛回内层调用点。
    - 支持 `if (cond)` 守卫（`false` 时落入下一 `catch` 或向外传播，带守卫分支不消除外层效应需求，除非同组存在无守卫兜底）。
  - **Deep Handler 与处理器作用域**：按单个操作方法粒度分别 `catch`，同一 `try` 可混写普通 `@Throws` 异常 `catch (e: Error)` 与效应 `catch (Eff.op(...), ctx)`，未拦截的操作自动向外层传播。`ctx.resume(...)` / `ctx.throw(...)` 恢复执行 `try` 剩余体时仍受**同一个 `try` 全部 `catch` 保护**（Deep Handler）；而 `catch` 处理器体自身执行在当前 `try` 之外（处理器内部再次触发同类效应传给更外层 `try`，避免自递归）。
  - **`TryExpression` 与 `return` 语义**：`try ... catch ... finally` 可作为表达式使用（`TryExpression`；语句开头优先解析为 `TryStatement`）：`try` 块与各 `catch` 块以尾表达式产出整个 `try` 表达式的值，`finally` 仅执行清理不贡献值。`return` **永远只表示从当前外层函数返回**；若 `ctx.resume(...)` / `ctx.throw(...)` 恢复后的 `try` 体执行了 `return` / `break` / `continue`，按 LIFO 执行清理并直接穿出调用，不再执行 `catch` 中其后的包装代码。
  - **同步/异步与 `CatchContext` 实例化**：`try` 在 `async` 函数中直接内联求值（无需写 `await try`）。纯同步 `try`/`catch` 零 `Promise` 开销，`Result` 为 `TryResult`、`ResumeError` 为同 `try` 未捕获的 `@Throws`；若 `try` 体或任一 `catch` 含 `await`，外层须为 `async` 上下文，且 `Result` 实例化为 `Promise<TryResult, UncaughtErr>`，须显式写 `await ctx.resume(value)` / `await ctx.throw(error)`。
  - **`CatchContext` 安全边界**：
    1. **One-shot**：`ctx.resume(...)` 与 `ctx.throw(...)` **共享同一个 one-shot 预算**，单条控制流路径上合计最多调用一次（分支互斥允许，顺序两次或循环内调用报编译错误）。
    2. **不可逃逸**：`ctx` 禁止逃逸出当前 `catch` 块（仅允许直接调用 `ctx.resume(...)` / `ctx.throw(...)`，不得赋值外层变量、存入容器、被逃逸闭包捕获或作为值返回）。
    3. **提前中止自动清理**：未调用 `ctx.resume` / `ctx.throw` 直接中止时，运行时按 LIFO 顺序自动执行被中止 `try` 块内所有尚未释放的 `using` / `await using` 与 `finally` 清理，再执行外层 `try` 自身的 `finally` 并产出 `catch` 结果。
  - **作用域效应生成器（Scoped Effectful Generator）**：`function*` / `async function*` 内部允许调用 `effect` 操作；此类生成器实例与 `Scoped Promise` 一样受限于当前能处理该效应的 `try ... catch` 作用域（禁止逃逸出块），步进时遇到 `yield` 产出元素、遇到效应操作上抛给 `try ... catch`、`resume` 后继续步进至下一 `yield`，提前中止自动按 LIFO 执行生成器内部清理。
  - **按需状态机编译**：仅直接或间接依赖 `effect` 的调用链编译为可挂起状态机（对传入 `effect` 回调的用户 `@Forward` 多态函数按需生成 effectful 克隆，对即时 `Array` HOF 降级为可挂起内联循环）；不涉及 `effect` 的普通函数与普通 `@Provide`/`@Inject` 保持零额外状态机开销。
- **闭包词法捕获与作用域隔离**：定义闭包时，当前词法作用域已 `@Provide` 的能力当场词法捕获并从闭包类型中消除；未提供的能力保留在闭包函数类型上，由调用点提供。同块重复提供同一精确键报编译错误；内层块遮蔽外层块；模块顶层 `@Provide` 仅作用于当前模块，不跨模块隐式泄露。
- **自动聚合与显式契约上限**：`.tsp` 中的函数（含 `export`）、方法、构造器与类实例均通过相应的函数/方法/构造器声明、`@Inject` 字段和实例字段初始化表达式表达能力需求；函数/方法/构造器声明头可以省略 `@Inject(...)`，编译器自动向上聚合函数体（含私有/公开下游调用链）、类字段与实例字段初始化表达式（含继承）所需的完整能力集合，调用方据此获得被调函数或构造器聚合出的全部能力需求；模块顶层语句（如 `await main()`）直接调用需要能力的函数或构造器而当前模块顶层作用域没有对应 `@Provide` 时，在顶层调用点报 `E4070`。在 `.tsp` 构造器/函数/方法声明头上显式写出的 `@Inject(...)` 是显式契约上限：函数体实际需要的能力超出声明时报 `E4070`。类声明头不能写 `@Inject(...)`。接口方法与 `.d.tsp` 声明（含 `.d.tsp` 中类的 `@Inject readonly` 字段和构造器 `@Inject(...)`）没有函数体，相应声明头仍是唯一能力契约来源，且 `.d.tsp` 链接到 `.tsp` 实现时实现体所需能力必须被 `.d.tsp` 契约覆盖；`.d.tsp` 生成器为省略了 `@Inject(...)` 的 `.tsp` 导出声明自动合成规范化后的 `@Inject(...)` 契约行（无 Tag 能力合并为一条 `@Inject(T1, T2, ...)`，带 Tag 能力每条单独一行 `@Inject(T, "tag")`），写在该声明的构造器/函数/方法上，并在需要时从 `"std"` 导入 `Inject`；若类没有显式构造器但构造需要额外能力，则合成 `constructor()` 并把能力写在该构造器上。
- **OOP 覆写与函数重载**：子类/接口实现方法的 `throws` 与 `injects` 均须为父方法的子集（协变）。函数重载各签名独立携带 `throws` / `injects`，实现体所需的 `injects` 须为所有重载声明的子集。
- **`@Provide using` 与 `Scoped Promise` 作用域逃逸及丢弃禁止**：捕获了 `@Provide using` / `@Provide await using` 绑定的闭包、类实例，以及在 `using` / `await using` 块内创建且依赖该作用域资源的 **`Scoped Promise`**（不误伤 `Timer.sleep` 等独立 `Promise`），均禁止未经 `await` 逃逸出当前词法块（`return`、赋值外层变量、成员/索引写入外部对象、存入外部容器），亦禁止在块内以裸语句丢弃或在离开块前未 `await`；在块内 `await` 或 `await Promise.all([...])` 等待完成后退出块合法。现阶段暂不引入 `TaskScope`。
- **IR 独立能力通道（非位置混参）**：能力通过独立于普通参数与 `...rest` 的通道传递；静态直调零开销，函数值赋值与 OOP 接口/虚方法覆写若能力列表不同，则由编译器生成轻量重排 adapter。

```ts
// 1. 高阶函数效应多态（统一替代内置 Array 特判；函数类型必须写成函数签名 interface）
interface RetryThunk<T> {
  (): T
}

export function retry<T>(times: Int, @Forward fn: RetryThunk<T>): T {
  return fn()
}

// 2. 控制流效应：effect 声明 + try ... catch (Eff.op(...), ctx)
export effect AskConfirm {
  confirm(prompt: String): Boolean
}

export effect Http {
  @Throws(NetworkError)
  get(url: String): String
}

function deleteAccount(userId: String): String {
  @Inject const ui: AskConfirm
  if (!ui.confirm(`delete ${userId}?`)) {
    return "cancelled"
  }
  return `deleted:${userId}`
}

// 3. 可复用 Handler（效应差集：自动吃掉 AskConfirm，仅向外透传 fn 的剩余效应）
//    函数类型上的 @Inject 注解写在函数签名 interface 的声明头。
@Inject(AskConfirm)
interface ConfirmAction<T> {
  (): T
}

function withAutoConfirm<T>(fn: ConfirmAction<T>): T {
  return try {
    fn()
  } catch (AskConfirm.confirm(_), ctx) {
    ctx.resume(true)
  }
}

async function runDelete(userId: String): Promise<String> {
  const result = try {
    using lock = acquireLock()
    deleteAccount(userId)
  } catch (AskConfirm.confirm(prompt), ctx) {
    if (prompt.includes("admin")) {
      "blocked" // 不调用 ctx.resume 直接中止：自动按 LIFO 释放 lock，尾表达式作为 try 值
    } else {
      const ok = await showModalDialog(prompt)
      const out = await ctx.resume(ok) // 含 await 的 catch 中 ctx.resume 返回 Promise；one-shot 且不可逃逸
      `[audited] ${out}`
    }
  }
  return result
}
```

#### 逃逸效应行（Escaping Effect Rows：`<T with E>` 与 `(): R with E`）

参数级 `@Forward` 表达**非逃逸**回调转发，接口声明头 `@Throws` / `@Inject` 表达**逃逸的固定契约**；逃逸效应行则用单个上下文关键字 `with` 把效应 / 错误行提升为类型的一部分，使其随值逃逸、参数化并在实例化时传播：
- 尖括号**内**的 `with ...`（如 `<T with E>`、`Box<Int with Policy, ParseError>`）表示类型**携带**的效应 / 错误行，用 `with` 与左侧数据泛型 `<T>` 清晰分隔；
- 返回类型**外**的 `with ...`（如 `run(): T with E`、`runAll(): T[] with E`）表示调用该函数或方法时**触发 / 释放**该效应行，彻底消除返回类型携带与函数自身触发的语法二义性；
- `with` 是**上下文关键字**（词法上仍是普通标识符）：仅在类型参数 / 类型实参的 `<...>` 内与返回类型之后开启效果行子句，`obj.with` 等普通成员访问不受影响。

```tsp
export interface Action<T with E> {
  (): T with E
}

export interface Box<T with E> {
  run(): T with E
}

export class LazyBox<T with E> implements Box<T with E> {
  private fn: Action<T with E>
  constructor(fn: Action<T with E>) { this.fn = fn }
  run(): T with E { return this.fn() }
}

const pureBox: Box<Int> = new LazyBox(() => 42)          // 纯：E 为空行
const policyBox: Box<Int with Policy> = new LazyBox(() => {
  @Inject const policy: Policy
  return policy.allow("save") ? 1 : 0
})                                                        // E = Policy，调用 run() 需要处理器

export class TaskQueue<T with E> {
  private tasks: Action<T with E>[]
  push(task: Action<T with E>): void { ... }
  runAll(): T[] with E { ... }
}

const q1 = new TaskQueue<Int>()                            // 纯队列
const q2 = new TaskQueue<Int with Policy, ParseError>()    // 携带 Policy 与 ParseError
```

- **类型参数与类型实参**：`<T with E>`、`<T, U with E>` 在数据类型参数之后引入一个或多个以逗号分隔的效果行参数（`<T with E1, E2>` 声明多个效果行参数）；`<with E>` 表示没有数据类型参数、仅有效果行参数的类型；`with` 之后不得再出现数据类型参数。类型实参侧 `<Int with Policy, ParseError>` 在数据类型实参之后给出具体效果行实参，`<with Policy>` 给出无数据实参的纯效果行实参。只有一个效果行参数时，`with` 之后的全部实参合并为**同一条**效应行（如 `Box<Int with Policy, ParseError>` 的 `E = { Policy, ParseError }`）；声明多个效果行参数时按位置一一对应，省略的尾部槽位取空行。省略 `with` 时（如 `Box<Int>`）效果行槽位默认为空行，与普通泛型完全一致。
- **效应行的组成**：一条效应行包含三类成员——`throws`（`Error` 子类型的并集，空时为 `never`）、`injects`（排序去重的具体能力 / 代数效应键 `(Type, Tag?)`，普通能力与 `effect` 均可）与 `row_vars`（排序去重的未实例化效果行参数符号 `E`）。效应行内每个 `TypeNode` 按以下规则归类：解析为效果行参数的写入 `row_vars`；是 `Error` 子类型的并入 `throws`；是普通能力（`interface` / `class`）或 `effect` 类型的并入 `injects`；其余（内建值类型、数组、非法项等）报 `E4042`。效果行参数本身只能出现在 `with` 子句与 `<... with E>` 中，作为普通值 / 数据类型使用报错。
- **返回类型后的 `with` 子句**：函数声明、类方法与接口方法、接口调用签名与箭头函数可在返回类型后跟同行的 `with TypeNode (, TypeNode)*`（`run(): T with E`、`runAll(): T[] with E, Logger`、`(): Int with Policy, ParseError`）。这些项按上述规则合并进可调用类型的 `throws` / `injects` / `with_row_vars`；调用一个要求效果行 `E` 的可调用值会让调用点同样需要 `E`（在 `with E` 的声明体内由外层效果行满足；否则报 `E4076` 未声明效果行）。`async` 函数 / 方法允许 `with` 子句中的 `injects` 与 `row_vars`，由已实例化的 `E` 带入的 `throws` 合并进 `Promise` 的拒绝类型。
- **实例化与代换**：用具体效果行替换 `E` 时，`Type::EffectRow` 与可调用类型中的 `row_vars` 被移除，并把具体行的 `throws`、`injects` 与剩余 `row_vars` 合并进来（保持排序去重）；因此实例化 `Box<Int with Policy, ParseError>` 会自动让 `box.run()` 抛出 `ParseError` 并要求 `Policy`，而 `Box<Int>` 的 `run()` 保持纯净、无需 `try/catch`。
- **推断与子类型**：把回调实参（其可调用类型带有 `throws` / `injects` / `with_row_vars`）与形参类型 `Action<T with E>` 统一时，推断 `E = { throws: 实参 throws, injects: 实参 injects, row_vars: 实参剩余行变量 }`；传入 `Action<T with E>` 的箭头函数体可使用 `@Inject` 能力并抛出错误，其需求被捕获进 `E`。`EffectRow` 的可赋值性要求 `source.throws <= target.throws`、`source.injects` 被 `target.injects` 满足且 `source.row_vars ⊆ target.row_vars`；`CallableType` 还要求 `source.with_row_vars ⊆ target.with_row_vars`（与既有 `throws` / `injects` 检查一致），因此纯实例可赋给携带更多效果 / 错误的实例，反之不可。
- **IR 与双后端**：任何带有非空 `with_row_vars` 的可调用体（以及调用它们且不纯的调用方）在 IR 中标记为 effectful-capable，JS 与 Native C11 后端为其生成代数效应挂起 / 恢复状态机；纯实例化、抛出实例化、单效果与 `Policy, ParseError, Logger` 等多效果实例化在两后端行为一致。非 stepper 上下文中的方法调用与间接调用经 `__tsp_effect_run` 驱动返回的 stepper。
- **契约输出与工具链**：`.d.tsp` 在类型参数表输出 `<T with E>`、类型引用输出 `Box<Int with Policy>`、可调用签名输出 `run(): T with E`（`.tsp` 实现体省略 `with E` 时自动合成）；LSP 索引 `effect_args` / `with_effects`（跳转定义、引用、悬停与补全签名、未使用效果行参数提示），语义高亮不把上下文 `with` 归类为普通标识符；VS Code TextMate 语法在 `<... with ...>` 与 `: Type with ...` 中把 `with` 高亮为关键字。
- **与既有机制正交**：`@Forward` 要求回调参数在当前调用内非逃逸并即时转发；`<T with E>` 允许效应行随值存储、返回或进入容器后继续追踪。显式 `interface` 声明头 `@Throws` / `@Inject` 固定声明一个调用的具体契约，逃逸效应行则把整个效应行参数化并传播到类型参数与实例。未写 `with` 时沿用既有语义，保持 v0.1 源码兼容。


## 1.14 Trap、资源失败与对象内存模型

### 1.14.1 Trap 与索引

- Trap 是不可恢复的运行时故障，不是 Error 或 Promise 拒绝，不能被 catch 或 Promise.catch 捕获，不参与拒绝类型推导，不保证 finally 或 dispose 执行。尽可能报告原因、源码位置和调用栈。
- Trap 终止当前运行时实例；实例具有独立 GC 范围、全局状态、模块实例、事件循环与执行栈。宿主可获取诊断；宿主级不可隔离故障允许终止进程。编译期 Trap 转为编译诊断。
- as 静态安全时直接转换，静态不可能时报编译错误，动态检查失败触发 Trap；安全检查使用 instanceof 或 match，不引入 as?。
- Array、ReadonlyArray、String 的索引读取越界触发 Trap；数组索引必须为合法 `Int` 范围，负数直接索引无效。数组 `at(index: Int): Optional<T>` 支持负数从末尾计数，无效索引返回 undefined。元组静态越界编译错误，动态越界 Trap，动态结果为元素类型联合。Map 缺键返回 undefined；自定义容器遵循自身协议。
- 未初始化绑定访问、栈溢出、内存耗尽属于 Trap；文件、网络、解析等可恢复失败通过 Promise 拒绝或 `@Throws` 同步错误通道表达。

### 1.14.2 资源释放失败

- 释放顺序见 1.7.4。某次释放拒绝后，仍继续释放剩余资源。
- 正常退出时释放拒绝替代原成功结果；已有拒绝时释放再次拒绝，以 `Error` 承载新错误，并通过 `cause`（`Optional<Error>`）串联先前错误，多次失败依次串联。暂不引入独立 `SuppressedError` 子类，自动推导不要求精确的 `cause` 链类型。
- 同步 `using` 资源的 `dispose()` 若声明 `@Throws(E)`，其错误合并语义与 `await using` 保持一致：正常退出时释放错误替代原成功结果，已有错误时以 `Error` 承载新错误并通过 `cause` 串联先前错误，且继续释放剩余资源。
- AbortSignal 保留 readonly aborted: Boolean 与 readonly reason: Optional<Error>，删除 throwIfAborted；调用者可返回 Promise.reject。可能失败的 Iterator.next 返回 Promise，通过 for await...of 消费，不增加同步异常泛型。

### 1.14.3 值与引用语义

- Int（含 Int.*）、Float（含 Float.*）、Boolean、null、undefined、常量枚举为值语义；String 为不可变值语义。Class、Array、Tuple、Map、Set、Function、Promise 为引用语义。联合类型、交叉类型、类型别名不改变实际类型的语义。
- 赋值、传参、返回均按值传递；引用类型复制引用而非对象。Tuple 为固定长度引用容器，可变元组的别名共享修改；readonly 元组限制写入，不改变引用身份。
- 带标签枚举为不可变值语义，无独立可观察引用身份；标签及载荷字段不可重新赋值，载荷中的引用仍共享对象，不深度复制。允许内联或共享存储。
- 不引入 struct、所有权、借用检查、生命周期标注或析构函数。内存布局、栈堆分配及逃逸分析属于实现细节。
- const 仅限制绑定；readonly 为浅层只读，字段可在初始化器或所属类构造阶段初始化，之后禁止修改。ReadonlyArray 限制容器修改而非元素对象。无新增深度不可变机制或 Object.freeze。

### 1.14.4 相等、哈希与复制

- 默认基础值按值比较，常量枚举按枚举身份与成员值，带标签枚举按标签及载荷逐项比较，引用类型按身份。Equatable 可覆盖默认相等；== 与 === 同义，!= 与 !== 为其否定。
- `Object` 当前不提供任何静态或实例方法，方法规划留待后续。

```ts
export interface Hashable extends Equatable {
  hashCode(): Int
}
export interface Cloneable<Output = this> {
  clone(): Output
}
```

- `Hashable`、`Cloneable` 归属 `std/types`。Hashable 要求相等值哈希相同；Map/Set 基础值使用 SameValueZero，普通引用按身份，Hashable 使用 equals/hashCode；仅 Equatable 的引用键仍按身份。键存储期间不得修改影响哈希及相等的状态，否则查找不受保证。
- Cloneable 由实现决定浅拷贝或深拷贝并说明契约；无自动深拷贝、Copy 标记、对象展开复制或通用 structuredClone。

### 1.14.5 GC 与弱引用

- 自动 GC 保证可达对象不被提前回收，支持不可达循环引用回收，不保证回收时机、固定地址或具体算法。GC 与确定性资源释放分离，不保证自动 dispose。
- 弱引用相关 API（`WeakRef`、`WeakMap`、`WeakSet`、`FinalizationRegistry`）暂缓，留待后续标准库设计。

### 1.14.6 String

- `length` 与索引使用 UTF-16 代码单元；`String` 实现 `Iterable<String>`，普通 `for...of` 按 Unicode 码点遍历。内部编码不强制，允许优化存储。

---

## 1.15 标准库与 Prelude

### 1.15.1 模块入口

标准库使用保留模块路径 `std` 与 `std/` 前缀，沿用 ESM 导入、类型导入及重新导出语法。第三方不得覆盖这些路径。公开入口如下，内部文件布局不受限制：

| 模块 | 主要导出 |
| --- | --- |
| `std` | Int（含 namespace Int 定宽整数）、Float（含 namespace Float 定宽浮点）、String、Boolean、Object、Error、RegExp、Platform、PlatformTarget、Architecture、ArchitectureTarget、Evaluation、EvaluationTarget、Target、AnnotationTarget、Retention、AnnotationRetention、Repeatable、Inherited、Implementation、Throws、Inject、Provide、Forward |
| `std/operator` | 20 个运算符协议（Addition、Subtraction 等）及 Ordering |
| `std/types` | 工具类型：Optional、Nullable、Nullish、NonNullable、Exclude、Extract、Callable、Parameters、ReturnType、Constructor、InstanceType、ConstructorParameters、Awaitable、Awaited、AwaitedError；核心协议：Disposable、Cloneable、Hashable |
| `std/collections` | Array（含 `namespace Array` 辅助接口）、ReadonlyArray、Map（含 `namespace Map` 辅助接口）、ReadonlyMap、Set（含 `namespace Set` 辅助接口）、ReadonlySet、ReadonlySetLike、Iterator（含 `Iterator.Object` 与工厂）、Iterable、Generator、IteratorResult |
| `std/async` | `Promise`（含 `namespace Promise` 辅助类型）、`SettleMode`、`AbortController`、`AbortSignal`（含 `namespace AbortSignal`）、`Timer`（含 `namespace Timer`） |
| `std/math` | 顶层导出数学常量函数（`getPi` 等）与全拼小驼峰数学运算函数（`absolute`、`sine`、`random` 等） |
| `std/time` | `Date`（不可变日期时间）、`Month`、`Weekday` |
| `std/encoding` | `Json`（namespace）、`JsonValue`、`Base64`（含 `Base64.Alphabet`）、`TextEncoding`（枚举与同名 namespace 合并） |
| `std/process` | `Console`（namespace：`info`、`warn`、`error`）、`EnvironmentManager`（接口）、`AbstractProcess`（接口）、`Process`（类）、`ChildProcess`（类） |
| `std/io` | `ReadableStream`（含 `namespace ReadableStream`）、`WritableStream`（含 `namespace WritableStream`）、`TransformStream`（含 `namespace TransformStream`）、`QueuingStrategy` |
| `std/ast` | AST 节点接口及同名工厂命名空间（`Xxx.create`）、SourcePosition、SourceFile、Type、TypeChecker、MacroContext、useMacroContext、Diagnostic、DiagnosticSeverity 及相关枚举 |

`std` 是核心模块。各子模块的公开签名以仓库内的 [标准库声明](stdlib) 为准。

全语言删除 `Symbol`、`Number`、`BigInt` 与 `WeakRef`，不再作为类型或标准库导出。基础类型（`Int`、`Float`、`String`、`Boolean`）删除 `valueOf()` 与本地化方法（`toLocaleString`、`localeCompare`、`toLocaleLowerCase`、`toLocaleUpperCase` 等留待后续 `std/intl`），构造暂设为 `private constructor()`；`Object` 暂不提供任何静态或实例方法，留待后续规划。内置错误类当前仅保留 `Error`，提供 4 个可写字段：`name: String`、`message: String`、`cause?: Optional<Error>`、`stack?: Optional<String>`；其他内置错误子类留待后续规划。

### 1.15.2 Prelude 与规范身份

- 固定 Prelude 成员为 `Int`、`Float`、`String`、`Boolean`、`Object`、`RegExp`，均来自 `std`，无需 import；V1 不提供用户自定义 Prelude 配置。
- 其余标准库类、接口、枚举、函数、工具对象和内置宏均需显式导入，包括 Error、Optional、Array、Promise。`unknown`、`never`、`void`、`null`、`undefined` 仍为语言自身特殊类型或字面量。
- 显式导入 Prelude 成员及别名合法，引用同一规范声明，不产生重复身份。Prelude 不要求生成 ImportDeclaration AST，也不因名称预导入而执行整个 std 初始化。
- 基础类型的标准库声明不改变原始值语义，不引入包装对象，构造暂设为 `private constructor()`；`Object` 当前不提供方法。编译器通过规范声明身份识别基础类型、Array、Promise、迭代与释放协议、运算符协议等，不依赖名称拼写。
- 数组字面量、async 返回类型推导及其他内建语义可以直接引用规范类型，无需源码显式导入；显式书写标准库类型名称则必须导入。本文其他章节的独立签名及示例可省略展示 import，不表示名称隐式全局可用。

```ts
import { type Optional } from "std/types"
import { Array } from "std/collections"
import { Promise } from "std/async"
import { Json } from "std/encoding"
import { type TypeNode, useMacroContext } from "std/ast"
const name: String = "Hello"
const values: Array<Int> = [1, 2, 3]
```

### 1.15.3 并发范围

- V1 移除 `std/binary` 模块；原始字节序列直接使用 `Array<Int.UInt8>`（`Int.UInt8[]`），编码与流式二进制 I/O 留待后续标准库按需规划。
- Worker、Channel、Mutex、Semaphore、跨运行时消息传递、多线程调度及共享内存一致性规则暂缓，不视为已确认的 API。保留既有 Promise、async/await、单执行上下文与协作式取消方向；事件循环精确调度待定。

### 1.15.4 内置宏与元注解的归属

- `Platform`、`Architecture`、`Evaluation` 内置宏及其相关枚举归入 `std`；`Target`、`Retention`、`Repeatable`、`Inherited` 元注解及相关枚举同样归入 `std`，其原有语义不变。`Implementation` 为 `.d.tsp` 专用的声明实现链接内建注解，`Throws`、`Inject`、`Provide`、`Forward` 为编译器内建效果与能力宏（契约见 1.13.10），同样归入 `std`。上述内置宏与元注解均需显式导入，不属于 Prelude。`@Transparent` 已移除。
- `std/ast` 专用于 AST、语义类型查询、宏上下文及编译诊断 API，不作为通用内置宏的集中入口。`macro` 与 `quote` 仍是语言关键字。

### 1.15.5 核心模块 `std` 基础类型契约

- **失败边界原则**：纯同步解析、格式化与构造 API（`Int.parse` 及 `Int.*.parse`、`Float.parse`、`Float.Float32.parse`、`RegExp.parse`、`Date.parse`、`Date.create`、`Date.with*`、`Json.parse`、`Json.stringify`、`Base64.decode`、`TextEncoding.decode`，共 24 个）采用 `@Throws(Error)` 同步返回 `T`：成功直接返回结果，可恢复失败抛出 `Error`，可被同步 `try`/`catch` 捕获，并在 `async` 函数中自动并入 `Promise` 拒绝。合法缺失值（如 `at`、`charCodeAt`、`codePointAt`、`RegExp.exec`、`String.match`）返回 `Optional<T>`；违反调用前提的非法参数与越界（如 `radix` 超出 `2..36`、`toFixed`/`toExponential`/`toPrecision` 位数越界、`repeat` 负数、`fromCodePoint` 非法码点、`matchAll`/`replaceAll` 缺少 `g` 标志、`toInt` 非有限值或越界）保持同步并触发 Trap。
- **协议实现**：
  - `Int`（含 `Int.*`）实现 `std/operator` 的全部算术（6）、位运算（6）、一元（`Positive`、`Negation`、`BitwiseNot`）、`Equatable`、`Comparable` 及 `std/types` 的 `Hashable`；
  - `Float`（含 `Float.Float32`）实现 `std/operator` 的全部算术（6）、一元（`Positive`、`Negation`）、`Equatable`、`Comparable` 及 `Hashable`（不含位运算）；
  - `Boolean` 实现 `LogicalNot`、`Equatable`、`Hashable`；
  - `String` 实现 `Addition`、`Equatable`、`Comparable`、`Hashable`、`IndexReadable<Int, String>` 与 `Iterable<String>`。
- **Prelude 类与 `Error` 公开成员**（`Int`、`Float`、`String`、`Boolean`、`RegExp` 均采用 `private constructor()`）：
  - **`Boolean`**：`toString(): String`。
  - **`Object`**：暂不提供任何静态或实例方法，留待后续规划。
  - **`Int`**（含 `namespace Int` 下同构定宽类型 `Int8`、`Int16`、`Int32`、`UInt8`、`UInt16`、`UInt32`、`UInt64`）：
    - 静态方法：`static getMinValue(): Int`、`static getMaxValue(): Int`、`@Throws(Error) static parse(text: String, radix?: Int): Int`（`Int.Int8`/`Int16`/`Int32`/`UInt8`/`UInt16`/`UInt32`/`UInt64` 的 `parse` 同为 `@Throws(Error)` 同步方法并返回对应定宽类型）；
    - 实例方法：`toString(radix?: Int): String`、`toFloat(): Float` 及细分定宽转换方法（`toInt8()` / `toInt16()` / `toInt32()` / `toUInt8()` / `toUInt16()` / `toUInt32()` / `toUInt64()`，越界 Trap）。
  - **`Float`**（含 `namespace Float` 下同构定宽类型 `Float32`）：
    - 静态方法：`static getEpsilon(): Float`、`static getMinValue(): Float`、`static getMaxValue(): Float`、`static getNaN(): Float`、`static getPositiveInfinity(): Float`、`static getNegativeInfinity(): Float`、`@Throws(Error) static parse(text: String): Float`（`Float.Float32.parse` 同为 `@Throws(Error)` 并返回 `Float32`）；
    - 实例方法：`isFinite(): Boolean`、`isNaN(): Boolean`、`isInteger(): Boolean`、`toExponential(fractionDigits?: Int): String`、`toFixed(fractionDigits?: Int): String`、`toPrecision(precision?: Int): String`、`toString(radix?: Int): String`、`toInt(): Int`（向零截断，非有限或越界 Trap）。
  - **`RegExp`**（辅助类型收纳于 `namespace RegExp`：`RegExp.Match`、`RegExp.MatchIndices`、`RegExp.MatchRange`、`RegExp.Groups`、`RegExp.ReplacementCallback`）：
    - 静态方法：`@Throws(Error) static parse(pattern: String, flags?: String): RegExp`、`static escape(text: String): String`；
    - 实例属性：只读 `source`、`flags`、`dotAll`、`global`、`hasIndices`、`ignoreCase`、`multiline`、`sticky`、`unicode`、`unicodeSets` 与可变 `lastIndex: Int`；
    - 实例方法：`exec(text: String): Optional<RegExp.Match>`、`test(text: String): Boolean`、`toString(): String`。
  - **`String`**：
    - 属性与迭代：`readonly length: Int`、`iterator(): Iterator<String>`；
    - 不提供 `codeUnits()` / `codePoints()` / `graphemes()`；默认字符串迭代与 `iterator()` 已覆盖码点遍历。
    - 静态方法：`static fromCharCode(...codeUnits: Int[]): String`、`static fromCodePoint(...codePoints: Int[]): String`、`static raw(template: String.RawTemplate, ...substitutions: unknown[]): String`；
    - 实例方法：`at(index?: Int): Optional<String>`、`charAt(index?: Int): String`、`charCodeAt(index?: Int): Optional<Int>`、`codePointAt(index?: Int): Optional<Int>`、`startsWith`、`endsWith`、`includes`、`indexOf`、`lastIndexOf`、`isWellFormed`、`slice`、`substring`、`concat`、`repeat`、`padStart`、`padEnd`、`trim`、`trimStart`、`trimEnd`、`toLowerCase`、`toUpperCase`、`normalize(form?: "NFC" | "NFD" | "NFKC" | "NFKD")`、`toWellFormed`、`toString`、`search(pattern: RegExp): Int`、`match(pattern: RegExp): Optional<Array<String> | RegExp.Match>`、`matchAll(pattern: RegExp): Iterator<RegExp.Match>`、`replace`、`replaceAll`、`split`（`search`、`match`、`matchAll` 仅接受已编译的 `RegExp`）。
  - **`Error`**：`constructor(message?: String, cause?: Error)`、4 个可写字段（`name: String`、`message: String`、`cause?: Optional<Error>`、`stack?: Optional<String>`）与 `toString(): String`。

### 1.15.6 集合与迭代模块 `std/collections` 契约

- **V1 范围与语法简写**：V1 锁定 `Array` / `ReadonlyArray`、`Map` / `ReadonlyMap`、`Set` / `ReadonlySet` / `ReadonlySetLike` 及迭代协议（`Iterator`、`Iterable`、`Generator`、`IteratorResult`），暂不新增 `Stack`、`Queue`、`Deque` 等其他容器。`T[]` 正式作为 `Array<T>` 的类型简写，`readonly T[]` 作为 `ReadonlyArray<T>` 的简写。
- **通用约定**：`Array`、`Map`、`Set` 均实现 `Cloneable`（浅拷贝）；配套回调与辅助接口分别收纳于同名 `namespace Array`、`namespace Map`、`namespace Set`、`namespace Iterator` 中。因 `String` 已实现 `Iterable<String>`，不再为 `String` 单独提供重复重载。`reduce` / `reduceRight` 在无初始值且容器为空时触发 Trap。原 `Number` 时代的 `NaN` / `Infinity` 长度或计数语义（如 `drop`/`take` 负数、`ReadonlySetLike.size`）统一收紧为非负 `Int`（负数触发 Trap）。
- **`Array<T>` 与 `ReadonlyArray<T>`**：
  - 实现 `ReadonlyArray<T>`、`IndexReadable<Int, T>`、`IndexWritable<Int, T>`、`Iterable<T>`、`Cloneable`。`Array` 采用 `private constructor()`；删除 `static of` 与 `static isArray`。
  - 静态工厂 `from` 合并原 `fromAsync` 重载：仅当输入迭代器本身为异步或 `mapper` 返回 `Promise` 时命中异步重载并返回 `Promise<Array<Awaited<U>>, Error>`；对同步元素为 `Promise` 的数组无 `mapper` 调用 `Array.from([p1, p2])` 保持同步拷贝。
  - 保留 `at(index: Int): Optional<T>`（安全读取，越界返回 `undefined`）；`get` / `set`（`arr[i]`）越界或负数触发 Trap。原地修改方法 `fill`、`copyWithin`、`reverse`、`sort` 返回 `this`。
  - 查找方法：`includes`、`firstIndexOf`（原 `indexOf`）、`lastIndexOf` 参数收紧为 `T`，复用 TSP `==` / `Equatable` 协议（`includes` 对 `Float.NaN` 使用 SameValueZero）；`findFirst`（原 `find`）、`findFirstIndex`（原 `findIndex`）、`findLast`、`findLastIndex` 的回调元素类型收紧为非可选 `T`。
  - 展平：`flat()` 无参重载默认完全展平；`flat(depth: Int)` 为必选深度重载。
  - 排序：`sort` 与 `toSorted` 比较器返回 `Ordering`（复用 `std/operator`），移除按字符串转义排序的默认行为；无参 `sort()` / `toSorted()` 仅当元素类型实现 `Comparable<T>` 时可用。
  - 保留 `entries()`、`keys()`、`values()`（返回 `Iterator.Object`）及 `iterator()`。
- **`Map<K, V>` 与 `ReadonlyMap<K, V>`**：
  - 实现 `ReadonlyMap<K, V>`、`ReadonlySetLike<K>`、`Iterable<[K, V]>`、`Cloneable`；**不实现** `IndexReadable` 与 `IndexWritable`。
  - 保留公开 `constructor<R = void>(iterable?: Iterable<readonly [K, V], R>)`（不接受 `null`，不提供 `static from`）；保留 `static groupBy`、`size`、`get`、`has`、`set`（返回 `this`）、`delete`、`clear`、`getOrInsert`、`getOrInsertComputed`、`keys`、`values`、`entries`、`iterator`；`forEach` 保持 ES 原版 `(value, key, map)` 回调参数顺序。
- **`Set<T>`、`ReadonlySet<T>` 与 `ReadonlySetLike<T>`**：
  - 实现 `ReadonlySet<T>`、`ReadonlySetLike<T>`、`Iterable<T>`、`Cloneable`。保留公开 `constructor<R = void>(iterable?: Iterable<T, R>)`（不接受 `null`，不提供 `static from`）。
  - 保留 `size`、`add`（返回 `this`）、`has`、`delete`、`clear`、集合运算（`union`、`intersection`、`difference`、`symmetricDifference`、`isSubsetOf`、`isSupersetOf`、`isDisjointFrom`）、`keys`、`values`、`entries`、`iterator`；`forEach` 保持 ES 原版 `(value, key, set)` 回调参数顺序。
- **`Iterator`、`Iterable`、`Generator` 与 `Iterator.Object`**：
  - `Iterator` 采用 `interface Iterator` 与同名 `namespace Iterator` 合并（提供 `Iterator.from`、`Iterator.concat` 及 `Iterator.Object`）。
  - `Iterator.Object<T, R = void>` 为**带默认方法的 `interface`**（继承 `Iterator<T, R>`、`Iterable<T, R>`、`Disposable<void>`），提供 5 个惰性助手（`map`、`filter`、`flatMap`、`take`、`drop`）与 6 个终结助手（`forEach`、`reduce`、`toArray`、`every`、`some`、`find`）。`Array`、`Map`、`Set` 作为可重复遍历容器不继承 `Iterator.Object`，而是通过 `values()` / `keys()` / `entries()` 返回它。

### 1.15.7 异步模块 `std/async` 契约

- **`Promise<T, E extends Error = never>` 与 `SettleMode`**：
  - 辅助类型统一收纳于同名 `namespace Promise` 并去掉 `Promise` 前缀：`Promise.Executor`、`Promise.Resolve`、`Promise.Reject`、`Promise.Handler`、`Promise.FinallyHandler`、`Promise.WithResolvers`（`readonly promise`、`readonly resolve`、`readonly reject`）、`Promise.SettledResult`（带标签枚举 `Fulfilled(value: T)` / `Rejected(reason: E)`）。顶层枚举 `SettleMode`（与 `Promise` 同级）包含 `FailFast`、`AllSettled`。
  - 保留公开 `constructor(executor: Promise.Executor<T, E>)`；用 Promise 自身解决自身（`resolve(self)`）触发 Trap，以维护 `E` 的静态错误类型安全。
  - 静态方法：`static resolve(): Promise<void>` 与 `static resolve<T>(value: T): Promise<Awaited<T>, AwaitedError<T>>`（双重载）；`static reject<T = never, E extends Error = never>(reason: E): Promise<T, E>`；`static withResolvers<T = unknown, E extends Error = never>(): Promise.WithResolvers<T, E>`。
  - `static all` 合并原 `allSettled` 重载：`static all<T, R = void>(values: Iterable<T, R>, mode?: SettleMode.FailFast): Promise<Array<Awaited<T>>, AwaitedError<T>>`，省略 `mode` 或传入 `SettleMode.FailFast` 时任一拒绝即拒绝；`static all<T, R = void>(values: Iterable<T, R>, mode: SettleMode.AllSettled): Promise<Array<Promise.SettledResult<Awaited<T>, AwaitedError<T>>>, never>`，等待全部落定。
  - `static any<T, R = void>(values: Iterable<T, R>): Promise<Awaited<T>, Error>`（全部拒绝时以 `Error` 拒绝）；`static race<T, R = void>(values: Iterable<T, R>): Promise<Awaited<T>, AwaitedError<T>>`。删除原 `Promise` 静态 `try` 与 `Callback` 辅助类型；因 `String` 已实现 `Iterable<String>`，`all`、`any`、`race` 删除重复的 `String` 重载。组合器空输入沿用 ES 标准：`all([])` 两种模式均完成为 `[]`，`any([])` 以 `Error` 拒绝，`race([])` 保持 pending。
  - 实例方法：`then(onFulfilled?, onRejected?)`、`catch(onRejected)`、`finally(onFinally?)`，回调分别使用 `Promise.Handler` 与 `Promise.FinallyHandler`；不再接受 `null` 作为省略回调，统一仅接受可选参数省略（`undefined`）。
- **`AbortController` 与 `AbortSignal`**：
  - `AbortController implements Disposable<void>`：提供 `constructor()`、`readonly signal: AbortSignal`、`abort(reason?: Error): void`、`dispose(): void`。
  - `AbortSignal`（`private constructor()`）：提供 `readonly aborted: Boolean`、`readonly reason: Optional<Error>`、`onAbort(listener: AbortSignal.Listener): Disposable<void>`、`waitAborted(): Promise<Optional<Error>, never>`；静态快捷工厂为 `AbortSignal.abort(reason?: Error): AbortSignal`、`AbortSignal.timeout(milliseconds: Int): AbortSignal`（负数触发 Trap）、`AbortSignal.any(signals: Iterable<AbortSignal>): AbortSignal`；回调接口 `Listener` 收纳于 `namespace AbortSignal`。
- **`Timer`**（完全抛弃 ES 全局定时器函数的裸整数句柄与 `...args` 透传，不提供全局定时器 API）：
  - `class Timer implements Disposable<void>`（`private constructor()`）：提供 `readonly active: Boolean`、`dispose(): void`、`reset(milliseconds?: Int): void`（负数触发 Trap）。
  - 3 个静态方法（负数毫秒均触发 Trap）：
    - `static sleep(milliseconds: Int): Promise<void, never>` 与重载 `static sleep(milliseconds: Int, signal: AbortSignal): Promise<void, Error>`；
    - `static timeout(milliseconds: Int, callback: Timer.Callback): Timer`（延迟回调，支持尾随闭包与 `using` 自动取消）与重载 `static timeout<T, E extends Error>(milliseconds: Int, task: Promise<T, E>): Promise<T, E | Error>`（为异步任务附加超时限制）；
    - `static interval(milliseconds: Int): Iterable<Int, void, Promise<IteratorResult<Int, void>, never>>` 与 `static interval(milliseconds: Int, signal: AbortSignal): Iterable<Int, void, Promise<IteratorResult<Int, void>, Error>>` 重载（异步节拍器，通过 `for await...of` 消费，提前退出自动 `dispose()`）。
  - `namespace Timer` 包含 `export interface Callback { (): void }`。

### 1.15.8 数学模块 `std/math` 契约

- **顶层导出**：全部成员由 `std/math` 顶层直接导出，不包裹于 `namespace Math`；统一采用完整英文小驼峰命名，删除 JS 单 `Number` 时代的遗留模拟方法（`imul`、`clz32`、`fround`、`f16round`）。
- **常量函数**：8 个数学常量均以无参函数形式导出并返回 `Float`：`getEulerNumber()`、`getPi()`、`getNaturalLogarithmOf2()`、`getNaturalLogarithmOf10()`、`getLogarithm2OfE()`、`getLogarithm10OfE()`、`getSquareRootOf2()`、`getSquareRootOfHalf()`。
- **通用运算**（同时提供 `Int` 与 `Float` 重载）：`absolute`（`Int.getMinValue()` 取绝对值溢出触发 Trap）、`sign`、`minimum`（`Int` 重载要求至少 1 个参数）、`maximum`（`Int` 重载要求至少 1 个参数）、`clamp`。
- **舍入、幂根、指数对数与三角/双曲函数**（`Float`）：`ceiling`、`floor`、`round`、`truncate`、`power`、`squareRoot`、`cubeRoot`、`hypotenuse`、`sumPrecise(items: Iterable<Float>): Float`、`exponential`、`exponentialMinusOne`、`naturalLogarithm`、`naturalLogarithmOnePlus`、`logarithm2`、`logarithm10`、`sine`、`cosine`、`tangent`、`arcSine`、`arcCosine`、`arcTangent`、`arcTangent2`、`hyperbolicSine`、`hyperbolicCosine`、`hyperbolicTangent`、`inverseHyperbolicSine`、`inverseHyperbolicCosine`、`inverseHyperbolicTangent`。
- **随机数**：采用重载 `random(): Float`（返回 `[0, 1)`）与 `random(minimum: Int, maximum: Int): Int`（`minimum > maximum` 时触发 Trap）。

### 1.15.9 时间模块 `std/time` 契约

- **不可变日期时间**：抛弃旧 ES 可变 `Date`、0 起始月份及 `Invalid Date` 机制；保留类名 `Date` 并设计为不可变类（`private constructor()`），实现 `Equatable`、`Comparable`、`Hashable`。V1 暂不引入 `Duration` 与单调时钟。
- **数字常量枚举**：`Month`（`January = 1` 至 `December = 12`）与 `Weekday`（`Monday = 1` 至 `Sunday = 7`）。
- **静态方法**：`Date.now(): Date`（本地当前时间）、`Date.utc(): Date`（UTC 当前时间）、`Date.timestamp(): Int`（当前 UTC 毫秒时间戳）、`Date.fromTimestamp(milliseconds: Int): Date`、`@Throws(Error) Date.parse(text: String): Date`（解析 ISO 8601，非法时抛出 `Error`）、`@Throws(Error) Date.create(year: Int, month: Month, day: Int, hour?: Int, minute?: Int, second?: Int, millisecond?: Int, offsetMinutes?: Int): Date`（校验合法日历，非法时抛出 `Error`）。
- **实例读取方法**：`getTimestamp(): Int`、`getYear(): Int`、`getMonth(): Month`、`getDay(): Int`、`getWeekday(): Weekday`、`getHour(): Int`、`getMinute(): Int`、`getSecond(): Int`、`getMillisecond(): Int`、`getTimezoneOffsetMinutes(): Int`。
- **转换与派生方法**：`toUtc(): Date`、`toLocal(): Date`、`toIsoString(): String`（同步且不失败）、`addMilliseconds(milliseconds: Int): Date`；`withYear`、`withMonth`、`withDay`、`withHour`、`withMinute`、`withSecond`、`withMillisecond` 均标注 `@Throws(Error)` 并同步返回新的 `Date`，需要日历合法性校验的派生在非法时抛出 `Error`。

### 1.15.10 编解码模块 `std/encoding` 契约

- **`Json` 与 `JsonValue`**：使用带标签枚举表达 JSON 数据：

```ts
export enum JsonValue {
  Null(),
  Boolean(value: Boolean),
  Number(value: Float),
  String(value: String),
  Array(items: Array<JsonValue>),
  Object(entries: Map<String, JsonValue>),
}
```

  `namespace Json` 提供 `@Throws(Error) parse(text: String): JsonValue` 与 `@Throws(Error) stringify(value: JsonValue, indent?: Int): String`（非法 JSON、循环引用或非有限浮点抛出 `Error`）；类实例与 `JsonValue` 的自动映射留由编译期宏承担。
- **`Base64`**：`namespace Base64` 抛弃 `atob` / `btoa`，直接面向字节数组 `Int.UInt8[]`；提供枚举 `Base64.Alphabet { Standard, UrlSafe }`、`encode(bytes: ReadonlyArray<Int.UInt8>, alphabet?: Base64.Alphabet): String` 与 `@Throws(Error) decode(text: String, alphabet?: Base64.Alphabet): Array<Int.UInt8>`。
- **`TextEncoding`**：采用枚举与同名命名空间合并（`export enum TextEncoding { Utf8 }` + `export namespace TextEncoding`），提供 `TextEncoding.encode(text: String, encoding?: TextEncoding): Array<Int.UInt8>` 与 `@Throws(Error) TextEncoding.decode(bytes: ReadonlyArray<Int.UInt8>, encoding?: TextEncoding): String`（默认 `TextEncoding.Utf8`）。

### 1.15.11 进程与控制台模块 `std/process` 契约

- **`Console`**（`namespace Console`）：移除命名不准确的 `log`，提供 3 个分级输出函数：`info(message: String): void`、`warn(message: String): void`、`error(message: String): void`。
- **`EnvironmentManager`**（`interface EnvironmentManager extends Iterable<[String, String]>`）：在 `std/process` 顶层独立抽象宿主进程环境变量管理，提供 4 个方法（暂不提供 `hasEnvironmentVariable` 与 `clear`）：
  - `getEnvironmentVariable(name: String): Optional<String>`：读取指定环境变量，未设置时返回 `undefined`；
  - `@Throws(Error) setEnvironmentVariable(name: String, value: String): void`：实时设置宿主进程环境变量；名称为空、包含 `=` 或 `\0`，或值包含 `\0` 时抛出 `Error`；
  - `@Throws(Error) deleteEnvironmentVariable(name: String): Boolean`：实时删除宿主进程环境变量；名称非法时抛出 `Error`，返回删除前该变量是否存在；
  - `toMap(): Map<String, String>`：返回当前全部环境变量的独立快照，修改返回的 `Map` 不影响宿主进程。
  - 环境变量键名的大小写敏感性遵循宿主平台语义（POSIX 大小写敏感，Windows 大小写不敏感）。
- **`AbstractProcess`**（`interface AbstractProcess`）：所有进程实例共享的基础契约，包含 `getId(): Int`（进程 PID）、`getParentId(): Optional<Int>`（父进程 PPID，宿主环境不可用时返回 `undefined`）、`getArguments(): ReadonlyArray<String>` 与 `@Throws(Error) getExecutablePath(): String`（可执行文件绝对路径）。
- **`Process`**（`class Process implements AbstractProcess`，`private constructor()`）：表示当前宿主进程，通过 `static getCurrentProcess(): Process` 获取当前进程实例。除实现 `AbstractProcess` 外，独有实例方法包括：
  - 环境变量：`getEnvironmentManager(): EnvironmentManager`（取代原直接挂在 `Process` 上的 `getEnvironmentVariable`）；
  - 工作目录：`@Throws(Error) getCurrentWorkingDirectory(): String`、`@Throws(Error) setCurrentWorkingDirectory(path: String): void`；
  - 退出控制：`getExitCode(): Int`（进程正常结束时的默认退出码，初始为 `0`）、`setExitCode(code: Int): void`、`exit(code?: Int): never`（省略 `code` 时使用当前 `exitCode` 退出）。
- **`ChildProcess`**（`class ChildProcess implements AbstractProcess`，`private constructor()`）：表示由当前进程派生的子进程；具体成员（含子进程派生入口 `Process.spawn`、进程信号监听与标准流管道）待进一步细化。

### 1.15.12 流式 I/O 模块 `std/io` 契约

- **统一流模型**：不分裂同步与异步两套流接口；以 Web Streams Standard 为兼容基准，并结合 TSP 规范去除了 BYOB 分裂、超长前缀与 `any` 拒绝理由。流元素统一为 `Int.UInt8` 字节块，默认泛型参数遵循“输出具体、输入放宽”：`ReadableStream<R = Array<Int.UInt8>>`、`WritableStream<W = ReadonlyArray<Int.UInt8>>` 与 `TransformStream<I = ReadonlyArray<Int.UInt8>, O = Array<Int.UInt8>>`。利用 TSP 自动泛型型变推导，`WritableStream<W>` 对 `W` 逆变，故 `ReadableStream<Array<Int.UInt8>>.pipeTo(...)` 可直接对接 `WritableStream<ReadonlyArray<Int.UInt8>>`；辅助接口统一收纳于同名 `namespace`。
- **`ReadableStream<R = Array<Int.UInt8>>`**（实现异步 `Iterable<R, void, Promise<IteratorResult<R, void>, Error>>` 与 `Disposable<Promise<void, Error>>`）：
  - 构造与工厂：`constructor(underlyingSource?: ReadableStream.UnderlyingSource<R>, strategy?: QueuingStrategy<R>)`，以及静态重载 `static from<R>(source: Iterable<R>): ReadableStream<R>` 与异步迭代器重载。
  - 实例属性与方法：`readonly locked: Boolean`、`@Throws(Error) getReader(): ReadableStream.Reader<R>`（已锁定时抛出 `Error`）、`cancel(reason?: Error): Promise<void, Error>`、`@Throws(Error) pipeThrough<O>(transform: TransformStream<R, O>, options?: ReadableStream.PipeOptions): ReadableStream<O>`（不引入 `WritableReadablePair`）、`pipeTo(destination: WritableStream<R>, options?: ReadableStream.PipeOptions): Promise<void, Error>`、`@Throws(Error) tee(): [ReadableStream<R>, ReadableStream<R>]`、`values(options?: ReadableStream.IteratorOptions)`、`iterator()`、`dispose(): Promise<void, Error>`（遵循确定性资源回收原则：若流仍处于 `locked == true`，先强制使既有 `Reader` 失效并释放锁，随后执行 `cancel()`；幂等）。完整收集流元素可直接复用 `Array.from(stream)`。
  - 同名 `namespace ReadableStream` 包含 `Reader<R>`（实现 `Disposable<void>`，`dispose()` 等价于 `releaseLock()`；`read(): Promise<IteratorResult<R, void>, Error>` 复用标签枚举，避免匿名对象）、`Controller<R>`、`UnderlyingSource<R>`、`PipeOptions`（支持 `AbortSignal`）与 `IteratorOptions`。
- **`WritableStream<W = ReadonlyArray<Int.UInt8>>`**（实现 `Disposable<Promise<void, Error>>`）：
  - 构造：`constructor(underlyingSink?: WritableStream.UnderlyingSink<W>, strategy?: QueuingStrategy<W>)`。
  - 实例属性与方法：`readonly locked: Boolean`、`@Throws(Error) getWriter(): WritableStream.Writer<W>`（已锁定时抛出 `Error`）、`abort(reason?: Error): Promise<void, Error>`、`close(): Promise<void, Error>`、`dispose(): Promise<void, Error>`（遵循确定性资源回收原则：若流仍处于 `locked == true`，先强制使既有 `Writer` 失效并释放锁，随后执行 `close()`；幂等）。
  - 同名 `namespace WritableStream` 包含 `Writer<W>`（实现 `Disposable<void>`，`dispose()` 等价于 `releaseLock()`；提供 `closed`、`desiredSize`、`ready`、`write`、`close`、`abort`、`releaseLock`）、`Controller`（含 `readonly signal: AbortSignal` 与 `error(reason?: Error)`）与 `UnderlyingSink<W>`。
- **`TransformStream<I = ReadonlyArray<Int.UInt8>, O = Array<Int.UInt8>>`**：
  - 构造：`constructor(transformer?: TransformStream.Transformer<I, O>, writableStrategy?: QueuingStrategy<I>, readableStrategy?: QueuingStrategy<O>)`；提供只读属性 `readonly readable: ReadableStream<O>` 与 `readonly writable: WritableStream<I>`。
  - 同名 `namespace TransformStream` 包含 `Controller<O>` 与 `Transformer<I, O>`。
- **`desiredSize` 取值边界**：`ReadableStream.Controller.desiredSize`、`WritableStream.Writer.desiredSize` 与 `TransformStream.Controller.desiredSize` 均为 `Optional<Int>`，可为正、零或负（负数表示超出 `highWaterMark` 的背压状态），仅在流已关闭或出错时返回 `undefined`。
- **`QueuingStrategy<T = unknown>`**：顶层接口，包含 `readonly highWaterMark?: Int` 与可选 `size?(chunk: T): Int`；内置策略类（如 `CountQueuingStrategy`、`ByteLengthQueuingStrategy`）留待按需补充。

## 1.16 声明文件

- 引入 `.d.tsp` 声明文件，定位类似 TypeScript 的 `.d.ts`：描述公开 API 的类型及签名契约，不包含普通运行时实现。
- 标准库采用 `.d.tsp` 文件声明公开 API；实际行为由对应实现提供，声明文件本身不替代实现。原生绑定、运行时链接及编译器内建实现的具体机制待定。
- `.d.tsp` 后缀自动建立声明上下文，无需逐项使用 `declare`。函数、方法、构造器可省略实现体；类字段、const、let 可仅声明类型而不提供初始化器。普通源码仍遵循既有实现要求。
- 允许 class、interface、enum、type、function、const、let、namespace、annotation、macro 签名及 ESM import/export；禁止普通运行时语句和实现体，不生成运行时代码。
- 在 `.d.tsp` 的 `interface` 中，不带 `default` 的方法与访问器为抽象成员（实现类必须实现）；复用 `default` 关键字修饰的方法与访问器（如 `default map<U>(...): ...`）表示已有默认实现，实现类可省略或重写，调用方保证其非空存在，并参与默认方法冲突检查。普通 `.tsp` 源码仍凭是否带有 `{ ... }` 方法体区分抽象与默认成员，无需书写 `default`。
- `type` 类型计算块的 return/match 等编译期类型计算、联合/交叉类型别名及注解定义属于契约的一部分，允许保留；宏仅声明签名，通过 `@Implementation` 或同目录同名默认关联绑定到实际实现。
- 普通源码使用 `.tsp`。标准库可通过 `index.d.tsp` 组织内部文件及公开导出。
- `.d.tsp` 导出规范化后的 `@Throws(...)` 与 `@Inject(...)` 契约；`ContractOnly` 模式下直接用于跨包静态校验，无需读取实现源码。`.d.tsp` 声明与 `interface` 方法没有函数体，须在构造器/函数/方法声明头显式注明 `@Inject(...)`（`.d.tsp` 中类的 `@Inject readonly` 字段同样计入类的能力契约；`class` 声明头不允许写 `@Inject`）；需要透传回调实参效应 / 错误参数须显式在参数上写 `@Forward`；当 `.d.tsp` 通过 `@Implementation` 或同名默认关联链接到 `.tsp` 实现时，实现体聚合出的能力需求必须被 `.d.tsp` 契约覆盖，否则报 `E4070`。
- `.tsp` 实现文件中的 `export` 构造器、函数与方法声明头可以省略 `@Inject(...)`，由编译器自动聚合函数/构造器体、类字段与实例字段初始化表达式（含继承）的能力需求；声明头显式写出的 `@Inject(...)` 仅作为契约上限校验。非逃逸可调用参数可省略 `@Forward`，从 `.tsp` 生成 `.d.tsp` 时为编译器推断出的转发参数内联合成 `@Forward`，若源文件未导入 `Forward` 则自动从 `"std"` 导入。从 `.tsp` 生成 `.d.tsp` 时，生成器把能力写在各构造器/函数/方法的 `@Inject(...)` 上（无 Tag 的能力合并为一条 `@Inject(T1, T2, ...)`，带 Tag 的能力每条单独一行 `@Inject(T, "tag")`），不在 `class` 声明头写 `@Inject(...)`；若类没有显式构造器但仍有未被字段表达的构造能力需求，则生成带 `@Inject(...)` 的 `constructor();`。若生成了 `@Inject(...)` 且源文件未导入 `Inject`，自动从 `"std"` 导入。源码中已有的类 `@Inject readonly` 字段按其声明保留，不在构造器上重复计入这些字段已声明的能力。
- **两层声明与实现链接（`@Implementation`）**：
  - `std` 提供内建编译器注解 `@Implementation(path: String, symbol?: String)`，仅允许在 `.d.tsp` 中使用；在普通 `.tsp` 源码中使用报编译错误。
  - `path` 为编译期常量字符串，表示相对于当前 `.d.tsp` 的 `.tsp` 实现模块路径（仅作声明元数据，不作为编辑器跳转入口）；若目标 `.tsp` 文件不存在，发出编译警告而不阻断声明检查；可选 `symbol` 指定目标模块中的声明名称，省略时按同名匹配。
  - 函数与方法重载按参数类型签名、泛型参数及约束一对一精确匹配目标 `.tsp` 中的实现体；目标 `.tsp` 存在时，编译器静态校验 `.d.tsp` 声明签名与所链接 `.tsp` 实现的一致性（参数、返回类型、泛型、`async`/生成器性质及访问控制），缺失目标符号或签名不兼容时报编译错误。
  - **同目录同名默认关联**：若 `foo.d.tsp` 与 `foo.tsp` 位于同一目录，则 `foo.d.tsp` 中未显式标注 `@Implementation` 的声明自动默认关联 `./foo.tsp` 中的同名声明；显式 `@Implementation` 优先级更高，可将多个内部 `.tsp` 聚合至单一公开 `.d.tsp`。
  - **纯外部契约**：同目录无 `.tsp` 且未标注 `@Implementation` 的声明（如 `std/*` 或外部原生绑定包）视为纯外部实现契约。
  - **两层语义与跳转**：跨包消费带 `.d.tsp` 契约的模块时，第一层（类型检查、契约校验及编辑器常规跳转）落于 `.d.tsp`；第二层（代码生成、Tree Shaking、宏展开、`@Evaluation(CompileTime)` 及编辑器在 `.d.tsp` 声明上的二次跳转）沿 `@Implementation` 或同名默认关联解析至真实 `.tsp` 实现（纯外部契约则止步于 `.d.tsp`）。

```ts
import { Implementation } from "std"

@Implementation("./internal/format.tsp")
export function format(value: String): String

@Implementation("./internal/format.tsp")
export function format(value: Int): String

@Implementation("./internal/client.tsp", "InternalClient")
export class HttpClient {
  connect(): Promise<void, Error>
}
```

## 1.17 标准库 API 兼容与文档

- 整个标准库（不限基础类型）以正式发布的 ECMAScript 标准 API 及相关 Web 标准 API 为兼容基准。原则上完整同步适用的方法、属性、静态常量、参数顺序、默认值、重载、返回值及可观察行为；不随意重命名。后续正式标准更新纳入兼容审查，不自动引入未定稿提案或 Annex B 历史兼容 API。
- 本语言既有规范优先：不得因兼容而恢复 any、原型链、包装对象、`Symbol`、`Number`、`BigInt`、`valueOf()`、本地化方法、匿名对象/函数类型、Thenable、未声明的同步异常或已删除语法。使用具名接口、联合/交叉类型、Promise 拒绝、`@Throws` 及 Trap 等现有机制适配。std/ast 自主设计，不要求兼容 TypeScript Compiler API。实现不强制依赖 JS 引擎。
- 每个标准库公开声明及其公开成员、泛型参数和重载都须有 JSDoc 风格的文档说明。注释说明用途、参数、返回值、约束、副作用和边界条件，并按需说明 Promise 拒绝、Trap、内存语义、宏展开规则或注解目标。非平凡 API 应提供使用示例。

## 1.18 Tree Shaking 与死代码消除

### 1.18.1 定位与默认行为

- Tree Shaking 是编译器的内建默认行为，不提供开关选项。
- 分析与裁剪统一发生在宏展开及名称/类型解析之后、各后端代码生成之前，保证 JS 后端与 Native 后端共享一致的裁剪语义。
- 严格遵守语义等价（As-If）原则：不得改变程序的可观察行为，包括 I/O、状态修改、模块初始化顺序、Promise 拒绝及 Trap。

### 1.18.2 裁剪粒度

- **编译期裁剪**：`@Platform`、`@Architecture`、`@Evaluation` 未选中分支，`macro` / `async macro`，`import type`，以及 `std/ast`、`std/types` 等纯编译期声明及导入不进入运行时。
- **模块级裁剪**：没有任何可达导出且编译器静态证明顶层求值无副作用的模块，从初始化图与最终产物中移除；副作用导入（`import "./init"`）显式保活该模块的顶层初始化副作用，但其未使用的导出声明仍可裁剪。
- **声明与重载级裁剪**：未被引用的函数、类、枚举、常量、变量、命名空间成员、`declare global` 全局扩展方法，以及静态重载解析中未被任何可达调用点命中的独立重载分支均可裁剪。
- **类成员与 RTTI 级裁剪**：未被引用且未参与继承/接口多态派发的类成员，以及未被 `instanceof`、`as` 或泛型 RTTI 使用的类型描述符可裁剪；`@Retention(AnnotationRetention.Runtime)` 注解随其宿主声明的存活状态一并保留或裁剪。

### 1.18.3 自动副作用与纯度分析

- 模块副作用与表达式纯度完全由编译器静态自动判定；V1 不引入 `@Pure` 等显式纯度注解，也不引入 `sideEffects` 手动清单。
- 字面量、声明本身、无外部写入且不可触发 Trap 的局部计算、已知纯标准库操作以及 `@Evaluation(EvaluationTarget.CompileTime)` 函数自动判定为无副作用；I/O、模块/外部状态修改、顶层 `await`、未知外部调用及未证明安全的构造器保守判定为有副作用。
- **Trap 保守保留**：结果未被使用但运行时可能触发 Trap 的表达式（如动态数组索引 `items[0]`、动态 `as` 转换、可能溢出或除零的 `Int` 算术与除法等）保守保留，除非编译器可静态证明其绝不触发 Trap。
- **隐式协议保活**：由运算符协议（`std/operator`）、`for...of`（`Iterable`/`Iterator`）、`using`（`Disposable`）、`Map`/`Set` 键（`Hashable`）隐式调用的方法必须计入可达依赖，不得误删。
- **动态 `import()`**：因动态导入路径须编译期可确定，Tree Shaking 精确追踪其目标模块并保留目标可达导出。

## 1.19 包与项目规范

### 1.19.1 包清单 `tsp.json` 与命名规范

- 每个 TSP 包或工作区以根目录的 `tsp.json`（JSON 格式）作为清单文件；语言本身仍不引入 `package` 关键字或包级访问控制（见 1.12.1）。
- 包名（`name`）强制采用 `@scope/name` 命名空间格式，天然与标准库保留路径 `std` / `std/*` 隔离并避免包名抢注。
- 可发布包必须声明 `name` 与符合 SemVer 的 `version`；`"private": true` 的本地应用项目允许省略 `version` 与 `exports`。
- 可选元数据字段包括 `description`、`license`、`tsp`（编译器版本范围约束）。

```json
{
  "name": "@acme/http",
  "version": "1.2.0",
  "private": false,
  "description": "HTTP client and formatter",
  "license": "MIT",
  "tsp": ">=0.1.66 <0.2.0",
  "exports": {
    ".": {
      "types": "./dist/index.d.tsp",
      "source": "./src/index.tsp"
    },
    "./format": "./src/format.tsp",
    "./utils/*": "./src/utils/*.tsp"
  },
  "imports": {
    "#internal/*": "./src/internal/*.tsp"
  },
  "bin": {
    "http-cli": "./src/cli.tsp"
  },
  "build": {
    "entry": {
      "index": "./src/index.tsp",
      "cli": "./src/cli.tsp"
    },
    "dtsp": true,
    "outDir": "dist",
    "target": ["js", "native"]
  },
  "dependencies": {
    "@acme/core": "^1.0.0",
    "@acme/local": { "path": "../local" },
    "@acme/shared": { "workspace": true },
    "@acme/codec": {
      "git": "https://git.example.com/acme/codec.git",
      "rev": "3f2c9a1"
    }
  },
  "devDependencies": {
    "@acme/test-kit": "^1.0.0"
  }
}
```

### 1.19.2 导出封装、私有别名与分发形态

- **`exports` 严格封装**：跨包导入仅允许命中目标包 `tsp.json` 中 `exports` 显式声明的入口与子路径，禁止绕过 `exports` 深层导入包内私有文件。支持字符串简写（如 `"./src/index.tsp"`）、显式双层对象 `{ "types": "./dist/index.d.tsp", "source": "./src/index.tsp" }` 及单 `*` 子路径通配符（如 `"./utils/*": "./src/utils/*.tsp"`）。
- **`imports` 包内私有别名**：键必须以 `#` 开头（与 `@scope/name` 零冲突），支持单 `*` 通配符，仅在当前包内部解析，不暴露给外部消费者。
- **`bin` 可执行入口**：声明命令名到 `.tsp` 入口文件的映射，供 `tsp run` 与可执行构建使用。
- **源码优先与双层分发形态**：普通 TSP 库以 `.tsp` 源码优先分发，并配合 `build.dtsp` 自动生成（或手写）公开契约 `.d.tsp`（经 `@Implementation` 链接至 `.tsp`，见 1.16），以完整支持 `js`/`native` 双后端、编译期宏、条件编译与跨包 Tree Shaking；同时兼容仅提供 `.d.tsp` 契约与外部原生/JS 实现的绑定包。

### 1.19.3 构建配置（`build`）

- 不设顶层 `targets` 字段，统一由 `build` 配置决定产物目标；`build` 沿用 `tsdown` 风格，支持单个配置对象或配置对象数组（`BuildConfig | BuildConfig[]`），以便同一包同时构建多组产物（如库与 CLI）。
- 核心配置项：
  - `entry`：`String | String[] | Record<String, String>`，指定单个入口、多入口数组或具名输出映射；
  - `dtsp`：`Boolean`（默认 `false`），为 `true` 时为入口生成 `.d.tsp` 至 `outDir`，并自动写入指向对应 `.tsp` 源码的 `@Implementation` 链接；
  - `outDir`：`String`（默认 `"dist"`），产物输出目录；
  - `target`：`"js" | "native" | Array<"js" | "native">`，指定编译目标。

### 1.19.4 模块解析顺序与幽灵依赖禁止

- 对任意 `import ... from "<specifier>"`，按以下确定性类别顺序解析，不跨类回退：
  1. **标准库保留路径**：`std` 与 `std/*` 始终解析至内置标准库，禁止被任何依赖、别名或包名覆盖。
  2. **相对路径**：以 `./` 或 `../` 开头；显式带 `.tsp` / `.d.tsp` 扩展名时精确匹配；省略扩展名时按 `<path>.tsp` → `<path>.d.tsp` → `<path>/index.tsp` → `<path>/index.d.tsp` 顺序匹配。同包内部相对导入优先面向 `.tsp` 源码。
  3. **包内私有别名**：以 `#` 开头，在当前包 `tsp.json` 的 `imports` 中匹配，未命中直接报编译错误。
  4. **裸包标识符**：`@scope/name` 或 `@scope/name/<subpath>`；若 `@scope/name` 与当前包 `name` 一致则按当前包 `exports` 执行**包自引用**；否则在当前包显式声明的依赖中查找，并严格按目标包 `exports` 匹配（命中带 `.d.tsp` 契约的入口时遵循 1.16 两层模型）。
- **禁止幽灵依赖**：未在当前包 `tsp.json`（`dependencies` / `devDependencies`）中显式声明的包不可直接导入，即使其作为传递依赖或同工作区其他成员存在。

### 1.19.5 依赖模型、多版本隔离与 `tsp.lock`

- 依赖分类仅保留 `dependencies`（随包传递给下游消费者）与可选 `devDependencies`（仅当前包或工作区开发、测试与构建期解析，发布时不传递给下游）；不引入 `peerDependencies`、`optionalDependencies` 等复杂分类。
- 依赖来源支持 Registry SemVer 版本范围（字符串，如 `"^1.0.0"`）、本地路径（`{ "path": "../local" }`）、工作区成员（`{ "workspace": true }`）及 Git 来源（`{ "git": "...", "rev": "..." }`）。
- **多版本收敛与名义类型隔离**：同主版本且 SemVer 兼容的依赖约束在解析期收敛为同一版本，共享模块实例与名义类型身份；不兼容的不同主版本允许在同一依赖图中并存，模块解析身份包含 `(包名, 精确版本号, 模块路径)`，各自拥有独立的模块实例与隔离的名义类型身份，同名类型不得跨主版本互通。
- **全局缓存与锁文件**：第三方包本体存放于全局内容寻址缓存目录，不在项目内生成本地依赖目录；项目或工作区根目录维护 `tsp.lock`，记录精确解析版本、来源及完整性哈希以保证可复现构建。

### 1.19.6 Workspace 与 CLI 工作流

- 仓库根目录 `tsp.json` 可声明 `"workspace": { "members": ["packages/*"] }` 组织多包工作区；允许根目录为不含 `name`/`version` 的虚拟工作区清单。整个工作区共享根目录唯一一份 `tsp.lock`；成员包间通过 `{ "workspace": true }` 引用，发布时替换为精确 SemVer 版本范围。
- **零配置单文件模式**：向 CLI 显式传入 `.tsp` 文件路径（如 `tsp check a.tsp`、`tsp run a.tsp`、`tsp build a.tsp -o out`）时无需 `tsp.json` 即可直接执行。
- **包模式**：在含 `tsp.json` 的目录或其子目录执行无路径参数命令时自动读取最近的 `tsp.json`，涵盖 `tsp init`、`tsp check`、`tsp build`（命令行参数如 `--target` 可覆盖 `build` 配置）、`tsp run [binName]`、`tsp install`、`tsp add`、`tsp remove`。

---

# 2. 候选方案

## 2.1 接口默认实现与扩展冲突

- 方法解析依次选择类的显式实现、最具体的子接口默认实现、唯一可用的接口默认实现。多个同等适用的默认实现要求类显式覆盖。
- 全局扩展提供的同签名默认实现冲突时报错。不同参数签名按普通重载规则处理。结构化兼容本身不安装默认方法，全局扩展不增加实例存储。

## 2.2 类型与标准库

- 对象模型可使用 `Map`、`Set` 表达动态键值集合；匿名对象类型、映射类型和索引签名的保留范围见 3.1。
- 标准库文档可统一使用英文，沿用 JSDoc 或 TSDoc 标签，并为拒绝、Trap 和复杂度补充标签。可在 CI 中验证文档覆盖率及示例。
- AST 可提供访客与遍历 API。

## 2.3 契约与编译期验证

- 未来可预留 `std/verify` 模块，复用既有编译期宏机制（`Expression` 实参直接作为 AST 传入、宏允许修饰声明/成员/语句）表达契约与静态验证，不引入新的语言关键字。
- 候选内置宏与辅助能力包括：`@Requires(...)`（前置条件）、`@Ensures(...)`（后置条件，配合 `old(...)` 引用调用前状态）、`@Invariant(...)`（循环不变量与类不变量）、`@Decreases(...)`（循环与递归终止度量）、`@NoTrap`（证明永不触发 Trap）、`@Total`（证明必终止且无 Trap）及 `@Ghost`（仅编译期验证存在的幽灵状态，编译后擦除）。
- 不单独引入 `proofAssert`：中间证明提示统一复用 `assert(condition: Boolean): void`（配合 `@Evaluation` 覆盖编译期常量求值与运行期/单元测试；在 `@NoTrap` / `@Total` 函数内由编译器静态证明其永真后直接擦除，零运行时开销）。
- 该方向可分阶段演进：早期作为普通宏展开为运行期/调试期契约检查；后续可接入静态验证引擎（如 SMT 求解器）实现编译期证明，并在证明成立后消除冗余越界/溢出 Trap 检查。

候选 `std/verify`（`verify.d.tsp`）声明蓝本如下（仅作预留设计，暂不进入正式规范）：

```ts
import type {
  ClassConstructorDeclaration,
  ClassDeclaration,
  ClassFieldDeclaration,
  ClassGetterDeclaration,
  ClassMethodDeclaration,
  ClassSetterDeclaration,
  Expression,
  FunctionDeclaration,
  InterfaceMethodDeclaration,
  IterationStatement,
  VariableStatement,
} from "std/ast"

/** 可附加前置条件、后置条件或全函数保证的可调用声明 */
export type VerifiableCallable =
  | FunctionDeclaration
  | ClassMethodDeclaration
  | ClassConstructorDeclaration
  | ClassGetterDeclaration
  | ClassSetterDeclaration
  | InterfaceMethodDeclaration

/** 可附加不变量契约的目标：循环不变量或类数据结构不变量 */
export type InvariantTarget = IterationStatement | ClassDeclaration

/** 可声明终止度量的目标：循环或递归函数/方法 */
export type DecreasesTarget =
  | IterationStatement
  | FunctionDeclaration
  | ClassMethodDeclaration

/** 仅存在于验证域的幽灵存储声明 */
export type GhostTarget = ClassFieldDeclaration | VariableStatement

/** 声明前置条件（可重复，按逻辑与合并）；早期展开为运行期检查，后期由编译器在调用点静态证明 */
export macro Requires<T extends VerifiableCallable>(
  target: T,
  condition: Expression,
): T

/** 声明后置条件（可重复，按逻辑与合并）；支持 `old(expression)` 引用调用前状态及 `result => ...` 检查返回值 */
export macro Ensures<T extends VerifiableCallable>(
  target: T,
  condition: Expression,
): T

/** 声明循环不变量或类不变量（可重复，按逻辑与合并） */
export macro Invariant<T extends InvariantTarget>(
  target: T,
  condition: Expression,
): T

/** 声明严格递减且非负的终止度量（通常为 `Int` 或按字典序比较的 `Int` 元组），供 `@Total` 证明终止 */
export macro Decreases<T extends DecreasesTarget>(
  target: T,
  metric: Expression,
): T

/** 声明在满足 `@Requires` 前置条件下绝不触发运行时 Trap（不强制证明终止） */
export macro NoTrap<T extends VerifiableCallable>(target: T): T

/** 声明全函数：满足 `@Requires` 时必然终止且绝不触发 Trap（隐含 `@NoTrap`） */
export macro Total<T extends VerifiableCallable>(target: T): T

/** 标记幽灵字段或局部变量：仅参与编译期验证，代码生成时彻底擦除，禁止流入非幽灵运行时表达式 */
export macro Ghost<T extends GhostTarget>(target: T): T

/** 引用 `expression` 在函数入口处的逻辑值；仅允许在 `@Ensures` 后置条件内使用 */
export function old<T>(expression: T): T
```

# 3. 待决定的问题

## 3.1 类型与对象模型

- 匿名对象类型、映射类型和索引签名的适用范围，以及 JSON 与类实例的映射。
- `Object` 的精确类型边界与方法规划、基础类型显式转换方案，以及外部 JavaScript 值的互操作规则。
- 复杂交叉类型的成员冲突、递归型变、运行时类型的可判定边界和可变元组组合。
- 类型计算预算、重载签名的关联提取、构造器重载提取及静态侧名义契约。
- 接口默认方法与类字段、访问器或静态成员的同名冲突，以及绑定方法与重载集合的引用身份。

## 3.2 控制流、迭代与异步

- 自动分号插入与换行的完整规则，条件表达式的布尔转换，`for...in` 的遍历范围和属性顺序。
- 模式匹配的特殊常量遮蔽、复杂公共类型的选择及稀疏数组语义。
- 生成器的完整泛型签名、结束后重复 `next()` 的行为、`yield*` 的最终结果及可释放迭代器的协议识别。
- Promise 组合器的元组推导、未处理拒绝及事件循环调度。

## 3.3 模块、宏与声明文件

- 模块加载或链接失败后的重试，模块初始化故障与动态导入拒绝的边界，以及外部模块的绑定契约。
- `type` 类型计算块与 `namespace` 的合并边界。
- 包 Registry 远端传输协议、发布认证与签名校验规范，以及外部原生 FFI / JS 绑定在 `tsp.json` 与 `.d.tsp` 中的具体声明方式。
- 注解常量求值的边界，条件实现的跨目标公开契约验证。
- `quote` 在其他上下文中的类别推导、多个节点的解析边界、显式捕获与生成来源映射。
- 宏语义查询的快照和失效规则、额外源文件生成及诊断预算。

## 3.4 标准库与并发

- 尚未确定的标准库签名，包括子进程派生（`Process.spawn`）与标准流管道、文件系统与网络等系统模块规划，以及内置错误子类体系规划。
- 多线程调度、跨运行时通信及共享内存一致性规则。

# 4. 形式化语法（EBNF）

本章的唯一事实来源是同级文件 [grammar.ebnf](grammar.ebnf)。本文件仅保留语法入口与总览，不再内联维护 EBNF 产生式。

- 记号与 `EOS` / ASI 约定：使用标准 EBNF 记号；`EOS` 可为显式分号，也可由换行触发自动分号插入产生，在块右花括号 `"}"` 前及 `EOF` 处按需插入。
- 4 处 `[no LineTerminator here]` 约束：`return` / `break` / `continue` / `yield` 与其可选操作数或标签之间；后缀 `"++"` / `"--"` 与其操作数之间；箭头函数参数与 `"=>"` 之间；调用表达式末尾与尾随闭包 `"{"` 之间。
- 全局不允许尾随逗号；`ArrayLiteral` 与 `ArrayPattern` 中的连续逗号仅表示空位，末尾不得出现逗号。
- 只覆盖第 1 章已确定的语法；第 1 章已删除的语法不进入产生式。

本轮语法修订（产生式同步至 [grammar.ebnf](grammar.ebnf)）：

- 新增 `EffectDeclaration`（上下文关键字 `effect`，支持泛型与 `extends`，体内仅允许纯抽象同步操作签名 `EffectOperation`）。
- 扩展 `CatchClause` 支持双参数效应捕获 `EffectCatchPattern`（`TypeReference "." Identifier "(" [ Pattern { "," Pattern } ] ")" "," Identifier`，支持泛型效应如 `State<Int>.get()` 与自动推导 `State.get()`），与原有单参数异常/拒绝模式 `Pattern` 统一。
- `PrimaryExpression` 新增 `TryExpression`，支持将 `try ... catch ... finally` 作为表达式以尾表达式取值（`return` 始终从当前外层函数返回）。
- 删除内联箭头函数类型（无 `FunctionType` 产生式）；一等函数类型统一写成 `InterfaceDeclaration` 的函数调用签名 `InterfaceCallSignature`。参数级 `@Forward` 复用既有 `Annotation` 语法并修饰可调用参数；`@Throws(...)` / `@Inject(...)` 只接受类型实参（`@Inject` 可附加编译期字符串字面量 Tag，不再接受回调参数名实参），具体契约可直接写在函数签名 `interface` 声明头上。新增逃逸效应行产生式：`TypeParameterList` / `TypeArgumentList` 支持上下文关键字 `with`（`<T with E>`、`<with E>`、`<Int with Policy, ParseError>`），可调用返回类型支持同行的 `with TypeNode (, TypeNode)*` 子句（`run(): T with E`）；普通成员访问 `obj.with` 不受影响。`@Forward` 继续表达非逃逸参数转发，接口头 `@Throws` / `@Inject` 表达固定契约，三者正交。

分节导航：

- 4.1 词法规则（Lexical Grammar）
- 4.2 模块与程序（Modules）
- 4.3 声明（Declarations）
- 4.4 类与接口成员（Members）
- 4.5 语句（Statements）
- 4.6 表达式与优先级（Expressions）
- 4.7 类型语法与优先级（Types）
- 4.8 模式语法（Patterns）

历次规范修订见 `language-design.md` 的 Git 历史。
