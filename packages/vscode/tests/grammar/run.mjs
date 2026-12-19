import fs from 'node:fs/promises'
import module from 'node:module'
import process from 'node:process'
import url from 'node:url'
import oniguruma from 'vscode-oniguruma'
import vsctm from 'vscode-textmate'

const require = module.createRequire(import.meta.url)
const fixturesDirectory = url.fileURLToPath(new URL('.', import.meta.url))
const grammarPath = url.fileURLToPath(
  new URL('../../syntaxes/tsp.tmLanguage.json', import.meta.url),
)
const languageConfigPath = url.fileURLToPath(
  new URL('../../language-configuration.json', import.meta.url),
)

main().catch((error) => {
  console.error(error instanceof Error ? error.message : error)
  process.exitCode = 1
})

async function main() {
  const wasm = await fs.readFile(
    require.resolve('vscode-oniguruma/release/onig.wasm'),
  )
  await oniguruma.loadWASM(
    wasm.buffer.slice(wasm.byteOffset, wasm.byteOffset + wasm.byteLength),
  )

  const grammarText = await fs.readFile(grammarPath, 'utf8')
  const grammar = JSON.parse(grammarText)
  validatePatterns(grammar)
  const languageConfig = JSON.parse(await fs.readFile(languageConfigPath, 'utf8'))
  validateLanguageConfiguration(languageConfig)

  const registry = new vsctm.Registry({
    onigLib: Promise.resolve({
      createOnigScanner: patterns => new oniguruma.OnigScanner(patterns),
      createOnigString: value => new oniguruma.OnigString(value),
    }),
    loadGrammar: async scopeName =>
      scopeName === grammar.scopeName
        ? vsctm.parseRawGrammar(grammarText, grammarPath)
        : null,
  })

  const loaded = await registry.loadGrammar(grammar.scopeName)
  if (!loaded) {
    throw new Error(`Unable to load ${grammar.scopeName}`)
  }

  const fixtureNames = (await fs.readdir(fixturesDirectory))
    .filter(name => name.endsWith('.test.tsp'))
    .sort()
  if (fixtureNames.length === 0) {
    throw new Error(`${fixturesDirectory}: no .test.tsp grammar fixtures found`)
  }

  let assertions = 0
  for (const fixtureName of fixtureNames) {
    assertions += await runFixture(
      url.fileURLToPath(new URL(fixtureName, import.meta.url)),
      loaded,
      grammar.scopeName,
    )
  }

  process.stdout.write(
    `TSP grammar assertions passed (${assertions} assertions, ${fixtureNames.length} fixtures)\n`,
  )
}

async function runFixture(fixturePath, loaded, scopeName) {
  const fixture = await fs.readFile(fixturePath, 'utf8')
  const lines = fixture.split(/\r?\n/)
  const entries = []
  const tokenizedLines = new Map()
  let sourceLine = -1
  let ruleStack = vsctm.INITIAL

  for (const [lineIndex, line] of lines.entries()) {
    if (line.startsWith('// SYNTAX TEST')) {
      continue
    }

    const marker = parseMarker(line)
    if (marker) {
      if (sourceLine < 0) {
        throw new Error(`${fixturePath}:${lineIndex + 1}: assertion has no source line`)
      }
      entries.push({
        ...marker,
        line: sourceLine,
      })
      continue
    }

    sourceLine = lineIndex
    const result = loaded.tokenizeLine(line, ruleStack)
    ruleStack = result.ruleStack
    tokenizedLines.set(lineIndex, result.tokens)
  }

  let failures = 0
  for (const assertion of entries) {
    const line = lines[assertion.line]
    const tokens = tokenizedLines.get(assertion.line)
    const actual = Array.from({ length: line.length }, () => [scopeName])

    for (const token of tokens) {
      for (let index = token.startIndex; index < token.endIndex; index++) {
        actual[index] = token.scopes
      }
    }

    for (let index = assertion.start; index < assertion.end; index++) {
      const scopes = actual[index] ?? [scopeName]
      for (const expected of assertion.expected) {
        const wanted = !expected.startsWith('-')
        const scope = wanted ? expected : expected.slice(1)
        if (scopes.includes(scope) !== wanted) {
          failures++
          console.error(
            `${fixturePath}:${assertion.line + 1}:${index + 1}: expected ${wanted ? '' : 'no '}${scope}, got ${scopes.join(' ')}`,
          )
          break
        }
      }
    }
  }

  if (failures > 0) {
    throw new Error(`${failures} grammar assertion(s) failed`)
  }
  process.stdout.write(`TSP grammar assertions passed (${fixturePath})\n`)
  return entries.length
}

