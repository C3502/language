# TSP 编译器与语言工具链

这是 TSP 语言在 Rust 中的编译器工具链实现，对应语言规范 v0.1.65 的
`Confirmed` 部分。Rust 侧是唯一的词法、语法、名称解析、静态检查、Core IR、
宏展开、代码生成和 LSP 实现。`packages/language-server` 是启动 `tsp-lsp` 的
Node 启动薄层，`packages/vscode` 是使用同一语言服务器的 VS Code 扩展。
当前实现覆盖词法、语法、名称解析、类型检查、编译期宏展开、标准库身份表、
Core IR、JavaScript（ESM）与 C11 原生后端、LSP、跨平台 CLI 以及 VS Code 扩展。

## 当前范围

- 字节级 `Span`，所有 AST 节点保留源码位置。
- 词法分析：Unicode 标识符与标识符转义、二进制/八进制/十六进制/十进制数字、
  数字分隔符、BigInt、字符串转义、模板字符串、行/块注释、常用运算符和分隔符。
- 模块语法：命名、默认、命名空间、副作用和 `import type` 导入；声明导出、
  列表导出、别名、`export *`、`export * as`、`export type *` 和
  `export type * as`、字符串模块名和 `export default`。
- 声明：`let`/`const`、`using`/`await using`、函数、类、interface、不可变
  `type` 类型别名与类型计算块（支持可选 `: Bound` 返回上界）、enum、namespace、
  annotation、macro、`declare global`；类支持 `static {}` 初始化块、`override`
  和索引签名。
- 类型语法：命名/限定类型、泛型实参、模块/namespace/泛型/`type` 计算块局部
  `type` 别名、联合类型（`A | B`）、交叉类型（`A & B`）、数组、元组、字面量、静态 `typeof`、函数/构造签名、条件类型、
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

## 代码生成

`tsp build <file.tsp>` 支持两个基于宏展开后语义模型与共享 Core IR 的后端，
通过 `--target js|native` 选择（默认 `js`）：

- `--target js`：由 `crates/tsp-backend-js` 输出可由 Node.js 直接执行的自包含
  ES module（`.mjs`），内附运行时。独立程序不要求入口函数，顶层语句按顺序执行。
- `--target native`：由 `crates/tsp-backend-c` 输出 C11。默认调用系统
  `clang`/`cc`（优先 `clang`，可用 `CC` 环境变量覆盖）编译为原生可执行文件；
  加 `--emit-c` 则只输出可读 C11 源码（配合 `-o FILE` 写入文件）。

两个后端由 `crates/tsp-backend-c/tests/parity_js_native.rs` 做差分校验：同一批
TSP 程序分别经 JS 与 C11 后端运行，比较标准输出和退出状态。

`examples/hello.tsp` 是覆盖当前语言特性的完整示例，可同时运行于两个后端：

```bash
cargo run -p tsp-cli -- build examples/hello.tsp --target js -o /tmp/hello.mjs
node /tmp/hello.mjs
cargo run -p tsp-cli -- build examples/hello.tsp --target native -o /tmp/hello
/tmp/hello
cargo run -p tsp-cli -- build examples/hello.tsp --target native --emit-c -o /tmp/hello.c
```

标准库声明位于 `stdlib/std/*.d.tsp`，当前模块为 `std`、`std/types`、
`std/operator`、`std/collections`、`std/async`、`std/math`、`std/time`、
`std/encoding`、`std/process` 和 `std/ast`。Prelude 自动绑定 `Int`、`Float`、
`String`、`Boolean`、`Object`、`RegExp`；其余名称通过显式导入使用。

## 解析期校验

解析器遇到语法不接受的 token 时直接报错，例如 `const user = { name: "Zero" }`
在 `{` 处报告 `` expected an expression, found `{` ``。`parse()` 在构建 AST 后
执行本地校验，并可以返回多个诊断。当前覆盖：

- 联合与交叉类型使用 `A | B` 和 `A & B` 语法（搭配 `type` 别名命名），不再使用 `@Transparent`；标准库 `std` 不再提供 `Union`、`Intersection` 别名，仅保留 `Optional`、`Nullable`、`Nullish`。
  `enum` 仅保留常量枚举与带标签枚举两种形式：`enum Fruit { Apple, Orange }` 是常量枚举，两个成员的值分别为 `0` 和 `1`，
  显式指定数字后，后续省略初始化器的成员从该数字继续递增；带标签枚举的每个成员都带参数列表（包括 `()`）。
