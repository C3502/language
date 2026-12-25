# tsp-language-server

TSP Rust LSP 的 Node.js 启动薄层。LSP 协议、语法、名称解析、宏展开和编辑器分析全部由
`crates/tsp-lsp` 实现。

## 能力

LSP 能力以 `crates/tsp-lsp/src/server.rs` 的 `initialize` 响应与消息路由为唯一事实源。
当前声明并实现：

| 能力 | 配置 / 请求方法 |
| --- | --- |
| 文本同步 | `textDocumentSync: { openClose: true, change: 2, save: { includeText: true } }`；`textDocument/didOpen`、`didChange`（按顺序应用所有 UTF-16 range 编辑，缺省 range 时回退为全文替换）、`didSave`、`didClose` |
| 诊断 | 打开、修改、保存后发布解析与语义诊断（含宏展开诊断），关闭后清空；`workspace/didChangeWatchedFiles` 刷新依赖后重新发布已打开文档，`workspace/didChangeConfiguration` 更新目标设置并重新发布 |
| 导航 | `hoverProvider`（`hover`）、`definitionProvider`（`definition`）、`typeDefinitionProvider`（`typeDefinition`）、`referencesProvider`（`references`）、`documentHighlightProvider`（`documentHighlight`） |
| 补全与签名 | `completionProvider: { triggerCharacters: [".", "@", "/", "\""] }`、`signatureHelpProvider: { triggerCharacters: ["(", ","] }` |
| 编辑 | `renameProvider: { prepareProvider: true }`（`prepareRename` / `rename`）、`codeActionProvider: { codeActionKinds: ["quickfix"] }` |
| 结构 | `documentSymbolProvider`、`foldingRangeProvider`、`selectionRangeProvider`、`inlayHintProvider` |
| 链接与符号 | `documentLinkProvider: { resolveProvider: false }`、`workspaceSymbolProvider`（`workspace/symbol`） |
| 语义标记 | `semanticTokensProvider`：`legend`、`full: { delta: true }`、`range: true`；支持 `semanticTokens/full`、`semanticTokens/range`、`semanticTokens/full/delta` |
| 自定义协议 | `tsp/setVirtualFile`、`tsp/removeVirtualFile` |
| 取消 | `$/cancelRequest` 记录已取消请求 ID，对应请求返回 `-32800` `RequestCancelled` |

补充说明：

- 补全按光标处标识符前缀（大小写不敏感）过滤，每个候选项都附带精确的 `textEdit`。
  `/` 与 `"` 触发 `import`/`export ... from "..."` 字符串内的模块路径补全
  （标准库说明符与工作区相对 `.tsp` 文件）；未导入但可从 `std` 或工作区导出的
  符号提供带 `additionalTextEdits` 的自动导入补全。
- `@` 补全只列出本地注解/宏，以及已从 `std` 显式导入的标准注解/宏；未导入的
  内建名称不会作为全局补全出现。
- `references`、`rename` 与 `workspace/symbol` 会通过有界磁盘遍历（限制深度与
  文件数，跳过 `.git`、`node_modules`、`target`、`dist`）发现未打开的工作区
  `.tsp` 文件。`rename` 在客户端声明 `workspace.workspaceEdit.documentChanges`
  时返回带版本的 `documentChanges`，否则回退到 `changes`。
- `documentLink` 为相对模块与标准库模块说明符解析 `file://` 目标；
  `semanticTokens/full/delta` 使用每文档 `resultId` 做 token 块级差分。
- 代码操作（`quickfix`）覆盖标准库、相对模块与工作区自动导入修复，类型位置生成
  `import type`。

未在 `initialize` 中声明的能力（包括 `textDocument/formatting`、调用层次/类型层次、
`workspace/symbol/resolve` 等）未实现；未知请求返回 `-32601` `method not found`。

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
