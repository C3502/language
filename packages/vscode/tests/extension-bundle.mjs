import assert from 'node:assert/strict'
import fs from 'node:fs'
import moduleModule from 'node:module'
import path from 'node:path'
import process from 'node:process'
import url from 'node:url'

const testRoot = path.dirname(url.fileURLToPath(import.meta.url))
const bundlePath = path.resolve(testRoot, '..', 'dist', 'extension.cjs')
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
