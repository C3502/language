# 自研语言设计规范（草案）

版本：0.1.65 · 2026-12-17

本文档分为三个部分：**Confirmed（已确认）**、**Proposals（候选方案）**、**Open Questions（待解决问题）**。只有用户明确确认的决定才进入 Confirmed；助手提出但尚未确认的内容放入 Proposals；尚未形成具体方案或需要进一步澄清的内容放入 Open Questions。

---

# 1. Confirmed（已确认）

## 1.1 语言定位与设计原则

- 以 TypeScript 为语法基础，在其基础上增加或删除语法。
- 尽量沿用 TypeScript 熟悉的语法和开发体验；能通过现有语言能力解决的问题，不轻易增加新的关键字或隐式机制。
- 运算符采用固定语法与标准库名义接口协议。
- 运算符重载方法使用英文小驼峰（lowerCamelCase）；运算符协议 interface 使用英文完整名称及大驼峰（PascalCase），不使用缩写。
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

- 第一阶段沿用 TypeScript 本身的类型系统，除已明确确认的改造外，暂不主动修改其类型语义。包括基础类型、`unknown`、`never`、`void`、`null`、`undefined`、名义与结构兼容（按类型类别）、泛型、联合类型（`A | B`）、交叉类型（`A & B`）、字面量类型、类型推导与收窄、`type` 类型计算块等。
- `Number`、`String`、`Boolean` 同时作为基础类型名称和对应的构造/转换入口。
- 删除小写类型别名 `number`、`string`、`boolean`；类型标注与类型推导统一使用大写名称。
- `Number(value)`、`String(value)`、`Boolean(value)` 执行显式转换并返回原始值语义，不创建 JavaScript 包装对象；例如 `new Number(value)` 不允许。

```ts
let age: Number = 18
let name: String = "Zero"
let enabled: Boolean = true

const convertedAge = Number("18")
const convertedName = String(123)
const convertedEnabled = Boolean(1)
```

## 1.3.1 联合类型与枚举（已确认）

- 联合类型使用 `A | B` 语法，交叉类型使用 `A & B` 语法（支持可选前导 `|` / `&`），配合 `type` 别名命名组合类型；不引入 `@Transparent` 宏。优先级沿用 TypeScript：`[]` / `[K]` 高于 `&`，`&` 高于 `|`，`|` 高于类型比较（`instanceof`、`==`）与条件类型（`extends ? :`）。
- 联合类型和交叉类型均保留成员原本的运行时表示与值/引用语义，不引入包装或标签。标准库中的 `Optional<T>`、`Nullable<T>`、`Nullish<T>`（`std`）与 `Awaitable<T, E>`（`std/async`）均以 `export type` 别名定义；不再提供 `Union`、`Intersection` 别名，联合与交叉类型直接使用 `A | B`、`A & B` 语法。
- `enum` 仅支持传统常量枚举和带标签联合枚举两种形式，两者不得在同一 `enum` 声明中混用。常量枚举支持从 `0` 自动编号（如 `enum Fruit { Apple, Orange }`），显式指定数字后后续省略初始化器的成员继续递增，字符串成员后须显式初始化；带标签枚举支持携带数据。
- 带标签枚举的所有成员声明必须带括号，包括无数据成员（如 `None()`）；带数据成员如 `Some(value: T)`。
- 第一版带标签枚举不允许定义实例方法；类与接口不受影响。
- 语言必须支持模式匹配；具体语法及语义待定。
- 类型匹配模式必须使用括号：`(name: Type)`；禁止裸 `name: Type` 模式。
- `if` 条件守卫必须使用括号：`pattern if (condition) => expression`；禁止省略条件括号。
- 多模式连接符使用 `||`，不使用 `|`；仅表示模式选择，不调用逻辑或运算符。所有多模式必须整体使用括号，例如 `(200 || 201)`；内部类型模式仍须各自带括号，例如 `((n: Number) || (n: String))`（绑定类型兼容规则见下文）。
- 多模式的每个候选必须绑定相同名称及数量的变量，绑定位置和顺序可以不同；单个候选中重复绑定同名变量为编译错误，不允许缺失绑定或隐式填充 `undefined`。
- 同名绑定必须具有明确公共类型；允许显式类型标注，且须满足类型模式合法性。公共类型推导遵循统一类型系统，具体算法待定。
- 多模式从左到右尝试，首次匹配成功后建立绑定并执行作用于整个分支的守卫；守卫失败直接进入下一个分支，不再尝试当前分支的其他候选。
- 模式绑定默认采用 `const` 语义，仅在当前守卫和分支内可见；需要可变变量时显式声明 `let`。
- `match` 代码块分支使用 `yield` 产生匹配结果；`return` 仍退出所在函数。`yield` 采用最近合法上下文优先规则：match 分支内结束最近的 match；生成器上下文内暂停生成器；不得跨越函数边界。`yield*` 专属于生成器，在 match 分支中禁止。生成器可使用 `yield match (...) { ... }` 将整个匹配结果产出一次，无需新增语法。
- 删除 `switch` 语句及其专属 `case`、`default` 分支和隐式贯穿机制，统一由模式匹配承担多分支选择；循环控制及模块 `export default` 不受影响。

```ts
type Value = Number | String | Boolean
enum Result<T, E> { Ok(value: T), Err(error: E) }
enum Direction { Up = 0, Down = 1 }
```

## 1.3.2 类型声明与编译期类型计算（已确认）

- 恢复 `type` 不可变类型别名声明，删除 `keyof` 类型运算符；不引入 `interface Name = T`。`typeof` 仅保留类型位置的静态类型提取；运行时 typeof 删除。
- `type` 声明分为两种纯编译期形式，均不创建名义身份或运行时实体：
  - 纯类型别名：`type Name<Params> = TypeExpr`，与 TypeScript 严格一致，不允许 `: Bound` 返回约束。
  - 类型计算块：`type Name<Params>[: Bound] { ... }`，取代原类型计算接口；所有类型级控制流均位于类型计算块内，不提供 `= match (...)` 简写。
- 类型计算块直接在块体中使用 `return` 返回类型；每次实例化只返回一个类型，允许不同控制流路径各有 return。所有正常路径必须返回类型，不允许隐式返回；`return never` 合法，不可达代码报错。
- 类型计算块内部仅允许单行局部 `type Local = T` 别名（禁止嵌套类型计算块），支持 `if`/`else`、三元表达式、`match`/`yield`；禁止类型级循环、异常或异步，不支持类型级 `const`/`let` 和赋值。
- 可选 `: Bound` 为返回值提供类型上界约束，在声明时静态证明：每条返回路径均须满足 `Result instanceof Bound`（依据参数约束、`if`/`match` 收窄、`infer` 约束及有界递归）。该约束不拓宽具体求值结果，并为未解析的泛型实例化提供可信上界（例如 `type AwaitedError<T>: Error { ... }` 可用于 `Promise<Awaited<T>, AwaitedError<T>>`）。
- `interface` 声明收敛为三种互斥形式：对象契约接口（名义类型、显式 `implements`、支持默认方法）、函数签名接口（结构兼容、匿名调用签名）与构造签名接口（结构兼容、`new (...)` 及可选静态侧具名成员契约）。接口不再承载编译期类型计算，移除 `return`、局部 `type` 与 `if`。
- 函数签名接口采用匿名调用签名，支持泛型及重载；禁止内联箭头函数类型。
- 类型级 `match` 支持 `infer`，必须穷尽；块分支中的 `yield` 仅交付当前 match 的结果，外层 `return` 结束整个类型计算。infer 绑定仅在对应分支内有效。
- 匹配函数类型必须引用单独声明的具名函数接口，禁止在模式内直接写匿名调用签名或箭头函数类型。
- 类型计算仅在编译期执行，不产生运行时实体，不允许运行时变量访问、副作用、异步或生成器行为；支持递归及联合类型自动分发，见 1.3.4。

```ts
interface Callback {
  (a: Number): String
}

type Identity<T> = T

type Awaited<T> {
  return match (T) {
    Promise<infer V, infer E> => Awaited<V>,
    _ => T,
  }
}
```

上例 Awaited 仅展示类型计算语法，不替代待定的完整异常提取签名。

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

剩余参数元组约束及重载推导细节待定。

## 1.3.3 泛型 RTTI、类型检查与转换（已确认）

- 删除 `any`；保留 `unknown`（顶层类型）、`never`（底层类型）及 `void`（无有效返回结果）。外部数据与原生模块须经过类型检查或受控边界，不得以 any 绕过类型系统。
- 泛型保留可观察的运行时类型信息，不采用完全擦除，不强制单态化；允许共享执行代码及不改变可观察行为的按需优化。同一具体类型共享类型描述符；泛型函数可通过隐藏描述符传递实现运行时检查。泛型类型参数不是构造器值，禁止 `new T()` 和 `T()`。
- 运行时 `value instanceof T` 检查值是否满足目标类型，遵守静态型变规则；支持具备可判定运行时信息的泛型类型、联合类型（OR）和交叉类型（AND），不可可靠判定的类型不得假装检查成功。具体描述符布局与反射 API 后续设计。
- 类型计算中的 `A instanceof B` 判断 A 是否可赋值给 B；`A == B` 判断规范化后的类型等价。不引入 `is` 关键字。
- `typeof` 仅在类型位置提取表达式静态类型，包括 `typeof Class` 的构造器类型；删除运行时 typeof，不返回字符串或 TypeInfo。未来反射 API 独立设计。
- `as` 为受检查的类型转换，不创建对象或改变数据；静态安全无需检查，静态不可能时报错。动态检查失败触发 Trap；不产生 CastError；不引入 as?。

## 1.3.4 类型计算、泛型推导与空安全（已确认）

