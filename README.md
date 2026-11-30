# TSP bootstrap frontend

这是 TSP 语言在 Rust 中的第一个可运行实现切片，对应语言规范 v0.1.59 的
`Confirmed` 部分。Rust 侧是唯一的词法、语法、名称解析和静态检查实现；Node
语言服务器通过 napi-rs 复用同一份核心代码，VS Code 扩展再消费该语言服务器。
当前实现覆盖前端、保守但可用的类型检查、编译期宏执行、标准库身份表、LSP
和跨平台 CLI，尚不实现代码生成或运行时。

## 当前范围

- 字节级 `Span`，所有 AST 节点保留源码位置。
- 词法分析：Unicode 标识符与标识符转义、二进制/八进制/十六进制/十进制数字、
  数字分隔符、BigInt、字符串转义、模板字符串、行/块注释、常用运算符和分隔符。
- 模块语法：命名、默认、命名空间、副作用和 `import type` 导入；声明导出、
  列表导出、别名、`export *`、`export * as`、`export type *` 和
  `export type * as`、字符串模块名和 `export default`。
- 声明：`let`/`const`、`using`/`await using`、函数、类、interface、不可变
  `type` 别名、enum、namespace、annotation、macro、`declare global`；类支持
  `static {}` 初始化块、明确赋值字段、`override` 和索引签名。
- 类型语法：命名/限定类型、泛型实参、模块/namespace/泛型/类型计算接口局部
  `type` 别名、数组、元组、字面量、静态 `typeof`、函数/构造签名、条件类型、
  映射类型及键 `as` 重映射、索引访问类型、对象/interface 索引签名、类型比较
  和类型级 `match`。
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

- 移除语法：`var`、`switch`、`with`、`any`、`keyof`、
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
- 泛型参数不得重名，必需参数不能跟在带默认值的参数之后。
- `type` 仅允许在模块、namespace 或类型计算接口局部声明；后者禁止类型级
  `const`/`let`，且必须包含 `return`。
- 同一继承列表不得重复父类型，类与接口的继承关系不得形成循环。
- match 分支会检查重复字面量、重复类型模式，以及无守卫兜底分支之后的不可达
  分支；带守卫的分支不参与覆盖。静态类型明确为 `Boolean`、本地 enum 或
  `std` enum 的 match 会检查顶层穷尽性。

## 名称解析范围

`resolve` 在解析成功后执行有限的名称与上下文检查：

- 块级词法作用域、遮蔽、导入绑定、重复绑定和函数声明提升。
- 未定义名称、导出列表中的未定义名称，以及向 `const`、函数、类、枚举、导入、
  `using` 等不可变绑定赋值或执行 `++`/`--`。
- 登记类、interface、enum 与 `type` 别名的类型名称并检测同一作用域的重名。
- 解析命名、限定、泛型与类型参数引用，校验未知类型、类型实参数量和约束；
  模块级、namespace 与类型计算接口局部 `type` 别名均参与解析。
- 对基础类型、类、interface、enum、元组、数组、Promise 和泛型实例做保守静态
  类型推导，检查赋值、返回、构造、`implements` 成员、`as` 转换、严格空值和
  `Disposable` 资源协议。
- 继承泛型基类时组合整条 heritage 链的类型替换，并按 readonly/可变成员应用
  协变、逆变和不变规则；callable interface 会保留泛型约束并按参数逆变、返回
  协变比较。
- 按标准库名义接口检查一元/二元运算符协议，推导协议返回类型，并检查逻辑
  运算符、异构数组内部联合、`for...of`/`for await...of` 元素类型及 Promise
  成功/拒绝双轨契约。
- 目录级 `check` 会建立项目模块图，解析相对模块、默认/命名/星号导出及
  重导出，递归加载完整相对模块图，报告缺失模块、缺失导出、歧义导出和值/类型
  导入类别不匹配；纯内存项目与磁盘项目共用同一套 import macro 重写和模块身份。
- 动态 `import()` 会解析编译期可确定的字符串路径，包括常量绑定和模板字符串，
  并根据目标模块推导 Promise 的命名空间类型和初始化拒绝类型。
- 校验 `std`、`std/collections`、`std/async`、`std/binary`、`std/utils`、
  `std/ast` 的导出、类型实参、标准 enum 成员与带标签成员载荷数量；命名导入、
  命名空间导入和重新导出共享同一套规范身份表。
