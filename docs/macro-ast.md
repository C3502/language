# Macro AST runtime

[`stdlib/std/ast.d.tsp`](../stdlib/std/ast.d.tsp) is the public contract. Macro
bodies and quote interpolations use the ordinary type checker. `fn.name` on a
`Node` reports **E3043** on `name`, including in the LSP. A macro whose body fails
type checking is not executed. Invocation arguments are checked against the
macro declaration in their lexical scope, and an invalid invocation is skipped
without disabling a valid call to the same macro elsewhere.
Raw `quote { ... }` text is not checked until it is emitted and re-analyzed.

`Node` declares only `getSourcePosition()`, `clone()` and `toString()`. A macro
that needs the annotated function's name can use the concrete declaration API:

```tsp
import type { FunctionDeclaration, Node } from "std/ast"

macro inspect(fn: FunctionDeclaration): Node {
  const name = fn.getIdentifier()?.getName() ?? ""
  return fn
}
```

## Layout

| Location | Responsibility |
| --- | --- |
| `crates/tsp-macro/src/macro_ast/core.rs` | Shared `AstNode` and handle, source positions, cloning, rendering, and checked member dispatch. Parser-only state is not stored as dynamic properties. |
| `crates/tsp-macro/src/macro_ast/{kind,dispatch,member_contract}.rs` | Generated runtime kinds, operation dispatch, and declared member shapes. |
| `crates/tsp-macro/src/macro_ast/nodes/*.rs` | One operation file per non-readonly interface: declarations, statements, expressions, type nodes, patterns, class/interface members, and support and semantic types. |
| `crates/tsp-macro/tests/ast_contract/nodes/*.rs` | Matching per-interface tests, run by `tests/ast_contract.rs`. |
| `crates/tsp-macro/src/expand/{ast_bridge,hygiene,rewrite}.rs` | Convert parser targets, apply quote hygiene, and reparse the result with source provenance. The body of a quote is still represented as source text with separate origin ranges, not structured AST child slots. |

The 130 runtime-kind files include abstract interfaces (for example, `Node`
and `Statement`) and non-syntax values (for example, `Diagnostic` and `Type`).
Each of the 114 readonly interfaces is the static view of its matching
non-readonly interface: the pair shares one runtime file and storage, with
the type checker enforcing readonly access. There is no dynamic fallback for
AST field reads, writes or indexes. A declared but unimplemented operation
traps as `UnsupportedAstOperation` with the qualified operation name.
A declared method can be bound without executing it. `undefined` is reserved
for legitimate absent values, such as the source position of a synthesized
identifier or the name of an anonymous default-exported function.

Macro evaluation and diagnostic reporting run before JS or native emission.
Macro declarations and the helper functions synthesized within their bodies
are omitted from runtime output. Quote splicing carries hygiene and exact
source origins independently of the text returned by `toString()`.

## Contract coverage

The [contract manifest](../crates/tsp-macro/src/macro_ast/contract_manifest.json)
lists all interfaces, direct and inherited signatures, factories, enums and
the free function, with per-operation status. Inherited rows repeat the API
for each descendant; the following counts are rows, not unique operations.

| Contract | Implemented | Unsupported |
| --- | ---: | ---: |
| Factories | 103 | 0 |
| Direct member rows | 833 | 0 |
| Inherited member rows | 1,692 | 0 |
| Enums | 9 | 0 |
| Free functions | 1 | 0 |

All forms have runtime dispatch and contract coverage: concrete declaration,
statement, expression, type, pattern and member nodes; the abstract category
and readonly views inherited by their descendants; `SourceFile` statements;
`QuoteExpression`; semantic `Type` variants and `TypeChecker`; the macro
context; every enum; and every factory. The manifest is the API-by-API source
of truth because regeneration follows changes to `std/ast`.

`UnsupportedAstOperation` is still the defensive result for a missing
implementation or a runtime shape that does not satisfy an operation. It is
not an expected result for any operation marked `implemented` in the current
manifest. Tests execute concrete and inherited views in addition to checking
the generated inventory, so a broad status-table entry cannot by itself count
as proof that a descendant or optional target shape works.

## Extending one node

1. Implement its declared operations in the corresponding `nodes/` file.
   Register those operations through its `OPERATIONS` constant and keep
   source and child state private. Extend `clone_node` for new mutable child
   storage so copies are detached.
2. Add positive, inherited-view, readonly-view and invalid-shape tests to the
   corresponding test file. The generated inventory independently checks
   every factory, direct row and inherited row against the manifest.
3. Update the implemented-member and overload signature tables in
   `tools/extract_ast_contract.py`, then regenerate the manifest and dispatch
   tables. The generator scaffolds missing node files without rewriting
   existing implementations or tests.

```sh
python3 tools/extract_ast_contract.py
python3 tools/generate_ast_nodes.py
python3 tools/extract_ast_contract.py --check
python3 tools/generate_ast_nodes.py --check
cargo test -p tsp-macro --test ast_contract
```
