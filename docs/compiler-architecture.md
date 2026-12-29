# TSP 编译器架构蓝图

> 本文是 TSP 编译器面向人类开发者与 AI 的架构约束。它描述的是目标架构，
> 不是旧版实现的目录快照；旧版只作为回归资产保留。
> 具体实现细节留在对应 crate 的模块注释与测试中，本文只定义边界、依赖和验收门槛。

## 1. 设计原则：5 条硬规则与体量预算

### 1.1 单向流水线，阶段产物不可变

每个阶段只消费上一阶段的只读产物，并产出本阶段的新数据结构。

- 允许的流动：`SourceFile -> Ast -> TypedHir + SemanticModel -> CoreModule -> JS / Native`。
- 禁止跨层回改上游产物，也禁止用一个巨型可变 `God Object` 在阶段之间传状态。
- 诊断是阶段的显式产出，不通过全局可变状态偷偷传递。

### 1.2 整数 ID 驱动

实体引用统一使用 `SourceId`、`NodeId`、`SymbolId`、`TypeId`、`BlockId`。

- 用整数 ID + 索引表代替字符串往返比较、深层 AST 克隆和隐式对象身份。
- ID 由所属阶段分配，跨阶段传递时保持稳定；需要展示名时再查表渲染。
- 不能用“名字相同”冒充“同一符号”，也不能把字符串当作类型身份。

### 1.3 唯一语法事实来源

`tsp-syntax` 严格 1:1 对齐根目录 [`grammar.ebnf`](../grammar.ebnf)。

- 只负责词法、语法结构、源码区间和语法诊断。
- 不包含名称解析、类型判断、注解语义、宏展开或任何去糖。
- `grammar.ebnf` 改动必须同步修改解析器与语法回归用例，不能只改其中一边。

### 1.4 唯一去糖中心：Core IR

所有语法糖只在 `tsp-ir` 降维一次，包括重载、运算符协议、`match`、`using`、
`for...of`、尾随闭包、闭包捕获和生成器状态机。宏展开发生在这次降维之前，
由独立的 `tsp-macro` 编译期流水线负责。

- `tsp-ir` 将 `TypedHir` 降为 `CoreModule`，不把复杂度泄漏给后端。
- `tsp-backend-js` 与 `tsp-backend-c` 只消费 Core IR。
- 后端禁止重新解释语言语义；需要共享的语义必须先进入 Core IR。

### 1.5 唯一解释器

注解常量求值、`@Evaluation(CompileTime)` 与 `macro` / `async macro` 共用同一份
`tsp-macro` 编译期解释器。

- 解释器只接受 `tsp-ir` 生成的 Core IR，维护统一的求值状态机与错误模型。
- 能力边界只通过 `EvalCapabilities` 权限开关区分，不复制第二套求值器。
- 新增编译期能力应扩展权限和 Core IR 能力，而不是在宏或注解模块里另写解释循环。

### 1.6 代码体量与文件可读性预算

前五条约束语义形状，本条约束实现形状：

- 单文件尽量控制在 500 行以内，单函数只承担一个清晰步骤。
- 每个模块顶部必须有 `//!` 职责说明，说明输入、输出和不做什么。
- 禁止“10 行 facade + 30 个碎片文件”式假拆分；文件边界应跟随真实职责。
- 超过预算时优先拆分状态、算法和边界，不以机械转发函数制造层级。

## 2. 总体依赖图

箭头从“被依赖层”指向“消费层”；所有依赖必须单向，禁止反向引用或横向绕过。

```text
tsp-diagnostics -> tsp-syntax -> tsp-sema -> tsp-ir -> tsp-backend-js
                                 |           |
                                 |           +--> tsp-macro -> tsp-lsp (只读 SemanticModel + ExpandedModel)
                                 |                     |
                                 |                     +--> tsp-backend-js / tsp-backend-c (编译期流水线)
                                 +---------------------------------------> tsp-backend-c (Phase 5, C11 Target)
                                                                       |
                                                                       +--> tsp-cli (薄壳编排)
```

补充约束：