- `type Name = T` 支持模块级、namespace 及类型计算块内部的单行局部别名；别名不可变，不创建名义身份或运行时实体。禁止类型级 const/let 和赋值。类型计算块仍须显式 return；支持 if/else、三元表达式、match/yield，不支持类型级循环、异常或异步。
- 类型级 `match (T)` 自动对联合类型的规范化成员分发，分支内 T 收窄为当前成员，不改变原绑定；可提前以 type Original = T 保存整体类型。普通类型、元组、交叉类型、带标签及常量枚举不拆分；never 分发为空并返回 never。结果合并为联合类型，去重、展平并消除 never。禁止 `match (...T)`。整体关系使用 instanceof 或 ==；可用元组包装避免分发。运行时 match 不变。
- 类型模式按可赋值关系匹配，结构推导使用 infer；支持 infer E extends Constraint（不满足则模式失败）、重复同名 infer 要求类型等价、元组尾部 ...infer Rest。函数模式须引用具名函数接口；重载结果合并全部签名，关联提取细节待定。
- 泛型从实参、接收者、回调、上下文及约束推导；优先显式实参，其次约束求解，最后默认值。普通调用不自动合成联合或退化到 unknown/Object；明确共同类型可推导，否则报错。显式泛型从左向右绑定，省略尾部须有默认值，不引入占位符或可变泛型参数。
- const 基础字面量保留精确类型，let 拓宽；显式标注优先。数组字面量默认推导可变 Array，元素拓宽，异构元素允许内部联合。禁止 as const；精确只读元组通过显式标注。普通 as 仍为受检查转换。
- 元组固定长度，支持具名元素（名称不影响身份）、可变与 readonly 形式；禁止改变长度。可变元组与 Array 不变，只读元组与 ReadonlyArray 协变；允许可变到只读视图。常量索引静态检查，动态索引返回元素联合并运行时检查越界，越界触发 Trap。
- 保留受限索引访问类型 T[K]：类/接口成员遵守访问控制，元组常量索引、数组及元组 Number 索引、联合字面量索引支持；任意 String 索引禁止。联合目标所有成员须支持索引，否则先分发。keyof 不恢复。
- null 与 undefined 严格空检查；`Nullable<T>`、`Optional<T>`、`Nullish<T>` 由标准库 `type` 别名表达（`T | null`、`T | undefined`、`T | null | undefined`）。可选参数内部为 `Optional<T>`；默认参数省略或传 undefined 时采用默认值。保留 ?.、??、??=，删除后缀非空断言 !。
- 类、普通对象接口、带标签及常量枚举为名义类型；对象接口须显式 implements；函数接口、构造接口、元组结构兼容。联合类型、交叉类型、`type` 别名及类型计算块结果不引入独立名义身份。
- 类型计算支持递归、缓存、循环检测及实现定义的深度、实例化与分发预算；普通递归名义类型不受类型计算循环规则限制。

```ts
type Exclude<T, U> {
  return match (T) {
    U => never,
    _ => T
  }
}

type Result = Exclude<Number | String, String>
```

## 1.4 类、接口与对象模型

- 类与接口系统整体沿用 TypeScript 规则，另增加 interface 默认方法实现能力。
- 类通过 `implements` 实现接口；接口之间通过 `extends` 继承接口；类之间通过 `extends` 继承类。
- 接口只允许通过 `implements` 由类实现；不引入 `extend Type implements Interface`，也不引入其他为已有类型追加接口实现的机制。
- 删除语言层面的原型链编程模型：不向语言用户暴露 `__proto__`、`Object.prototype`、`Function.prototype`、`Class.prototype` 等原型操作；删除 `Object.create()` 的原型构造能力以及 `Object.setPrototypeOf()`、`Object.getPrototypeOf()`；禁止普通函数作为构造函数。
- 保留类继承、`extends`、`super`、`implements` 和 `instanceof`。底层运行时可以内部使用原型链实现类继承，但不向本语言用户暴露。

```ts
interface Equatable<Operand> {
  equals(operand: Operand): boolean

  notEquals(operand: Operand): boolean {
    return !this.equals(operand)
  }
}

class User implements Equatable<User> {
  constructor(public id: Number) {}

  equals(operand: User): boolean {
    return this.id === operand.id
  }
}
```

- 删除所有对象字面量表达式，包括空对象、属性简写、计算属性名、对象展开及字面量方法；类实例不得对象解构。数组字面量、数组/元组解构及枚举载荷匹配保留。
- interface 内禁止内联箭头函数类型（包括泛型参数及方法参数内）；可调用方法采用标准方法签名，可引用具名函数签名接口。

## 1.4.1 泛型多继承与交叉类型（已确认）

- 普通对象接口支持固定数量的泛型父接口，例如 `interface Combined<A, B> extends A, B {}`；实例化时检查父类型合法性、循环继承、重复父接口及成员冲突。V1 不支持泛型剩余参数或泛型参数包展开；普通函数剩余参数、注解展开和元组剩余模式不受影响。
- 交叉类型使用 `A & B` 语法（可用 `type` 别名命名），表示同时满足全部类型约束，不建立新的名义身份或运行时实体。允许类、对象接口、函数接口、基本类型、字面量、元组、联合类型及泛型参数作为约束。约束顺序无关，嵌套展开、去重、消除冗余父类型；unknown 为单位元，never 为吸收元，已证明互斥的约束化简为 never，无法证明互斥则保留约束。
- 标准库提供以下具名别名（删除 `@Transparent` 宏与透明接口/透明枚举；联合与交叉类型直接使用 `A | B`、`A & B` 语法，不再提供 `Union`、`Intersection` 别名）：

```ts
export type Optional<T> = T | undefined

export type Nullable<T> = T | null

export type Nullish<T> = T | null | undefined

export type Awaitable<T, E extends Error = never> = T | Promise<T, E>
```

- 目标为交叉类型时，源类型须满足全部约束；交叉类型可赋值给任一约束。类与接口的组合允许子类满足额外接口；不得仅因基类未实现接口就判为 never。无继承关系的两个单继承类互斥。联合约束按成员分发，可延迟展开以避免组合爆炸。
- 普通类 `implements` 或普通接口 `extends` 交叉类型（或展开为交叉类型的 `type` 别名），仅当其展开后全部为合法普通对象接口时允许，等价于直接列出这些接口；包含类、基本类型等约束时禁止此用法。
- 成员视图合并公开成员，不安装默认实现。不同名称直接合并；同名只读属性取交叉；同名可变属性要求类型等价，否则契约不兼容；只读与可变组合须保证可变契约满足只读契约。不同参数的方法形成重载；相同参数的方法合并返回类型和同步异常范围（取交叉），异步拒绝须同时满足双方 Promise 契约，不产生仅返回类型不同的重载。默认方法冲突由实际实现类解决。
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
console.log(counter.count) // 1
console.log(a === b)       // true
```

## 1.6 相等运算符

- 保留 `==`、`===`、`!=`、`!==` 四种运算符。
- `==` 和 `===` 均采用严格相等语义，不进行隐式类型转换。
- `!=` 和 `!==` 均采用严格不等语义，不进行隐式类型转换。

## 1.7 函数相关限制

- 函数不提供隐式 `arguments` 对象，使用剩余参数替代。
- 删除语言内建的 `call()`、`apply()`、`bind()` API；普通用户自行定义同名方法不受限制。
- 普通函数沿用 TypeScript 的显式闭包机制；不增加通用 `@Lazy` 或 `@Evaluation` 参数注解。
- 语言本身不定义全局 `eval` 函数。未来如需动态代码执行，由运行时提供 API，而不是语言规范要求。

```ts
function sum(...values: Number[]): Number {
  return values.reduce((a, b) => a + b, 0)
}

const callback = () => doSomething()
```

## 1.7.1 函数重载（已确认）

- 采用真正的函数重载：每个具体重载签名必须具有独立实现体，不采用 TS 多个签名共享单一实现体的机制。
- 类方法同样适用；接口抽象契约可仅声明签名，具体实现或接口默认实现须覆盖对应重载。外部声明的规则待定。
- 普通函数、实例方法、静态方法及构造函数均支持重载；支持泛型重载。禁止仅凭返回类型或参数名称区分重载，重复等价参数签名报错。
- 编译期收集候选，检查参数数量、泛型推导与约束、类型兼容性，优先选择更具体的候选；等价匹配时非泛型优先、不需要补充默认参数优先、固定参数优先于剩余参数。无法确定唯一最优候选时报错，不依赖声明顺序。
- 采用静态分派，不自动进行运行时重载选择。联合类型实参必须整体匹配一个签名，或先进行类型收窄。
- 支持通过上下文函数类型选择单个重载，也允许完整重载集合作为一等函数传递；调用仍按静态类型解析。抽象接口调用签名无需实现体。
- 完整实例方法重载集合遵循自动绑定及稳定引用规则；单个重载与集合之间的引用身份待定。


```ts
function convert(value: String): Number {
  return Number(value)
}
function convert(value: Number): String {
  return String(value)
}
```

## 1.7.2 函数声明、表达式、参数与闭包（已确认）

- 保留 `function` 声明、泛型、递归、嵌套声明和返回类型推导。函数声明在所属块级词法作用域内提升，允许声明前调用及相互递归；变量声明仍禁止声明前访问。函数声明绑定不可重新赋值，同作用域同名声明按重载规则处理。
- 删除普通匿名及命名 `function` 表达式；保留 TypeScript 风格的箭头函数（表达式体、块体、泛型、上下文类型推导及 async 箭头语法）。匿名 Generator 函数表达式保留，不受本条删除规则约束。
- 普通参数、默认参数、可选参数 `?`、剩余参数、数组/元组解构参数及调用时展开沿用 TS。默认值每次调用按需计算；可选参数可由编译器内部联合类型表示。参数绑定允许重新赋值。
- 普通函数实参从左到右立即求值；延迟求值须显式传递闭包，不引入通用延迟参数注解。
- 闭包沿用 TS 词法作用域，捕获变量绑定而非复制当前值；箭头函数允许捕获合法外层类或接口成员的 `this`。普通函数建立 `this` 隔离边界，不可直接访问外层 `this`，但可捕获显式保存的实例变量。
- 保留 `void`、`never` 等返回类型；函数返回类型推导复用全语言统一公共类型规则。无法确定公共类型时要求显式类型，不自动生成匿名联合结果类型。要求返回值的函数必须检查所有正常结束路径均产生符合要求的返回值。

```ts
function createCounter(): () => Number {
  let count = 0
  return () => ++count
}

function greet(name: String = "World"): String {
  return `Hello ${name}`
}
```

## 1.7.3 Generator 与迭代器协议（已确认）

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
// Generator 的完整异常泛型签名待定；同步与异步共用 Generator。
```

