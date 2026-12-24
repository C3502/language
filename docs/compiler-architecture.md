# 编译器模块边界

本文档约束 TSP 编译器前端和后端的文件职责。文件可以继续拆分，但新的实现应当落在拥有该职责的模块中。

约定：`foo.rs` 是稳定入口和 facade，只保留类型再导出、阶段入口和跨子模块 glue；具体实现放在 `foo/` 下的职责模块。子模块通过 `pub(super)` 暴露给同族模块，不对外泄漏内部状态。

## 总体依赖方向

```text
输入源码
  -> 词法分析和语法分析
  -> AST
  -> 目标过滤、宏展开、项目链接
  -> 解析和类型检查
  -> tree shaking
  -> 后端 lowering
  -> JavaScript 或 Native 输出
```

- `tsp-core` 只负责语言语义和与后端无关的 AST、诊断、项目图和类型信息。
- `tsp-backend-js` 和 `tsp-backend-native` 只消费 `tsp-core` 的 AST 和语义结果。
- `tsp-core` 不依赖任何后端 crate。
- 后端之间不共享具体输出实现。需要共享的语义应先进入 `tsp-core`，需要共享的运行时协议应通过明确的数据结构表达。

## 前端文件规范

### 入口和语法层

| 文件 | 职责 |
| --- | --- |
| `crates/tsp-core/src/lib.rs` | 对外编译入口和 facade，只组合阶段，不承载具体语义算法 |
| `crates/tsp-core/src/lexer.rs` | 字符流到 token，负责位置和 Unicode 词法规则 |
| `crates/tsp-core/src/parser.rs` | 语法分析 facade：公共 parse API、`ParseResult`、quote 类型环境和 lexer/lookahead 胶水；实现位于 `parser/` |
| `crates/tsp-core/src/ast.rs` | AST 数据结构和稳定的 AST 公共接口 |
| `crates/tsp-core/src/ast_helpers.rs` | 前端和后端共享的 AST 命名/绑定辅助函数（见“共享 AST 辅助函数”） |
| `crates/tsp-core/src/ast_parse_api.rs` | AST 构造和解析 API 适配 |
| `crates/tsp-core/src/span.rs` | 源码位置和范围 |
| `crates/tsp-core/src/diagnostic.rs` | 诊断数据结构和严重级别 |

### 解析器实现（`parser/`）

| 文件 | 职责 |
| --- | --- |
| `parser/core.rs` | `Parser` 构造、入口、注解和顶层 statement 分派 |
| `parser/declarations.rs` | 声明、class 成员、参数和绑定模式解析 |
| `parser/expressions.rs` | 表达式、箭头函数、字面量和 match 解析 |
| `parser/lookahead.rs` | 前瞻谓词和试探性类型参数解析 |
| `parser/patterns.rs` | pattern 解析 |
| `parser/quote_types.rs` | quote 类型环境、quote category 名称映射和 quote 形状匹配 |
| `parser/quotes.rs` | quote 表达式解析、规范化和恢复 |
| `parser/statements.rs` | statement 和控制流解析 |
| `parser/token_helpers.rs` | `Parser` 共享状态、宏签名扫描、token/模板前缀辅助和运算符映射 |
| `parser/tokens.rs` | token 游标和期望检查辅助 |
| `parser/types.rs` | 类型节点、类型成员和类型运算符解析 |

`parser.rs` 中的 `impl Parser` 只保留公共入口和跨模块共享的辅助；新的语法规则放进对应职责文件，方法使用 `pub(super)` 可见性。

### 语义准备阶段

