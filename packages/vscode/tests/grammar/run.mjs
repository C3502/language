import fs from 'node:fs/promises'
import module from 'node:module'
import process from 'node:process'
import url from 'node:url'
import oniguruma from 'vscode-oniguruma'
import vsctm from 'vscode-textmate'

const require = module.createRequire(import.meta.url)
const fixturePath = url.fileURLToPath(new URL('./basic.test.tsp', import.meta.url))
const grammarPath = url.fileURLToPath(
  new URL('../../syntaxes/tsp.tmLanguage.json', import.meta.url),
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
    const actual = Array.from({ length: line.length }, () => [grammar.scopeName])

    for (const token of tokens) {
      for (let index = token.startIndex; index < token.endIndex; index++) {
        actual[index] = token.scopes
      }
    }

    for (let index = assertion.start; index < assertion.end; index++) {
      const scopes = actual[index] ?? [grammar.scopeName]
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
