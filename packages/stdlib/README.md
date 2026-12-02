# @tsp/stdlib

Bundled v0.1.61 TSP standard library declaration files.

The package exports stable specifier-to-file lookup helpers for editor tooling. It contains only
real `.d.tsp` declaration files under `std/`; runtime implementations are not part of this package.

```js
const { getStdlibFiles, resolveStdlibSpecifier, version } = require('@tsp/stdlib')

version() // "0.1.61"
resolveStdlibSpecifier('std/operator') // "std/operator.d.tsp"
resolveStdlibPath('std/ast') // absolute path inside the installed package
getStdlibFiles() // [{ specifier: "std", file: "std/index.d.tsp", source: "..." }, ...]
```