| 文件 | 职责 |
| --- | --- |
| `annotations.rs` | 注解语义 facade；实现位于 `annotations/` |
| `target.rs` | 编译目标过滤 facade；实现位于 `target/` |
| `target/model.rs` | Platform、Architecture、EvaluationPhase 和 CompilationTarget 模型 |
| `target/conditions.rs` | 条件注解集合和条件实现候选模型 |
| `target/filter.rs` | 过滤入口和 `FilteredSource` |
| `target/statements.rs` | statement、声明和成员过滤 |
| `target/nested.rs` | 嵌套 statement 过滤 |
| `target/expressions.rs` | 表达式、block、binding pattern 和类型节点过滤 |
| `target/selection.rs` | 条件实现选择、专用性和条件集合解析 |
| `target/annotations.rs` | 条件注解合法性校验和辅助函数 |
| `target/host.rs` | 宿主平台和架构推断 |
| `compile_time.rs` | 编译期执行 facade；实现位于 `compile_time/` |
| `compile_time/model.rs` | 求值上下文、模块状态、预算和键模型 |
| `compile_time/context.rs` | 上下文构造、常量导入和导出函数解析 |
| `compile_time/errors.rs` | 求值错误和可选链辅助 |
| `compile_time/indexing.rs` | 模块声明索引和函数注册 |
| `compile_time/evaluator.rs` | 编译期求值器与求值执行 |
| `compile_time/helpers.rs` | 模式绑定、数值解析和缓存键辅助 |
| `macros.rs` | 宏展开 facade；实现位于 `macros/` |
| `macro_imports.rs` | 宏模块导入和模块源加载 |
| `project.rs` | 项目文件、模块图和链接环境 facade；实现位于 `project/` |
| `tree_shake.rs` | tree shaking facade；实现位于 `tree_shake/` |
| `validation.rs` | 语义校验 facade；实现位于 `validation/` |
| `stdlib.rs` | 标准库 facade：对外再导出标准库导出表、契约表和查询 API；实现位于 `stdlib/` |
| `stdlib_sources.rs` | 标准库元数据和源码供给 |

这些模块可以产生 AST、项目链接数据和诊断，但不应直接生成 JavaScript 或 LLVM IR。

#### `annotations/`

| 文件 | 职责 |
| --- | --- |
| `annotations/model.rs` | 注解数据模型（retention、target、注解记录） |
| `annotations/semantics.rs` | 注解语义解释和内置宏环境 |
| `annotations/constants.rs` | 编译期常量值求值（含 UTF-16 字符串） |
| `annotations/environment.rs` | 注解环境和声明作用域 |
| `annotations/validator.rs` | 注解校验 facade；实现位于 `validator/` |
| `annotations/constant_strings.rs` | 编译期常量字符串集合 |
| `annotations/constraints.rs` | 注解约束检查 |
| `annotations/metadata.rs` | 注解元数据读取 |
| `annotations/nominal.rs` | 名义类型声明作用域 |

#### `annotations/validator/`

| 文件 | 职责 |
| --- | --- |
| `validator/state.rs` | validator 状态、诊断入口和 statement 遍历 |
| `validator/statements.rs` | for-each 等语句子结构校验 |
| `validator/members.rs` | class/interface 成员和参数注解校验 |
| `validator/declarations.rs` | 注解声明、宏声明和宏返回类型校验 |
| `validator/annotations_meta.rs` | 注解目标、注解参数、meta 注解和条件宏参数校验 |
| `validator/constants_eval.rs` | 注解常量调用与表达式求值 |
| `validator/constants_ops.rs` | 常量一元/二元运算、匹配、模板和成员求值 |

#### `macros/`

| 文件 | 职责 |
| --- | --- |
| `macros/model.rs` | 宏数据模型、函数值和类型描述 |
| `macros/ast_factory.rs` | 宏生成的 AST 节点构造 |
| `macros/expansion.rs` | 宏展开入口和展开过程中的诊断 |
| `macros/member_access.rs` | 宏内成员访问 |
| `macros/quote_substitution.rs` | quote 插值与替换 |
| `macros/quotes.rs` | quote 解析和执行 |
| `macros/runtime.rs` | 宏运行时辅助 |
| `macros/semantic.rs` | 宏语义求值 |
| `macros/source_render.rs` | 宏源码渲染 |
| `macros/substitute.rs` | 宏参数替换 |
| `macros/types.rs` | 宏类型系统和类型运算 |
| `macros/value_types.rs` | 宏值的运行时类型 |
| `macros/world.rs` | 宏执行世界（已加载宏模块、设置） |
| `macros/evaluator.rs` | 宏求值器 facade；实现位于 `macros/evaluator/` |
| `macros/evaluator/binding.rs` | 绑定解构 |
| `macros/evaluator/builtins.rs` | 内置函数 |
| `macros/evaluator/calls.rs` | 调用求值 |
| `macros/evaluator/context.rs` | 求值上下文 |
| `macros/evaluator/expressions.rs` | 表达式求值 |
| `macros/evaluator/members.rs` | 成员访问求值 |
| `macros/evaluator/scopes.rs` | 作用域栈 |
| `macros/evaluator/statements.rs` | statement 求值 |

