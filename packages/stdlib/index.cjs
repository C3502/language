'use strict'

const fs = require('node:fs')
const path = require('node:path')

const VERSION = '0.1.57'
const STDLIB_DIR = __dirname
const STDLIB_FILES = Object.freeze([
  Object.freeze({ specifier: 'std', file: 'std/index.tsp' }),
  Object.freeze({ specifier: 'std/collections', file: 'std/collections.tsp' }),
  Object.freeze({ specifier: 'std/async', file: 'std/async.tsp' }),
  Object.freeze({ specifier: 'std/binary', file: 'std/binary.tsp' }),
  Object.freeze({ specifier: 'std/utils', file: 'std/utils.tsp' }),
  Object.freeze({ specifier: 'std/ast', file: 'std/ast.tsp' }),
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