- `tsp-diagnostics` 是基础类型层，不依赖任何其他 TSP crate。
- `tsp-syntax` 只依赖 `tsp-diagnostics` 和 `unicode-ident`。
- `tsp-sema` 消费语法产物，产出只读 `SemanticModel` 与 `TypedHir`。
- `tsp-ir` 消费类型化中间表示；`tsp-macro` 在其上提供编译期 AST、求值、宏展开和编译流水线；`tsp-backend-c` 是 Phase 5 的 C11 后端，与 `tsp-backend-js` 一样只消费 Core IR。
- `tsp-lsp` 直接依赖 `tsp-diagnostics`、`tsp-syntax`、`tsp-sema` 与 `tsp-macro`；宏展开通过 `tsp_macro::expand_model` 返回包含最终 `SemanticModel` 的 `ExpandedModel`，不用于后端代码生成。
- `tsp-cli` 只做薄壳编排，按命令调用各阶段，不自行实现词法、类型或 IR 逻辑。

### 2.1 阶段输入与输出

- `tsp-syntax`：读取 `SourceMap` 与源码文本，输出不可变 `Ast` 和语法诊断；不读取符号或类型。
- `tsp-sema`：读取 `Ast`，输出 `TypedHir`、只读 `SemanticModel` 和语义诊断；不生成目标语言。
- `tsp-ir`：读取 `TypedHir`，输出去糖后的 `CoreModule`；语言语义不依赖后端开关。
- `tsp-macro`：读取 `SemanticModel`，使用 `tsp-ir` 的 Core IR 执行编译期代码，输出展开后的 `SemanticModel` 与编译流水线结果。
- `tsp-backend-js`：只读取 `CoreModule`，输出 ESM JS 与 Runtime；不回查 AST。
- `tsp-backend-c`：只读取 `CoreProgram`，输出可读 C11 与 C11 运行时，并调用宿主 `clang`/`cc` 编译为原生二进制；不回查 AST。
- `tsp-lsp`：读取只读 `SemanticModel` 与宏展开后的 `ExpandedModel`，输出 LSP 响应与诊断；不修改语义模型，不运行后端代码生成。
- `tsp-cli`：只组合以上阶段与 I/O，不解析源码、不构造 IR，也不修补下游诊断。

## 3. Crate 职责与目标体量

| Crate | 阶段 | 职责与边界 | 目标体量 |
| --- | --- | --- | --- |
| `tsp-diagnostics` | Phase 1 | 定义 `SourceId`、`Span`、`SourceFile`、`SourceMap`、`Severity`、`Label`、`Diagnostic`；提供源码行列号换算和终端下划线渲染。 | 约 350 行；零外部依赖 |
| `tsp-syntax` | Phase 1 | 提供严格对应 `grammar.ebnf` 的 `Token` / `Lexer`、递归下降 + Pratt `Parser`、纯不可变 `Ast`；处理 `quote` 语法片段、ASI 与 `[no LineTerminator here]`。 | 约 2,500–3,500 行；仅依赖 `tsp-diagnostics` + `unicode-ident` |
| `tsp-sema` | Phase 2 | 模块图、名称解析与 `SymbolTable`、条件宏裁剪与宏展开调度、双向类型检查、类型驻留（`TypeId`）与类型计算、`match` 穷尽性检查、Promise 错误流分析；产出供 LSP 直接复用的只读 `SemanticModel`。 | 按模块/符号/类型/检查分域组织；单文件遵守 500 行预算 |
| `tsp-ir` | Phase 3 | 去糖器（`TypedHir -> CoreModule`）、约 18 种核心指令的纯 Core IR 与稳定打印器。 | 去糖、指令和打印边界清楚；单文件遵守 500 行预算 |
| `tsp-macro` | Phase 3 | 编译期宏 AST 契约、Core IR 求值器、宏展开与 `CompileSession` 流水线。 | 编译期能力集中且与纯 Core IR 保持单向依赖 |
| `tsp-backend-js` | Phase 4 | 消费 `CoreModule`，输出干净可读的 ESM JS 与精简 Runtime；不重复实现语言语义。 | 只包含代码生成和必要运行时映射；Runtime 保持精简 |
| `tsp-cli` | Phase 1–5 | 薄壳命令：`tsp lex`、`tsp parse`、`tsp check`、`tsp ir`、`tsp build --target js\|native`、`tsp run`；负责参数、I/O、退出码和阶段编排。 | 不承载解析、类型或 IR 算法 |
| `tsp-backend-c` | Phase 5 | 直接消费 `tsp-ir` 的 `CoreProgram`，输出可读 C11 与运行时，由宿主 `clang`/`cc` 编译为原生二进制；通过 `tsp-macro` 取得编译期准备结果。 | 只包含代码生成和必要运行时映射 |
| `tsp-lsp` | Phase 5 | 直接消费 `tsp-sema::SemanticModel`（只读）与 `tsp-macro` 的宏展开结果 `ExpandedModel`，提供编辑器能力。 | 不修改语义模型，不做代码生成；宏展开仅通过 `tsp-macro` |

