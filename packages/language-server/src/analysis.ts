import type {
  AnalyzeResult,
  Declaration,
  OutlineSymbol,
  SourceSpan,
  Word,
} from 'tsp-native'

export interface Completion {
  label: string
  kind: number
  detail: string
}

const BUILTINS = [
  'Number',
  'String',
  'Boolean',
  'Error',
  'Promise',
  'Array',
  'Map',
  'Set',
  'Object',
  'Function',
  'AbortController',
  'AbortSignal',
  'NaN',
  'Infinity',
]

export function declarationIndexAt(
  analysis: AnalyzeResult,
  offset: number,
): number | undefined {
  let best: number | undefined
  for (const [index, declaration] of analysis.declarations.entries()) {
    if (!contains(declaration.span, offset)) {
      continue
    }
    if (
      best === undefined
      || declaration.span.end - declaration.span.start
      < analysis.declarations[best]!.span.end
      - analysis.declarations[best]!.span.start
    ) {
      best = index
    }
  }
  return best
}

export function resolveWord(
  analysis: AnalyzeResult,
  word: Word,
): number | undefined {
  const local = declarationIndexAt(analysis, word.span.start)
  if (
    local !== undefined
    && analysis.declarations[local]!.name === word.text
  ) {
    return local
  }

  if (word.member) {
    const receiver = word.receiver
      ? resolveName(analysis, word.receiver, word.span.start, false)
      : undefined
    const container
      = receiver === undefined
        ? undefined
        : analysis.declarations[receiver]!.typeName
          ?? analysis.declarations[receiver]!.name
    return resolveName(analysis, word.text, word.span.start, true, container)
  }

  return resolveName(analysis, word.text, word.span.start, false)
}

export function resolveName(
  analysis: AnalyzeResult,
  name: string,
  offset: number,
  member: boolean,
  container?: string,
): number | undefined {
  return member
    ? resolveMember(analysis, name, offset, container)
    : resolveLexical(analysis, name, offset)
}

export function references(
  analysis: AnalyzeResult,
  target: number,
  includeDeclaration: boolean,
): SourceSpan[] {
  const declaration = analysis.declarations[target]
  if (!declaration) {
    return []
  }

  const spans = analysis.words
    .filter(word => word.text === declaration.name)
    .filter(
      word =>
        includeDeclaration
        || !(
          word.span.start === declaration.span.start
          && word.span.end === declaration.span.end
        ),
    )
    .filter(word => resolveWord(analysis, word) === target)
    .map(word => word.span)
    .sort(compareSpans)

  return spans.filter(
    (span, index) =>
      index === 0
      || span.start !== spans[index - 1]!.start
      || span.end !== spans[index - 1]!.end,
  )
}

export function completions(
  analysis: AnalyzeResult,
  source: string,
  offset: number,
): Completion[] {
  const prefixStart = wordPrefixStart(source, offset)
  const prefix = source.slice(prefixStart, offset)
  const [member, receiver] = completionReceiver(source, prefixStart)
  const seen = new Set<string>()
  const result: Completion[] = []

  if (member) {
    let container: string | undefined
    if (receiver) {
      if (receiver === 'this' || receiver === 'super') {
        container = enclosingContainer(analysis, offset)
      }
      else {
        const resolved = resolveName(analysis, receiver, offset, false)
        container
          = resolved === undefined
            ? receiver
            : analysis.declarations[resolved]!.typeName
              ?? analysis.declarations[resolved]!.name
      }
    }

    for (const declaration of analysis.declarations) {
      if (
        !declaration.member
        || !declaration.name.startsWith(prefix)
        || !memberMatches(declaration, offset, container)
      ) {
        continue
      }
      if (!seen.has(declaration.name)) {
        seen.add(declaration.name)
        result.push({
          label: declaration.name,
          kind: declaration.completionKind,
          detail: declaration.detail,
        })
      }
    }
  }
  else {
    for (const declaration of analysis.declarations) {
      if (
        !declaration.lexical
        || !contains(declaration.scope, offset)
        || !declaration.name.startsWith(prefix)
      ) {
        continue
      }
      if (!seen.has(declaration.name)) {
        seen.add(declaration.name)
        result.push({
          label: declaration.name,
          kind: declaration.completionKind,
          detail: declaration.detail,
        })
      }
    }

    for (const builtin of BUILTINS) {
      if (builtin.startsWith(prefix) && !seen.has(builtin)) {
        seen.add(builtin)
        result.push({
          label: builtin,
          kind: 7,
          detail: 'built-in type or value',
        })
      }
    }
  }

  return result.sort((left, right) => compareText(left.label, right.label))
}

export function wordAt(
  analysis: AnalyzeResult,
  offset: number,
): Word | undefined {
  return analysis.words.find(
    word =>
      contains(word.span, offset)
      || (word.span.end === offset && word.span.start < offset),
  )
}

export function targetAt(
  analysis: AnalyzeResult,
  offset: number,
): number | undefined {
  const word = wordAt(analysis, offset)
  return word ? resolveWord(analysis, word) : undefined
}

