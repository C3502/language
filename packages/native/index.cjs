'use strict'

const implementation = require('./binding.cjs')

if (
  typeof implementation.parse !== 'function'
  || typeof implementation.analyze !== 'function'
  || typeof implementation.indexExports !== 'function'
  || typeof implementation.semanticTokens !== 'function'
  || typeof implementation.semanticTokenTypes !== 'function'
  || typeof implementation.checkProject !== 'function'
  || typeof implementation.checkEditorProject !== 'function'
  || typeof implementation.signatureHelp !== 'function'
) {
  throw new TypeError(
    'The TSP napi binding does not expose parse/analyze/indexExports/semanticTokens/semanticTokenTypes/checkProject/checkEditorProject/signatureHelp',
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
  analyze(source, platform, architecture, evaluation, sourcePath) {
    return JSON.parse(
      implementation.analyze(source, platform, architecture, evaluation, sourcePath),
    )
  },
  indexExports(source, platform, architecture, evaluation, sourcePath) {
    return JSON.parse(implementation.indexExports(source, platform, architecture, evaluation, sourcePath))
  },
  semanticTokens(source, platform, architecture, evaluation, sourcePath) {
    return JSON.parse(
      implementation.semanticTokens(
        source,
        platform,
        architecture,
        evaluation,
        sourcePath,
      ),
    )
  },
  semanticTokenTypes() {
    return JSON.parse(implementation.semanticTokenTypes())
  },
  checkProject(sourcesJson, platform, architecture, evaluation) {
    return JSON.parse(
      implementation.checkProject(
        sourcesJson,
        platform,
        architecture,
        evaluation,
      ),
    )
  },
  checkEditorProject(sourcesJson, readSource, platform, architecture, evaluation) {
    return JSON.parse(implementation.checkEditorProject(sourcesJson, readSource, platform, architecture, evaluation))
  },
  analyzeEditorProject(sourcesJson, readSource, platform, architecture, evaluation) {
    return JSON.parse(implementation.checkEditorProject(sourcesJson, readSource, platform, architecture, evaluation, true))
  },
  signatureHelp(source, offset, sourcePath) {
    const result = implementation.signatureHelp(source, offset, sourcePath)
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
