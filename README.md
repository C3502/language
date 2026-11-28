# TSP bootstrap frontend

这是 TSP 语言在 Rust 中的第一个可运行实现切片，对应语言规范 v0.1.56 的
`Confirmed` 部分。Rust 侧是唯一的词法、语法和名称解析实现；Node 语言服务器
通过 napi-rs 复用同一份核心代码，VS Code 扩展再消费该语言服务器。当前实现止于
“源码 -> AST”、最小名称解析和语言服务，不实现类型检查、宏执行、代码生成或
运行时。

## 当前范围

- 字节级 `Span`，所有 AST 节点保留源码位置。
- 词法分析：Unicode 标识符与标识符转义、二进制/八进制/十六进制/十进制数字、
  数字分隔符、BigInt、字符串转义、模板字符串、行/块注释、常用运算符和分隔符。
- 模块语法：命名、默认、命名空间、副作用和 `import type` 导入；声明导出、
  列表导出、别名、`export *`、`export * as`、`export type *` 和
  `export type * as`、字符串模块名和 `export default`。
- 声明：`let`/`const`、`using`/`await using`、函数、类、interface、enum、
  namespace、annotation、macro、`declare global`；类支持 `static {}` 初始化块、
  明确赋值字段、`override` 和索引签名。
- 类型语法：命名/限定类型、泛型实参、数组、元组、字面量、静态 `typeof`、
  函数/构造签名、条件类型、映射类型及键 `as` 重映射、索引访问类型、对象/
  interface 索引签名、类型比较和类型级 `match`。
- 表达式：标量/数组/模板字面量、`this`/`super`、成员访问、索引、调用、
  可选链、`new`、展开、更新、一元/二元/条件/赋值运算、箭头函数、
  匿名生成器函数、类表达式与表达式形式的类继承、稀疏数组、`await`、`yield`、
  动态 `import()`、受检查的 `as`、`match` 和 `quote`。
- 控制流：`return`、`if`/`else`、`while`、`do...while`、经典 `for`、
  `for...in`、`for...of`、`for await...of`、`break`、`continue`、多分支
  `catch` 和 `finally`。可恢复错误由 `Promise<T, E>` 和 `await` 拒绝传播，
  不存在同步 `throw`。
- 模式：字面量、绑定、类型模式、`||` 多模式、数组模式、枚举载荷模式、
  通配符和特殊常量模式。

## 解析期校验

`parse()` 在构建 AST 后会执行本地语法校验，并累积返回多个诊断。当前覆盖：

- 移除语法：`var`、`switch`、`with`、类型别名、`any`、`keyof`、
  运行时 `typeof`、`void`/`delete` 运算符、对象字面量和对象解构。
- v0.1.55 移除：`throw`、`@Throws`、同步异常推导、后缀非空断言 `!`、
  表达式级 `in`、`as const`、运算符宏和自定义运算符注解。
- enum 三种形式消歧：全裸成员为透明枚举；含初始化器时为常量枚举，允许裸成员
  与初始化成员共存；带标签成员必须全部使用括号，不能与其他形式混用。
- interface 五种形式不得混用；禁止内联箭头函数类型；`@Transparent` 仅用于
  interface 且接口体必须为空。
- 索引签名仅允许单个标识符参数；interface/class 不允许 `static`、访问控制、
  `abstract` 或 `override` 修饰索引签名，class 索引签名另不允许 `async`/
  generator。
- `static {}` 初始化块不得带访问控制、`readonly`、`abstract` 或 `override`；
  明确赋值字段不得同时可选或带初始化器，也不能用于 `abstract` 字段。
- `override` 仅可用于有基类的类的成员，不能用于构造器；普通成员名
  `override` 仍按上下文正确消歧。
- 每个模块最多一个 `export default`。
- 匿名默认函数/类声明只允许出现在 `export default` 后；生成器函数表达式必须
  匿名。
- 每次调用最多一个尾随闭包；尾随闭包中禁止 `await`、`await using` 和
  `for await`。
- `yield`/`yield*` 的上下文、match 分支中的 `yield*` 限制，以及数组模式中
  剩余模式必须位于末尾。
- annotation 声明仅允许一个空体构造器。
- catch 仅允许绑定、类型与 `||` 组合；禁止 `catch ()`、`catch (_)`、字面量、
  对象/数组解构和枚举载荷模式。

## 名称解析范围

`resolve` 在解析成功后执行有限的名称与上下文检查：

- 块级词法作用域、遮蔽、导入绑定、重复绑定和函数声明提升。
- 未定义名称、导出列表中的未定义名称，以及向 `const`、函数、类、枚举、导入、
  `using` 等不可变绑定赋值或执行 `++`/`--`。
