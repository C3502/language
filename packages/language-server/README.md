# tsp-language-server

TSP Rust LSP 的 Node.js 启动薄层和浏览器连接层。LSP 协议、语法、名称解析和编辑器分析全部由
`crates/tsp-lsp` 实现。

## 能力

LSP 能力由 `crates/tsp-lsp` 的 Rust 实现提供，包括诊断、悬停、定义和类型定义、
引用、文档高亮、补全、签名帮助、选择范围、重命名、折叠、文档链接、语义高亮、
符号查询、代码操作、调用层次和类型层次。

## 构建与测试

```bash
pnpm exec vp run tsp-language-server#build
pnpm exec vp run tsp-language-server#build:browser
pnpm exec vp run tsp-language-server#check
pnpm exec vp run tsp-language-server#test
node packages/language-server/dist/bin.cjs
```

Node 构建生成 `dist/bin.cjs` 和 `dist/index.cjs`。启动器会优先查找
`TSP_LSP_PATH` 或 `TSP_RUST_LSP_PATH`，然后查找同目录的 `tsp-lsp` / `tsp`，
最后查找仓库的 `target/debug` 或 `target/release`。传入 `--stdlib-dir` 时，
启动器会把路径传给 Rust LSP。

浏览器构建生成 `dist/browser.mjs`、`dist/browser-worker.mjs` 及对应声明文件。
`browser.mjs` 提供 `connectBrowserLsp` 和 `createBrowserLspSession`。
`browser-worker.mjs` 在 Worker 中运行 WASI 编译的 Rust LSP。
浏览器中的文档可以使用 `tsp://workspace/main.tsp` 这类虚拟 URI，并通过
`tsp/setVirtualFile` 和 `tsp/removeVirtualFile` 同步虚拟文件。