#### `project/`

| 文件 | 职责 |
| --- | --- |
| `project/model.rs` | 项目、模块和链接环境的数据模型 |
| `project/linked.rs` | linked module 物化和跨模块类型链接 |
| `project/module_graph.rs` | 模块图构建和文件依赖 |
| `project/module_resolver.rs` | 模块路径解析和导入命名空间 |
| `project/exports.rs` | 导出收集和导出解析 |
| `project/extension_initialization.rs` | 扩展初始化顺序分析 |

#### `tree_shake/`

| 文件 | 职责 |
| --- | --- |
| `tree_shake/model.rs` | tree shaking 数据模型 |
| `tree_shake/resolver.rs` | 模块路径解析、入口查找和声明名称辅助 |
| `tree_shake/purity.rs` | 纯度和副作用判断 |
| `tree_shake/scanner.rs` | 引用扫描 |
| `tree_shake/activity.rs` | 活动声明标记 |
| `tree_shake/output.rs` | 剪枝后的模块输出 |

#### `stdlib/`

| 文件 | 职责 |
| --- | --- |
| `stdlib.rs` | facade：只做 `pub use` 再导出，保持 `tsp_core::stdlib::*` 的公共 API 不变 |
| `stdlib/model.rs` | 标准库数据模型（`StdExport`、`StdEnumMember`、`StdMember`、`StdTypeContract`）和通用常量/判定（prelude、语言类型、接口名、operator 协议、`is_interface_name`、`core_export_uses_declaration`） |
| `stdlib/exports.rs` | 各标准库模块（`std`、`std:types`、`std:collections` 等）的导出表，以及 `module_exports`、`export`、`enum_members`、`type_contract`、`contract_member` 等查询 API |
| `stdlib/contracts.rs` | 标准库类型契约成员表（Array、Map、Set、String、Int、Float、Boolean、Promise、Error 等）和枚举成员表（PromiseSettledResult、IteratorResult、Target 类枚举等），只包含声明式数据 |
| `stdlib/ast.rs` | AST 节点类型导出表（`AST_NODE_TYPE_NAMES`、抽象节点名、辅助导出和 `exports()`） |

规则：

- `stdlib/` 只包含声明式数据表和纯查询函数，不依赖 resolver、宏执行或任何后端。
- 子模块之间的共享常量用 `pub(super)`；对外只有 `stdlib.rs` facade 的 `pub use` 是稳定 API。
- 新增标准库符号时，类型/契约数据放 `model.rs` 或 `contracts.rs`，模块导出条目放 `exports.rs`，不要新增跨文件 glob 依赖。
- `contracts.rs` 是纯数据表，行数较大但不含算法；新增成员应追加到对应类型分组的表里，不引入业务逻辑。

#### `validation/`

| 文件 | 职责 |
| --- | --- |
| `validation/validator.rs` | 校验入口和声明级校验 |
| `validation/members.rs` | 成员、重载和接口成员诊断 |
| `validation/match_coverage.rs` | match 覆盖和穷尽性检查 |
| `validation/heritage.rs` | 继承和协议实现校验 |
| `validation/statements.rs` | statement 和控制流校验 |
| `validation/visitors.rs` | 嵌套校验 visitor 和 AST 遍历 |
| `validation/helpers.rs` | 校验共享辅助函数 |

### 解析器（resolver）

`crates/tsp-core/src/resolve.rs` 只保留 `Resolution`、公共入口和 resolver facade；数据模型和通用辅助位于 `crates/tsp-core/src/resolve/` 下的支撑模块，resolver 方法位于 `crates/tsp-core/src/resolve/resolver/`。

