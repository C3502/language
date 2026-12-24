'use strict'

const fs = require('node:fs')
const path = require('node:path')
const { version: VERSION } = require('./package.json')

const STDLIB_DIR = __dirname
const STDLIB_FILES = Object.freeze([
  Object.freeze({ specifier: 'std', file: 'std/index.d.tsp' }),
  Object.freeze({ specifier: 'std/types', file: 'std/types.d.tsp' }),
  Object.freeze({ specifier: 'std/operator', file: 'std/operator.d.tsp' }),
  Object.freeze({ specifier: 'std/collections', file: 'std/collections.d.tsp' }),
  Object.freeze({ specifier: 'std/async', file: 'std/async.d.tsp' }),
  Object.freeze({ specifier: 'std/math', file: 'std/math.d.tsp' }),
  Object.freeze({ specifier: 'std/time', file: 'std/time.d.tsp' }),
  Object.freeze({ specifier: 'std/encoding', file: 'std/encoding.d.tsp' }),
  Object.freeze({ specifier: 'std/ast', file: 'std/ast.d.tsp' }),
  Object.freeze({ specifier: 'std/process', file: 'std/process.d.tsp' }),
])

function version() {
  return VERSION
}

function resolveStdlibSpecifier(specifier) {
  return STDLIB_FILES.find(entry => entry.specifier === specifier)?.file ?? null
}

function resolveStdlibPath(specifier) {
  const file = resolveStdlibSpecifier(specifier)
  return file === null ? null : path.join(__dirname, file)
}

function getStdlibFiles() {
  return STDLIB_FILES.map(entry => ({
    ...entry,
    source: fs.readFileSync(path.join(STDLIB_DIR, entry.file), 'utf8'),
  }))
}

module.exports = {
  STDLIB_FILES,
  getStdlibFiles,
  resolveStdlibPath,
  resolveStdlibSpecifier,
  version,
}
