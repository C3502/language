# Rust 测试结构规范

本项目的 Rust 测试按验证边界分层，不按开发批次或历史波次命名。测试文件应让读者
能够从路径和测试名判断：被验证的能力、进入系统的边界，以及预期结果。

## 当前迁移状态

第一批结构重构已完成：

- `crates/tsp-syntax/tests/parser.rs` 保留为薄入口，按声明、语句、表达式、字面量、
  类型、模式、错误恢复和验证等能力拆分到 `tests/parser/`。
- `crates/tsp-sema/tests/type_check.rs` 保留为薄入口，按操作符、字面量、类、调用、
  协议、上下文推断、初始化、流程收窄和类型级行为拆分到 `tests/type_check/`。
- `tools/check_rust_test_layout.py` 和 `docs/rust-test-baseline.json` 提供测试数量、
  文件布局和 ignored 测试的非回归检查。

其余后端、LSP、IR 契约和历史批次文件继续按后续批次迁移；本轮不改变它们的测试语义。

## 测试分层

### Unit tests

放在实现旁边：

```text
crates/<crate>/src/<module>/tests.rs
crates/<crate>/src/<module>/tests/*.rs
```

用于私有函数、局部算法、状态转换和不需要公共 API 的边界测试。小模块可以保留内联
`#[cfg(test)] mod tests`；测试模块超过约 8 个测试或约 250 行时拆为独立文件。

### Component / integration tests

放在：

```text
crates/<crate>/tests/<capability>.rs
crates/<crate>/tests/<capability>/*.rs
```

入口文件保持为薄模块，让原有命令继续有效。例如 `cargo test -p tsp-syntax --test parser`
仍然由 `tests/parser.rs` 负责挂载 `tests/parser/` 下的能力模块。

### Contract tests

契约测试单独标记。`tsp-macro` 的 `ast_contract` 由生成器维护，生成的逐节点文件不与普通
人工测试合并，也不使用普通文件长度作为质量判断。

### E2E / protocol / backend tests

依赖 Node.js、clang、文件系统、进程或 JSON-RPC 的测试必须明确放在对应的 E2E 或协议
测试 target 中。它们不是 unit test，不应隐藏在通用 helper 中。

### Performance tests

性能回归测试保留独立的 `perf_regression` target。每个用例必须声明输入规模、测量项、
预算和实际输出；不能用“没有 panic”替代性能断言。

## 测试命名

优先使用描述行为和结果的动词：

```text
parses_...
rejects_...
recovers_...
resolves_...
infers_...
reports_...
lowers_...
evaluates_...
emits_...
executes_...
preserves_...
```

普通行为测试不再使用 `round*`、`wave*`、`track*`、`remediation*` 等历史批次作为文件
分类。`hardening`、`parity`、`perf_regression` 可以保留，因为它们描述测试性质。

## 单个测试的结构

测试应尽量保持 Arrange / Act / Assert 三段结构，并在失败消息中包含输入、阶段和实际值：

```rust
#[test]
fn parser_rejects_trailing_comma_in_type_match_arms() {
    // Arrange
    let source = "type Result = match T { A => X, }";

    // Act
    let result = parse(SourceId(0), source);

    // Assert
    let diagnostic = result
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code.as_deref() == Some("E1001"))
        .expect("trailing comma diagnostic");

    assert_eq!(diagnostic.severity, Severity::Error);
    assert!(diagnostic.message.contains("trailing comma"));
}
```

一个测试聚焦一个主要契约。错误测试至少应检查稳定的错误码、严重级别和主要 span；
不应只检查“没有 panic”，也不应只修改提示文字来让测试通过。

## 可量化门禁

运行测试布局 inventory：

```bash
python3 tools/check_rust_test_layout.py
```

生成或更新当前基线：

```bash
python3 tools/check_rust_test_layout.py \
  --write-baseline docs/rust-test-baseline.json
```

检查重构没有减少测试函数、增加 ignored 测试或减少外部测试文件：

```bash
python3 tools/check_rust_test_layout.py \
  --check-baseline docs/rust-test-baseline.json
```

覆盖率和性能预算仍使用 Cargo/LLVM 工具链单独验证：

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets --no-fail-fast
cargo test --release --test perf_regression -- --nocapture
```

测试结构重构的验收条件是：测试函数数量不下降、相关 target 全部通过、覆盖率不低于
重构前基线、性能预算不被无理由放宽，并且失败能够定位到具体能力模块。

说明：inventory 的 `test_source_lines` 对内联测试所在的生产文件采用保守的整文件计数；
它用于趋势比较，不代表精确的测试代码行数。
