import type { AnalyzeResult, ModuleReference, Word } from 'tsp-native'

interface StringLiteral {
  start: number
  end: number
  value: string
}

export interface AnalysisModuleReference extends ModuleReference {
  isDynamic: boolean
}

export function moduleReferencesForAnalysis(
  analysis: AnalyzeResult,
  source: string,
): AnalysisModuleReference[] {
  const references = new Map<string, AnalysisModuleReference>()
  for (const reference of analysis.moduleReferences) {
    references.set(referenceKey(reference), {
      ...reference,
      isDynamic: false,
    })
  }

  const words = analysis.words
  for (const [index, word] of words.entries()) {
    if (word.text !== 'import' || word.member) {
      continue
    }
    const reference = dynamicReferenceFor(
      source,
      words,
      index,
      word,
    )
    if (reference) {
      references.set(referenceKey(reference), reference)
    }
  }

  return [...references.values()].sort(
    (left, right) =>
      left.span.start - right.span.start
      || left.span.end - right.span.end,
  )
}

function dynamicReferenceFor(
  source: string,
  words: Word[],
  index: number,
  word: Word,
): AnalysisModuleReference | undefined {
  let cursor = skipTrivia(source, word.span.end)
  if (source[cursor] !== '(') {
    return undefined
  }
  cursor = skipTrivia(source, cursor + 1)
  const literal = stringLiteralAt(source, cursor)
  if (!literal) {
    return undefined
  }
  cursor = skipTrivia(source, literal.end + 1)
  if (source[cursor] !== ')') {
    return undefined
  }
  return {
    span: {
      start: literal.start,
      end: literal.end,
    },
    source: literal.value,
    isTypeOnly: isTypeQueryImport(source, words, index, word),
    isDynamic: true,
  }
}

function isTypeQueryImport(
  source: string,
  words: Word[],
  index: number,
  word: Word,
): boolean {
  const previous = words[index - 1]
  return (
    previous?.text === 'typeof'
    && source.slice(previous.span.end, word.span.start).trim() === ''
  )
}

function skipTrivia(source: string, start: number): number {
  let cursor = start
  while (cursor < source.length) {
    const character = source[cursor]
    if (/\s/u.test(character ?? '')) {
      cursor += 1
      continue
    }
    if (character === '/' && source[cursor + 1] === '/') {
      const newline = source.indexOf('\n', cursor + 2)
      cursor = newline < 0 ? source.length : newline + 1
      continue
    }
    if (character === '/' && source[cursor + 1] === '*') {
      const close = source.indexOf('*/', cursor + 2)
      cursor = close < 0 ? source.length : close + 2
      continue
    }
    break
  }
  return cursor
}

function stringLiteralAt(
  source: string,
  start: number,
): StringLiteral | undefined {
  const quote = source[start]
  if (quote !== '"' && quote !== '\'') {
    return undefined
  }
  let raw = ''
  let cursor = start + 1
  while (cursor < source.length) {
    const character = source[cursor]!
    if (character === '\n' || character === '\r') {
      return undefined
    }
    if (character === '\\') {
      const next = source[cursor + 1]
      if (next === undefined) {
        return undefined
      }
      raw += decodeEscape(source, cursor, quote)
      cursor += 2
      continue
    }
    if (character === quote) {
      return {
        start: start + 1,
        end: cursor,
        value: raw,
      }
    }
    raw += character
    cursor += 1
  }
  return undefined
}

function decodeEscape(
  source: string,
  slash: number,
  quote: string,
): string {
  const next = source[slash + 1]!
  if (next === quote || next === '\\' || next === '/') {
    return next
  }
  if (next === 'n') {
    return '\n'
  }
  if (next === 'r') {
    return '\r'
  }
  if (next === 't') {
    return '\t'
  }
  return next
}

function referenceKey(reference: ModuleReference): string {
  return `${reference.span.start}:${reference.span.end}:${reference.source}`
}