- interface 三种形式（对象契约、函数签名、构造签名）不得混用，不再承载编译期类型计算；函数签名使用具名接口。
- 索引签名仅允许单个标识符参数；interface/class 不允许 `static`、访问控制、
  `abstract` 或 `override` 修饰索引签名，class 索引签名另不允许 `async`/
  generator。
- `static {}` 初始化块不得带访问控制、`readonly`、`abstract` 或 `override`；
  字段声明支持可选标记和初始化器。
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
- `type` 声明分为纯类型别名（不允许 `: Bound`）与类型计算块两种形式；计算块
  支持可选 `: Bound` 返回上界，仅允许在模块、namespace 或计算块内部声明 `type`
  别名（块内局部别名限单行且禁止嵌套计算块），禁止类型级 `const`/`let`，且所有
  正常路径必须显式 `return`。
- 同一继承列表不得重复父类型，类与接口的继承关系不得形成循环。
- match 分支会检查重复字面量、重复类型模式，以及无守卫兜底分支之后的不可达
  分支。只有无守卫的分支参与穷尽性证明。

## 名称解析范围

语义分析在解析成功后执行名称与上下文检查：

- 块级词法作用域、遮蔽、导入绑定、重复绑定和函数声明提升。
- 未定义名称、导出列表中的未定义名称，以及向 `const`、函数、类、枚举、导入、
  `using` 等不可变绑定赋值或执行 `++`/`--`。
- 登记类、interface、enum 与 `type` 别名的类型名称并检测同一作用域的重名。
- 解析命名、限定、泛型与类型参数引用，校验未知类型、类型实参数量和约束；
  模块级、namespace 与 `type` 类型计算块局部 `type` 别名均参与解析。
- 对基础类型、类、interface、enum、元组、数组、Promise 和泛型实例做保守静态
  类型推导，检查赋值、返回、构造、`implements` 成员、`as` 转换、严格空值和
  `Disposable` 资源协议。
- 继承泛型基类时组合整条 heritage 链的类型替换，并按 readonly/可变成员应用
  协变、逆变和不变规则；callable interface 会保留泛型约束并按参数逆变、返回
  协变比较。
- 按标准库名义接口检查一元/二元运算符协议，推导协议返回类型，并检查逻辑
  运算符、异构数组内部联合、`for...of`/`for await...of` 元素类型及 Promise
  成功/拒绝双轨契约。
- 分析入口文件时会建立项目模块图，解析相对模块、默认/命名/星号导出及
  重导出，递归加载完整相对模块图，报告缺失模块、缺失导出、歧义导出和值/类型
  导入类别不匹配。纯内存项目与磁盘项目共用同一套 import macro 重写和模块身份。
  只导入宏绑定的语句仅产生编译期依赖。宏通过 `@` 调用。有实现体的宏可以省略
  返回类型，编译器从 `return` 推导 AST 节点、节点序列或 `void`。仅提供签名的宏须标注返回类型。
- 动态 `import()` 会解析编译期可确定的字符串路径，包括常量绑定和模板字符串，
  并根据目标模块推导 Promise 的命名空间类型和初始化拒绝类型。
- 校验 `std`、`std/types`、`std/operator`、`std/collections`、`std/async`、`std/math`、
  `std/time`、`std/encoding`、`std/process`、`std/ast` 的导出、类型实参、标准 enum
  成员与带标签成员载荷数量；
  命名导入、命名空间导入和重新导出共享同一套规范身份表。
- `Int`、`Float`、`String`、`Boolean`、`Object` 和 `RegExp` 的 Prelude
  绑定指向 `std` 中的声明。显式导入及别名共享其声明身份。
- `readonly` 字段和构造参数属性只能在字段初始化器或构造器中赋值；继承链上的
  `readonly` 字段同样受检查。静态长度元组的数字索引会在编译期检测越界。
