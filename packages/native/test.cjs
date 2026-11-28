'use strict'

const assert = require('node:assert/strict')
const tsp = require('./index.cjs')

const parsed = tsp.parse('const answer = 42;')
assert.equal(parsed.ok, true)
assert.equal(parsed.statements[0].kind, 'VariableStatement')
assert.equal(parsed.statements[0].name, 'answer')

const source = 'const emoji = "😀";\nconst copy = emoji;\n'
const analysis = tsp.analyze(source)
assert.equal(analysis.ok, true)
const declaration = analysis.declarations.find(
  candidate => candidate.name === 'emoji',
)
assert.ok(declaration)
assert.deepEqual(declaration.span, { start: 6, end: 11 })
assert.equal(typeof tsp.version(), 'string')

console.warn(`TSP napi ${tsp.version()} loaded through ${tsp.getBackend()}`)