| 文件 | 职责 |
| --- | --- |
| `resolve/std_support.rs` | std 类型/导出名称映射和 linked export 类型规范化 |
| `resolve/binding.rs` | 绑定与声明模型：BindingKind、TypeBinding、命名空间绑定和 TypeArity |
| `resolve/static_type.rs` | StaticType、结构属性、函数签名和字面量模型 |
| `resolve/member_model.rs` | class、enum 和成员访问模型 |
| `resolve/contracts.rs` | 类成员契约、callable 契约和兼容性模型 |
| `resolve/state.rs` | Resolver 状态、作用域、上下文和 flow 状态 |
| `resolve/match_support.rs` | match 值键、数值规范化、MatchDomain 和 match 覆盖收集 |
| `resolve/helpers.rs` | 模式绑定类型、导入绑定、运算符协议和签名策略辅助 |
| `resolve/substitution.rs` | 类型节点替换和类型显示标签 |
| `resolve/signatures.rs` | callable 签名构造、参数计数和显示名称 |
| `resolve/callable_flow.rs` | 可调用流分析（返回/拒绝路径） |
| `resolve/instantiated_heritage.rs` | 实例化继承关系 |
| `resolve/match_payload.rs` | match payload 类型分析 |
| `resolve/runtime_descriptors.rs` | runtime descriptor 需求分析 |
| `resolve/type_keys.rs` | 类型键和 alpha 规范化 |

| 文件 | 职责 |
| --- | --- |
| `lifecycle.rs` | resolver 初始化、作用域栈和预置类型 |
| `namespaces.rs` | namespace 声明、成员和 re-export |
| `imports.rs` | import、linked module 和跨模块类型物化 facade；实现位于 `imports/` |
| `declarations.rs` | 声明注册、绑定和类型别名 |
| `heritage.rs` | class/interface 继承和协议契约 |
| `members.rs` | receiver、成员视图、match 域和 override facade；实现位于 `members/` |
| `types.rs` | 静态类型 interning、结构类型和类型键 facade；实现位于 `types/` |
| `inference.rs` | 泛型推断 facade；实现位于 `inference/` |
| `promises.rs` | Promise、async 和公共表达式结果类型 |
| `operators.rs` | 运算符协议和索引读取 |
| `assignments.rs` | 赋值目标、解构和索引写入 |
| `bindings.rs` | 函数、类型节点、命名空间和绑定查找 |
| `calls.rs` | 调用检查 facade；实现位于 `calls/` |
| `compatibility.rs` | 结构兼容性和 variance facade；实现位于 `compatibility/` |
| `checks.rs` | 可赋值检查、cast 和 runtime descriptor |
| `statements.rs` | statement、循环、try 和 match 解析 facade；实现位于 `statements/` |
| `callable_resolution.rs` | 函数、class、enum、宏和 type computation 解析 |
| `assignment_resolution.rs` | readonly、enum 和命名空间赋值检查 |
| `expressions.rs` | 表达式遍历和剩余成员检查 |

#### `resolve/resolver/statements/`

| 文件 | 职责 |
| --- | --- |
| `statements/context.rs` | 当前作用域、resolver context 和 statement 列表入口 |
| `statements/dispatch.rs` | statement 分类分派和 export 解析 |
| `statements/variables.rs` | 变量声明、初始化和 annotated callable binding |
| `statements/iteration.rs` | for/for-of/for-in 绑定、迭代器协议和元素类型 |
| `statements/promise.rs` | await、Promise error 收集和 fallible release 错误路由 |
| `statements/types.rs` | 泛型 class 和 canonical type name 辅助 |
| `statements/loop_try.rs` | loop body、try/catch 作用域和 catch pattern 类型 |
| `statements/match_resolution.rs` | match pattern 绑定、narrowing 和覆盖判断 |
| `statements/blocks.rs` | block 作用域、refinement 和表达式尾值缓存 |

#### `resolve/resolver/imports/`