- `readonly` 字段和构造参数属性只能在字段初始化器或构造器中赋值；继承链上的
  `readonly` 字段同样受检查。静态长度元组的数字索引会在编译期检测越界。
- 检查显式返回类型的所有正常路径；`void`、`undefined`、`never` 与
  `Promise<void>` 不要求返回值。
- 检查 `override` 目标及静态/实例放置，支持完整基类链。
- 检查类是否以公开实例成员满足 interface 契约；可选成员和 interface 默认方法
  不要求实现，参数属性计入实例成员，未知外部接口与索引/调用签名接口会跳过。
- 检查类成员及构造器的 `private`/`protected` 可见性、静态与实例位置，以及抽象
  类实例化；`super()` 仅允许在派生类构造器中调用可访问的基类构造器。
- 项目初始化分析会区分仅延迟执行的函数体、可选链与条件分支及顶层 await 暂停，
  并对跨模块函数调用执行确定的参数读取建模；缺少无条件 catch 的分支不会误报 TDZ。
- 对静态类型明确为 `Boolean`、本地 enum 或 `std` enum 的运行时/类型级 match
  检查顶层成员穷尽性；带 guard 的分支不参与覆盖，无法可靠映射的复杂模式保持
  保守跳过。
- 检查 interface 方法中参数类型等价的重复重载。
- `const` 初始化要求，可选参数/剩余参数顺序，以及剩余参数必须位于末尾。
- `return`、`this`、`super`、`await`、`break`、`continue` 的允许上下文。
- 循环作用域、catch 作用域、无参数 catch 必须位于最后，以及 `this` 在普通函数
  中的隔离和箭头函数中的捕获。
- 命名类表达式的名字只在其自身类体作用域内可见；匿名默认声明不创建空名称绑定。
- 参数默认值、数组解构默认值和命名类表达式 heritage 使用正确的 TDZ 顺序；
  重复的局部 import、namespace import 和 namespace 内类型声明不会被错误合并。
- 类 `static {}` 初始化块允许 `this`/`super`，但禁止 `return`、`await`、
  `yield`、`break` 和 `continue`；其局部声明使用独立块作用域。
- 编译期求值支持同模块顶层 `const`、前序默认参数、显式泛型实参缓存，以及
  `&&`、`||`、`??` 的真正短路。
- `parseAst` 返回节点前执行与普通解析一致的本地校验；`quote` 支持
  `SourceFile`、声明、表达式、类型、模式、类成员、interface 成员和参数等类别。

当前静态检查仍是保守子集：重载决议和 Promise 拒绝类型推导覆盖常见路径，
但不实现完整控制流敏感效果、运行时链接、索引签名/映射类型求值、递归透明接口
求值和 RTTI。运行时 match 会在布尔、枚举、有限元组与有限布尔/数字/字符串
字面量领域执行穷尽性检查。宏在编译期执行并经过正常语义检查，但尚无独立宏沙箱、完整计算
预算与增量展开缓存；接口成员的整节点 quote 插值仍受占位语法约束。

## 语言服务

编辑器中的语言服务器位于 `packages/language-server`，通过 `tsp-native` 的
napi-rs 绑定调用 `tsp-core::parse()`、`resolve()` 和 `tsp-lsp` 的轻量分析索引。
它支持原生 `.node` 后端，并在不可用时回退到 WASI。`crates/tsp-lsp` 仍保留为
Rust 参考实现和 CLI 入口。当前支持：

- 增量文本同步：`didOpen`、`didChange`（range 编辑）、`didSave`、`didClose`。
- 发布解析期和名称解析期诊断，诊断包含稳定错误码和阶段元数据，错误范围转换为
  LSP UTF-16 坐标。
- 悬停、定义跳转、类型定义跳转、引用查找、文档高亮、补全、重载签名帮助、
  选择范围、重命名和 `prepareRename`。
  Node 语言服务器会解析相对模块路径，在导入、命名导出、默认导出、
  `export *` 和重命名再导出之间跨文件追踪定义。
- 折叠范围、相对模块文档链接，以及未闭合调用/括号下的容错分析与签名帮助。
- 文档符号大纲和跨已打开文档的 `workspace/symbol` 搜索。
- 单文件内的词法作用域、类/interface/enum 成员、`type` 别名和类型参数索引，
  以及跨文件 import/export 绑定元数据。
