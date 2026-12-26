# Changelog

## 0.2.0

- Rewrote the language server as a native Rust LSP (`crates/tsp-lsp`) shared by the extension and the Node.js launcher.
- Added document highlights, folding ranges, selection ranges, document links, type definitions, workspace symbols, inlay hints, and range/delta semantic tokens.
- Added incremental UTF-16 text synchronization with dependency-aware diagnostics and request cancellation.
- Added the native C11 code generation backend alongside the JavaScript ES module backend.
- Added cross-platform VSIX packaging and release validation for 25 CLI targets (each bundling `tsp` and `tsp-lsp`) and 9 platform VSIX packages.

## 0.1.62

- Add the `std/process` module with `Console.log` for writing UTF-8 text to standard output.
- Add a minimal JavaScript backend that emits runnable Node.js ES modules from supported TSP programs.
- Complete `std/process` completion, hover, and definition support in the language server.

## 0.1.61

- Recognize bare members in ordinary enums as auto-numbered constants, including members named `String` or `Number`.

## 0.1.60

- Resolve operator protocols and `Ordering` from `std/operator`, including definitions in the bundled declarations.
- Use `@Transparent` for transparent enums and explicit initializers for constant enums.
- Offer completions and definition links for constant and tagged enum members. Treat transparent alternatives as type references.

## 0.1.59

- Resolve `.d.tsp` declaration files and open standard library definitions
  from the extension bundle.
- Load the extension and its language server directly from the packaged
  VSIX in the Extension Host CI check.

## 0.1.57

- Follow the v0.1.57 standard-library layout: `std`, `std/collections`,
  `std/async`, `std/binary`, `std/utils`, and `std/ast`.
- Validate standard-module imports and retain imported type arity.
- Add standard-library enum member validation, completion, hover, and semantic
  highlighting.
- Add full semantic tokens with a stable legend, decorator classification, and
  UTF-16 coordinates.

## 0.1.56

- Updated the language frontend to the v0.1.56 semantics.
- Restored immutable `type` aliases across the parser, resolver, and language server.
- Added duplicate/cyclic heritage validation and duplicate generic parameter diagnostics.
- Added document highlights and improved type-alias and standard-library highlighting.
- Added cross-file module definition lookup and incremental document sync.
- Added diagnostic phases and stable diagnostic codes.
- Added signature help, folding ranges, module document links, and recovery analysis
  for unfinished calls.
- Added selection ranges and active overload selection in signature help.
- Added compiler checks for type references, return paths, `override`, interface
  contracts, and duplicate or unreachable match arms.
- Added `private`/`protected`/static member checks, constructor visibility,
  abstract-class instantiation checks, and conservative enum/Boolean match
  exhaustiveness diagnostics.

## 0.1.0

- Initial TSP language registration and syntax highlighting.
- Added the `tsp-lsp` language client with diagnostics and language features.
- Added server discovery, restart, output, and VSIX packaging support.
