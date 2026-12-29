# TSP Native 后端架构规划（`tsp-backend-c`）

> 本文定义 TSP 原生后端（CLI 入口：`--target native`）的目标架构、运行时契约与分阶段验收门禁。
> 与 [`compiler-architecture.md`](compiler-architecture.md) 保持完全一致：后端只消费 `tsp_ir::CoreProgram`，编译期宏通过 `tsp_macro` 统一准备，绝不回查 AST，绝不重复实现语言去糖。

## 1. 选型结论：Core IR → 可读 C11 Target

- **可读可调试**：支持 `tsp build <file> --target native --emit-c` 直接输出整洁缩进的 C11 代码；调试阶段直接打开 `clang -std=c11 -Wall -Wextra -Werror -fsanitize=address,undefined` 捕获越界、悬空指针与未定义行为。
- **零重型 Rust 依赖**：`crates/tsp-backend-c` 的发射器只消费 `tsp-diagnostics`、`tsp-ir`、`tsp-sema`；外层编译入口额外依赖 `tsp-macro` 统一处理编译期宏。目标平台代码生成与 `-O2` 优化全部交由系统 `cc`/`clang`。
- **不锁死未来**：由于所有语言糖均在 `tsp-ir` 去糖完毕，未来如需增加 `tsp-backend-cranelift`（零外部 C 编译器分发或 JIT），可与 `tsp-backend-c` 并行共存而无需修改前端与 IR。

## 2. 核心运行时设计

### 2.1 值表示（Tagged Value，拒绝脆弱 NaN-boxing）

```c
typedef enum {
  TSP_VAL_UNDEFINED = 0,
  TSP_VAL_NULL,
  TSP_VAL_BOOL,
  TSP_VAL_INT,   // 完整 64 位有符号整数 int64_t
  TSP_VAL_FLOAT, // IEEE 754 double
  TSP_VAL_OBJ,   // TspHeader*（String / Array / Tuple / Object / Enum / Closure / Promise / Map / Set）
} TspValTag;

typedef struct {
  TspValTag tag;
  union {
    bool b;
    int64_t i;
    double f;
    TspHeader *obj;
  } as;
} TspValue;
```

所有堆对象共享 `TspHeader { TspObjKind kind; uint32_t type_id; uint8_t gc_mark; TspHeader *gc_next; }`，`instanceof` 与受检查 `as` 通过静态生成的类继承链与接口表 O(1) 判定。

### 2.2 内存管理与双模式 GC（告别黑盒自研 GC）

`runtime/tsp_alloc.c` 仅暴露极薄接口（`tsp_gc_init` / `tsp_alloc` / `tsp_gc_collect` / `tsp_gc_push_roots` / `tsp_gc_pop_roots`）：

- **生产模式（`-DTSP_USE_BOEHM_GC -lgc`）**：`driver.rs` 自动探测系统 `bdw-gc`（`pkg-config bdw-gc` 或常见库路径），存在时优先链接工业级 Boehm GC；
- **零外部依赖回退模式（默认）**：内置约 220 行完全透明可审计的 **Shadow-Stack Mark-Sweep GC**，支持循环引用回收且 100% 兼容 AddressSanitizer / UBSan。

### 2.3 Checked 64 位整数、Trap 与异步错误流

- **Checked `Int`**：使用 `__builtin_add_overflow` / `__builtin_sub_overflow` / `__builtin_mul_overflow`；整数除法使用 C11 原生向零截断，除以 `0` 或 `INT64_MIN / -1` 调用 `tsp_trap`。
- **`Trap`**：`tsp_trap(msg)` 打印故障信息至 stderr 并直接 `exit(1)`，天然不可被任何用户 `try/catch` 捕获（对齐规范 1.14.1）。
- **`try/catch/finally` 与 `Promise`**：拒绝 `setjmp/longjmp` 的未定义行为风险；使用显式 `TspResult { bool rejected; TspValue value; }` 传递拒绝状态，配合结构化 `if (r.rejected) goto catch_L;` 与统一 `finally` 清理块。

## 3. 目录与模块边界

```text
crates/tsp-backend-c/
├── Cargo.toml                 # 依赖 tsp-diagnostics, tsp-ir, tsp-macro, tsp-sema
├── src/
│   ├── lib.rs                 # emit_c / compile_native / NativeOptions
│   ├── driver.rs              # 调用系统 cc/clang 编译链接，自动探测 bdw-gc，支持 --emit-c / -O2 / ASan
│   └── emit/
│       ├── mod.rs             # CEmitter 状态与 C11 组装流程
│       ├── names.rs           # C11 关键字避让与可读标识符映射
│       ├── types.rs           # 类表、接口表、枚举表、RuntimeTypeDesc 常量表
│       ├── decl.rs            # 前置声明、函数、类构造器/方法/物化默认方法、全局与模块初始化
│       ├── stmt.rs            # 全部 10 种 CoreStmt（显式 try/catch/finally、标签循环、根帧）
│       └── expr.rs            # 全部 ~18 种 CoreExprKind
├── runtime/                   # 独立纯 C11 文件（Rust 用 include_str! 内嵌，支持 clangd 与直接单测）
│   ├── tsp_runtime.h          # TspValue / TspHeader / 公共 API 声明
│   ├── tsp_alloc.c            # Boehm GC / Shadow-Stack Mark-Sweep 双模式分配器
│   ├── tsp_int_float.c        # Checked i64、位运算、f64 与格式化
│   ├── tsp_string.c           # 不可变字符串、UTF-16 length、拼接、比较
│   ├── tsp_object.c           # 类实例、方法分派、稳定绑定、Enum、RTTI instanceof/cast
│   ├── tsp_collections.c      # Array（越界 Trap）、Tuple、Map、Set、Iterator
│   ├── tsp_promise.c          # 单线程协作式 Promise / 微任务队列 / Timer
│   └── tsp_std.c              # Console、Math、Process、Error、Json 等标准库桥接
└── tests/
    ├── e2e_native.rs          # 编译 TSP → C11 → clang → 运行原生二进制 + ASan/UBSan 验收
    └── parity_js_native.rs    # JS vs Native 双后端差分回归测试
```

## 4. 里程碑与验收门禁

| 里程碑 | 范围 | 验收门禁 |
| --- | --- | --- |
| **N1** | `tsp-backend-c` 核心管线 + 核心 C Runtime（分配器、Int/Float、String、Object/Enum/Closure、Console）+ `tsp build/run --target native`（含 `--emit-c`） | `clang -std=c11 -Wall -Wextra -Werror -fsanitize=address,undefined` 零警告通过；跑通 Int/Float/Trap、重载、运算符协议、继承与默认方法、稳定方法绑定、标签枚举 + `match`、`using` LIFO、尾随闭包与捕获。 |
| **N2** | `tsp_collections.c`、`tsp_promise.c`、`tsp_std.c` 补全 + `parity_js_native.rs` | 跑通 Array 越界 Trap、`for...of`、Map/Set、`async`/`await`/`Promise` + `try/catch/finally`、多模块；同一批端到端测试在 JS 与 Native 后端的 stdout 与退出码 100% 一致。 |
| **N3** | Shadow-Stack GC 循环引用压测 + Boehm GC 开关验证 + 更新 `docs/compiler-architecture.md` | 循环引用内存回收测试通过、ASan/UBSan 零泄漏零越界、全 workspace `cargo test` + `clippy -D warnings` + `fmt --check` 全绿。 |
