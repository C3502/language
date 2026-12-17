# tsp-language-server

基于 `vscode-languageserver` 的 TSP stdio 语言服务器。语法与名称解析由
`tsp-native` 调用 Rust 核心完成，本包只实现 LSP 协议适配和轻量查询逻辑。

## 能力

- 增量文本同步与带错误码/阶段的解析、名称解析诊断。
- 悬停、定义、引用、文档高亮、补全、按参数位置选择重载的签名帮助、选择范围、
  重命名和 `prepareRename`，支持相对 `.tsp` 模块的导入、默认导出、命名导出、
  `export *` 和重命名再导出定义追踪。
- `type` 类型别名、类型计算块与计算块内局部别名的声明、悬停、跳转、引用、
  高亮、补全和符号大纲。
- 折叠范围、相对模块文档链接，以及未闭合调用/括号下的容错分析和签名帮助；
  访问控制、接口契约和已知 Boolean/enum match 穷尽性诊断复用 Rust 核心。
- 文档符号和工作区符号搜索。`workspace/symbol` 会索引工作区内尚未打开的 `.tsp` 文件。
- v0.1.60 的 `std/operator` 导出 20 个运算符协议和 `Ordering`。从该模块导入后可查询补全、悬停，并跳转到 `operator.d.tsp`。
- 枚举成员补全、定义跳转与符号索引覆盖常量和标签成员。联合与交叉类型通过 `A | B`、`A & B` 表达式和 `type` 别名处理；`std` 仅保留 `Optional`、`Nullable`、`Nullish` 工具类型别名。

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