- 检查显式返回类型的所有正常路径。`void`、`undefined` 与 `Promise<void>`
  允许无值结束。`never` 和 `Promise<never>` 要求函数体没有正常完成路径。
  返回路径分析会区分类定义时执行的静态初始化和实例化时执行的字段初始化，也会判断
  数组或字符串字面量是否一定进入 `for...of` 或 `for...in` 的循环体。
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
- `const` 初始化要求、参数默认值类型、可选参数顺序，以及剩余参数必须位于末尾。
- `return`、`this`、`super`、`await`、`break`、`continue` 的允许上下文。
- 循环作用域、catch 作用域、无参数 catch 必须位于最后，以及 `this` 在普通函数
  中的隔离和箭头函数中的捕获。
- 命名类表达式的名字只在其自身类体作用域内可见；匿名默认声明不创建空名称绑定。
- 参数默认值、数组解构默认值和命名类表达式 heritage 使用正确的 TDZ 顺序；
  重复的局部 import、namespace import 和 namespace 内类型声明不会被错误合并。
- 类 `static {}` 初始化块允许 `this`/`super`，但禁止 `return`、`await`、
  `yield`、`break` 和 `continue`；其局部声明使用独立块作用域。
- 编译期求值支持同模块顶层 `const`、前序默认参数、显式泛型实参缓存，以及
  `&&`、`||`、`??` 的短路。执行受指令数、递归深度、内存和结果大小限制。
  导入的常量在其声明模块中求值，编译期函数按目标平台和架构选择实现。
  宏中可用 `?.`、`?.[]` 和 `?.()`。接收者为空时，同一条链上的下标和实参均跳过求值。
- 泛型调用传播运行时类型描述符要求，覆盖跨模块导入、重导出、方法和构造器。
- 命名类型的成员索引访问遵守可见性；有限键联合的映射类型支持具体成员和键重映射。
- `parseAst` 返回节点前执行与普通解析一致的本地校验；`quote` 支持
  `SourceFile`、声明、表达式、类型、模式、类成员、interface 成员和参数等类别，
  包括 interface 声明体中的成员插值和成员列表展开。

当前静态检查仍是保守子集：重载决议和 Promise 拒绝类型推导覆盖常见路径，
复杂控制流的效果推导仍有缺口。运行时 `match` 会检查开放类型、字面量、枚举及其载荷、
元组和数组长度模式。编译器无法证明覆盖时，可以用无守卫的兜底分支覆盖剩余情况。
宏执行和展开有步数与深度限制。

## 语言服务

编辑器中的语言服务器位于 `crates/tsp-lsp`。`packages/language-server` 只负责
启动该 Rust LSP 并转发 stdio，VS Code 扩展使用同一份 Rust 协议实现。当前支持：

- 增量文本同步：`textDocumentSync` 声明 `openClose: true`、`change: 2`、
  `save: { includeText: true }`，支持 `didOpen`、`didChange`（range 编辑）、
  `didSave`、`didClose`。
- 诊断：打开、修改、保存后发布解析期和名称解析期诊断，诊断包含稳定错误码和阶段
  元数据，错误范围转换为 LSP UTF-16 坐标；`workspace/didChangeWatchedFiles`
  刷新依赖，`workspace/didChangeConfiguration` 更新目标设置。
- 导航：`hover`、`definition`、`typeDefinition`（跳转到推断或标注的名义类型声明）、
  `references`（包含有界磁盘遍历发现的未打开工作区 `.tsp` 文件）、
  `documentHighlight`（同一文件内按读/写分类高亮同符号）。解析相对模块路径，
  在导入、命名导出、默认导出、`export *` 和重命名再导出之间跨文件追踪定义。
- 补全与签名：`completion`（触发字符 `.`、`@`、`/`、`"`；按光标前缀大小写不敏感
  过滤并返回精确 `textEdit`；`/` 与 `"` 触发 `import`/`export ... from "..."`
  内的模块路径补全；未导入的标准库/工作区导出提供带 `additionalTextEdits` 的
  自动导入）、`signatureHelp`（触发字符 `(`、`,`）。遇到局部语法错误时，语言
  服务器保留错误诊断，并尽量继续为可解析的代码提供悬停、补全、签名帮助和内联提示。