### 3.1 关键数据结构与所有权

- `SourceId` / `SourceMap`：标识源码文件并负责行列号换算；`Span` 永远指向其中一段源码。
- `NodeId`：语法阶段分配的不可变 AST 节点句柄；语义阶段只能读取，不能改写节点。
- `SymbolId`：模块链接和名称解析后稳定的声明身份；同名遮蔽由作用域表决定。
- `TypeId`：类型驻留后的唯一身份；类型比较走 ID，展示文本不参与判断。
- `BlockId`：Core IR 基本块的控制流身份；基本块只由 `CoreModule` 持有和管理。
- `TypedHir`：已标注类型但仍保留语言级结构与语法糖，是 `tsp-ir` 的专用输入。
- `SemanticModel`：供诊断和 LSP 查询的只读语义快照，不是执行或绕过去糖的入口。
- `CoreModule`：语言语义与后端之间的唯一契约，不泄漏 JS 语法、Native ABI 或宿主细节。
- `EvalCapabilities`：解释器可调用能力的显式白名单；能力变化不改写已定义的语言语义。

### 3.2 各层不变量

- **语法层**：AST 不携带符号 ID、类型 ID 或后端提示；所有语法错误在语法层结束。
- **语义层**：`SemanticModel` 是只读查询表面，内部可以增量构建，但对外不暴露可变状态。
- **IR 层**：Core IR 是语言语义的唯一可执行描述；JS/Native 的差异只存在于后端代码生成。
- **解释器层**：同一 Core IR 在 `EvalCapabilities` 不同权限下行为确定且可审计，不靠分支实现“另一套语言”。
- **CLI 层**：任何新增命令只能是已有阶段的组合，不能用 CLI 便利函数绕过层边界。

## 4. 分阶段重构路线与回归验收

### 4.1 基线与分支策略

旧版约 20 万行代码和 1900+ 测试用例安全保留在分支
`codex/spec-completion`（commit `12aca8c`）。该分支是行为基线和兼容性回归资产，
不是新架构的实现模板。

重构在 `refactor/clean-architecture` 按阶段单向推进：

- 不把旧目录整体搬入新分支，也不在新分支保留“旧实现兜底”。
- 旧测试按阶段迁移为新架构可执行的验收用例；迁移前不得删除或静默跳过。
- 每个阶段先通过该阶段门禁，再开始下一阶段；不得跨阶段用后端捷径绕过 Core IR。

### 4.2 阶段计划与验收门禁

| 阶段 | 范围 | 进入下一阶段前必须满足的验收 |
| --- | --- | --- |
| **Phase 1** | `tsp-diagnostics` + `tsp-syntax` + `tsp-cli` 的 `lex` / `parse` | `tsp lex`、`tsp parse` 可独立运行；全量解析 `stdlib/std/*.d.tsp` 与代表性语法测试；合法输入无意外诊断，非法输入产生稳定语法诊断；`tsp-syntax` 与 `grammar.ebnf` 逐条对照评审。 |
| **Phase 2** | `tsp-sema`：符号表、模块链接、类型系统、类型计算、`match` 穷尽性、Promise 错误流 | 模块和符号解析覆盖旧回归用例；类型驻留和类型计算可由诊断验证；`match` 与 Promise 错误流有正反例；`SemanticModel` 可被只读查询；旧语义/类型用例按阶段迁移通过。 |
| **Phase 3** | `tsp-ir` + `tsp-macro`：Core IR 去糖、编译期解释器与宏展开接通 | `TypedHir -> CoreModule` 覆盖全部语法糖；约 18 种核心指令有执行测试；注解常量、`@Evaluation(CompileTime)`、`macro` / `async macro` 都走 `tsp-macro` 的同一解释器，仅权限不同；宏展开调度与语义层接通。 |
| **Phase 4** | `tsp-backend-js`：端到端 JS 运行与旧测试集迁移验收 | `CoreModule -> ESM JS` 输出可读且可运行；精简 Runtime 覆盖所需协议；端到端执行通过；旧版 1900+ 测试按域迁移并全部通过，不接受通过跳过用例降低门槛。 |
| **Phase 5** | `tsp-lsp` 与 `tsp-backend-c`（`--target native`，详见 [`native-backend-plan.md`](native-backend-plan.md)） | LSP 直接读取 `SemanticModel` 且不复制检查逻辑，宏展开复用 `tsp-macro::expand_model` 产出的 `ExpandedModel`；Native 后端只消费 Core IR 输出可读 C11；同一程序在 JS 与 Native 上的可观察语义一致，并有差分回归记录。 |