export function declarationForWord(
  analysis: AnalyzeResult,
  word: Word,
): Declaration | undefined {
  const target = resolveWord(analysis, word)
  return target === undefined
    ? undefined
    : analysis.declarations[target]
}

export function isIdentifier(value: string): boolean {
  return /^[$_\p{ID_Start}][$\u200C\u200D\p{ID_Continue}]*$/u.test(value)
}

export function flattenOutline(
  outline: OutlineSymbol[],
  parent?: OutlineSymbol,
): Array<{ symbol: OutlineSymbol, parent?: OutlineSymbol }> {
  const result: Array<{ symbol: OutlineSymbol, parent?: OutlineSymbol }> = []
  for (const symbol of outline) {
    result.push({ symbol, parent })
    result.push(...flattenOutline(symbol.children, symbol))
  }
  return result
}

function resolveLexical(
  analysis: AnalyzeResult,
  name: string,
  offset: number,
): number | undefined {
  const candidates = analysis.declarations
    .map((declaration, index) => ({ declaration, index }))
    .filter(
      ({ declaration }) =>
        declaration.lexical
        && declaration.name === name
        && contains(declaration.scope, offset),
    )
    .sort((left, right) => {
      const leftContains = contains(left.declaration.span, offset) ? 0 : 1
      const rightContains = contains(right.declaration.span, offset) ? 0 : 1
      if (leftContains !== rightContains) {
        return leftContains - rightContains
      }
      const scopeDelta
        = spanLength(left.declaration.scope)
          - spanLength(right.declaration.scope)
      if (scopeDelta !== 0) {
        return scopeDelta
      }
      const leftBefore = left.declaration.span.start <= offset ? 0 : 1
      const rightBefore = right.declaration.span.start <= offset ? 0 : 1
      if (leftBefore !== rightBefore) {
        return leftBefore - rightBefore
      }
      return right.declaration.span.start - left.declaration.span.start
    })
  return candidates[0]?.index
}

function resolveMember(
  analysis: AnalyzeResult,
  name: string,
  offset: number,
  container?: string,
): number | undefined {
  let candidates = analysis.declarations
    .map((declaration, index) => ({ declaration, index }))
    .filter(
      ({ declaration }) =>
        declaration.member && declaration.name === name,
    )

  if (container !== undefined) {
    candidates = candidates.filter(({ declaration }) =>
      memberMatches(declaration, offset, container),
    )
  }
  else {
    candidates = candidates.filter(({ declaration }) =>
      declaration.containerSpan
        ? contains(declaration.containerSpan, offset)
        : false,
    )
  }

  if (candidates.length === 0 && container !== undefined) {
    candidates = analysis.declarations
      .map((declaration, index) => ({ declaration, index }))
      .filter(
        ({ declaration }) =>
          declaration.member
          && declaration.name === name
          && declaration.containerSpan !== null
          && contains(declaration.containerSpan, offset),
      )
  }

  return candidates.sort(
    (left, right) =>
      spanLength(left.declaration.scope)
      - spanLength(right.declaration.scope),
  )[0]?.index
}

function enclosingContainer(
  analysis: AnalyzeResult,
  offset: number,
): string | undefined {
  return analysis.declarations
    .filter(
      declaration =>
        (declaration.kind === 'class' || declaration.kind === 'interface')
        && contains(declaration.fullSpan, offset),
    )
    .sort(
      (left, right) =>
        spanLength(left.fullSpan) - spanLength(right.fullSpan),
    )[0]
    ?.name
}

function memberMatches(
  declaration: Declaration,
  offset: number,
  container?: string,
): boolean {
  if (container !== undefined) {
    return (
      declaration.container === container
      || declaration.container?.endsWith(`.${container}`) === true
    )
  }
  return declaration.containerSpan
    ? contains(declaration.containerSpan, offset)
    : false
}

function completionReceiver(
  source: string,
  prefixStart: number,
): [member: boolean, receiver: string | undefined] {
  let beforePrefix = source.slice(0, prefixStart).trimEnd()
  if (!beforePrefix.endsWith('.')) {
    return [false, undefined]
  }
  beforePrefix = beforePrefix.slice(0, -1).trimEnd()
  if (beforePrefix.endsWith('?')) {
    beforePrefix = beforePrefix.slice(0, -1).trimEnd()
  }
  const start = wordPrefixStart(source, beforePrefix.length)
  if (start === beforePrefix.length) {
    return [true, undefined]
  }
  return [true, source.slice(start, beforePrefix.length)]
}

function wordPrefixStart(source: string, offset: number): number {
  const characters = Array.from(source.slice(0, offset))
  let start = Math.min(offset, source.length)
  for (let index = characters.length - 1; index >= 0; index -= 1) {
    const character = characters[index]!
    if (!/^[\p{Alphabetic}\p{Number}_$]$/u.test(character)) {
      break
    }
    start -= character.length
  }
  return start
}

function contains(span: SourceSpan, offset: number): boolean {
  return span.start <= offset && offset < span.end
}

function spanLength(span: SourceSpan): number {
  return span.end - span.start
}

function compareSpans(left: SourceSpan, right: SourceSpan): number {
  return left.start - right.start || left.end - right.end
}

function compareText(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0
}