- 编辑：`prepareRename` / `rename`（引用与重命名包含未打开的工作区磁盘文件；
  客户端声明 `workspace.workspaceEdit.documentChanges` 时返回带版本的
  `documentChanges`，否则回退 `changes`）、`codeAction`（`quickfix`，覆盖标准库、
  相对模块和工作区自动导入，类型位置生成 `import type`）。
- 结构：`documentSymbol`（包含 interface 调用/构造签名）、`foldingRange`（块、
  类、接口、枚举、命名空间、函数、多行导入与多行注释）、`selectionRange`
  （从最内层 token 到模块根的嵌套 AST 父链）、`inlayHint`（未标注 `const`/`let`
  变量的推断 `: Type` 与调用参数名）。
- 链接与符号：`documentLink`（`resolveProvider: false`，为相对模块与标准库
  模块说明符解析 `file://` 目标）、`workspace/symbol`（大小写不敏感子串搜索
  已打开与未打开的工作区 `.tsp` 模块）。
- `quote` 主体支持语义高亮、悬停、定义跳转、引用、补全及签名帮助。
  引用片段内的局部符号按片段作用域解析，插值表达式使用外层作用域。
- 单文件内的词法作用域、类/interface/enum 成员、`type` 别名和类型参数索引，
  以及跨文件 import/export 绑定元数据。
- 语义标记：`semanticTokensProvider` 提供 UTF-16 编码的 `semanticTokens/full`、
  `semanticTokens/range` 与基于每文档 `resultId` 的 `semanticTokens/full/delta`
  差分，覆盖声明、引用、注解和标准库成员。`Console`、`Math`、`JSON` 使用命名
  空间标记。`function`、`const`、`let` 等关键字由 TextMate 语法着色，沿用主题
  对 TypeScript 关键字作用域的样式。
- 标准库模块路径和导出支持补全。标准库导出、枚举成员和内置宏支持悬停。
- VS Code 扩展在键入 `/**` 后补齐 ` */`，回车展开并续写行首 `*`。
  `/` 触发的补全仅用于模块路径。
- `@` 补全只列出本地注解/宏，以及已从 `std` 显式导入的标准注解/宏；未导入的
  内建名称不会作为全局补全出现。
- 自定义协议：`tsp/setVirtualFile`、`tsp/removeVirtualFile`；`$/cancelRequest`
  记录取消并让对应请求返回 `-32800`。
- 打包语言服务器后扫描运行时 chunk，禁止重新引入 `@tsp/stdlib` 运行时依赖；
  smoke test 从隔离目录启动 bundled server，Extension Host E2E 验证 LSP 实际进入
  `running` 状态。

代码操作已覆盖标准库/相对模块导入修复，编辑器仍不提供格式化。模块解析覆盖
相对 `.tsp` 路径与标准库声明文件（`stdlib/std/*.d.tsp`），不解析 `std/*`
运行时实现、node_modules、路径映射或远程模块。成员解析结合轻量容器索引和
静态检查结果，但不宣称等同完整类型服务。

## 代码生成后端

仓库提供两个基于宏展开后 AST 的代码生成后端，均可通过 `tsp build --emit <js|native>` 调用：

- **原生后端（`crates/tsp-backend-native`）**：经由 MIR 降级输出可移植 LLVM IR（兼容 Linux glibc、macOS libSystem 与 Windows UCRT/MSVC），支持完整控制流、类/继承/虚表/接口默认方法/可调用构造器/参数属性、常量与带标签枚举、`match`/`yield`、生成器与自定义 `Iterable`、`using`/`await using`、状态化 `Promise` 与微任务/定时器事件循环（`then`/`catch`/`finally`/`all`/`race`/`allSettled`/`any`/`withResolvers`/`setTimeout`/`AbortController`）、泛型 RTTI 与接口/联合/交叉 `instanceof`/受检查 `as` Trap、托管堆分配、20 个 `std/operator` 协议、多文件相对模块链接，以及覆盖 `std` / `std/collections` / `std/utils` / `std/binary` / `std/async` / `std/process` 的标准库原生运行时。
- **JavaScript 后端（`crates/tsp-backend-js`）**：输出独立可运行的 ES Module（`.mjs`），完整覆盖上述语言特性、多文件模块打包与实时可变重导出、20 个运算符协议分发、泛型/接口/联合/交叉 RTTI 与受检查 `as` Trap，以及无全局遮蔽冲突的标准库运行时绑定。
- **跨后端一致性与跨平台 CI**：`crates/tsp-cli/tests/backend_parity.rs` 将 44 组覆盖全语言与标准库的 TSP 程序分别通过原生后端（`clang`）与 JS 后端（`node`）编译运行，校验标准输出与 Trap 退出状态严格一致；`.github/workflows/backends.yml` 在 Linux、macOS 与 Windows 平台持续验证双后端与一致性测试。