| 文件 | 职责 |
| --- | --- |
| `imports/predeclare.rs` | statement 绑定预声明 |
| `imports/local.rs` | 本地 import 预声明、初始化和命名空间声明 |
| `imports/linked_predeclare.rs` | linked import 的预声明、缺失导入诊断和 alias 绑定 |
| `imports/linked_types.rs` | linked module 类型注册、namespace 成员和 type query 成员 |
| `imports/namespace.rs` | linked namespace 物化 |
| `imports/semantic.rs` | linked export 语义、函数/class 返回值和 linked 值静态类型 |
| `imports/initialization.rs` | 初始化错误类型和诊断节点构造 |
| `imports/static_types.rs` | linked export/type path/value path 的静态类型解析 |
| `imports/rewrite_types.rs` | linked 类型节点、类型参数和 quote 类型规范化 |
| `imports/rewrite_declarations.rs` | linked function、class、interface、enum 和 type alias 重写 |
| `imports/rewrite_expressions.rs` | linked 表达式重写 |

#### `resolve/resolver/calls/`

| 文件 | 职责 |
| --- | --- |
| `calls/conditional.rs` | 条件函数名称、不可用诊断与 callable contract 查找 |
| `calls/context.rs` | 上下文回调、参数类型解析和宏参数上下文 |
| `calls/generic.rs` | 泛型调用参数、函数契约和隐式泛型调用检查 |
| `calls/inference.rs` | 调用推断失败诊断和参数计数检查 |
| `calls/arguments.rs` | spread 参数、rest 参数和调用参数序列检查 |
| `calls/static_call.rs` | 静态函数签名、静态类型和 namespace 调用检查 |
| `calls/interfaces.rs` | interface、intersection interface 和 callable 实例兼容性 |
| `calls/methods.rs` | 方法重载、method contract 和 intersection method 检查 |
| `calls/promises.rs` | Promise 静态/实例方法调用检查 |
| `calls/compatibility.rs` | 签名兼容性和参数静态类型接受关系 |

#### `resolve/resolver/compatibility/`

| 文件 | 职责 |
| --- | --- |
| `compatibility/static_types.rs` | 静态类型兼容性与 named type shape 判定 |
| `compatibility/structural.rs` | 结构类型、property/index contract 和 named/structural 双向满足 |
| `compatibility/variance.rs` | 泛型参数、callable、type function、对象和 match 的 variance 检查 |
| `compatibility/renaming.rs` | 泛型参数重命名后的静态类型兼容 |
| `compatibility/signatures.rs` | 函数签名可赋值性 |
| `compatibility/runtime_descriptors.rs` | runtime descriptor、annotation descriptor 和 callback descriptor 记录 |
| `compatibility/unresolved.rs` | 未解析类型引用和 cast 保真检查 |
| `compatibility/descriptors.rs` | 注解和静态类型 descriptor 渲染 |
| `compatibility/casting.rs` | cast domain、cast 兼容性和静态类型显示 |

#### `resolve/resolver/inference/`

| 文件 | 职责 |
| --- | --- |
| `inference/call_return.rs` | 可调用返回值推断和 AST category 返回类型 |
| `inference/arguments.rs` | 静态调用参数、上下文参数与绑定收集 |
| `inference/generics.rs` | 泛型替换、约束推断、签名替换和重载专用性判断 |
| `inference/calls.rs` | 调用替换和上下文返回类型推断 |
| `inference/spreads.rs` | spread 展开、rest 参数和数组字面量展开 |
| `inference/unification.rs` | 泛型实参统一与推断辅助 |
| `inference/constructors.rs` | 构造器、class 构造结果和 constructor utility 推断 |
| `inference/queries.rs` | match 表达式和 static type query 结果 |
| `inference/type_queries.rs` | namespace、macro 与 linked module 的 type query 解析 |
| `inference/utilities.rs` | constructor static type、标准类型 utility 和参数 tuple/forms 生成 |

#### `resolve/resolver/types/`

| 文件 | 职责 |
| --- | --- |
| `types/intern.rs` | 类型 interning 和类型存储 |
| `types/linked_types.rs` | linked module 类型物化 |
| `types/contracts.rs` | 协议/契约类型 |
| `types/assignability.rs` | 可赋值性与兼容关系 |
| `types/bindings.rs` | 类型绑定和泛型替换 |
| `types/callables.rs` | callable 类型和签名 |
| `types/type_nodes.rs` | 类型节点解析 |
| `types/indexed_access.rs` | 索引访问类型 |
| `types/type_computation.rs` | 类型计算 |
| `types/queries.rs` | 类型查询和谓词 |

#### `resolve/resolver/members/`

