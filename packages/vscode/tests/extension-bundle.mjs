import assert from 'node:assert/strict'
import fs from 'node:fs'
import moduleModule from 'node:module'
import path from 'node:path'
import process from 'node:process'
import url from 'node:url'

const testRoot = path.dirname(url.fileURLToPath(import.meta.url))
const packageRoot = path.resolve(testRoot, '..')
const bundlePath = path.join(packageRoot, 'dist', 'extension.cjs')
const source = fs.readFileSync(bundlePath, 'utf8')
const builtins = new Set(moduleModule.builtinModules)
const runtimeDependencies = new Set()

for (const match of source.matchAll(/\brequire\((['"])([^'"]+)\1\)/g)) {
  const request = match[2]
  if (request === 'vscode') {
    continue
  }
  const bareSpecifier = request.replace(/^node:/, '')
  if (builtins.has(bareSpecifier)) {
    continue
  }
  runtimeDependencies.add(request)
}

assert.deepEqual(
  [...runtimeDependencies],
  [],
  'The extension bundle must not require packages that are absent from the '
  + 'VSIX. Add runtime dependencies to pack.deps.alwaysBundle.',
)

process.stdout.write(
  '[extension-bundle] no packaged runtime dependencies outside vscode\n',
)

for (const removed of [
  'extension.browser.mjs',
  'browser-worker.mjs',
  'tsp-native.wasm32-wasip1.wasm',
]) {
  assert.equal(
    fs.existsSync(path.join(packageRoot, 'dist', removed)),
    false,
    `${removed} must not be produced by the Node-only extension build`,
  )
}

const serverRoot = path.join(packageRoot, 'server')
assert.equal(
  fs.existsSync(path.join(serverRoot, 'native')),
  false,
  'the bundled server must not contain legacy native bindings',
)

const languageServerRoot = path.join(serverRoot, 'language-server')
assert.ok(
  fs.statSync(path.join(languageServerRoot, 'bin.cjs')).isFile(),
  'the bundled language-server launcher must exist',
)

const lspBinaryName = process.platform === 'win32' ? 'tsp-lsp.exe' : 'tsp-lsp'
const lspBinary = path.join(languageServerRoot, lspBinaryName)
const lspStat = fs.statSync(lspBinary)
assert.ok(lspStat.isFile() && lspStat.size > 0, 'the bundled tsp-lsp must exist')

for (const relative of [
  'stdlib/std/index.d.tsp',
  'stdlib/std/collections.d.tsp',
  'stdlib/std/operator.d.tsp',
]) {
  const file = path.join(languageServerRoot, relative)
  const stat = fs.lstatSync(file)
  assert.equal(
    stat.isSymbolicLink(),
    false,
    `${relative} must be copied as a real file, not a symlink`,
  )
  assert.ok(stat.isFile() && stat.size > 0, `${relative} must be non-empty`)
}

process.stdout.write(
  '[extension-bundle] Node extension and bundled language server are self-contained\n',
)