- 使用普通接口及 `iterator()` 作为迭代协议，不以 `Symbol.iterator` 作为语言内建协议。`for...of` 获取迭代器并调用 `next()`，消费 Yield 值，遇到 Done 结束，不消费最终返回值。
- 保留 `function*` 声明和匿名生成器表达式，不引入生成器箭头语法。调用生成器函数创建对象，函数体在首次 next 时开始执行。
- 支持单向产出、暂停与恢复、最终 return 值、`yield*` 委托及既有 `yield match` 规则。V1 不支持 next(value)、接收 yield 表达式的输入或外部注入异常。
- 禁止生成器重入；结束后不可重新启动。
- V1 不引入 `close()`；Generator 通过 `Disposable<void>` 提供终止与清理能力，详见 1.7.4。
- 支持 async function*；同步与异步共用 Iterator、Iterable、Generator，不引入独立 Async 系列接口。普通迭代器允许混合返回同步结果和 Promise；具体生成器的执行模式固定。

## 1.7.4 统一资源释放协议（已确认）

```ts
export interface Disposable<R extends Awaitable<void, Error> = Awaitable<void, Error>> {
  dispose(): R
}
// 不存在同步异常泛型。
```

- `Disposable` 为 `std` 导出的标准接口，`dispose()` 为唯一释放协议方法；不引入 `AsyncDisposable`、`disposeAsync()`、`Symbol.dispose`、`Symbol.asyncDispose` 或 `close()`。同步返回 `void`，异步返回 `Promise<void>`；允许省略泛型参数，具体类按实际方法签名检查。
- `using` 仅接受静态可确定为同步释放的资源；`await using` 接受同步、异步或两者的联合返回类型，并等待释放完成。允许 `null`、`undefined`，空值不注册释放，非空成员必须满足协议。
- `using` / `await using` 采用块级、不可重新赋值的 const 绑定；必须初始化，不提升，支持类型推导与显式标注，V1 不支持解构。不引入所有权或借用检查，不保证 GC 自动调用 dispose。
- `dispose()` 必须幂等，由具体实现保证；异步释放尚未完成时重复调用应等待同一次释放操作。
- 同步和异步资源共享释放栈，按成功注册的逆序（LIFO）逐个释放；异步释放必须等待完成，不自动并行。初始化失败时释放此前已注册的资源。
- 正常退出、return、未处理的 await 拒绝、离开作用域的 break/continue 及 match 的 yield 均触发相应作用域释放；match yield 先计算结果，再释放，最后交付结果。Generator yield 和 await 仅暂停，不触发释放。
- Iterator 不强制继承 Disposable；for...of 提前退出（break、return、拒绝传播等）时自动释放具备 Disposable 能力的实际迭代器，而非原始 Iterable。正常耗尽不额外释放，continue 当前循环不释放。协议识别机制待定。
- Generator 继承 Disposable<void>。Created 状态释放直接终止而不执行函数体；Running 状态释放报运行时错误（禁止重入）；Suspended 状态释放终止并执行清理（finally 与内部 using）；Completed/Disposed 状态释放无操作。Disposed 不可恢复。
- V1 禁止 Generator 的 finally 中向该生成器产出值（包括委托产出）；属于 match 的 yield 不受影响。
- 释放失败的传播与聚合见 1.14.2；不得恢复同步异常机制。

## 1.7.5 异步函数与类型安全 Promise（已确认）

```ts
export type Awaitable<T, E extends Error = never> = T | Promise<T, E>
// Promise<T, E extends Error = never> 为 std/async 导出的标准库类。
```

- 保留 async/await、异步箭头、异步方法及 async function*；异步函数返回 Promise，调用立即开始执行，生成器仍为惰性执行。支持成功与异常类型推导及显式契约检查。
- 删除 Thenable 和 PromiseLike；仅真正的 Promise 被吸收或展开，普通值 await 后经异步队列恢复。Promise 身份须可靠识别。保留 then/catch/finally 和常见 Promise 静态 API，错误类型必须准确传播；allSettled 使用带标签结果枚举。
- `Awaitable` 为 `std/async` 导出的联合类型别名，替代 DisposeResult；不引入 ExecutionMode。条件类型与类型级 `match` 对联合成员自动分发。`Awaited<T>` 与 `AwaitedError<T>: Error` 为 `std/async` 导出的 `type` 类型计算块，分别提取成功值与拒绝类型；异常提取的完整签名见候选方案。
- for...of 仅接受确定同步的迭代器；for await...of 支持同步、异步及混合迭代，提前退出时等待释放。异步生成器 next 请求 FIFO 串行处理，dispose 纳入队列，不自动取消正在等待的操作。同步生成器禁止重入。
- 保留协作式 AbortController/AbortSignal；AbortController 可通过 Disposable 释放时发出取消信号。不引入 Promise.cancel；第一版采用单执行上下文协作式并发，运行时与语言规范解耦，多线程和结构化并发后续设计。

## 1.7.6 Promise 统一错误模型（已确认）

- 删除 throw、@Throws、ThrowType、Throwable 及独立同步异常效果系统；不引入 Result 或额外错误传播运算符。Error 保留为普通错误对象，Promise<T,E extends Error = never> 是可恢复错误的统一通道。同步函数可以直接返回 Promise.resolve 或 Promise.reject，不必声明 async。
- await 成功产生 T；拒绝时中止当前路径，查找最近匹配的 catch，执行必要的 finally 与资源清理；未处理的拒绝自动拒绝当前 async 函数的 Promise。推导 E 时合并未处理的 await 拒绝与返回 Promise 的拒绝，消除冗余子类型。显式返回契约必须覆盖这些错误。
- 保留 try/catch/finally、多 catch、类型模式、OR、守卫、推导绑定和末尾无绑定 catch；守卫不保证覆盖，未匹配继续传播，同组后续 catch 不捕获前一处理器产生的拒绝。同步函数允许 try/finally，无拒绝来源的 catch 不可用。
- return Promise.reject(e) 直接返回拒绝并由 async 结果吸收，不触发同一 try 的 catch；return await Promise.reject(e) 或 await Promise.reject(e) 则触发正常拒绝处理。finally 保留原控制流覆盖语义；using 的释放失败处理见 1.14.2。
- 保留 Awaited<T> 与 AwaitedError<T>，以类型计算块递归提取成功值与拒绝类型（`AwaitedError<T>: Error` 声明期证明返回上界）；联合类型自动分发。Promise 的 resolve、then 与 async return 吸收真正的 Promise，不吸收 Thenable。
- 不为 Disposable、Iterator 或普通函数接口增加同步异常泛型。运行时故障不是可捕获的 Promise 拒绝；故障边界、as 失败、索引越界与释放失败见 1.14。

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

## 1.7.7 构造器类型与可选 new（已确认）

- 类在类型位置表示实例类型，在值位置表示构造器值；类型位置的 `typeof Class` 提取构造器静态类型。普通函数不能作为构造器。
- 类构造器值及构造签名接口类型的值均可使用 `new C(args)` 或 `C(args)` 实例化，两者语义完全相同；静态类型决定调用类别，不引入自定义普通调用行为。禁止 `new T()` 和 `T()`，其中 T 为泛型类型参数。
- 构造签名必须保留 `new`，支持泛型、重载及普通参数规则；允许附带静态侧具名属性和方法契约，不允许默认实现或混合普通匿名调用签名。静态侧契约无需写 static。
- 构造器签名结构化兼容：参数逆变，实例返回协变，覆盖目标全部重载；静态成员满足契约，可变静态属性类型等价。公开可实例化构造签名不接受抽象类或私有/受保护构造器。V1 不引入 abstract new 或 static implements。
- 构造表达式不传播同步可恢复异常。构造签名类型匹配必须引用具名接口。固定泛型参数 P 可表达参数元组，不属于泛型剩余参数。
- 标准库 Constructor、InstanceType、ConstructorParameters 采用具名构造签名及 `type` 类型计算块；重载提取规则待定。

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

## 1.7.8 尾随闭包与链式调用（已确认）

- 尾随闭包严格为同步、无参数箭头函数表达式的语法糖，作为最后一个实参；每次调用最多一个。支持普通函数、方法、构造器及返回可调用值的表达式。无其他实参时可省略圆括号。
- 开始的 `{` 必须与调用表达式末尾处于同一行；尾随闭包属于后缀调用表达式，结束后可继续成员访问、索引、调用及跨行链式调用；ASI 不截断以点号继续的链。每次调用可独立携带尾随闭包。
- 实参求值、重载解析、异常效果和返回类型遵循普通调用；闭包词法捕获变量及合法外层 this，不引入接收者闭包、隐式 this、this 重绑定或隐式 it；return 仅退出闭包。
- 禁止异步尾随闭包，不支持前置或后置 `async` 修饰尾随闭包，也不根据上下文隐式推断 async。尾随闭包自身禁止 `await` 和 `await using`，外层函数是否异步不影响该规则；内部独立的异步函数或异步箭头函数不受影响。允许调用异步函数或返回 Promise，但闭包自身始终为同步箭头函数。需要异步回调时，必须使用普通异步箭头函数作为实参。
- UI 组件树优先由框架的构建上下文实现，不在语言层自动收集组件；编译期 DSL 转换留待后续。

```ts
Column {
  Text("Hello")
  Button("Continue").onClick { navigate() }.width(200)
}
  .padding(24)
execute(async () => { await sleep(1000) })
```

## 1.7.9 闭包尾表达式隐式返回（已确认）

- 普通箭头函数块体及尾随闭包允许最后一个未带显式分号的表达式隐式返回；显式分号丢弃结果，ASI 不得改变尾表达式语义。显式 return 保留，空闭包或无值结束为 void。
- 明确要求 void 的闭包上下文可丢弃尾表达式结果；无上下文时按正常返回类型推导。异步闭包按 Promise 成功值与异常效果规则处理。
- 普通具名函数、类方法及 `type` 类型计算块仍要求显式 return；match 分支支持尾表达式隐式交付结果，详见 1.11。隐式返回与显式返回采用相同的作用域资源清理与异常传播规则。

## 1.8 其他语法清理与控制流

- 删除 `with` 语句。
- 删除内建 `new Function()` 动态函数构造能力。
- 删除 `delete` 运算符。
- 删除 `void` 运算符，但保留 `void` 类型。
- 保留自动分号插入（ASI），也允许显式分号。
- 暂时保留 `for...in` 与 `for...of`。
- `Reflect` 整体留待后续设计。

## 1.9 固定运算符协议（已确认）