| 文件 | 职责 |
| --- | --- |
| `members/core.rs` | 成员解析核心视图 |
| `members/disposal.rs` | using / disposal 协议成员 |
| `members/compatibility.rs` | 成员兼容性 |
| `members/receivers.rs` | receiver 类型和 this 视图 |
| `members/nullish.rs` | nullish 和非空视图 |
| `members/access.rs` | 成员访问和可见性 |
| `members/match_domains.rs` | match 判别域 |
| `members/overrides.rs` | override 和重写检查 |

resolver 的扩展模块使用 `Resolver` 的内部状态，但不会重新定义解析入口。新增语义应放入已有职责文件，无法归类时先拆出新的职责模块。

## 后端文件规范

### JavaScript 后端

| 文件 | 职责 |
| --- | --- |
| `crates/tsp-backend-js/src/lib.rs` | 公共 API、项目加载和最终输出组合 |
| `crates/tsp-backend-js/src/emit.rs` | emitter 数据结构和输出 facade |
| `crates/tsp-backend-js/src/emit/emitter.rs` | JavaScript emitter facade；实现位于 `emit/emitter/` |
| `crates/tsp-backend-js/src/modules.rs` | 模块图、导出收集和 bundle 绑定 |
| `crates/tsp-backend-js/src/runtime.rs` | JavaScript runtime helper 注册和依赖 |
| `crates/tsp-backend-js/src/names.rs` | 标识符冲突处理和生成名 |

#### `emit/emitter/`

| 文件 | 职责 |
| --- | --- |
| `emitter/core.rs` | emitter 构造、完成和公共辅助 |
| `emitter/declarations.rs` | function、variable、class、enum 和 namespace emission |
| `emitter/descriptors.rs` | interface 和类型描述符 emission |
| `emitter/exports.rs` | export 和 bundle 边界 emission |
| `emitter/expressions.rs` | 表达式、箭头函数、match 和赋值目标 emission |
| `emitter/imports.rs` | import 绑定和标准 import emission |
| `emitter/overloads.rs` | overload 注册和包装函数 emission |
| `emitter/patterns.rs` | pattern 编译和类型检查 emission |
| `emitter/scopes.rs` | 命名、作用域和内置 receiver 跟踪 |
| `emitter/statements.rs` | statement、控制流和 using emission |

JavaScript 文本拼接只进入 `emit/emitter/`。模块图分析和名称分配不能隐藏在单个表达式 emission 分支中。

### Native 后端

| 文件 | 职责 |
| --- | --- |
| `crates/tsp-backend-native/src/lib.rs` | 公共 API 和模块导出 |
| `crates/tsp-backend-native/src/mir.rs` | MIR facade、公共 MIR 类型导出和 lowering 入口 |
| `crates/tsp-backend-native/src/mir/model.rs` | MIR 数据模型和 `MirBuilder` 状态 |
| `crates/tsp-backend-native/src/mir/model/lowering.rs` | lowering facade，声明子模块 |
| `crates/tsp-backend-native/src/mir/model/lowering/state.rs` | builder 状态、局部值种类和诊断 |
| `crates/tsp-backend-native/src/mir/model/lowering/module.rs` | 模块图 lowering 和内建 runtime 注册 |
| `crates/tsp-backend-native/src/mir/model/lowering/declarations.rs` | class、enum、namespace 和 overload 声明 lowering |
| `crates/tsp-backend-native/src/mir/model/lowering/statements.rs` | statement、import、variable 和 disposal lowering |
| `crates/tsp-backend-native/src/mir/model/lowering/generators.rs` | generator 状态机 lowering |
| `crates/tsp-backend-native/src/mir/model/lowering/functions.rs` | function、closure、parameter 和返回值 lowering |
| `crates/tsp-backend-native/src/mir/model/lowering/loops.rs` | loop、iterable 和 assignment target lowering |
| `crates/tsp-backend-native/src/mir/model/lowering/expressions.rs` | 表达式 lowering facade；实现位于 `expressions/` |
| `crates/tsp-backend-native/src/mir/model/lowering/expressions/core.rs` | 核心表达式 lowering |
| `crates/tsp-backend-native/src/mir/model/lowering/expressions/match_expr.rs` | match 表达式 lowering |
| `crates/tsp-backend-native/src/mir/model/lowering/expressions/overloads.rs` | overload 调用 lowering |
| `crates/tsp-backend-native/src/mir/model/lowering/expressions/stdlib.rs` | 标准库调用 lowering |
| `crates/tsp-backend-native/src/mir/model/lowering/expressions/types.rs` | 类型描述符 lowering |
| `crates/tsp-backend-native/src/emit.rs` | LLVM emission facade、输出选项和路径处理 |
| `crates/tsp-backend-native/src/emit/codegen.rs` | MIR 到 LLVM IR 的具体 code generation facade；实现位于 `emit/codegen/` |
| `crates/tsp-backend-native/src/modules.rs` | Native 项目模块加载和 tree shaking |
| `crates/tsp-backend-native/src/runtime*.rs` | runtime helper，按协议或标准库领域拆分 |
| `crates/tsp-backend-native/src/capture.rs` | closure capture 分析 |

