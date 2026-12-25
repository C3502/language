# tsp-language-server

TSP Rust LSP 的 Node.js 启动薄层。LSP 协议、语法、名称解析、宏展开和编辑器分析全部由
`crates/tsp-lsp` 实现。

## 能力

LSP 能力以 `crates/tsp-lsp/src/server.rs` 的 `initialize` 响应与消息路由为唯一事实源。
当前实现：

- 文本同步：增量同步（`textDocumentSync: { openClose: true, change: 2, save: { includeText: true } }`），
  支持 `textDocument/didOpen`、`didChange`（按顺序应用所有 UTF-16 range 编辑，缺省
  range 时回退为全文替换）、`didSave` 和 `didClose`。
- 诊断：打开、修改、保存后发布解析与语义诊断（含宏展开诊断），关闭后清空；
  `workspace/didChangeConfiguration` 更新目标设置、`workspace/didChangeWatchedFiles`
  通知依赖文件变化后重新发布已打开文档。
- 导航与查询：`hover`、`definition`、`references`。
- 编辑：`completion`（触发字符 `.`、`@`）、`signatureHelp`（触发字符 `(`、`,`）、
  `prepareRename` / `rename`、`codeAction`（`quickfix`，用于缺失导入修复）。
- 结构：`documentSymbol`、`semanticTokens/full`。
- 自定义协议：`workspace/didChangeConfiguration`、`tsp/setVirtualFile`、
  `tsp/removeVirtualFile`。
- 取消：`$/cancelRequest` 记录已取消请求 ID，对应请求返回 `-32800` `RequestCancelled`。

未在 `initialize` 中声明的能力（包括 `semanticTokens` 的 range/delta、
折叠范围、文档链接、内联提示、文档高亮、选择范围、`workspace/symbol`、类型定义、
调用层次/类型层次和格式化）当前均未实现；未知请求返回 `-32601` `method not found`。

## 启动器

`dist/bin.cjs` 只负责定位并直接启动 `tsp-lsp`，然后把 stdio 原样转发。`tsp` CLI
没有 `lsp` 子命令，因此启动器不会向 `tsp` 注入 `lsp` 参数；如果环境变量指向
`tsp` CLI 二进制，启动器会报错退出。语言服务器路径按以下顺序解析：

1. 环境变量 `TSP_LANGUAGE_SERVER_PATH`
2. 环境变量 `TSP_LSP_PATH`
3. 环境变量 `TSP_RUST_LSP_PATH`
4. 同目录的 `tsp-lsp` / `tsp-lsp.exe`
5. 仓库 `target/debug`、`target/release` 下的 `tsp-lsp` / `tsp-lsp.exe`

指向 JavaScript 启动器（`.js` / `.cjs` / `.mjs`）的候选会被跳过，避免递归启动。
命令行参数（包括 `--stdlib-dir`）以及 `TSP_STDLIB_DIR` 会原样传给 `tsp-lsp`。

## 构建与测试

```bash
pnpm exec vp run tsp-language-server#build
pnpm exec vp run tsp-language-server#check
pnpm exec vp run tsp-language-server#test
node packages/language-server/dist/bin.cjs
```

Node 构建生成 `dist/bin.cjs` 和 `dist/index.cjs`。`tsp-language-server#test` 依赖
`rust:lsp:build` 与 `build`，通过 `packages/language-server/tests/completion-performance.test.ts`
检查补全延迟预算。