- 固定 TS 风格语法、优先级与结合性；删除全部六个运算符宏（@Fixity、@Operator、@OperatorPosition、@OperatorFixity、@OperatorReceiver、@OperatorEvaluation）。不允许自定义符号、优先级、结合性、右接收者或延迟求值。普通宏可生成协议实现，但不能修改解析语法。
- 编译器按标准库接口的名义身份识别协议，左操作数为接收者，复用静态方法重载；普通操作数从左到右各求值一次。
- 20 个标准接口如下（Ordering 的具体数值编码不构成规范）：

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
export interface LeftShift<Operand = Number, Output = this> {
  leftShift(operand: Operand): Output
}
export interface RightShift<Operand = Number, Output = this> {
  rightShift(operand: Operand): Output
}
export interface UnsignedRightShift<Operand = Number, Output = this> {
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

## 1.10 模式匹配的比较与结构语义（已确认）

- Pattern 负责声明式匹配，Guard 负责显式可编程判断。模式匹配不调用用户自定义相等运算符；守卫可调用普通函数及运算符。
- 字面量和常量枚举值采用内建 SameValueZero 比较，不进行隐式类型转换；`NaN` 匹配自身，`0` 与 `-0` 匹配，`null` 与 `undefined` 不匹配。
- 支持 `NaN`、`Infinity`、`-Infinity` 特殊内建常量模式；其他普通标识符为变量绑定，外部常量通过条件守卫匹配。特殊常量的名称遮蔽规则待定。
- 联合类型按可判定的运行时类型匹配；标签枚举按枚举身份、成员标签及递归数据模式匹配。
- 删除对象结构模式；类实例不得解构，match 与 catch 均不支持对象解构模式。
- 数组模式默认精确匹配长度；剩余模式最多一个且必须位于末尾。内部模式允许递归组合。
- 稀疏数组语义仍待定。

## 1.11 模式匹配的静态语义（已确认）

- 所有 match 强制穷尽性检查，包括递归子模式；带守卫的分支不计入穷尽性证明。不可达分支及可证明冗余的多模式候选均为编译错误。
- 支持正向及排除式类型收窄；模式绑定自动推导类型，原始变量仅在能证明仍引用被匹配值时同步收窄。守卫失败不能直接排除整个模式覆盖范围。
- 公共类型推导全语言统一：优先检查上下文类型，其次相同类型（按统一字面量拓宽规则），再选择唯一明确的公共类型；无法确定时要求显式标注类型（如 `A | B` 或具名 `type` 别名）。不自动搜索项目中的枚举，不自动合成匿名联合结果，也不为通过检查而退化为 unknown 或 Object。
- 正常产生值的表达式及指向当前 match 的 yield 参与结果类型推导；分支代码块末尾未带显式分号的表达式等价于向当前 match yield 该值，显式分号丢弃结果，ASI 不改变该语义。显式 yield 可提前交付结果；return 仍退出外围函数或 `type` 类型计算块。类型级 match 同样适用，`type` 类型计算块本身仍须显式 return；never 路径（如 throw、退出外层函数的 return）不参与合并。
- 使用 match 结果时，所有可正常结束路径必须产生所需值；不允许隐式补充 undefined。忽略结果的表达式语句允许有值与无值分支混合；纯副作用 match 类型为 void。
- 控制流分析必须检查每条可正常结束路径，而非仅检查是否存在 yield。

---

## 1.12 模块系统与访问控制（已确认）

### 1.12.1 ESM 与模块身份

- 每个源文件均为独立模块；无全局脚本，不引入 package、子包、module 声明或包级访问权限。目录仅组织文件。
- 保留 TS/ESM 的命名、别名、默认、星号、混合及副作用导入；保留声明导出、列表导出、别名、重新导出、`export *`、`export * as`。星号不包含 default，冲突不按顺序覆盖，显式导出可消歧。
- 完整保留 `export default`，每模块最多一个；支持命名或匿名类/函数声明及表达式。匿名默认函数仍是声明，不恢复普通函数表达式。
- 导入是不可重新赋值的实时绑定；模块内部导出 let 的修改对导入者可见。未导出的顶层声明仅本模块可直接访问。
- 保留 `import type`、`export type`、内联 `type` 修饰及 `export type *`；type 在此为上下文关键字，不恢复类型别名。类型专用导入不触发运行时初始化。
- 相对路径、显式文件路径、裸模块标识符均由模块解析器定位；第三方依赖安装、别名、标准库定位由工具链负责。相同解析身份共享模块实例、绑定及类型身份。不支持 CommonJS。
- 动态 `import()` 仅接受编译期可确定的模块路径；支持顶层 await。`typeof import("./utils")` 是纯类型操作，不执行导入。

### 1.12.2 访问控制

- 类成员、构造器、访问器、静态成员支持 public（默认）、protected、private；protected 遵循 TS 的子类及接收者限制。private 是唯一私有声明方式，删除 # 私有字段，不允许借助索引、转换等普通语言操作绕过。
- 私有构造器仅在所属类合法上下文可调用；protected 构造器允许子类 super 调用，不允许外部直接实例化；有无 new 的权限相同。
- 模块顶层以 export 控制可见性，不允许 public/private 等顶层修饰符；不引入 internal、fileprivate、friend 或 package 权限。
- 接口成员始终公开；类必须以公开成员满足接口契约。默认实现及全局扩展不获得目标类私有或受保护成员访问权。

### 1.12.3 模块初始化、异常与循环依赖

- 采用 ESM 链接、实例化、求值及缓存模型；每个模块实例仅求值一次。允许循环依赖；函数声明遵循既有提升规则。确定必然发生的 TDZ 访问编译报错，否则发生模块初始化故障（具体报告方式待定），不以 undefined 掩盖。
- 顶层 await 使依赖模块等待异步初始化完成；循环依赖本身不是死锁。运行时检测可确定的模块初始化等待环，报告模块初始化死锁（具体报告方式待定）；不保证检测任意用户 Promise 或外部操作形成的间接死锁，不以任意超时判定死锁。
- 内部状态包括未初始化、已链接、求值中、异步等待、成功、失败；等待可多次恢复求值。
- 推导顶层 await 未处理的拒绝及静态依赖的初始化失败；同步异常效果已删除。具体初始化故障与 Promise 拒绝边界待定。
- 静态依赖初始化失败向导入者传播，阻止其继续求值；静态 import 不可由普通 try/catch 包裹。动态导入返回 `Promise<typeof import("./target"), ModuleLoadError | E>`（E 为目标模块及其依赖的初始化异常集合），保留原始异常类型，不统一包装；ModuleLoadError 表示加载、链接或运行时依赖解析失败。
- 求值失败缓存原异常，不自动重试、不回滚已发生副作用；加载或链接失败的重试策略由加载器后续定义。

### 1.12.4 模块命名空间与 RTTI

- `import * as M` 及动态导入返回同一模块实例的特殊只读命名空间引用；导出成员实时读取，不允许赋值、增删或手动构造。可传参、返回、作为泛型实参，支持 `typeof M`、`typeof import("./m")`；名义身份由模块身份决定。
- 类型导出可通过限定名在类型位置引用，不因此成为运行时普通值；类型描述符由编译器管理。
- 普通导入提供所需运行时值及 RTTI；类型专用导入仅提供静态类型。需要运行时检查的 instanceof、as、构造或泛型实例化不能仅依赖类型专用导入；静态证明安全的 as 可使用类型专用导入。
- 编译器自动分析泛型参数的 RTTI 需求，跨调用传播并写入编译元数据；无需 reified。保留泛型实例 RTTI 的构造需要对应描述符，纯静态 identity 等无需描述符。类型元数据建立与顶层求值分离，但显式运行时 RTTI 操作仍要求普通导入。

### 1.12.5 全局接口扩展

- 保留 `declare global { interface Number { isEven(): Boolean { return this % 2 == 0 } } }` 等带默认实现的全局接口扩展；不修改原型链，不依赖运行时执行顺序，遵循既有扩展冲突规则。
- 编译依赖图与运行时初始化依赖图分离。静态编译依赖图统一收集、检查全局扩展；动态导入不能改变已编译代码的全局类型环境。
- 类型专用导入参与静态编译图；纯类型增强可参与收集。带默认实现的增强须链接必要运行时代码，不得偷偷执行原模块顶层初始化；若实现依赖必须经初始化获得的值，要求普通导入，否则编译错误。
- 删除 `declare module` 的全部用途（已有模块增强及环境模块声明）；外部模块契约留待 FFI 设计，不恢复该语法。

### 1.12.6 namespace（已确认）

- 保留 TS 风格 namespace，仅为名称组织机制，不形成独立模块、包或权限层级。内部以 export 控制外部可见性；支持普通声明（类、函数、接口、枚举、变量、类型别名、`type` 类型计算块等），支持类型与值的限定名访问。
- 支持嵌套 `namespace Network { export namespace Http { ... } }` 及 `namespace Network.Http { ... }`；支持命名空间导出、导入、重新导出及类型专用导入。
- 同一声明作用域同名 namespace 合并，导出成员共享；未导出成员仅原声明块可见。重复成员遵循已有冲突与重载规则；不同模块同名 namespace 不自动合并。
- 支持 TS 风格类、函数、枚举与 namespace 合并，提供关联类型及静态成员式访问，不增加实例成员或改变实例布局。`type` 类型计算块的合并细节仍待定义。
- namespace 是编译器管理的特殊实体，支持 typeof；不能手动构造、继承、implements、动态添加或删除成员。导出的 let 可经 namespace 修改，const 不可修改；这与 ESM 模块命名空间的只读绑定不同。
- 各声明块运行时代码按出现顺序执行，共享合并后的 namespace；无独立模块生命周期，初始化异常计入所属模块或外围执行上下文。

```ts
export namespace Geometry {
  export class Circle {
    constructor(public radius: Number) {}
  }
}

class HttpClient {
  constructor(config: HttpClient.Config) {}
}
namespace HttpClient {
  export class Config {
    timeout: Number = 5000
  }
}
const client = HttpClient(HttpClient.Config())
```

## 1.13 注解与宏系统（已确认）

### 1.13.1 注解声明与参数

- 引入 `annotation` 声明；注解是元数据，不是普通类，不可继承普通类或直接实例化。构造器描述参数，不执行任意运行时代码。
- 使用 `@Name` 或 `@Name(args)`；支持普通、默认和剩余参数。参数必须编译期可确定；普通 const 不天然等于编译期常量。
- 支持 Number、String、Boolean、BigInt、字面量、常量枚举、编译期常量数组与元组及其他注解值；禁止普通类实例、闭包、Promise、运行时变量。普通注解暂不支持直接传递类型引用；类型语法参数由宏处理。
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

- RetentionPolicy 为 Source、Binary、Runtime；默认 Source（仅编译期），Binary 保留于编译产物但不开放运行时读取，Runtime 可由未来反射 API 读取。使用 @Retention 指定。
- 默认禁止重复；@Repeatable 显式允许重复并保留源码顺序。默认不继承；@Inherited 仅沿类继承传播，不沿接口、方法重写或全局扩展传播。
- 内建注解按声明身份识别，而非字符串名称；同名用户声明不能伪造编译器语义。@Target、@Retention、@Repeatable、@Inherited 为内建元注解；@Evaluation、@Platform、@Architecture 为编译器标准库内置宏，按声明身份识别。内置宏可拥有普通宏不具备的语义权限。

### 1.13.4 编译期宏与 AST

- 引入 `macro`；使用 @ 调用。首参数由编译器传入被修饰 AST 节点，其类型限定合法目标，其余参数为调用配置。宏在编译期执行，不进入最终运行时。
- 宏作为模块成员使用普通 ESM 导入导出，不引入宏包；导入宏本身不触发运行时模块初始化。
- AST 节点类型统一使用完整英文名称，不使用 Decl、Expr、Stmt 等缩写，例如 ClassDeclaration、FunctionDeclaration、MethodDeclaration、CallExpression、ArrowFunctionExpression、ReturnStatement、BlockStatement。完整继承体系待定。
- 提供类型安全 AST API（std/ast），支持独立节点工厂函数、字符串解析与 `quote` 代码引用；quote 生成 AST 而非执行代码，插值直接插入 AST 而非字符串拼接，详见 1.13.8。

```ts
import { ClassDeclaration } from "std/ast"

export macro Serializable(declaration: ClassDeclaration): ClassDeclaration {
  return declaration
}
```

### 1.13.5 统一宏模型、作用域与卫生（已确认）

- 统一使用 `macro`，不区分语法宏、类型宏或导入宏声明类别；不引入 `MacroPhase` 或 `@MacroPhase`。编译器内部自动调度宏及按需语义分析，允许宏查询语义类型并转换当前声明；最终生成代码必须通过正常类型检查。
- 支持用户自定义导入宏及内置条件导入宏；普通注解不得修饰 import，AnnotationTarget 保持 15 项。ImportDeclaration AST 保留。导入宏在其目标依赖解析前按需执行，无法解析的宏依赖循环报编译错误。
- 支持查询当前模块及静态依赖图（跨模块只读）；禁止修改其他模块及任意源文件。默认禁止网络和系统命令；额外源文件生成待讨论。
- 默认宏卫生，通过符号身份防止意外捕获；同一声明的宏按源码从上到下处理，依赖调度细节待定。递归展开受深度与计算预算限制，超限报编译错误。

### 1.13.6 注解参数、类型语法与编译期求值

- 注解仅允许一个描述参数的空体构造器，参数属性隐式 readonly；支持普通、默认、可选、剩余参数及编译期展开，沿用位置参数绑定，不引入命名参数。V1 不支持普通字段、方法、访问器、静态成员、构造器重载、泛型或继承实现。
- 参数允许 Number、String、Boolean、BigInt、null、undefined、字面量、常量枚举及递归合法的联合类型、交叉类型、类型别名、数组、元组、嵌套注解；禁止 Symbol、unknown、void、never、普通类实例、函数、Promise 和运行时变量。注解数据深度不可变；嵌套注解使用 `@Header(...)`，仅在合法常量上下文中作为值。
- `TypeReference` 是命名类型引用 AST 节点，继承 TypeNode，包含名称及类型实参；TypeNode 表示类型语法，Type 表示解析后的语义类型。删除 `TypeReference<T>` 容器提案；普通注解暂不接受类型引用，宏可接受 TypeNode。AST 具体继承与构造 API 待定。
- 常量求值按上下文触发，不引入 constexpr/comptime；const 不天然是编译期常量。支持基础字面量、内建算术/比较/逻辑/位运算、字符串拼接及模板、三元、match、常量枚举、可求值 const、数组元组构造和索引、确定性基础转换。普通函数和自定义运算符默认不可求值；普通类实例化、异步操作禁止（异常构造用于诊断的具体边界待定）。
- 通过 `@Evaluation(EvaluationTarget.CompileTime)` 允许函数编译期执行；不引入 @CompileTime 或 @ConstEvaluable。允许局部 const/let、局部修改、条件、循环、递归、泛型、其他编译期函数及常量读取；禁止外部可观察副作用、文件系统、网络、系统时间、随机数、异步、默认禁止原生调用。编译期故障转为编译诊断；不存在同步异常捕获。
- 跨模块编译期求值使用 ESM，读取实现或编译期 IR，不执行目标模块顶层代码；常量循环依赖报错。设置指令、递归、内存、结果大小预算，超限报错；允许按实现、依赖、泛型及实参缓存。内建宏产生的语义元数据不受普通注解保留策略影响。

### 1.13.7 条件实现与内置宏

```ts
enum EvaluationTarget { CompileTime = "compile-time", Runtime = "runtime" }
enum PlatformTarget {
  Windows = "windows", MacOS = "macos", Linux = "linux", Android = "android",
  IOS = "ios", HarmonyOS = "harmonyos", OpenHarmony = "openharmony", FreeBSD = "freebsd"
}
enum ArchitectureTarget {
  X64 = "x64", ARM64 = "arm64", X86 = "x86", ARM = "arm",
  RISCV64 = "riscv64", WASM32 = "wasm32", WASM64 = "wasm64"
}
```

- `@Evaluation`、`@Platform`、`@Architecture` 是三个独立的编译器标准库内置宏，不是普通 annotation。各接受对应枚举的多个参数，支持重复使用；同维度取并集（OR）并去重，不同维度取交集（AND），顺序无关。未指定 Evaluation 时仅允许运行时执行；同时指定 CompileTime 与 Runtime 可共享实现，仅 CompileTime 的函数不作为普通运行时函数生成。
- 同一签名可具有多个条件实现及至多一个无条件默认实现。先按当前阶段、目标平台与目标架构筛选，再按条件适用集合的严格包含关系选择唯一最具体实现，然后进行普通重载解析。匹配的不可比较或等价竞争实现报错，不按源码顺序或宏数量决定；无匹配实现时该签名不可用。默认实现仅在其适用阶段内作为回退。
- 同一条件实现组的名称、参数类型、泛型及约束、返回类型、同步/异步性质和访问权限一致；函数体可不同。编译期与运行时可分别实现。平台及架构始终指编译目标而非宿主，交叉编译亦然；无运行时分派开销。
- 条件宏在普通宏展开、最终依赖解析及类型检查之前处理；未选中代码仍须词法和语法合法，但不参与名称解析、类型检查、普通宏展开、代码生成或初始化。条件导入不进入不匹配目标的依赖图。公开契约的跨目标验证方式待定。

```ts
@Evaluation(EvaluationTarget.CompileTime)
@Platform(PlatformTarget.Windows)
@Architecture(ArchitectureTarget.X64)
function calculate(): Number { return 100 }

@Platform(PlatformTarget.Windows)
import { openFile } from "./native/windows"
```

- 静态 import 仅允许宏修饰，普通 annotation 禁止；AnnotationTarget 保持原 15 项，不增加 ImportDeclaration。AST 中保留 ImportDeclaration，用户宏可通过首参数类型匹配它；动态 import() 不因此成为宏目标。修改导入路径的宏须在最终依赖图建立前执行，具体阶段与循环处理待定。
- 普通注解目标由 @Target 决定；用户宏目标由首个 AST 参数类型决定；内置宏可额外规定目标与特殊语义。未来 BuildMode、Backend、Feature、HostPlatform、HostArchitecture 等独立条件暂不引入。

### 1.13.8 AST 公开接口、工厂与 quote（已确认）

- AST 公开类型使用 interface 而非 class；具体实现由编译器标准库内部管理。节点名称使用完整英文名称。节点创建通过独立导出的 `createXxx()` 函数完成，不公开节点构造器，不引入独立 NodeFactory 对象。具体字段、工厂参数及节点更新 API 暂不定稿。
- `quote` 不支持 `quote<T>` 语法；通过变量的类型标注提供预期 AST 语法类别。无歧义的自动推导及其他上下文位置的推导细节见候选方案。
- 插值采用 `${expression}`（单节点）和 `${...expression}`（节点序列展开）；直接插入类型兼容的 AST 节点，不隐式转换字符串。插值表达式在宏执行期间求值；序列展开仅用于合法节点列表位置。
- 宏上下文获取函数命名为 `useMacroContext()`，不使用 `getMacroContext()`。

```ts
export interface ClassDeclaration extends Declaration {
  // 具体字段待定
}

// 工厂签名示意，具体参数待定
export function createClassDeclaration(...args): ClassDeclaration { /* 内部实现 */ }

const type: TypeNode = quote {
  Array<String>
}

const name = createIdentifier("User")
const declaration: ClassDeclaration = quote {
  class ${name} {}
}
```

### 1.13.9 最小宏上下文（已确认）

```ts
export interface MacroContext {
  getTypeChecker(): TypeChecker
  getSourceFile(): SourceFile
  report(diagnostic: Diagnostic): void
}
```

- 通过 `useMacroContext()` 获取上下文。当前只公开以上三个方法，不增加 phase、目标平台/架构属性、资源读取或 reportDiagnostic 等接口。
- TypeChecker、SourceFile、Diagnostic 的具体接口、AST 操作及节点更新 API 留给后续编译器标准库设计。

## 1.14 Trap、资源失败与对象内存模型（已确认）

### 1.14.1 Trap 与索引

- Trap 是不可恢复的运行时故障，不是 Error 或 Promise 拒绝，不能被 catch 或 Promise.catch 捕获，不参与拒绝类型推导，不保证 finally 或 dispose 执行。尽可能报告原因、源码位置和调用栈。
- Trap 终止当前运行时实例；实例具有独立 GC 范围、全局状态、模块实例、事件循环与执行栈。宿主可获取诊断；宿主级不可隔离故障允许终止进程。编译期 Trap 转为编译诊断。
- as 静态安全时直接转换，静态不可能时报编译错误，动态检查失败触发 Trap；安全检查使用 instanceof 或 match，不引入 as?。
- Array、ReadonlyArray、String 的索引读取越界触发 Trap；数组索引必须为有限整数，负数直接索引无效。数组 at(index: Number): Optional<T> 支持负数从末尾计数，无效索引返回 undefined。元组静态越界编译错误，动态越界 Trap，动态结果为元素类型联合。Map 缺键返回 undefined；自定义容器遵循自身协议。
- 未初始化绑定访问、栈溢出、内存耗尽属于 Trap；文件、网络、解析等可恢复失败通过 Promise 拒绝。

### 1.14.2 资源释放失败

- Disposable 保持单泛型 R extends Awaitable<void, Error>，普通 using 仅接受 void 释放，await using 支持 void 与 Promise<void,E>。释放按 LIFO 串行进行，失败后继续释放剩余资源。
- 正常退出时释放拒绝替代原成功结果；已有拒绝时释放再次拒绝，构造 SuppressedError，新错误为 error，旧错误为 suppressed；多次失败依次嵌套。自动推导允许将聚合错误拓宽为 SuppressedError<Error, Error>，不要求精确嵌套类型。

```ts
export class SuppressedError<E extends Error = Error, S extends Error = Error> extends Error {
  readonly error: E
  readonly suppressed: S
  constructor(error: E, suppressed: S) { /* runtime */ }
}
```

- AbortSignal 保留 readonly aborted: Boolean 与 readonly reason: Optional<Error>，删除 throwIfAborted；调用者可返回 Promise.reject。可能失败的 Iterator.next 返回 Promise，通过 for await...of 消费，不增加同步异常泛型。

### 1.14.3 值与引用语义

- Number、Boolean、BigInt、null、undefined、常量枚举为值语义；String 为不可变值语义；Symbol 为唯一标识值。Class、Array、Tuple、Map、Set、Function、Promise 为引用语义。联合类型、交叉类型、类型别名不改变实际类型的语义。
- 赋值、传参、返回均按值传递；引用类型复制引用而非对象。Tuple 为固定长度引用容器，可变元组的别名共享修改；readonly 元组限制写入，不改变引用身份。
- 带标签枚举为不可变值语义，无独立可观察引用身份；标签及载荷字段不可重新赋值，载荷中的引用仍共享对象，不深度复制。允许内联或共享存储。
- 不引入 struct、所有权、借用检查、生命周期标注或析构函数。内存布局、栈堆分配及逃逸分析属于实现细节。
- const 仅限制绑定；readonly 为浅层只读，字段可在初始化器或所属类构造阶段初始化，之后禁止修改。ReadonlyArray 限制容器修改而非元素对象。无新增深度不可变机制或 Object.freeze。

### 1.14.4 相等、哈希与复制

- 默认基础值按值比较，Symbol 按唯一标识，常量枚举按枚举身份与成员值，带标签枚举按标签及载荷逐项比较，引用类型按身份。Equatable 可覆盖默认相等；== 与 === 同义，!= 与 !== 为其否定。
- Object.is(a,b) 不调用 Equatable；引用按身份，值按内建值比较（Number 使用 SameValue：NaN 等于自身，正负零不同）。带标签枚举按标签及载荷内建比较。

```ts
export interface Hashable extends Equatable {
  hashCode(): Number
}
export interface Cloneable<Output = this> {
  clone(): Output
}
```

- Hashable 要求相等值哈希相同；Map/Set 基础值使用 SameValueZero，普通引用按身份，Hashable 使用 equals/hashCode；仅 Equatable 的引用键仍按身份。键存储期间不得修改影响哈希及相等的状态，否则查找不受保证。
- Cloneable 由实现决定浅拷贝或深拷贝并说明契约；无自动深拷贝、Copy 标记、对象展开复制或通用 structuredClone。

### 1.14.5 GC 与弱引用

- 自动 GC 保证可达对象不被提前回收，支持不可达循环引用回收，不保证回收时机、固定地址或具体算法。GC 与确定性资源释放分离，不保证自动 dispose。
- 支持 WeakRef<T extends Object>，constructor(target: T)，deref(): Optional<T>；目标须具有引用身份，回收后返回 undefined。暂不引入 FinalizationRegistry；WeakMap/WeakSet 后续标准库设计。

### 1.14.6 String

- length 与索引使用 UTF-16 代码单元；普通 for...of 按 Unicode 码点遍历。标准库提供 codeUnits()、codePoints()、graphemes() 三层遍历能力。内部编码不强制，允许优化存储。

---

## 1.15 标准库、Prelude 与二进制数据（已确认）

### 1.15.1 模块入口

标准库使用保留模块路径 `std` 与 `std/` 前缀，沿用 ESM 导入、类型导入及重新导出语法。第三方不得覆盖这些路径。公开入口如下，内部文件布局不受限制：

| 模块 | 主要导出 |
| --- | --- |
| `std` | Number、String、Boolean、BigInt、Symbol、Object、Error、RegExp、Optional、Nullable、Nullish、Disposable、WeakRef、Cloneable、Hashable、Platform、PlatformTarget、Architecture、ArchitectureTarget、Evaluation、EvaluationTarget、Target、AnnotationTarget、Retention、RetentionPolicy、AnnotationRetention、Repeatable、Inherited |
| `std/operator` | 20 个运算符协议（Addition、Subtraction 等）及 Ordering |
| `std/collections` | Array、ReadonlyArray、Map、Set、Iterator、Iterable、Generator、IteratorResult |
| `std/async` | Promise、Awaitable、Awaited、AwaitedError、AbortController、AbortSignal、定时器 |
| `std/binary` | ArrayBuffer、SharedArrayBuffer、DataView、TypedArray 系列、Atomics、TextEncoder、TextDecoder、Base64 |
| `std/utils` | Math（namespace）、Date、JSON（namespace） |
| `std/process` | Console |
| `std/ast` | AST 接口、独立工厂函数、SyntaxKind、SourceFile、Type、TypeChecker、MacroContext、useMacroContext、Diagnostic 及相关类型 |

`std` 是核心模块而非全部子模块的聚合入口。不保留 `std/core`、`std/text` 或 `std/compiler`。上述为模块归属规划，不代表全部 API 签名已经定稿。

### 1.15.2 Prelude 与规范身份

- 固定 Prelude 成员为 `Number`、`String`、`Boolean`、`BigInt`、`Symbol`、`Object`，均来自 `std`，无需 import；V1 不提供用户自定义 Prelude 配置。
- 其余标准库类、接口、枚举、函数、工具对象和内置宏均需显式导入，包括 RegExp、Error、Optional、Array、Promise。`unknown`、`never`、`void`、`null`、`undefined` 仍为语言自身特殊类型或字面量。
- 显式导入 Prelude 成员及别名合法，引用同一规范声明，不产生重复身份。Prelude 不要求生成 ImportDeclaration AST，也不因名称预导入而执行整个 std 初始化。
- 基础类型的标准库声明不改变原始值语义、转换规则或 Object 的既有约束。编译器通过规范声明身份识别基础类型、Array、Promise、迭代与释放协议、运算符协议等，不依赖名称拼写。
- 数组字面量、async 返回类型推导及其他内建语义可以直接引用规范类型，无需源码显式导入；显式书写标准库类型名称则必须导入。本文其他章节的独立签名及示例可省略展示 import，不表示名称隐式全局可用。
- 保留数组字面量及 Array 的编译器识别能力；Array 类属于 `std/collections`，不是 Prelude。T[] 类型简写是否删除仍待确认。

```ts
import { RegExp, Optional } from "std"
import { Array } from "std/collections"
import { Promise } from "std/async"
import { Uint8Array, TextEncoder, Base64 } from "std/binary"
import { JSON } from "std/utils"
import { TypeNode, useMacroContext } from "std/ast"
const name: String = "Hello"
const values: Array<Number> = [1, 2, 3]
```

### 1.15.3 二进制对象与并发范围

- 引入 ArrayBuffer、SharedArrayBuffer、DataView、TypedArray 公共抽象、Int8Array、Uint8Array、Uint8ClampedArray、Int16Array、Uint16Array、Int32Array、Uint32Array、Float16Array、Float32Array、Float64Array、BigInt64Array、BigUint64Array 及 Atomics，尽量沿用 JS API；数值数组元素为 Number，大整数数组元素为 BigInt，不新增基础数值类型。
- TextEncoder、TextDecoder 和 Base64 归入 `std/binary`；默认文本编码方向为 UTF-8，流式编码器及精确 API 待设计。RegExp 归入 `std`，JSON 归入 `std/utils`，错误报告遵循 Promise/Trap 模型。
- Worker、Channel、Mutex、Semaphore、跨运行时消息传递、多线程调度及共享内存一致性规则暂缓，不视为已确认的 API。保留既有 Promise、async/await、单执行上下文与协作式取消方向；事件循环精确调度、Atomics 等待和共享内存规则待定。


### 1.15.4 内置宏与元注解的归属（已确认）

- `Platform`、`Architecture`、`Evaluation` 内置宏及其相关枚举归入 `std`；`Target`、`Retention`、`Repeatable`、`Inherited` 元注解及相关枚举同样归入 `std`。其原有语义不变，均需显式导入，不属于 Prelude。`@Transparent` 已移除。
- `std/ast` 专用于 AST、语义类型查询、宏上下文及编译诊断 API，不作为通用内置宏的集中入口。`macro` 与 `quote` 仍是语言关键字。

### 1.16 声明文件（已确认）

- 引入 `.d.tsp` 声明文件，定位类似 TypeScript 的 `.d.ts`：描述公开 API 的类型及签名契约，不包含普通运行时实现。
- 标准库采用 `.d.tsp` 文件声明公开 API；实际行为由对应实现提供，声明文件本身不替代实现。原生绑定、运行时链接及编译器内建实现的具体机制待定。
- 声明文件不改变既有模块身份、Prelude 或显式导入规则。

- `.d.tsp` 后缀自动建立声明上下文，无需逐项使用 `declare`。函数、方法、构造器可省略实现体；类字段、const、let 可仅声明类型而不提供初始化器。普通源码仍遵循既有实现要求。
- 允许 class、interface、enum、type、function、const、let、namespace、annotation、macro 签名及 ESM import/export；禁止普通运行时语句和实现体，不生成运行时代码。
- `type` 类型计算块的 return/match 等编译期类型计算、联合/交叉类型别名及注解定义属于契约的一部分，允许保留；宏仅声明签名，实际实现另行绑定。
- 标准库内部可按文件拆分，通过 index.d.tsp 统一导出，保持八个公开模块入口不变。普通源码扩展名 `.tsp` 暂定；原生绑定不提前引入 native/extern 关键字。

### 1.17 标准库 API 兼容与文档（已确认）

- 整个标准库（不限基础类型）以正式发布的 ECMAScript 标准 API 及相关 Web 标准 API 为兼容基准。原则上完整同步适用的方法、属性、静态常量、参数顺序、默认值、重载、返回值及可观察行为；不随意重命名。后续正式标准更新纳入兼容审查，不自动引入未定稿提案或 Annex B 历史兼容 API。
- 本语言既有规范优先：不得因兼容而恢复 any、原型链、包装对象、匿名对象/函数类型、Thenable、同步异常或已删除语法。使用具名接口、联合/交叉类型、Promise 拒绝及 Trap 等现有机制适配。std/ast 自主设计，不要求兼容 TypeScript Compiler API。实现不强制依赖 JS 引擎。
- 所有标准库公开声明必须提供详尽的 JSDoc 风格文档注释，质量至少达到 TypeScript lib.*.d.ts 水平，并尽可能超过；公开 API 文档覆盖率为 100%。
- 覆盖类、接口、枚举及成员、类型别名、函数、方法、构造器、字段、属性、getter/setter、宏、注解、常量、泛型参数及每个重载。说明用途、参数及类型参数、返回值、约束、可观察行为、副作用、边界条件，以及适用时的 Promise 拒绝、Trap、内存语义、宏展开和注解目标等。非平凡 API 应提供有帮助的示例；不得仅以重复签名的注释代替说明。



---

# 2. Proposals（候选方案）

- 标准库文档配套候选：统一英文，兼容 JSDoc/TSDoc 标签，扩展 @rejects、@trap、@complexity；容器复杂度说明、CI 文档覆盖及示例编译检查、LSP 与文档生成集成。具体标签和工程要求尚待确认。

以下内容是此前讨论过的设计提案，尚未全部得到用户确认，不应视为正式规范。

## 2.1 基础类型命名扩展

- 候选：将 `BigInt`、`Symbol` 也统一为大驼峰类型名称，并兼作构造/转换入口，保持原始值语义。
- 候选：`Object` 作为非原始对象的通用类型名称；是否提供 `Object()` 构造入口尚未决定，初步倾向不提供通用构造器。

## 2.2 接口默认实现与冲突处理

- 候选：类自身显式实现优先于接口默认实现。
- 候选：子接口默认实现优先于父接口默认实现。
- 候选：多个接口提供冲突的默认实现时，要求类显式覆盖；不按接口声明或导入顺序决定胜负。
- 候选：全局接口扩展中的同名同签名默认实现冲突应报错；不同方法或合法重载可以合并。
- 候选：结构化类型兼容本身不注入接口默认方法；需要显式 `implements` 或继承关系。
- 候选：全局接口扩展不得访问原类型私有成员，也不得增加实例存储字段。

## 2.3 全局接口扩展

- 核心语法与模块生效范围已确认，见 1.12.5；具体运行时分派实现仍可优化。

## 2.4–2.5 运算符候选（已由 1.9 取代）

- 旧扩展语法方案废弃。

## 2.6 方法解析与扩展冲突

候选解析优先级：

1. 类自身实现的方法。
2. 最具体的子接口默认实现。
3. 唯一可用的接口默认实现。
4. 没有实现时，如果调用要求该成员则报错。

候选冲突规则：

- 多个接口提供同名冲突默认实现：要求类显式覆盖。
- 多个全局扩展提供相同签名默认实现：编译错误，不按导入顺序、依赖顺序或加载顺序选择。
- 不同参数签名可以构成重载，按已确认的统一重载决议规则选择；无法唯一匹配时报错。
- 全局扩展不允许访问原始类型私有成员，不允许增加实例存储字段。

## 2.7 运算符修改（已由 1.9 取代）

## 2.8 编译器与运行时路线

- 候选：使用 Rust 编写编译器，生成 JavaScript，并以 QuickJS 作为第一阶段运行时。
- 该路线尚未确认。

---

## 2.9 模式匹配（候选）



- `match (value) { pattern => expression, ... }` 作为表达式；允许丢弃结果。按源码顺序匹配，首个匹配且 guard 成功的分支执行；无贯穿。
- 模式比较、枚举及数组匹配语义见 Confirmed；通配与类型模式的完整静态检查规则仍待定。
- guard 语法已确认：`pattern if (condition) => expression`；分支绑定及多模式守卫语义见 Confirmed。穷尽性检查、守卫覆盖及不可达诊断见 Confirmed。
- 分支结果类型推导及控制流检查见 Confirmed。块分支返回值和模式替代语法见 Confirmed；运行时表示待定。

---

## 2.10 Promise 与资源协议补充（候选）

- Promise 完整 API 签名、元组逐元素计算、空输入组合器、未处理拒绝及取消细节待定。通用 Callback<P,R> 不含异常泛型。
- Error 的 name/message/stack 具体契约待定；释放失败聚合见 1.14.2；不得恢复同步抛出机制。
- Generator 的完整输出及释放类型、AbortSignal 删除 throwIfAborted，使用 aborted 与 reason。

## 2.11 对象模型与类型计算补充（候选）

- 名义及结构兼容已确认，见 1.3.4。
- 删除匿名对象类型、对象映射类型、动态索引签名；保留 Map/Set；Object 作为引用类型公共类型，JSON 使用带标签枚举。以上尚未单独确认。
- 类型计算与自动分发已确认，见 1.3.4。

## 2.12 AST 与宏 API 补充（候选）

- 统一宏模型的候选实现：按需语义分析、修改后增量失效、每个宏应用默认只执行一次、新生成宏继续展开、查询结果为分析快照；不可解析依赖循环报错。宏执行依赖与运行时依赖分离；同步执行、编译期函数调用及确定性沙箱的精确规则待确认。

- 不可变 AST 与持久化共享；Node、Declaration、Expression、Statement、TypeNode、Pattern 等公开接口及 SyntaxKind 分类；完整继承关系、字段及节点更新 API 后续设计。
- 宏返回单节点表示替换，节点数组表示按顺序展开，void 表示删除；返回结果必须符合原语法位置，删除仅限允许缺省或列表位置。候选类型别名 `MacroResult<T> = T | T[] | void` 表达三种结果；精确返回契约待确认。
- quote 可在无歧义时自动推导节点类别，候选支持参数与返回值等上下文类型；歧义须提供类型标注。多节点 quote 的序列类型及解析规则待定。
- useMacroContext() 候选支持宏辅助函数、条件、循环及重复调用（同次展开返回同一上下文），不采用 React Hooks 调用顺序限制；无宏上下文或普通运行时禁止。MacroContext 的公开接口已确定，见 1.13.9。
- quote 卫生候选：新局部符号独立、外部引用优先宏定义环境、插值保留原绑定或解析上下文；显式捕获与生成代码依赖细节待定。
- NodeVisitor、NodeTransformer、walk、transform 为候选遍历/转换 API；源码范围及宏调用、定义、生成来源映射与诊断 API 待细化。

# 3. Open Questions（待解决问题）

- `.d.tsp` 的完整形式文法、默认参数的具体表示、声明生成、声明与实现的匹配及解析优先级、第三方声明支持和标准库原生绑定机制待定。标准库逐项 API 签名及文档标签细节待审查。

- 交叉类型的复杂成员冲突诊断、可变元组组合、泛型 RTTI 的具体实现与运行时可判定性、递归型变推导及约束规范化算法待细化。普通对象接口名义化已确认。

## 3.1 语言基础与对象模型

- 删除对象字面量后，匿名对象类型、映射类型、索引签名、结构化兼容性及 JSON 映射的取舍待定。
- `Object` 的精确定义是什么：所有非原始值、普通对象，还是其他对象类型根类型？
- BigInt、Symbol 的大写名称及 Prelude 归属已确认；具体转换入口契约待定。
- 外部 JavaScript 互操作如何处理原型链、包装对象和动态属性？

- 带标签 enum 的其余成员语法、构造、类型收窄、泛型，以及可选类型和类型推导中的联合语义待定。常量枚举已确认支持从 `0` 自动编号。

- 类型计算的具体求解算法、预算默认值与重载关联提取待细化，核心规则见 1.3.4。
- 索引访问与越界规则已确认，见 1.14.1。

## 3.2 函数系统

- Generator 结束后重复 next 的返回行为、void 枚举载荷表示、迭代协议结构化兼容边界、yield* 最终结果、Disposed 后 next 的具体返回行为待定。
- for...of 对 Disposable 的运行时协议识别、同步循环遇到异步释放迭代器的处理，以及 void 返回类型的严格判定待定。
- 构造器重载提取规则及静态名义接口实现待定；尾随闭包在复杂语法位置的解析消歧待细化；异步尾随闭包已取消；match 尾表达式规则已确认。
- 重载具体程度的精确比较算法、次级优先规则相互冲突时的处理、泛型描述符优化、重载集合的运行时表示及引用身份待定。
- 自动绑定方法的身份、生命周期与垃圾回收如何实现？
- `Reflect.apply()` 等反射 API 是否允许，以及如何保证不能绕过实例方法绑定规则？

## 3.3 接口默认实现与全局声明合并

- 默认方法的继承、覆盖、冲突规则最终如何定稿？
- 全局扩展的具体分派实现及重复引用去重算法待细化（生效范围见 1.12.5）。
- 接口默认方法与类字段、访问器、静态成员发生同名冲突时如何处理？
- 结构化类型兼容与默认方法注入之间的边界如何定义？

## 3.4 运算符系统

- 固定协议的多泛型实现冲突、内建数值细节、哈希实现细节待细化；对象身份与索引规则见 1.14。

## 3.5 控制流与语法清理

- ASI 是否完全沿用 TypeScript 规则？固定运算符与换行如何交互？
- 条件表达式是否继续要求 `Boolean`，还是沿用 TypeScript/JavaScript 的 Truthy/Falsy 语义？（此前助手提出过禁止隐式布尔转换，但用户尚未确认。）
- `for...in` 的遍历范围、属性顺序和类型推导如何定义？
- 迭代器提前退出的资源清理机制待定；V1 暂不引入 close()。

- 公共类型的结构化选择算法、类型模式运行时可判定范围、稀疏数组细节待定。

## 3.6 模块、注解与元编程

- 模块加载或链接失败的重试策略、`type` 类型计算块与 namespace 合并细节、外部模块 FFI 契约待细化。
- 注解值表示及编译期常量求值的剩余实现细节待细化；普通注解不直接接收类型引用。
- AST 完整接口继承体系、不可变性细节、工厂参数与节点更新 API；宏返回契约（删除声明、生成多个或同级声明）。
- quote 上下文推导边界、多节点类别、卫生及显式捕获规则；插值语法已确定。
- 统一宏模型下的类型查询边界、导入宏依赖解析、语义快照及缓存失效；宏执行环境、沙箱、增量编译及额外源文件生成。
- 宏诊断、错误与警告、源码定位、修复建议、可重复构建及计算预算的具体规则。

## 3.7 错误处理、异步与运行时

- Trap、转换、越界与释放失败规则已确认，见 1.14。
- Promise API 精确签名、未处理拒绝、异步取消与事件循环规则待定。
- 模块初始化故障与动态导入拒绝的边界、FFI 故障边界及运行时实例隔离实现待定。
- Worker、Channel、Mutex、Semaphore、跨运行时消息传递、多线程调度暂缓；共享内存一致性、Atomics API、标准库 I/O、运行时实现待定。
- 标准库精确签名、JSON 类实例映射、动态 RegExp 编译、二进制边界行为及 T[] 类型简写待定；模块归属见 1.15。

## 3.8 编译器与工具链

- Lexer、Parser、AST、类型检查、语义分析、运算符解析和代码生成的具体架构。
- 如何提供 LSP、格式化器、测试运行器、包管理器和调试器？
- 如何定义源映射、诊断格式、增量编译与缓存？

---

# 变更记录

- 0.1.0–0.1.23：此前逐步确认的语言设计决定与讨论记录，历史细节见早期版本。
- 0.1.24：将文档重组为 Confirmed、Proposals、Open Questions 三部分；把已确认决定、候选方案和待解决问题分离。同步整理基础类型、类与接口、运算符、函数和对象模型相关内容。

- 0.1.25：确认每个具体函数重载必须独立提供实现体，替代 TS 共享实现机制。

- 0.1.26：确认删除 `A | B` 联合类型语法，改用 `enum` 定义；具体语义待定。

- 0.1.27：确认 enum 同时支持透明联合、带标签联合和传统常量枚举；具体语法及消歧规则待定。

- 0.1.28：确认三种枚举的混用边界；透明联合和常量枚举各自遵循 TS 对应规则，带标签枚举独立，三种形式不得在同一声明中混用。

- 0.1.29：确认带标签枚举成员声明必须使用括号，无数据成员亦然。

- 0.1.30：确认第一版带标签枚举不允许实例方法，必须支持模式匹配；记录 match 候选设计。

- 0.1.31：确认删除 switch 语句，统一使用模式匹配进行多分支选择。

- 0.1.32：确认 match 代码块使用 yield 返回分支结果；多模式使用 `||` 作为候选，尚待确认。

- 0.1.33：确认多模式使用 `||`、yield 最近上下文优先及函数边界隔离、yield* 限制，以及生成器使用 yield match 产出匹配结果。

- 0.1.34：确认类型模式与 if 条件守卫必须使用括号。

- 0.1.35：确认所有 `||` 多模式必须整体使用括号。

- 0.1.36：确认多模式绑定一致性、公共类型与显式标注、匹配顺序、守卫失败行为、绑定不可变性和作用域。

- 0.1.37：确认模式匹配内建比较、特殊常量、标识符绑定、枚举及递归对象/数组匹配规则。

- 0.1.38：确认 match 穷尽性、不可达与冗余诊断、类型收窄、公共类型推导及分支结果控制流规则。
- 0.1.39：确认统一函数重载解析、静态分派、透明联合实参及一等重载集合规则。

- 0.1.40：确认函数声明与提升、块级作用域及不可变绑定、普通函数表达式删除、箭头函数、参数系统、求值顺序、闭包与 this 边界、返回类型推导和路径检查；清理对应待解决问题。

- 0.1.41：确认 Generator 与 Iterator/Iterable 协议、带标签迭代结果、单向生成器及 for...of 语义；暂不引入 close()，保留资源清理等待解决问题。

- 0.1.42：确认统一 Disposable/ dispose 协议、using 与 await using、幂等性、LIFO、作用域退出、迭代器提前退出清理、Generator 释放状态及异常保留规则。

- 0.1.43：同步 Awaitable 统一协议、类型安全 Promise、隐式异常效果、ThrowType、@Throws 多参数及展开、多 catch、无参数 catch、接口箭头类型限制和对象字面量删除；未确认的衍生规则保留候选。

- 0.1.44：删除 type 与 keyof，确认三种 interface 声明形式、具名函数接口匹配限制及类型计算 return 单次返回语义；保留未确认的对象模型与类型计算细节。

- 0.1.45：确认固定泛型接口多继承、暂不支持泛型剩余参数；新增透明接口及通用约束组合、成员合并、自动型变和运行时检查规则。

- 0.1.46：确认构造签名接口、可选 new、禁止泛型直接实例化、无参数箭头尾随闭包及后缀链式调用、前置 async、闭包隐式返回；保留 RTTI 和异步链绑定等未决事项。

- 0.1.47：确认泛型 RTTI、静态 typeof、运行时与类型级 instanceof、类型等价判断、受检查 as、删除 any/is、match 分支尾表达式；限制前置 async 仅绑定直接尾随闭包，链式异步回调使用普通箭头函数。

- 0.1.48：取消异步尾随闭包，限定为同步无参数箭头函数；异步回调使用普通异步箭头函数。取代 0.1.46 和 0.1.47 的异步尾随闭包规则，其余链式调用及隐式返回规则保持不变。

- 0.1.49：确认 TS/ESM 模块系统、访问控制、模块初始化异常与循环依赖、模块命名空间、RTTI 与类型专用导入、全局接口扩展；删除 declare module 和 # 私有字段，恢复并确认 TS 风格 namespace 及声明合并。

- 0.1.50：确认 annotation、macro、quote、可重复 @Target、15 种注解目标（含 FunctionParameterDeclaration）、保留与继承策略、AST 全称命名、宏阶段与卫生、ESM 导入及跨模块只读查询；不引入运行时 Decorator，保留具体实现细节待议。

- 0.1.51：确认注解参数限制、编译期常量求值、TypeReference AST 与语义 Type 分离、@Throws 等内置宏分类；新增独立 @Evaluation、@Platform、@Architecture 条件宏及实现选择；静态 import 仅允许宏，AnnotationTarget 保持 15 项。

- 0.1.52：确认 AST 公开 interface 与独立 createXxx 工厂、暂缓节点更新 API、quote 通过变量类型标注指定类别且禁止 quote<T>、AST 插值语法、useMacroContext 命名；其余 AST 与宏 API 细节列为候选。
- 0.1.53：统一宏模型，取消 MacroPhase 与语法宏/类型宏分类；确认最小 MacroContext 三方法接口，恢复用户自定义导入宏及内置条件导入宏，普通 import 注解仍禁止；具体标准库 API 与调度细节暂缓。

- 0.1.54：恢复不可变 type 别名，禁止类型级 const/let；确认 match(T) 自动分发、infer、严格泛型推导、元组、受限索引访问、严格空安全与名义接口；明确不引入 as const。

- 0.1.55：固定 20 个运算符协议，删除六个运算符宏；删除 throw、@Throws、ThrowType 和同步异常效果，统一使用 Promise<T,E>，保留 try/catch/finally 与 await 拒绝传播；转换、越界及释放失败待定。

- 0.1.56：确认 Trap、as 与索引越界、await using 拒绝聚合、AbortSignal 简化；确认引用/值语义、不可变带标签枚举、浅层 readonly、Object.is、Hashable、Cloneable、GC、WeakRef、UTF-16 字符串及运行时实例隔离；不引入 struct。

- 0.1.57：确认六个标准库入口、std/ast 命名、固定 Prelude、其余声明显式导入及规范身份识别；引入 JS 二进制对象，合并文本编码、Base64、RegExp 与 JSON 的模块归属；暂缓 Worker、Channel 等并发设计。

- 0.1.58：确认通用内置宏与元注解归入 std，std/ast 专用于编译期元编程 API；引入 .d.tsp 签名声明文件并作为标准库公开契约形式，具体文法与实现绑定待定。

- 0.1.59：确认 .d.tsp 声明上下文、允许声明及类型计算例外；全标准库以 JS 标准 API 为兼容基准；强制公开声明详尽文档注释与完整覆盖，文档标签、语言及 CI 配套方案暂列候选。

- 0.1.60–0.1.62：将 20 个运算符协议与 `Ordering` 移至 `std/operator`，新增 `std/process`（`Console`），`Math` 与 `JSON` 调整为 `namespace`，`std` 仅保留根 `Error`；确认常量枚举从 `0` 自动编号（显式数字后继续递增，字符串后须显式初始化）；落地最小 JS 后端与 LLVM IR 原生后端。

- 0.1.63：恢复类型级联合运算符 `A | B` 与交叉运算符 `A & B`（配合 `type` 别名命名），彻底移除 `@Transparent` 内置宏、透明联合枚举与透明接口；`enum` 收敛为常量枚举与带标签枚举两种形式，`interface` 收敛为四种形式；标准库 `Union`、`Intersection`、`Optional`、`Nullable`、`Nullish`（`std`）与 `Awaitable`（`std/async`）统一改写为 `export type` 别名。

- 0.1.64：`type` 声明收敛为纯类型别名与类型计算块两种纯编译期形式；类型计算块取代原类型计算接口，支持可选 `: Bound` 返回上界并在声明期静态证明，内部仅允许单行局部 `type` 别名；`interface` 收敛为对象契约、函数签名与构造签名三种形式，不再承载编译期类型计算；`std/async` 的 `Awaited<T>` 与 `AwaitedError<T>: Error`、`std/collections` 的数组展平辅助改为 `type` 计算块，`std/ast` 移除 `InterfaceReturnDeclaration`。

- 0.1.65：`std` 移除 `Union` 与 `Intersection` 工具类型别名，联合与交叉类型直接使用 `A | B`、`A & B` 语法；成员契约签名同步改用原生 `|` 语法（如 `Promise<U, E | F>`）；保留 `Optional<T>`、`Nullable<T>`、`Nullish<T>`（`std`）与 `Awaitable<T, E>`（`std/async`）。