#### `emit/codegen/`

| 文件 | 职责 |
| --- | --- |
| `codegen/module.rs` | 模块级 LLVM IR 布局、class 表和函数设置 |
| `codegen/statements.rs` | MIR statement 和 try/catch lowering |
| `codegen/expressions.rs` | 表达式、运算符和控制流表达式 lowering |
| `codegen/containers.rs` | 成员、索引、数组、enum、对象和 closure lowering |
| `codegen/calls.rs` | 直接调用、spread 和 closure 调用 lowering |
| `codegen/stdlib.rs` | 标准库 codegen facade；实现位于 `stdlib/` |
| `codegen/helpers.rs` | 值转换、字符串和 LLVM 寄存器辅助 |

#### `emit/codegen/stdlib/`

| 文件 | 职责 |
| --- | --- |
| `stdlib/support.rs` | 标准库调用的一般 word/kind/shape 辅助和 runtime 调用封装 |
| `stdlib/collections.rs` | Array、Map、Set 和 iterator 构造器/集合运算 lowering |
| `stdlib/typed_arrays.rs` | TypedArray 构造和 `Array.prototype.slice` lowering |
| `stdlib/call.rs` | 静态标准库调用分派：Int/Float/Math/Symbol/JSON/RegExp/Console 等 |
| `stdlib/json.rs` | `JSON.stringify` 的 MIR 值递归渲染 |
| `stdlib/instance.rs` | 标准库实例方法和重载方法 lowering |

MIR 是后端内部的稳定中间表示。AST 语义判断应在 lowering 阶段完成，LLVM 字符串和控制流标签只在 `emit/codegen/` 处理。

## 共享 AST 辅助函数

`crates/tsp-core/src/ast_helpers.rs` 是前端和后端唯一允许共享的 AST 命名/绑定工具集合：

- 导出名：`module_export_name`、`module_export_name_ref`、`member_name_key`、`type_member_name_key`。
- 绑定名收集：`collect_binding_names`、`collect_binding_names_set`、`binding_pattern_names`、`collect_pattern_names`、`pattern_names`。
- 诊断标签：`statement_kind_label`（小写形式，供后端诊断文本使用）。

规则：

- 只放“对同一 AST 结构做同名键/绑定名/诊断标签”的纯函数，不依赖 resolver、诊断上下文或项目状态。
- 新增共享 helper 前先确认前后端语义完全一致。仅名字相似但行为不同的辅助（例如运算符文本、路径规范化）不得机械合并，需逐项审查或保留在各自模块。
- 后端不得再复制这些实现，统一从 `tsp_core::ast_helpers` 导入。
- 函数必须是 `pub`（后端 crate 需要跨 crate 访问），并附带单测覆盖关键分支。

## 文件和可见性规则