- `readonly` 字段和构造参数属性只能在字段初始化器或构造器中赋值；继承链上的
  `readonly` 字段同样受检查。静态长度元组的数字索引会在编译期检测越界。
- `const` 初始化要求，可选参数/剩余参数顺序，以及剩余参数必须位于末尾。
- `return`、`this`、`super`、`await`、`break`、`continue` 的允许上下文。
- 循环作用域、catch 作用域、无参数 catch 必须位于最后，以及 `this` 在普通函数
  中的隔离和箭头函数中的捕获。
- 命名类表达式的名字只在其自身类体作用域内可见；匿名默认声明不创建空名称绑定。
- 类 `static {}` 初始化块允许 `this`/`super`，但禁止 `return`、`await`、
  `yield`、`break` 和 `continue`；其局部声明使用独立块作用域。

名称解析不检查类型名称、类型兼容、成员存在性、索引签名键类型、映射键重映射
结果、模式绑定类型、match 穷尽性、重载决议或模块解析。

## 语言服务

编辑器中的语言服务器位于 `packages/language-server`，通过 `tsp-native` 的
napi-rs 绑定调用 `tsp-core::parse()`、`resolve()` 和 `tsp-lsp` 的轻量分析索引。
它支持原生 `.node` 后端，并在不可用时回退到 WASI。`crates/tsp-lsp` 仍保留为
Rust 参考实现和 CLI 入口。当前支持：

- 增量文本同步：`didOpen`、`didChange`（range 编辑）、`didSave`、`didClose`。
- 发布解析期和名称解析期诊断，诊断包含稳定错误码和阶段元数据，错误范围转换为
  LSP UTF-16 坐标。
- 悬停、定义跳转、引用查找、补全、重命名和 `prepareRename`。Node 语言服务器会
  解析相对模块路径，在导入、命名导出、默认导出、`export *` 和重命名再导出之间
  跨文件追踪定义。
- 文档符号大纲和跨已打开文档的 `workspace/symbol` 搜索。
- 单文件内的词法作用域、类/interface/enum 成员和类型参数索引，以及跨文件
  import/export 绑定元数据。

第一版仍不实现类型感知成员补全、代码操作、格式化或 semantic tokens。模块定义
跳转只处理相对 `.tsp` 路径，不解析 `@std/*`、node_modules、路径映射或远程模块。
成员解析基于标识符和轻量容器索引，不等同于类型检查。

## 明确不实现

以下内容不属于当前 v1：

- `Proposals` 和 `Open Questions` 中尚未确认的规则。解析器不会为未定语法自行
  选择语义。
- 类型检查、类型推导、控制流分析、异常效果、RTTI、重载解析、match 穷尽性、
  隐式尾表达式返回判定和编译期求值。
- 宏展开、宏卫生、`useMacroContext()` 运行时/编译期实现，以及 `@std/compiler`
  标准库。
- 规范最终定稿的 AST 公开 interface 字段、独立 `createXxx()` 工厂、访问器/
  遍历器和节点更新 API。当前 `crates/tsp-core/src/ast.rs` 只是引导阶段的具体
  AST 表示；
  `quote` 保留原始语法片段、已解析插值并校验语法类别、括号/后缀和插值槽位，
  但不组装目标 AST。
- 宏沙箱、增量编译、模块加载、代码生成和执行运行时。
- 类静态初始化块的执行语义、`override` 的继承成员检查、索引签名与映射类型的
  类型检查/求值，以及动态 import 的非字面量路径常量折叠。
- 规范 1.3 声明删除小写 `number`/`string`/`boolean`。源码示例统一使用
  `Number`/`String`/`Boolean`；小写名称会在解析后的语法校验中报错。

这些省略是阶段性范围，不代表对未定设计作出决定。

## 使用

```bash
pnpm install
pnpm exec vp run check
pnpm exec vp run build
cargo run -p tsp-cli -- parse crates/tsp-core/examples/basic.tsp
cargo run -p tsp-cli -- resolve crates/tsp-core/examples/basic.tsp
cargo run -p tsp-cli -- check crates/tsp-core/examples
cargo run -p tsp-cli -- check crates/tsp-core/examples --json
```

`parse` 输出 `Debug` 格式 AST；`resolve` 在最小名称解析通过时输出成功信息；
`check` 可递归检查目录中的 `.tsp` 文件，输出带错误码、阶段和源码片段的诊断，
`--json` 用于 CI 或编辑器集成。没有专用错误码的诊断会按阶段回退为
`parse-error` 或 `semantic-error`。失败时均以非零状态退出。

