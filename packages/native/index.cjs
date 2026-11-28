'use strict'

const implementation = require('./binding.cjs')

if (
  typeof implementation.parse !== 'function'
  || typeof implementation.analyze !== 'function'
  || typeof implementation.signatureHelp !== 'function'
) {
  throw new TypeError(
    'The TSP napi binding does not expose parse/analyze/signatureHelp',
  )
}

const target = typeof implementation.__napiBindingTarget === 'string'
  ? implementation.__napiBindingTarget
  : 'native'
const backend = target === 'native' ? 'native' : 'wasi'

module.exports = {
  parse(source) {
    return JSON.parse(implementation.parse(source))
  },
  analyze(source) {
    return JSON.parse(implementation.analyze(source))
  },
  signatureHelp(source, offset) {
    const result = implementation.signatureHelp(source, offset)
    return result === null ? null : JSON.parse(result)
  },
  version() {
    return implementation.version()
  },
  getBackend() {
    return backend
  },
  backend,
}