- `lib.rs`、`mod.rs` 和 facade 文件只负责组合、导出和稳定入口。
- facade 保留原有公共性和 `pub(crate)` 再导出，不改变外部调用方的导入路径。
- 同族子模块之间用 `pub(super)` 暴露实现；只有确实需要跨阶段访问的符号才提升到 `pub(crate)`/`pub`。
- 跨阶段数据结构使用明确的 `pub` 类型。阶段内部状态保持私有或限制在所属模块树内。
- 子模块文件首行写职责注释（`//! <阶段>: <职责>`），避免出现无说明的大文件。
- 不为了复用而复制同一套 AST 遍历。重复遍历应提取到拥有该语义的数据层，或者明确命名为不同阶段的适配器。
- 解析、lowering 和 emission 不在同一函数中交叉执行。
- 新文件优先保持一个主要职责。文件持续增长时按方法族拆分，而不是按任意行数截断。
- 新增公共 API 时同步更新 facade 和对应测试入口。
- 测试按层放置。前端语义测试位于 `tsp-core/tests`，后端输出测试位于各后端 crate 的 `tests`。

## 当前拆分结果

本轮已经完成以下结构调整：

- `validation.rs`、`project.rs`、`annotations.rs`、`tree_shake.rs`、`macros.rs` 均已变成 facade，实现拆到同名目录下的职责模块。
- resolver 的 `types.rs`（约 5090 行）和 `members.rs`（约 4338 行）分别拆为 `types/`、`members/` 子模块。
- `resolve.rs`（约 3570 行）缩减为 facade，数据模型和辅助拆到 `resolve/` 下的 10 个支撑模块。
- `target.rs`（约 2718 行）缩减为 facade，目标过滤实现拆到 `target/` 下的 9 个职责模块。
- `compile_time.rs`（约 2511 行）缩减为 facade，求值上下文与求值器拆到 `compile_time/` 下的 6 个职责模块。
- `stdlib.rs`（约 2692 行）缩减为 21 行 facade，数据模型、导出表、类型契约和 AST 导出表拆到 `stdlib/` 下的 4 个职责模块。
- `parser.rs`（约 7217 行）缩减为 310 行 facade，quote 类型、token/模板前缀和共享 parser 状态拆到 `parser/` 下的 11 个职责模块。
- `annotations/validator.rs`（约 2706 行）缩减为 21 行 facade，校验状态、声明/成员/注解校验和常量求值拆到 `validator/` 下的 7 个职责模块。
- Native `emit/codegen/stdlib.rs`（约 2898 行）缩减为 10 行 facade，调用分派、集合、实例方法和 JSON lowering 拆到 `stdlib/` 下的 6 个职责模块。
- `resolve/resolver/inference.rs`（约 2849 行）缩减为 14 行 facade，调用返回、参数、泛型、spread、unification 和构造器推断拆到 `inference/` 下的 10 个职责模块。
- `resolve/resolver/calls.rs`（约 2722 行）缩减为 14 行 facade，条件函数、上下文、泛型、参数、静态调用、接口/方法、Promise 和兼容性检查拆到 `calls/` 下的 10 个职责模块。
- `resolve/resolver/imports.rs`（约 2525 行）缩减为 15 行 facade，本地/linked import、类型注册、语义解析、初始化错误和声明重写拆到 `imports/` 下的 11 个职责模块。
- `resolve/resolver/statements.rs`（约 2427 行）缩减为 13 行 facade，上下文、分派、变量、迭代、Promise、循环/try 和 match 解析拆到 `statements/` 下的 9 个职责模块。
- `resolve/resolver/compatibility.rs`（约 2375 行）缩减为 13 行 facade，静态/结构兼容、variance、签名、runtime descriptor 和 cast 判定拆到 `compatibility/` 下的 9 个职责模块。
- Native MIR lowering 的 `expressions.rs` 拆为 `expressions/` 子模块；`emit/codegen.rs`（约 6318 行）拆为 `emit/codegen/` 子模块。
- JavaScript `emit/emitter.rs`（约 3670 行）拆为 `emit/emitter/` 子模块。
- 前后端重复的 AST 命名/绑定辅助统一到 `crates/tsp-core/src/ast_helpers.rs`。
- `cargo fmt --all -- --check`、`cargo check --workspace --all-targets`、`cargo test --workspace --all-targets`、`git diff --check` 均通过（1962 passed, 103 ignored）。

后续继续整理时，优先处理仍未拆分且体量较大的文件：

- `crates/tsp-lsp/src/server.rs`（约 14500 行）和 `crates/tsp-lsp/src/analysis.rs`（约 10800 行）。

每次拆分都应先通过现有 workspace 测试，再继续改变内部边界。