- 全量 semantic tokens（UTF-16 编码，包含声明、引用、关键字、注解和标准库
  enum 成员）及失败时清空旧 token 的恢复策略。
- 标准库模块、导出、enum 成员和 `std` 内建宏的补全与悬停。
- 打包语言服务器后扫描运行时 chunk，禁止重新引入 `@tsp/stdlib` 运行时依赖；
  smoke test 从隔离目录启动 bundled server，Extension Host E2E 验证 LSP 实际进入
  `running` 状态。

代码操作已覆盖标准库/相对模块导入修复，编辑器仍不提供格式化。模块定义跳转
只处理相对 `.tsp` 路径，不解析 `std/*` 运行时实现、node_modules、路径映射或
远程模块。成员解析结合轻量容器索引和静态检查结果，但不宣称等同完整类型服务。

## 明确不实现

以下内容不属于当前 v1：

- `Proposals` 和 `Open Questions` 中尚未确认的规则。解析器不会为未定语法自行
  选择语义。
- 完整重载决议、控制流敏感 Promise 拒绝效果推导、RTTI、实时模块绑定、
  完整运算符协议分派、完整编译期执行语义，以及复杂 match 模式的穷尽性检查。
- 独立宏沙箱、完整卫生证明、宏计算预算和增量展开缓存。`std/ast` 已提供宏
  执行所需的 AST 工厂、`quote` 与 `useMacroContext()` 子集，但节点更新 API
  仍未定稿。
- 规范最终定稿的 AST 公开 interface 字段、访问器/遍历器和节点更新 API。
  当前 `parseAst`、`quote` 分类和 `std/ast` 工厂已覆盖前端测试所需子集；
  `crates/tsp-core/src/ast.rs` 仍是编译器内部的具体 AST 表示。
- 宏沙箱、增量编译、模块加载、代码生成和执行运行时。
- 类静态初始化块的执行语义、类 `implements` 的完整成员类型兼容、索引签名与
  映射类型的类型检查/求值。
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
25 个 napi 原生/WASI 目标；宿主可直接运行的目标会加载 `.node`/WASI 绑定执行
smoke test，其余交叉目标只验证产物格式与平台元数据。CLI 与 NAPI 覆盖相同的 25 个
发布目标，包括 macOS（含 universal）、Windows、Linux、FreeBSD、Android、
OpenHarmony 和 WASI。CLI 在 9 个目标上执行原生 smoke test，其余 16 个目标记录
跳过原因。随后生成九个平台的 VSIX artifact，并在
CI 中校验归档布局与二进制架构。独立的 `vscode-e2e` 任务在 Ubuntu/Xvfb 中启动
真实 VS Code Extension Host，验证扩展激活、语言服务器启动、诊断和补全。

扩展运行时最低要求 VS Code 1.101（扩展宿主 Node.js 22.15.1），WASI 回退要求
Node.js 22.13+。仓库构建工具 Vite+ 支持 Node `^22.18.0`、`^24.11.0` 或
`>=26.0.0`；CI 使用 Node 24。

Linux GNU CLI 使用固定 Zig 0.15.2 和 glibc 基线构建：x86_64、aarch64、
armv7 和 s390x 为 2.17，ppc64le 为 2.19，riscv64 为 2.34，loongarch64 为
2.36。CI 会检查 ELF 架构、端序、动态依赖和 glibc 版本上限；Windows MSVC
检查静态 CRT，Windows GNU 检查 MinGW 运行库泄漏（msvcrt.dll 是 GNU 目标
使用的系统 CRT）；macOS universal 产物使用 `lipo` 验证 arm64 与 x86_64。

Rust CLI 的跨平台构建通过 Vite+ task 执行：

```bash
pnpm exec vp run rust:cli:build --target aarch64-apple-darwin
pnpm exec vp run rust:cli:build:zig --target x86_64-unknown-linux-musl
```

真实 VS Code Extension Host E2E 也通过 Vite+ task 启动：

```bash
pnpm exec vp run tsp-vscode#test:e2e
```