function validatePatterns(value, path = '$') {
  if (!value || typeof value !== 'object') {
    return
  }

  for (const [key, entry] of Object.entries(value)) {
    const nextPath = `${path}.${key}`
    if (
      (key === 'match' || key === 'begin' || key === 'end')
      && typeof entry === 'string'
    ) {
      try {
        const scanner = new oniguruma.OnigScanner([entry])
        scanner.dispose()
      }
      catch (error) {
        throw new Error(`${grammarPath}: ${nextPath}: ${error.message}`)
      }
    }
    else {
      validatePatterns(entry, nextPath)
    }
  }
}

function validateLanguageConfiguration(config) {
  const fail = (message) => {
    throw new Error(`${languageConfigPath}: ${message}`)
  }

  if (
    !config.comments
    || typeof config.comments.lineComment !== 'string'
    || !Array.isArray(config.comments.blockComment)
    || config.comments.blockComment.length !== 2
    || config.comments.blockComment.some(entry => typeof entry !== 'string')
  ) {
    fail('comments must define lineComment and a two-element blockComment')
  }

  if (
    !Array.isArray(config.brackets)
    || config.brackets.length === 0
    || config.brackets.some(
      pair => !Array.isArray(pair)
        || pair.length !== 2
        || pair.some(entry => typeof entry !== 'string'),
    )
  ) {
    fail('brackets must be a non-empty array of string pairs')
  }

  if (
    !Array.isArray(config.autoClosingPairs)
    || config.autoClosingPairs.length === 0
    || config.autoClosingPairs.some(
      pair => !pair
        || typeof pair !== 'object'
        || Array.isArray(pair)
        || typeof pair.open !== 'string'
        || typeof pair.close !== 'string',
    )
  ) {
    fail('autoClosingPairs must be a non-empty array of objects')
  }

  if (
    !config.indentationRules
    || typeof config.indentationRules.increaseIndentPattern !== 'string'
    || typeof config.indentationRules.decreaseIndentPattern !== 'string'
  ) {
    fail('indentationRules must define increase and decrease patterns')
  }
  validateRegex(config.indentationRules.increaseIndentPattern, 'indentationRules.increaseIndentPattern')
  validateRegex(config.indentationRules.decreaseIndentPattern, 'indentationRules.decreaseIndentPattern')
  if (config.indentationRules.unIndentedLinePattern !== undefined) {
    validateRegex(config.indentationRules.unIndentedLinePattern, 'indentationRules.unIndentedLinePattern')
  }

  if (!Array.isArray(config.onEnterRules) || config.onEnterRules.length === 0) {
    fail('onEnterRules must be a non-empty array')
  }
  for (const [index, rule] of config.onEnterRules.entries()) {
    if (
      !rule
      || typeof rule.beforeText !== 'string'
      || !rule.action
      || !['none', 'indent', 'indentOutdent', 'outdent'].includes(rule.action.indent)
    ) {
      fail(`onEnterRules[${index}] must define beforeText and a valid indent action`)
    }
    validateRegex(rule.beforeText, `onEnterRules[${index}].beforeText`)
    for (const key of ['afterText', 'previousLineText']) {
      if (rule[key] !== undefined) {
        if (typeof rule[key] !== 'string') {
          fail(`onEnterRules[${index}].${key} must be a string`)
        }
        validateRegex(rule[key], `onEnterRules[${index}].${key}`)
      }
    }
  }
}

function validateRegex(pattern, path) {
  try {
    new RegExp(pattern).test('')
  }
  catch (error) {
    throw new Error(`${languageConfigPath}: ${path}: ${error.message}`)
  }
}

function parseMarker(line) {
  if (!line.startsWith('//')) {
    return null
  }

  const start = line.indexOf('^')
  if (start < 2) {
    return null
  }

  let end = start
  while (line[end] === '^') {
    end++
  }
  if (line[end] !== ' ') {
    return null
  }

  const expected = line.slice(end + 1).trim().split(/\s+/)
  if (expected.length === 0 || expected[0].length === 0) {
    return null
  }

  return { end, expected, start }
}
