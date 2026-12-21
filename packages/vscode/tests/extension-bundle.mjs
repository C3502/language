import assert from 'node:assert/strict'
import fs from 'node:fs'
import moduleModule from 'node:module'
import path from 'node:path'
import process from 'node:process'
import url from 'node:url'

const testRoot = path.dirname(url.fileURLToPath(import.meta.url))
const bundlePath = path.resolve(testRoot, '..', 'dist', 'extension.cjs')
const browserBundlePath = path.resolve(
  testRoot,
  '..',
  'dist',
  'extension.browser.mjs',
)
const workerBundlePath = path.resolve(
  testRoot,
  '..',
  'dist',
  'browser-worker.mjs',
)
const source = fs.readFileSync(bundlePath, 'utf8')
const browserSource = fs.readFileSync(browserBundlePath, 'utf8')
const workerSource = fs.readFileSync(workerBundlePath, 'utf8')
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

assert.doesNotMatch(browserSource, /node:(?:fs|path|process|child_process)/u)
assert.doesNotMatch(browserSource, /vscode-languageclient\/node/u)
assert.doesNotMatch(browserSource, /from ['"]jsonc-parser/u)
assert.match(browserSource, /new Worker\(new URL\(["']\.\/browser-worker\.mjs/u)

assert.doesNotMatch(workerSource, /^\s*import\s.+from ['"][^./]/mu)
assert.doesNotMatch(workerSource, /require\(["'][^./]/u)
assert.match(
  workerSource,
  /new URL\(["']\.\/tsp-native\.wasm32-wasip1\.wasm["'], import\.meta\.url\)/u,
)
assert.ok(
  fs.existsSync(path.resolve(testRoot, '..', 'dist', 'tsp-native.wasm32-wasip1.wasm')),
  'the browser WASM asset must be next to the worker bundle',
)

process.stdout.write(
  '[extension-bundle] browser entry and worker are self-contained\n',
)