## 后续范围

独立宏沙箱和增量编译尚待实现。AST 的公开字段、完整继承关系、工厂参数和节点更新 API 仍以规范后续定稿为准。

## 使用

```bash
pnpm install
pnpm exec vp run check
pnpm exec vp run build
cargo run -p tsp-cli -- parse crates/tsp-core/examples/basic.tsp
cargo run -p tsp-cli -- resolve crates/tsp-core/examples/basic.tsp
cargo run -p tsp-cli -- check crates/tsp-core/examples
cargo run -p tsp-cli -- check crates/tsp-core/examples --json
cargo run -p tsp-cli -- build crates/tsp-core/examples/basic.tsp --emit js -o /tmp/basic.mjs
cargo run -p tsp-cli -- build crates/tsp-core/examples/basic.tsp --emit native -o /tmp/basic.ll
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
pnpm exec vp run tsp-vscode#package:web
```

在 VS Code 中按 `F5` 会执行 `TSP: Prepare Extension` 任务并启动扩展开发宿主。
本地包位于 `packages/vscode/tsp-vscode-<target>.vsix`。GitHub Actions 会构建
25 个 napi 原生/WASI 目标；宿主可直接运行的目标会加载 `.node`/WASI 绑定执行
smoke test，其余交叉目标只验证产物格式与平台元数据。CLI 与 NAPI 覆盖相同的 25 个
发布目标，包括 macOS（含 universal）、Windows、Linux、FreeBSD、Android、
OpenHarmony 和 WASI。CLI 在 9 个目标上执行原生 smoke test，其余 16 个目标记录
跳过原因。随后生成九个平台的 VSIX artifact 和一个 Web VSIX，并在
CI 中校验归档布局与二进制架构。`package:web` 生成
`tsp-vscode-web.vsix`，使用浏览器入口、模块 Worker 和 WASI Rust LSP，
不依赖 Node.js 原生扩展宿主。独立的 `vscode-e2e` 任务在 Ubuntu/Xvfb 中启动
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
CI 产物，先校验 `.github/release-artifacts.json` 中固定的 25 个 CLI、25 个 NAPI、10 个 VSIX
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
- `crates/tsp-cli`：`tsp` 命令，使用 `clap` 提供 `parse`、`resolve`、`check`、
  `build` 和 `lsp` 子命令。
- `crates/tsp-backend-js`：消费宏展开后的 AST，输出最小 Node.js ES module；
  子集外语法产生 `backend-unsupported` 诊断。
- `crates/tsp-lsp`：LSP 协议 framing、UTF-16 位置转换、AST 索引、服务端和
  `tsp-lsp` 二进制。
- `crates/tsp-napi`：napi-rs 边界，将 `parse()`、`analyze()`、
  `signatureHelp()` 和 UTF-16 位置转换为 JS 可消费的 JSON。
- `packages/native`：napi-rs 根加载器、类型声明和跨目标测试；
  `packages/native/npm/*` 分别发布原生 `.node` 平台包和 WASI 平台包。
- `packages/language-server`：定位并启动 `crates/tsp-lsp` 的 Node 薄层。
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
- `src/stdlib.rs`：标准库模块、导出、enum 成员和内建宏身份表。

测试按词法、声明、类型、结构语法、模式、控制流、模块、元编程和名称解析拆分；
`crates/tsp-core/tests/spec_confirmed.rs` 直接解析[语言规范](language-design.md)
第 1 章的每段代码示例。`crates/tsp-core/tests/type_aliases.rs` 覆盖 `type` 别名的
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
