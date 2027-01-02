# TSP 编译器与语言工具链

TSP 是一门静态类型编程语言，提供纯 Rust 安全句柄 GC 运行时、LSP 与 VS Code 扩展。
编译器、代码生成后端、语言服务器和 CLI 均位于本仓库，支持 JavaScript 与 native 目标。

## 快速开始

```bash
pnpm install
cargo run -p tsp-cli -- check examples/packages/01-basics/src/numbers-and-strings.tsp
cargo run -p tsp-cli -- run examples/packages/01-basics/src/numbers-and-strings.tsp --target js
cargo run -p tsp-cli -- build examples/packages/01-basics/src/numbers-and-strings.tsp --target js -o /tmp/numbers-and-strings.mjs
cargo run -p tsp-cli -- build examples/packages/01-basics/src/numbers-and-strings.tsp --target native -o /tmp/numbers-and-strings
```

示例按主题组织为一个 TSP workspace（[examples/tsp.json](examples/tsp.json)），成员包位于 `examples/packages/`，每个示例文件都可独立运行且 JS 与 native 输出一致：

- `examples/packages/01-basics/`（`@examples/basics`）：数字与字符串、静态函数重载、标签枚举与 `match`。
- `examples/packages/02-types-and-oop/`（`@examples/types-and-oop`）：类与协议、泛型与集合、闭包与高阶函数。
- `examples/packages/03-runtime-and-async/`（`@examples/runtime-and-async`）：确定性资源释放、生成器、异步与 Promise。
- `examples/packages/04-metaprogramming/`（`@examples/metaprogramming`）：平台条件编译与编译期宏。
- `examples/packages/05-effects-and-capabilities/`（`@examples/effects-and-capabilities`）：`@Throws`、`@Inject`、`@Provide`、代数效应（`effect` / `try ... catch`）与可复用 Handler。

在 `examples/` 目录下可直接执行 `tsp check` / `tsp build` 一次性检查或构建全部 workspace 成员包。

常用命令：

- `tsp check <file.tsp>`：执行词法、解析、语义检查与 IR 降级。
- `tsp run <file.tsp> --target js|native`：编译并运行程序。
- `tsp build <file.tsp> --target js|native -o <path>`：生成 JavaScript 模块或 native 可执行文件。
- `--target js` 输出可由 Node.js 执行的 ES module；`--target native` 使用 C11 后端和系统 `clang`/`cc`。
- 也可使用 `cargo run -p tsp-cli -- <command>` 直接调用 CLI。

## 仓库结构

当前 workspace 包含 14 个 Rust crate：

- `crates/tsp-diagnostics`：诊断、源码位置、源码映射与终端/JSON 渲染。
- `crates/tsp-syntax`：词法分析、token、AST、解析器与解析期校验。
- `crates/tsp-pkg`：包管理基础层，统一提供 manifest、SemVer、lockfile、workspace 发现、依赖求解与文件系统抽象，是包管理规则的唯一事实来源。
- `crates/tsp-sema`：名称解析、类型系统、类型检查、模块图与标准库身份表。
- `crates/tsp-ir`：纯 Core IR、统一 lowering 与可读 IR 打印。
- `crates/tsp-macro`：宏 AST 契约、编译期求值与宏展开。
- `crates/tsp-driver`：编译会话编排，连接语义模型、Core IR 与各后端。
- `crates/tsp-backend-js`：将 Core IR 输出为 Node.js 可运行的 ES module。
- `crates/tsp-backend-c`：将 Core IR 输出为 C11 并驱动 native 编译。
- `crates/tsp-backend-dtsp`：将语义模型中的公开接口输出为 `.d.tsp` 内置声明文件。
- `crates/tsp-runtime`：纯 Rust VM 与安全句柄 GC 运行时，提供静态库和 Rust 库产物。
- `crates/tsp-lsp`：Rust LSP 服务端、协议处理、工作区缓存与 `tsp-lsp` 二进制。
- `crates/tsp-cli`：`tsp` 命令行工具，提供检查、运行、构建等子命令。
- `crates/xtask`：仓库验证、AST 契约生成、测试布局与发布契约检查工具。

其他目录：

- `stdlib/`：TSP 标准库声明与运行时实现。
- `packages/language-server`：启动 Rust LSP 的 Node.js stdio 薄层。
- `packages/vscode`：VS Code 扩展、语言服务器打包与扩展测试。

## 本地开发与验证

格式化、静态检查和 workspace 测试：

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

仓库契约与生成文件检查：

```bash
cargo xtask verify-versions
cargo xtask verify-release-contract
cargo xtask extract-ast-contract --check
cargo xtask generate-ast-nodes --check
cargo xtask check-test-layout --check-baseline .github/rust-test-baseline.json
```

VS Code 扩展测试：

```bash
node --test packages/vscode/tests/platform.test.mjs
python3 -m unittest discover -s packages/vscode/tests -p '*_test.py'
```

需要完整扩展开发流程时，可运行 `pnpm exec vp run test`，或在 VS Code 中按 `F5` 启动扩展开发宿主。
Rust LSP 的入口是 `cargo run -p tsp-lsp --bin tsp-lsp`；扩展与语言服务器共用同一套 Rust 协议实现。

## 目标与运行时

JavaScript 目标生成自包含 ES module，适合直接交给 Node.js 执行；native 目标先生成 C11，再由系统编译器生成可执行文件。
两条后端共享 `tsp-driver` 编排的语义模型与 Core IR。`tsp-runtime` 以纯 Rust 实现 VM 和安全句柄 GC，避免依赖 C/C++ 运行时。
