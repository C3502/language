# TSP Language Support for VS Code

为 `.tsp` 与 `.d.tsp` 文件提供语法高亮、诊断、补全、重载签名帮助、选择范围、悬停、定义、
引用、文档高亮、折叠、模块链接、重命名和符号大纲。扩展启动内置的 Rust
语言服务器。

## 架构

- `packages/vscode` 负责 VS Code 集成和扩展生命周期。
- `packages/language-server` 只负责启动并代理 `crates/tsp-lsp`。
- `crates/tsp-lsp` 是唯一的 LSP 协议和编辑器分析实现，底层复用
  `crates/tsp-core`。
- `extension.browser.mjs` 和 `browser-worker.mjs` 为 VS Code Web 提供浏览器入口，
  在模块 Worker 中运行 WASI 编译的 Rust LSP，并使用 `tsp://` 虚拟 URI 映射工作区文件。
- `tsp-native` 仍作为编译器运行时依赖随 VSIX 打包。

## 开发

扩展运行时最低要求 VS Code 1.101（扩展宿主 Node.js 22.15.1），WASI 回退要求
Node.js 22.13+。仓库构建工具 Vite+ 支持 Node `^22.18.0`、`^24.11.0` 或
`>=26.0.0`；CI 使用 Node 24。

从仓库根目录运行：

```bash
pnpm install
pnpm exec vp run vscode:prepare
```

在 VS Code 中按 `F5` 启动 `Launch TSP Extension` 调试配置。该配置会先执行
`TSP: Prepare Extension`，再以 `packages/vscode` 作为开发扩展目录启动宿主。

语言服务器可执行文件可用 `TSP_LANGUAGE_SERVER_PATH`、`TSP_LSP_PATH` 或
`tsp.server.path` 覆盖；不设置时使用扩展内的
`server/language-server/bin.cjs`，再由该启动器运行同目录的 Rust 二进制。
VS Code Web 不启动 Node 子进程，扩展会加载同一份 Rust LSP 的 WASI 版本。

工作区根目录的 `tspconfig.json` / `tspconfig.jsonc` 可以为
`platform`、`architecture` 和 `evaluation` 提供项目级默认值；VS Code 的
`tsp.platform` 等显式设置优先。保存配置文件后扩展会立即把新目标发送给语言
服务器并重新分析已打开文档。`tsp.trace.server` 可设为 `messages` 或
`verbose`，协议 trace 会写入独立的 “TSP Language Server Trace” 输出通道。

v0.1.60 将 20 个运算符协议和 `Ordering` 移至 `std/operator`。联合类型与交叉类型使用 `A | B` 与 `A & B` 语法（搭配 `type` 别名命名），`@Transparent` 已移除。自 v0.1.65 起，`std` 不再提供 `Union` 与 `Intersection` 别名，仅保留 `Optional`、`Nullable`、`Nullish`。自 v0.1.61 起，`enum Fruit { Apple, Orange }` 声明两个从 `0` 开始编号的常量。标签枚举的每个成员都带括号。

语法高亮由 `syntaxes/tsp.tmLanguage.json` 提供，覆盖 v0.1.65 的 `type` 类型
别名与类型计算块声明（含可选 `: Bound`），以及关键字、标准类型与协议、
注解/宏调用、`quote` 插值和展开、尾随闭包、可选链、空值合并、match 箭头与
标签枚举。`language-configuration.json` 提供括号、注释、自动闭合和缩进规则。运行下面的任务会用 `vscode-textmate` 和 Oniguruma
校验所有正则，检查 `tests/grammar/*.test.tsp` 中的 scope 断言，并验证语言
配置结构：

```bash
pnpm exec vp run tsp-vscode#test
```

### Extension Host E2E

`tests/e2e` 使用 `@vscode/test-electron` 启动真实的 Extension Development
Host，验证扩展激活、内置语言服务器启动、`.tsp` 文档诊断和补全，以及跳转到
扩展包内的标准库 `.d.tsp` 声明。夹具位于 `tests/e2e/fixtures/workspace`，
只使用本地文件，不依赖网络或远程服务。

一个任务会完成扩展/语言服务器构建并启动真实 Extension Host：

```bash
pnpm exec vp run tsp-vscode#test:e2e
```

默认下载并缓存 VS Code stable；可用 `TSP_VSCODE_EXECUTABLE` 指向本机 VS
Code 可执行文件，或用 `TSP_VSCODE_VERSION`/`TSP_VSCODE_CACHE` 固定版本和缓存
目录。Linux 在未设置 `DISPLAY`/`WAYLAND_DISPLAY` 时会自动通过 `xvfb-run`
重入；运行环境需预先安装 Xvfb。CI 的 `vscode-e2e` 任务在 Ubuntu 上安装
Xvfb 后执行同一任务。CI 也会解包 Linux x64 VSIX 并启动扩展宿主，验证
发布包能够独立激活和启动语言服务器。解包后可用同一测试套件验证本机产物：

```bash
pnpm exec vp run tsp-vscode#test:e2e:packaged /path/to/unpacked/extension
```

验证实际安装路径时，传入本机平台的 VSIX。任务会用 VS Code CLI 将它安装到
隔离的扩展目录，再由独立的测试扩展启动套件。测试会核对 TSP 扩展的加载目录，
并在宿主内检查 TextMate 作用域、跨文件语义标记及语言服务。

```bash
pnpm exec vp run tsp-vscode#test:e2e:packaged /path/to/tsp-vscode-<target>.vsix
```

## 打包

```bash
pnpm exec vp run tsp-vscode#package
```

产物为当前宿主平台的 `packages/vscode/tsp-vscode-<target>.vsix`，包含
`dist/extension.cjs`、Rust LSP 启动薄层和 Rust LSP 二进制、`tsp-native` 根加载器、
`tsp-native-<platform>` 原生包、`tsp-native-wasm32-wasi`、
`tsp-native-wasm32-wasip1` 以及 WASI 运行时依赖。

VS Code Web 版本使用下面的任务打包：

```bash
pnpm exec vp run tsp-vscode#package:web
```

产物为 `packages/vscode/tsp-vscode-web.vsix`。它包含
`dist/extension.browser.mjs`、`dist/browser-worker.mjs` 和
`dist/tsp-native.wasm32-wasip1.wasm`，不包含 Node 语言服务器目录或原生 `.node`
绑定。

CI 会为每个平台生成带 `TargetPlatform` 的独立 VSIX。先准备目标平台的原生包和
WASI 包，再执行：

```bash
pnpm exec vp run tsp-vscode#package:platform \
  --platform tsp-native-darwin-arm64 \
  --target darwin-arm64
```

目前覆盖 `darwin-arm64`、`darwin-x64`、`linux-x64`、`linux-arm64`、
`linux-armhf`、`alpine-x64`、`alpine-arm64`、`win32-x64` 和 `win32-arm64`。
输出文件名为
`tsp-vscode-<target>.vsix`，每个包只携带对应原生绑定和两种 WASI 回退。

GitHub Actions 的 `.github/workflows/CI.yml` 会并行构建 napi 支持的原生/WASI
目标，测试绑定，再为上述九个平台和 Web 平台分别打包并上传 VSIX artifact。
