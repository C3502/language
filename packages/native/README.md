# tsp-native

`tsp-native` 提供 Rust TSP 解析与分析能力的 napi-rs 绑定，并按 napi-rs
推荐的多包方式分发：

- `tsp-native`（`packages/native`）：只包含加载器、类型声明和生成的
  `binding.cjs`，通过 `optionalDependencies` 选择平台包。
- `tsp-native-darwin-arm64`（`packages/native/npm/darwin-arm64`）：macOS
  Apple Silicon 原生 `.node` 包；其他平台使用相同结构，包括
  `darwin-universal`、`win32-x64-gnu`、`openharmony-arm64` 和
  `freebsd-arm64` 等 napi target。
- `tsp-native-wasm32-wasi`（`packages/native/npm/wasm32-wasi`）：线程版
  WASI WebAssembly 包。
- `tsp-native-wasm32-wasip1`（`packages/native/npm/wasm32-wasip1`）：无线程
  WASI WebAssembly 包；两者都携带 `@emnapi/*` 和 `@napi-rs/wasm-runtime`
  运行时依赖。

## API

- `parse(source)`：返回语句摘要和解析诊断。
- `analyze(source)`：返回诊断、声明、符号大纲和标识符索引。
- `version()`：Rust crate 版本。
- `getBackend()`：当前使用 `native` 或 `wasi` 后端。

所有 Span 在 JS 边界均为 UTF-16 偏移。`parse()` 和 `analyze()` 在原生边界传输
JSON 字符串，加载器再解析为对象。

## 构建与测试

`tsp-native` 根包和 WASI 回退包的 Node.js 运行时最低版本均为 22.13.0。

```bash
pnpm exec vp run tsp-native#packages
pnpm exec vp run tsp-native#build
pnpm exec vp run tsp-native#test
pnpm exec vp run tsp-native#test:wasi
```

`packages` 仅在新增 napi target 时需要执行，它生成 `npm/<target>/package.json`
等平台包元数据。`build` 会先确保平台包元数据存在，再生成当前平台的原生
`.node` 以及 `wasm32-wasip1-threads`、`wasm32-wasip1` 两种 WASI 产物：

- 原生产物写入 `npm/<platform-arch-abi>/`。
- WASI 产物写入 `npm/wasm32-wasi/`。
- 无线程 WASI 产物写入 `npm/wasm32-wasip1/`。
- 根目录只保留生成的 `binding.cjs` 作为统一加载入口。

平台二进制、WASM、worker 和生成的 JS/类型声明均不提交到 Git；平台包的
`package.json` 与 `README.md` 作为分发元数据提交。

CI 通过附加参数构建指定 target：

```bash
pnpm exec vp run tsp-native#build:native --target x86_64-unknown-linux-gnu
```

可以强制验证 WASI 路径：

```bash
NAPI_RS_FORCE_WASI=error node packages/native/test.cjs
NAPI_RS_FORCE_WASI=error NAPI_RS_WASI_FLAVOR=wasm32-wasip1 node packages/native/test.cjs
```

生成的 `binding.cjs` 会优先加载 `tsp-native-<platform>-<arch>`，缺失或加载
失败时回退到 `tsp-native-wasm32-wasi` 或 `tsp-native-wasm32-wasip1`。消费方
只需要依赖根包 `tsp-native`。

## 发布

根包和所有平台包分别打包/发布；根包的 `workspace:*` 可选依赖会在 `pnpm pack`
/ `pnpm publish` 时改写为当前版本：

```bash
pnpm -r --filter './packages/native/npm/*' pack
pnpm --filter tsp-native pack
```

其他平台只需在 `napi.targets` 增加 Rust target，然后重新执行
`vp run tsp-native#packages` 与 `vp run tsp-native#build`。

`powerpc64le-unknown-freebsd` 仍属于 Rust Tier 3，官方不提供预编译
`rust-std`，GitHub Actions 也没有可用的原生 FreeBSD ppc64 runner，因此当前
不纳入构建与发布矩阵。