构建并测试 napi 绑定的原生与 WASI 目标：

```bash
pnpm exec vp run tsp-native#test
pnpm exec vp run tsp-native#test:wasi
```

构建语言服务器后可独立启动：

```bash
pnpm exec vp run tsp-language-server#build
node packages/language-server/dist/bin.cjs
```

VS Code 扩展开发：

```bash
pnpm exec vp run vscode:prepare
pnpm exec vp run tsp-vscode#package
pnpm exec vp run tsp-vscode#package:platform \
  --platform tsp-native-linux-x64-gnu \
  --target linux-x64
```

在 VS Code 中按 `F5` 会执行 `TSP: Prepare Extension` 任务并启动扩展开发宿主。
本地包位于 `packages/vscode/tsp-vscode-<target>.vsix`。GitHub Actions 会构建
并测试 napi 支持的原生/WASI 目标，为 CLI 构建 macOS、Windows、Linux 和
FreeBSD 的多架构二进制，然后生成六个平台的 VSIX artifact。

Rust CLI 的跨平台构建通过 Vite+ task 执行：

```bash
pnpm exec vp run rust:cli:build --target aarch64-apple-darwin
pnpm exec vp run rust:cli:build:zig --target x86_64-unknown-linux-musl
```

CI artifact 命名为 `tsp-cli-<target>`，macOS 额外提供
`tsp-cli-universal-apple-darwin`。

Rust 侧的原有 LSP 入口仍可用于对照：

```bash
cargo run -p tsp-lsp --bin tsp-lsp
cargo run -p tsp-cli -- lsp
```

## 代码结构

- `crates/tsp-core`：核心库，lib target 仍命名为 `tsp`，包含词法、AST、解析、
  语法校验和名称解析。
- `crates/tsp-cli`：`tsp` 命令，使用 `clap` 提供 `parse`、`resolve`、`check`
  和 `lsp` 子命令。
- `crates/tsp-lsp`：LSP 协议 framing、UTF-16 位置转换、AST 索引、服务端和
  `tsp-lsp` 二进制。
- `crates/tsp-napi`：napi-rs 边界，将 `parse()`、`analyze()` 和 UTF-16 位置
  转换为 JS 可消费的 JSON。
- `packages/native`：napi-rs 根加载器、类型声明和跨目标测试；
  `packages/native/npm/*` 分别发布原生 `.node` 平台包和 WASI 平台包。
- `packages/language-server`：基于 `vscode-languageserver` 的 Node LSP 实现。
- `packages/vscode`：VS Code 扩展与内置语言服务器打包逻辑。
- `tools/eslint`：工作区 ESLint 配置与 TypeScript 6 API 兼容层。

`tsp-core` 内部模块：

- `src/span.rs`：源码范围。
- `src/diagnostic.rs`：诊断、稳定错误码与行列转换。
- `src/check.rs`：解析/名称解析统一检查入口，供 CLI 和编辑器复用。
- `src/lexer.rs`：词法分析。
- `src/ast.rs`：公开 AST 数据结构。
- `src/parser.rs`：解析器和公开的 `parse(source: &str)`。
- `src/validation.rs`：解析后的本地语法校验。
- `src/resolve.rs`：最小名称解析，公开 `resolve` 与 `resolve_source`。

测试按词法、声明、类型、结构语法、模式、控制流、模块、元编程和名称解析拆分；
`crates/tsp-core/tests/fixtures/spec_confirmed.tsp` 汇总规范 Confirmed 区的
全部 25 个代码块。`crates/tsp-core/tests/v0_1_56_semantics.rs` 覆盖移除语法、
`readonly` 和元组越界检查。`crates/tsp-lsp/tests/stdio.rs` 验证 Rust LSP 的
增量编辑，`packages/language-server/tests/server.test.ts` 会启动真实 Node 语言
服务器并验证初始化、增量诊断、悬停、跨文件定义、引用、关闭和退出流程。

## 解析约定

- 位置使用 UTF-8 字节偏移，区间为左闭右开。
- 词法或 parser 错误采用 fail-fast；构建 AST 后的语法校验会累积诊断。
- ASI 仍是保守子集：当前 token 位于换行之后、`}` 之前或 EOF 之前时允许省略
  分号；后缀 `++`/`--` 不会跨越换行；跨行点号链仍会继续。
- 关键字中的上下文词（例如 `type`、`namespace`）可在合法标识符位置使用。
- 名称解析中的全局内建值只是引导阶段的保守列表，不代表最终标准库定义。
