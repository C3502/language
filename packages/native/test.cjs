'use strict'

const assert = require('node:assert/strict')
const tsp = require('./index.cjs')

const parsed = tsp.parse('const answer = 42;')
assert.equal(parsed.ok, true)
assert.equal(parsed.statements[0].kind, 'VariableStatement')
assert.equal(parsed.statements[0].name, 'answer')

for (const source of [
  'const value = { field: 1 }',
  'const value = { field: "unfinished',
  'const value = { field: 1e! }',
]) {
  const brace = source.indexOf('{')
  const diagnostics = [{
    code: 'parse-error',
    message: 'expected an expression, found `{`',
    phase: 'parse',
    span: { start: brace, end: brace + 1 },
  }]
  assert.deepEqual(tsp.parse(source), { ok: false, diagnostics, statements: [] })
  assert.deepEqual(tsp.analyze(source).diagnostics, diagnostics)
}

const source = 'const emoji = "😀";\nconst copy = emoji;\n'
const analysis = tsp.analyze(source)
assert.equal(analysis.ok, true)
const declaration = analysis.declarations.find(
  candidate => candidate.name === 'emoji',
)
assert.ok(declaration)
assert.deepEqual(declaration.span, { start: 6, end: 11 })
assert.equal(typeof tsp.version(), 'string')

const factory = 'export class Box { count: Number = 0 }\nexport function box() { return new Box() }'
const consumer = 'import { box, Box as Result } from "./factory"\nconst value = box()\nconst count = value.count\nconst invalid: String = count'
assert.deepEqual(tsp.indexExports(factory).map(symbol => symbol.label), ['Box', 'box'])
assert.equal(tsp.indexExports('export * from "./factory"'), null)
const checked = tsp.analyzeEditorProject(JSON.stringify([{ path: 'app.tsp', source: consumer }]), name => name === 'factory.tsp' ? factory : undefined)
assert.ok(checked.diagnostics.some(issue => issue.code === 'initializer-type-mismatch'))
const bindings = checked.analyses[0].analysis.declarations
assert.equal(bindings.find(decl => decl.name === 'value').typeName, 'Result')
assert.equal(bindings.find(decl => decl.name === 'count').typeName, 'Number')

const semanticTokens = tsp.semanticTokens(source, 'linux', 'x64')
assert.equal(semanticTokens[0].tokenType, 'keyword')
const copyStart = source.indexOf('copy')
assert.ok(
  semanticTokens.some(
    token =>
      token.tokenType === 'variable'
      && token.span.start === copyStart
      && token.span.end === copyStart + 'copy'.length,
  ),
)
assert.deepEqual(tsp.semanticTokens('const value = ;'), [])
assert.deepEqual(tsp.semanticTokenTypes(), [
  'namespace',
  'class',
  'interface',
  'enum',
  'type',
  'typeParameter',
  'function',
  'method',
  'variable',
  'parameter',
  'property',
  'enumMember',
  'decorator',
  'keyword',
  'annotation',
  'macro',
])

const projectDiagnostics = tsp.checkProject(
  JSON.stringify([
    {
      path: 'project/main.tsp',
      source: [
        'import { missing } from "./nowhere"',
        'import { absent } from "./types"',
        'import { Plain } from "./types"',
        'import type { runtimeValue } from "./values"',
        'import { conflict } from "./barrel"',
        'export * as MissingNamespace from "./nowhere"',
      ].join('\n'),
    },
    {
      path: 'project/types.tsp',
      source: 'export interface Plain {}',
    },
    {
      path: 'project/values.tsp',
      source: 'export const runtimeValue = 1',
    },
    {
      path: 'project/barrel.tsp',
      source: 'export * from "./left"\nexport * from "./right"',
    },
    {
      path: 'project/left.tsp',
      source: 'export const conflict = 1',
    },
    {
      path: 'project/right.tsp',
      source: 'export const conflict = 2',
    },
  ]),
)
const projectCodes = new Set(projectDiagnostics.map(diagnostic => diagnostic.code))
assert.equal(projectCodes.has('module-not-found'), true)
assert.equal(projectCodes.has('module-export-kind'), true)
assert.equal(projectCodes.has('ambiguous-export'), true)
assert.equal(projectCodes.has('module-export-missing'), true)
assert.equal(
  projectDiagnostics.filter(diagnostic => diagnostic.code === 'module-not-found').length,
  2,
)

console.warn(`TSP napi ${tsp.version()} loaded through ${tsp.getBackend()}`)
