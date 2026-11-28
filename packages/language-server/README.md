# tsp-language-server

基于 `vscode-languageserver` 的 TSP stdio 语言服务器。语法与名称解析由
`tsp-native` 调用 Rust 核心完成，本包只实现 LSP 协议适配和轻量查询逻辑。

## 能力

- 增量文本同步与带错误码/阶段的解析、名称解析诊断。
- 悬停、定义、引用、补全、重命名和 `prepareRename`，支持相对 `.tsp` 模块的
  导入、默认导出、命名导出、`export *` 和重命名再导出定义追踪。
- 文档符号和跨已打开文档的 `workspace/symbol`。

## 构建与测试

```bash
pnpm exec vp run tsp-language-server#build
pnpm exec vp run tsp-language-server#check
pnpm exec vp run tsp-language-server#test
node packages/language-server/dist/bin.cjs
```

构建会把 `vscode-languageserver` 运行时依赖内联到 `dist`，因此产物不依赖工作区
`node_modules`。`tsp-native` 仍作为独立包动态加载；它会在运行时从相邻的
`node_modules` 中选择 `tsp-native-<platform>` 原生包，或回退到
`tsp-native-wasm32-wasi`。
