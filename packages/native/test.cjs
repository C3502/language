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

const factory = 'export class Box { count: Int = 0 }\nexport function box() { return new Box() }'
const consumer = 'import { box, Box as Result } from "./factory"\nconst value = box()\nconst count = value.count\nconst invalid: String = count'
assert.deepEqual(tsp.indexExports(factory).map(symbol => symbol.label), ['Box', 'box'])
assert.equal(tsp.indexExports('export * from "./factory"'), null)
const checked = tsp.analyzeEditorProject(JSON.stringify([{ path: 'app.tsp', source: consumer }]), name => name === 'factory.tsp' ? factory : undefined)
assert.ok(checked.diagnostics.some(issue => issue.code === 'initializer-type-mismatch'))
const bindings = checked.analyses[0].analysis.declarations
assert.equal(bindings.find(decl => decl.name === 'value').typeName, 'Result')
assert.equal(bindings.find(decl => decl.name === 'count').typeName, 'Int')

const semanticTokens = tsp.semanticTokens(source, 'linux', 'x64')
assert.equal(semanticTokens[0].tokenType, 'variable')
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

const stdNamespaceSource = [
  'import { Console } from "std/process"',
  'import { Json, Base64 } from "std/encoding"',
  'Console.info("hi")',
  'const value = Json',
  'const encoded = Base64',
  '',
].join('\n')
const stdNamespaceTokens = tsp.semanticTokens(stdNamespaceSource, 'linux', 'x64')
for (const name of ['Console', 'Json', 'Base64']) {
  const starts = [...stdNamespaceSource.matchAll(new RegExp(`\\b${name}\\b`, 'g'))]
    .map(match => match.index)
  assert.equal(starts.length, 2, `expected import and use for ${name}`)
  for (const start of starts) {
    assert.ok(
      stdNamespaceTokens.some(
        token =>
          token.span.start === start
          && token.tokenType === 'namespace',
      ),
      `missing namespace token for ${name}`,
    )
  }
}

const quoteSource = [
  'class Interpolated {}',
  'const members = []',
  `const node: ClassDeclaration = quote { class \${Interpolated} { \${...members} } }`,
  '',
].join('\n')
const quoteAnalysis = tsp.analyze(quoteSource)
assert.equal(quoteAnalysis.ok, true)
assert.equal(quoteAnalysis.quoteScopes.length, 1)
const quoteScope = quoteAnalysis.quoteScopes[0]
assert.ok(
  quoteSource.slice(quoteScope.span.start, quoteScope.span.end)
    .includes(`class \${Interpolated} { \${...members} }`),
)
assert.deepEqual(
  quoteScope.interpolations.map(span =>
    quoteSource.slice(span.start, span.end),
  ),
  [`\${Interpolated}`, `\${...members}`],
)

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