### 4.3 旧测试迁移策略

按“测试最早能由哪一层拥有”分类迁移，而不是把旧测试整包搬到 CLI 端到端：

- 语法与解析用例归 `tsp-syntax`；符号、类型、`match`、Promise 用例归 `tsp-sema`。
- Core IR 去糖用例归 `tsp-ir`；编译期求值与宏展开用例归 `tsp-macro`；代码生成与运行用例归 `tsp-backend-js`。
- 纯行为断言的优先级高于旧输出快照；快照只在确认语义不变后更新。
- 标准库 `stdlib/std/*.d.tsp` 是 Phase 1 的固定语料，不能通过修改语料掩盖解析缺陷。
- 无法迁移的旧用例必须记录原因、责任阶段和替代覆盖，禁止直接删除或静默跳过。
- 旧分支只读保留；需要复用时按用例移植，不合并旧实现代码。

### 4.4 验收记录要求

- 每次阶段验收记录语料版本、执行命令、通过/失败统计和已确认差异。
- 失败基线必须绑定具体测试与预期诊断，不能只记录“数量减少”。
- 跨阶段回归由下游阶段复跑上游核心用例，确保层间契约没有被绕过。
- 验收记录随阶段提交保留；未满足门禁的阶段不能标记为完成。

### 4.5 回归验收机制

1. **单一语义路径**：每项语言行为只在一个层实现；测试定位到该层，避免三层各修一遍。
2. **阶段快照与差分**：语法诊断、语义诊断、Core IR 形态和 JS 运行结果分别建立回归样本；
   对旧版差异逐条确认是缺陷修复或有记录的语言变更。
3. **权限矩阵**：编译期求值统一按常量、编译期、普通宏、异步宏四种 `EvalCapabilities`
   组合验收，验证能力隔离而不是验证四套实现。
4. **端到端闭环**：Phase 4 起每个核心语言特性至少有一条从源码到 JS 执行的用例，并保留
   对应语义层和 IR 层单测；不以外层通过掩盖下层错误。
5. **体量门禁**：每个阶段评审单文件行数、模块 `//!` 注释和依赖方向；发现跨层引用或
   语义复制时先修正架构，不记入技术债后继续堆功能。

## 5. 最终验收清单

- [x] 所有 crate 依赖严格符合第 2 节单向图，无环、无反向依赖。
- [x] 所有语法树节点能对应到 `grammar.ebnf`，语法层没有语义判断（10/10 `stdlib/std/*.d.tsp` 零诊断通过）。
- [x] 所有语法糖在 `tsp-ir` 去糖一次，JS（`tsp-backend-js`）与 Native（`tsp-backend-c`）后端均只消费 `CoreProgram`，并通过双后端逐字节差分测试。
- [x] 注解求值、编译期执行与宏共用同一 `tsp-macro` 解释器与 `EvalCapabilities`，该解释器只执行 `tsp-ir` Core IR。
- [x] `SemanticModel` 只读且已被 `tsp-lsp` 直接复用（支持真实 stdlib `.d.tsp` 跳转与 TS 风格 Hover + JSDoc）；`tsp-lsp` 的宏展开直接复用 `tsp_macro::expand_model` 产出的 `ExpandedModel`，不复制检查逻辑；`CoreProgram` 已被 JS 与 C11 两种后端消费。
- [ ] 从 `codex/spec-completion`（`12aca8c`）按域增量迁移剩余 1900+ 历史边界回归用例。
- [x] 全部 crate 零 `clippy -D warnings` 告警、`cargo fmt --check` 通过、构建产物 `target/` 从 115 GB 降至 ~1 GB 级别。