CI artifact 命名为 `tsp-cli-<target>`，macOS 额外提供
`tsp-cli-universal-apple-darwin`。Android CLI 使用 NDK API 24 链接，OpenHarmony
CLI 使用 OpenHarmony SDK 链接。WASI CLI 提供 `wasm32-wasip1` 和
`wasm32-wasip1-threads` 两种构建，后者需要支持 WASI 线程的运行时。发布工作流复用
CI 产物，先校验 `.github/release-artifacts.json` 中固定的 25 个 CLI、25 个 NAPI、9 个 VSIX
和 native loader 的完整集合与格式，再生成 `SHA256SUMS` 并创建 GitHub Release；
任何缺失、架构不符或依赖不合规的产物都会阻止发布。

CI 只对当前 runner 能直接执行的 CLI 目标运行 `--version`、`parse`、`resolve`
和 `check`，并额外验证 Unix 绝对路径（含空格）及 Windows 盘符路径、相对模块
解析。交叉构建的 Android、OpenHarmony、WASI 等目标会输出明确的跳过原因。
每个 `tsp-cli-<target>` artifact 只包含一个文件，通常为 `tsp`。Windows 使用
`tsp.exe`，WASI 使用 `tsp.wasm`，macOS universal 的 CI artifact 使用
`tsp-universal-apple-darwin`。发布归档中，Windows 使用 `.zip`，其余目标使用
`.tar.gz`，macOS universal 的文件名统一为 `tsp`。发布阶段会重新校验归档中的
文件名、原生二进制的可执行权限及平台约束，以及 WASM 文件头。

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
- `crates/tsp-napi`：napi-rs 边界，将 `parse()`、`analyze()`、
  `signatureHelp()` 和 UTF-16 位置转换为 JS 可消费的 JSON。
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
- `src/operator.rs`：固定运算符协议到标准库方法与返回类型的映射。
- `src/project.rs`：目录级模块解析、导入导出图和跨模块诊断。
- `src/resolve.rs`：名称解析、保守静态检查与规范类型身份，公开 `resolve` 与
  `resolve_source`。
- `src/stdlib.rs`：v0.1.59 标准库模块、导出、enum 成员和内建宏身份表。

测试按词法、声明、类型、结构语法、模式、控制流、模块、元编程和名称解析拆分；
`crates/tsp-core/tests/fixtures/spec_confirmed.tsp` 汇总规范 Confirmed 区的
全部 25 个代码块。`crates/tsp-core/tests/type_aliases.rs` 覆盖 `type` 别名的
声明、作用域、导出与 `quote` 结构；`crates/tsp-core/tests/heritage_validation.rs`
覆盖泛型重名、重复父类型和循环继承；
`crates/tsp-core/tests/implements_contracts.rs` 覆盖接口成员契约；
`crates/tsp-core/tests/access_control.rs` 覆盖成员、构造器和静态位置访问控制；
`crates/tsp-core/tests/match_reachability.rs` 覆盖 match 重复与不可达分支；
`crates/tsp-core/tests/match_exhaustiveness.rs` 覆盖已知 Boolean/enum 的运行时
与类型级穷尽性；
`crates/tsp-core/tests/type_checks.rs` 覆盖赋值、构造、`implements`、泛型推导、
空安全和资源协议；`crates/tsp-core/tests/stdlib_semantics.rs` 覆盖标准库模块、
enum 成员、命名空间访问和导入身份；
`crates/tsp-core/tests/v0_1_56_semantics.rs` 覆盖移除语法、`readonly` 和元组
越界检查。`crates/tsp-lsp/tests/stdio.rs` 验证 Rust LSP 的增量编辑与未闭合调用
签名帮助，`packages/language-server/tests/server.test.ts` 会启动真实 Node 语言
服务器并验证初始化、增量诊断、悬停、类型别名、文档高亮、跨文件定义、引用、
折叠、文档链接、签名帮助、semantic tokens、标准库 enum 补全/悬停、关闭和退出
流程。

## 解析约定

- 位置使用 UTF-8 字节偏移，区间为左闭右开。
- 词法或 parser 错误采用 fail-fast；构建 AST 后的语法校验会累积诊断。
- ASI 仍是保守子集：当前 token 位于换行之后、`}` 之前或 EOF 之前时允许省略
  分号；后缀 `++`/`--` 不会跨越换行；跨行点号链仍会继续。
- 关键字中的上下文词（例如 `type`、`namespace`）可在合法标识符位置使用。
- Prelude 只自动绑定 `Number`、`String`、`Boolean`、`BigInt`、`Symbol` 和
  `Object`。这些名称与 `std` 中的类声明共享类型身份。其他标准库名称通过显式导入使用。
