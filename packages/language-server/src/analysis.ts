import type {
  AnalyzeResult,
  Declaration,
  OutlineSymbol,
  SourceSpan,
  Word,
} from 'tsp-native'
import type { StdMember, StdTypeContract } from './stdlib'
import type { StdDefinitionResolver } from './stdlib-definitions'
import { CompletionItemKind } from 'vscode-languageserver'
import { keywordDocs } from './documentation'
import {
  isStdSpecifier,
  STD_PRELUDE,
  stdAstTypeContract,
  stdContractMember,
  stdContractMemberCompletions,
  stdEnumMemberCompletions,
  stdEnumMembers,
  stdExport,
  stdExportCompletions,
  stdExportHasType,
  stdExportHasValue,
  stdModule,
  stdModuleCompletions,
  stdTypeContract,
  stdTypeContractForExport,
  stdValueEnumMembers,
} from './stdlib'
import { createStdDefinitionResolver } from './stdlib-definitions'

export interface Completion {
  label: string
  kind: number
  detail: string
  replacementSpan?: SourceSpan
}

let defaultStdDefinitions: StdDefinitionResolver | undefined

function defaultPreludeCompletions(prefix: string): Completion[] {
  try {
    defaultStdDefinitions ??= createStdDefinitionResolver()
  }
  catch {
    return []
  }
  const classes = defaultStdDefinitions.exportedClasses('std')
  return STD_PRELUDE
    .filter(name => name.startsWith(prefix) && classes?.has(name))
    .map(name => ({ label: name, kind: CompletionItemKind.Class, detail: `class ${name}` }))
}

export function isUsableAnalysis(analysis: AnalyzeResult): boolean {
  return (
    analysis.ok
    && (
      analysis.recovered
      || !analysis.diagnostics.some(diagnostic => diagnostic.phase === 'parse')
    )
  )
}

const BUILTIN_ANNOTATIONS = [
  'Target',
  'Retention',
  'Repeatable',
  'Inherited',
] as const

const BUILTIN_MACROS = [
  'Evaluation',
  'Platform',
  'Architecture',
] as const

const RESERVED_WORDS = new Set([
  'await',
  'break',
  'case',
  'catch',
  'class',
  'const',
  'continue',
  'debugger',
  'default',
  'delete',
  'do',
  'else',
  'enum',
  'export',
  'extends',
  'false',
  'finally',
  'for',
  'function',
  'if',
  'implements',
  'import',
  'in',
  'instanceof',
  'interface',
  'let',
  'new',
  'null',
  'private',
  'protected',
  'public',
  'return',
  'static',
  'super',
  'switch',
  'this',
  'throw',
  'true',
  'try',
  'typeof',
  'var',
  'void',
  'while',
  'with',
  'yield',
])

const TYPE_DECLARATION_KINDS = new Set([
  'class',
  'enum',
  'interface',
  'type alias',
])

const DECLARED_TYPE_SOURCE_KINDS = new Set([
  'constant',
  'field',
  'parameter',
  'property',
  'variable',
])

export function isTypeDeclaration(declaration: Declaration): boolean {
  return TYPE_DECLARATION_KINDS.has(declaration.kind)
}

export function declaredTypeFor(
  analysis: AnalyzeResult,
  declaration: Declaration,
): Declaration | undefined {
  if (isTypeDeclaration(declaration)) {
    return declaration
  }
  if (!DECLARED_TYPE_SOURCE_KINDS.has(declaration.kind)) {
    return undefined
  }
  const typeName = declaration.typeName
  if (!typeName) {
    return undefined
  }
  const resolved = resolvePath(analysis, typeName, declaration.span.start)
  return resolved?.kind === 'declaration'
    ? analysis.declarations[resolved.index]
    : undefined
}

interface DeclarationSpanIndex {
  order: number[]
  prefixMaxEnd: number[]
}

interface AnalysisIndex {
  declarationsByName: Map<string, number[]>
  memberDeclarationsByName: Map<string, number[]>
  namespaceMembersByKey: Map<string, Array<AnalyzeResult['namespaceMembers'][number]>>
  namespaceDeclarationsByPath: Map<string, number[]>
  namespaceSpanIndex: DeclarationSpanIndex
  typeSpanIndex: DeclarationSpanIndex
  spanIndex: DeclarationSpanIndex
  declarationsByEnd: number[]
  wordsByText: Map<string, Word[]>
  resolveCache: Map<string, number | null>
}

const analysisIndexes = new WeakMap<AnalyzeResult, AnalysisIndex>()

function buildSpanIndex(
  declarations: Declaration[],
  indexes: number[],
  useFullSpan: boolean,
): DeclarationSpanIndex {
  const spanOf = (index: number): SourceSpan =>
    useFullSpan ? declarations[index]!.fullSpan : declarations[index]!.span
  const order = [...indexes].sort(
    (left, right) =>
      spanOf(left).start - spanOf(right).start
      || spanOf(left).end - spanOf(right).end,
  )
  const prefixMaxEnd: number[] = Array.from<number>({ length: order.length }).fill(0)
  let maxEnd = 0
  for (let position = 0; position < order.length; position += 1) {
    const end = spanOf(order[position]!).end
    if (end > maxEnd) {
      maxEnd = end
    }
    prefixMaxEnd[position] = maxEnd
  }
  return { order, prefixMaxEnd }
}

function containingDeclarationIndexes(
  declarations: Declaration[],
  index: DeclarationSpanIndex,
  useFullSpan: boolean,
  offset: number,
): number[] {
  const spanOf = (declaration: Declaration): SourceSpan =>
    useFullSpan ? declaration.fullSpan : declaration.span
  let low = 0
  let high = index.order.length - 1
  let position = -1
  while (low <= high) {
    const middle = (low + high) >> 1
    const declaration = declarations[index.order[middle]!]!
    if (spanOf(declaration).start <= offset) {
      position = middle
      low = middle + 1
    }
    else {
      high = middle - 1
    }
  }
  const result: number[] = []
  for (
    let cursor = position;
    cursor >= 0 && index.prefixMaxEnd[cursor]! > offset;
    cursor -= 1
  ) {
    const declarationIndex = index.order[cursor]!
    const declaration = declarations[declarationIndex]!
    const span = spanOf(declaration)
    if (contains(span, offset)) {
      result.push(declarationIndex)
    }
  }
  return result
}

function analysisIndex(analysis: AnalyzeResult): AnalysisIndex {
  const cached = analysisIndexes.get(analysis)
  if (cached) {
    return cached
  }
  const declarations = analysis.declarations
  const declarationsByName = new Map<string, number[]>()
  const memberDeclarationsByName = new Map<string, number[]>()
  const namespaceDeclarationsByPath = new Map<string, number[]>()
  const namespaceIndexes: number[] = []
  const typeIndexes: number[] = []
  for (let index = 0; index < declarations.length; index += 1) {
    const declaration = declarations[index]!
    let named = declarationsByName.get(declaration.name)
    if (!named) {
      named = []
      declarationsByName.set(declaration.name, named)
    }
    named.push(index)
    if (declaration.member) {
      let members = memberDeclarationsByName.get(declaration.name)
      if (!members) {
        members = []
        memberDeclarationsByName.set(declaration.name, members)
      }
      members.push(index)
    }
    if (declaration.kind === 'namespace') {
      namespaceIndexes.push(index)
      const path = declaration.container
        ? `${declaration.container}.${declaration.name}`
        : declaration.name
      let namespaces = namespaceDeclarationsByPath.get(path)
      if (!namespaces) {
        namespaces = []
        namespaceDeclarationsByPath.set(path, namespaces)
      }
      namespaces.push(index)
    }
    if (declaration.kind === 'class' || declaration.kind === 'interface') {
      typeIndexes.push(index)
    }
  }
  const namespaceMembersByKey = new Map<string, Array<AnalyzeResult['namespaceMembers'][number]>>()
  for (const member of analysis.namespaceMembers) {
    const key = `${member.namespace}\u0000${member.name}`
    let entries = namespaceMembersByKey.get(key)
    if (!entries) {
      entries = []
      namespaceMembersByKey.set(key, entries)
    }
    entries.push(member)
  }
  const declarationsByEnd = Array.from(
    { length: declarations.length },
    (_, position) => position,
  ).sort(
    (left, right) =>
      declarations[left]!.span.end - declarations[right]!.span.end,
  )
  const wordsByText = new Map<string, Word[]>()
  for (const word of analysis.words) {
    let words = wordsByText.get(word.text)
    if (!words) {
      words = []
      wordsByText.set(word.text, words)
    }
    words.push(word)
  }
  const index: AnalysisIndex = {
    declarationsByName,
    memberDeclarationsByName,
    namespaceMembersByKey,
    namespaceDeclarationsByPath,
    namespaceSpanIndex: buildSpanIndex(declarations, namespaceIndexes, true),
    typeSpanIndex: buildSpanIndex(declarations, typeIndexes, true),
    spanIndex: buildSpanIndex(
      declarations,
      Array.from({ length: declarations.length }, (_, position) => position),
      false,
    ),
    declarationsByEnd,
    wordsByText,
    resolveCache: new Map(),
  }
  analysisIndexes.set(analysis, index)
  return index
}

export function declarationIndexAt(
  analysis: AnalyzeResult,
  offset: number,
): number | undefined {
  const index = analysisIndex(analysis)
  const candidates = containingDeclarationIndexes(
    analysis.declarations,
    index.spanIndex,
    false,
    offset,
  )
  let best: number | undefined
  for (const declarationIndex of candidates) {
    const declaration = analysis.declarations[declarationIndex]!
    if (
      best === undefined
      || spanLength(declaration.span)
      < spanLength(analysis.declarations[best]!.span)
    ) {
      best = declarationIndex
    }
  }
  return best
}

export function wordsWithText(
  analysis: AnalyzeResult,
  text: string,
): Word[] {
  return analysisIndex(analysis).wordsByText.get(text) ?? []
}

export function declarationsEndingInRange(
  analysis: AnalyzeResult,
  start: number,
  end: number,
): Declaration[] {
  const declarations = analysis.declarations
  const order = analysisIndex(analysis).declarationsByEnd
  let low = 0
  let high = order.length - 1
  let first = order.length
  while (low <= high) {
    const middle = (low + high) >> 1
    if (declarations[order[middle]!]!.span.end >= start) {
      first = middle
      high = middle - 1
    }
    else {
      low = middle + 1
    }
  }
  const result: Declaration[] = []
  for (let position = first; position < order.length; position += 1) {
    const declaration = declarations[order[position]!]!
    if (declaration.span.end > end) {
      break
    }
    result.push(declaration)
  }
  return result
}

export function resolveWord(
  analysis: AnalyzeResult,
  word: Word,
): number | undefined {
  const cache = analysisIndex(analysis).resolveCache
  const key = `${word.span.start}:${word.span.end}`
  if (cache.has(key)) {
    return cache.get(key) ?? undefined
  }
  const resolved = resolveWordUncached(analysis, word)
  cache.set(key, resolved ?? null)
  return resolved
}

function resolveWordUncached(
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
    if (!word.receiver) {
      return resolveName(analysis, word.text, word.span.start, true)
    }
    const resolved = resolvePath(analysis, word.receiver, word.span.start)
    if (resolved) {
      if (resolved.kind === 'namespace') {
        return resolveNamespaceMember(
          analysis,
          resolved.namespace,
          word.text,
          word.span.start,
        )
      }
      const declaration = analysis.declarations[resolved.index]!
      const typeText = declaration.typeName ?? declaration.name
      return resolveName(
        analysis,
        word.text,
        word.span.start,
        true,
        typeText,
      ) ?? resolveMemberOnType(
        analysis,
        word.text,
        word.span.start,
        typeText,
      )
    }
    if (receiverStartsWithNamespace(analysis, word.receiver, word.span.start)) {
      return undefined
    }
    const receiver = word.receiver.split('.').at(-1) ?? word.receiver
    const receiverDeclaration = resolveName(
      analysis,
      receiver,
      word.span.start,
      false,
    )
    const container
      = receiverDeclaration === undefined
        ? receiver
        : analysis.declarations[receiverDeclaration]!.typeName
          ?? analysis.declarations[receiverDeclaration]!.name
    return resolveMemberOnType(
      analysis,
      word.text,
      word.span.start,
      container,
    ) ?? resolveName(analysis, word.text, word.span.start, true, container)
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
  return resolveNameInScope(analysis, name, offset, member, container)
}

function resolveNameInScope(
  analysis: AnalyzeResult,
  name: string,
  offset: number,
  member: boolean,
  container?: string,
  quoteScope?: SourceSpan | null,
): number | undefined {
  const scope = effectiveQuoteScope(analysis, offset, quoteScope)
  if (member) {
    if (scope) {
      const inQuote = resolveMember(analysis, name, offset, container, scope)
      if (inQuote !== undefined) {
        return inQuote
      }
    }
    return resolveMember(analysis, name, offset, container)
  }
  return resolveLexical(analysis, name, offset, scope)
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

  const spans = wordsWithText(analysis, declaration.name)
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

export interface ParsedTypeReference {
  name: string
  arguments: ParsedTypeReference[]
}

export function parseTypeReference(text: string): ParsedTypeReference | undefined {
  let trimmed = text.trim()
  if (!trimmed) {
    return undefined
  }
  while (isWrappedInParens(trimmed)) {
    trimmed = trimmed.slice(1, -1).trim()
    if (!trimmed) {
      return undefined
    }
  }
  const unionParts = splitTopLevelTypeParts(trimmed, ['|']).filter(Boolean)
  if (unionParts.length > 1) {
    const arguments_ = unionParts.map(part => parseTypeReference(part))
    if (arguments_.includes(undefined)) {
      return undefined
    }
    return {
      name: '|',
      arguments: arguments_ as ParsedTypeReference[],
    }
  }
  const intersectionParts = splitTopLevelTypeParts(trimmed, ['&']).filter(Boolean)
  if (intersectionParts.length > 1) {
    const arguments_ = intersectionParts.map(part => parseTypeReference(part))
    if (arguments_.includes(undefined)) {
      return undefined
    }
    return {
      name: '&',
      arguments: arguments_ as ParsedTypeReference[],
    }
  }
  const open = topLevelTypeAngleOpen(trimmed)
  if (open < 0) {
    return { name: trimmed, arguments: [] }
  }
  if (!trimmed.endsWith('>')) {
    return undefined
  }
  const name = trimmed.slice(0, open).trim()
  if (!name) {
    return undefined
  }
  const arguments_ = splitTopLevelTypeParts(
    trimmed.slice(open + 1, -1),
    [','],
  ).map(part => parseTypeReference(part))
  if (arguments_.includes(undefined)) {
    return undefined
  }
  return {
    name,
    arguments: arguments_ as ParsedTypeReference[],
  }
}

function isWrappedInParens(text: string): boolean {
  if (!text.startsWith('(') || !text.endsWith(')')) {
    return false
  }
  let depth = 0
  for (let index = 0; index < text.length; index += 1) {
    const character = text[index]!
    if (character === '(') {
      depth += 1
    }
    else if (character === ')') {
      depth -= 1
      if (depth === 0 && index < text.length - 1) {
        return false
      }
    }
  }
  return depth === 0
}

export function renderTypeReference(reference: ParsedTypeReference): string {
  if (reference.name === '|' || reference.name === '&') {
    return reference.arguments.map(renderTypeReference).join(` ${reference.name} `)
  }
  return reference.arguments.length === 0
    ? reference.name
    : `${reference.name}<${reference.arguments.map(renderTypeReference).join(', ')}>`
}

function topLevelTypeAngleOpen(text: string): number {
  let paren = 0
  let bracket = 0
  let brace = 0
  for (let index = 0; index < text.length; index += 1) {
    const character = text[index]!
    if (character === '(') {
      paren += 1
    }
    else if (character === ')') {
      paren = Math.max(0, paren - 1)
    }
    else if (character === '[') {
      bracket += 1
    }
    else if (character === ']') {
      bracket = Math.max(0, bracket - 1)
    }
    else if (character === '{') {
      brace += 1
    }
    else if (character === '}') {
      brace = Math.max(0, brace - 1)
    }
    else if (character === '<' && paren === 0 && bracket === 0 && brace === 0) {
      return index
    }
  }
  return -1
}

export function splitTopLevelTypeParts(
  text: string,
  separators: readonly string[],
): string[] {
  const parts: string[] = []
  let start = 0
  let angle = 0
  let paren = 0
  let bracket = 0
  let brace = 0
  for (let index = 0; index < text.length; index += 1) {
    const character = text[index]!
    if (character === '<') {
      angle += 1
    }
    else if (character === '>') {
      angle = Math.max(0, angle - 1)
    }
    else if (character === '(') {
      paren += 1
    }
    else if (character === ')') {
      paren = Math.max(0, paren - 1)
    }
    else if (character === '[') {
      bracket += 1
    }
    else if (character === ']') {
      bracket = Math.max(0, bracket - 1)
    }
    else if (character === '{') {
      brace += 1
    }
    else if (character === '}') {
      brace = Math.max(0, brace - 1)
    }
    if (
      separators.includes(character)
      && angle === 0
      && paren === 0
      && bracket === 0
      && brace === 0
    ) {
      const part = text.slice(start, index).trim()
      if (part) {
        parts.push(part)
      }
      start = index + 1
    }
  }
  const part = text.slice(start).trim()
  if (part) {
    parts.push(part)
  }
  return parts
}

export function substituteTypeParameters(
  text: string,
  substitutions: ReadonlyMap<string, string>,
): string {
  if (substitutions.size === 0) {
    return text
  }
  return text.replace(
    /[$_\p{ID_Start}][$\u200C\u200D\p{ID_Continue}]*/gu,
    identifier => substitutions.get(identifier) ?? identifier,
  )
}

function resolveTypeDeclarationIndices(
  analysis: AnalyzeResult,
  typeText: string,
  offset: number,
  seen = new Set<string>(),
): number[] {
  const reference = parseTypeReference(typeText)
  if (!reference) {
    return []
  }
  if (reference.name === '&' || reference.name === '|') {
    return dedupeIndices(
      reference.arguments.flatMap(argument =>
        resolveTypeDeclarationIndices(
          analysis,
          renderTypeReference(argument),
          offset,
          seen,
        ),
      ),
    )
  }
  const key = `${offset}:${renderTypeReference(reference)}`
  if (seen.has(key)) {
    return []
  }
  seen.add(key)
  const index = resolveName(analysis, reference.name, offset, false)
  if (index === undefined) {
    seen.delete(key)
    return []
  }
  const declaration = analysis.declarations[index]
  if (!declaration) {
    seen.delete(key)
    return []
  }

  let result: number[] = []
  if (declaration.kind === 'type alias') {
    const equals = declaration.detail.indexOf('=')
    const target
      = equals >= 0 ? declaration.detail.slice(equals + 1).trim() : ''
    if (target) {
      result = resolveTypeDeclarationIndices(
        analysis,
        target,
        declaration.span.start,
        seen,
      )
    }
  }
  if (result.length === 0) {
    result = [index]
  }
  if (declaration.kind === 'interface') {
    const header = parseInterfaceHeader(analysis, declaration)
    const substitutions = new Map<string, string>()
    for (const [parameterIndex, parameter] of header.parameters.entries()) {
      const argument = reference.arguments[parameterIndex]
      if (argument) {
        substitutions.set(parameter, renderTypeReference(argument))
      }
    }
    for (const base of header.bases) {
      const substituted = substituteTypeParameters(base, substitutions)
      result.push(
        ...resolveTypeDeclarationIndices(
          analysis,
          substituted,
          declaration.span.start,
          seen,
        ),
      )
    }
  }
  seen.delete(key)
  return dedupeIndices(result)
}

function parseInterfaceHeader(
  analysis: AnalyzeResult,
  declaration: Declaration,
): { parameters: string[], bases: string[] } {
  const header = /^interface\b[^{]*/u.exec(declaration.detail)?.[0] ?? ''
  const parameterMatch = /^interface\b[^<]*<([^>]*)>/u.exec(header)
  const parameters = parameterMatch
    ? splitTopLevelTypeParts(parameterMatch[1]!, [','])
    : analysis.declarations
        .filter(
          candidate =>
            candidate.kind === 'type parameter'
            && sameSourceSpan(candidate.scope, declaration.fullSpan),
        )
        .sort((left, right) => left.span.start - right.span.start)
        .map(candidate => candidate.name)
  const extendsIndex = header.search(/\bextends\b/u)
  const bases = extendsIndex >= 0
    ? splitTopLevelTypeParts(
        header.slice(extendsIndex + 'extends'.length).trim(),
        [',', '&'],
      )
    : []
  return { parameters, bases }
}

function resolveMemberOnType(
  analysis: AnalyzeResult,
  name: string,
  offset: number,
  typeText: string,
): number | undefined {
  for (const index of resolveTypeDeclarationIndices(analysis, typeText, offset)) {
    const declaration = analysis.declarations[index]
    if (!declaration) {
      continue
    }
    const member = resolveMember(
      analysis,
      name,
      offset,
      declaration.name,
      declaration.quoteScope ?? undefined,
    )
    if (member !== undefined) {
      return member
    }
  }
  return undefined
}

function pushMemberCompletionsForType(
  analysis: AnalyzeResult,
  prefix: string,
  offset: number,
  typeText: string,
  seen: Set<string>,
  result: Completion[],
): void {
  for (const completion of stdDefinitionMemberCompletions(
    typeText,
    false,
    prefix,
  )) {
    if (!seen.has(completion.label)) {
      seen.add(completion.label)
      result.push(completion)
    }
  }
  const standard = stdContractForTypeText(analysis, typeText, offset)
  if (standard) {
    for (const completion of stdContractMemberCompletions(
      standard,
      false,
      prefix,
    )) {
      if (!seen.has(completion.label)) {
        seen.add(completion.label)
        result.push(completion)
      }
    }
  }
  for (const index of resolveTypeDeclarationIndices(analysis, typeText, offset)) {
    const declaration = analysis.declarations[index]
    if (!declaration) {
      continue
    }
    pushMemberCompletions(
      analysis,
      prefix,
      offset,
      declaration.name,
      seen,
      result,
      declaration.quoteScope ?? undefined,
    )
  }
}

function dedupeIndices(indices: number[]): number[] {
  return [...new Set(indices)]
}

function sameSourceSpan(left: SourceSpan, right: SourceSpan): boolean {
  return left.start === right.start && left.end === right.end
}

export function completions(
  analysis: AnalyzeResult | undefined,
  source: string,
  offset: number,
  completePrelude: (prefix: string) => Completion[] = defaultPreludeCompletions,
): Completion[] {
  const prefixStart = wordPrefixStart(source, offset)
  const prefix = source.slice(prefixStart, offset)

  const annotationContext = annotationCompletionContextAt(source, offset)
  if (annotationContext) {
    return annotationCompletions(analysis, annotationContext)
  }

  const moduleContext = moduleSpecifierContextAt(source, offset)
  if (moduleContext) {
    return stdModuleCompletions(moduleContext.prefix).map(completion => ({
      ...completion,
      replacementSpan: {
        start: moduleContext.start,
        end: moduleContext.end,
      },
    }))
  }

  const importSpecifier = namedSpecifierSourceAt(source, offset)
  if (importSpecifier !== undefined) {
    return (stdExportCompletions(importSpecifier.specifier, prefix) ?? [])
      .filter(completion =>
        importSpecifier.isTypeOnly
          ? stdExportHasType(importSpecifier.specifier, completion.label) === true
          : stdExportHasValue(importSpecifier.specifier, completion.label) === true,
      )
  }

  const [member, receiver] = completionReceiver(source, prefixStart)
  const seen = new Set<string>()
  const result: Completion[] = []

  if (member) {
    if (!analysis) {
      return []
    }
    const expression = analysis.memberReceivers?.find(site => !site.isPath && site.span.start === prefixStart)
    const quoteScope = quoteScopeAt(analysis, offset)
    if (expression) {
      if (expression.type) {
        pushMemberCompletionsForType(analysis, prefix, offset, expression.type, seen, result)
      }
      return result
    }
    if (receiver) {
      const stdEnum = stdEnumAtReceiver(analysis, receiver, offset)
      if (stdEnum) {
        for (const completion of stdEnumMemberCompletions(
          stdEnum.specifier,
          stdEnum.enumName,
          prefix,
        ) ?? []) {
          if (!seen.has(completion.label)) {
            seen.add(completion.label)
            result.push(completion)
          }
        }
        return result
      }
      const staticContract = stdStaticContractAtReceiver(
        analysis,
        receiver,
        offset,
      )
      if (staticContract) {
        result.push(
          ...stdContractMemberCompletions(staticContract, true, prefix),
        )
        return result.sort(
          (left, right) => compareText(left.label, right.label),
        )
      }
      const stdMembers = stdDefinitionMemberCompletions(
        receiver,
        true,
        prefix,
      )
      if (stdMembers.length) {
        return stdMembers
      }
      if (receiver === 'this' || receiver === 'super') {
        const container = enclosingContainer(analysis, offset)
        pushMemberCompletions(
          analysis,
          prefix,
          offset,
          container?.name,
          seen,
          result,
          container?.quoteScope,
        )
      }
      else {
        const resolved = resolvePath(analysis, receiver, offset)
        if (resolved?.kind === 'namespace') {
          pushNamespaceCompletions(
            analysis,
            resolved.namespace,
            prefix,
            offset,
            seen,
            result,
          )
        }
        else if (resolved?.kind === 'declaration') {
          const declaration = analysis.declarations[resolved.index]!
          if (
            declaration.importKind === 'namespace'
            && declaration.importSource
            && isStdSpecifier(declaration.importSource)
          ) {
            for (const completion of stdExportCompletions(
              declaration.importSource,
              prefix,
            ) ?? []) {
              if (!seen.has(completion.label)) {
                seen.add(completion.label)
                result.push(completion)
              }
            }
          }
          else {
            pushMemberCompletionsForType(
              analysis,
              prefix,
              offset,
              declaration.typeName ?? declaration.name,
              seen,
              result,
            )
          }
        }
        else if (!receiverStartsWithNamespace(analysis, receiver, offset)) {
          const last = receiver.split('.').at(-1) ?? receiver
          const declaration = resolveName(analysis, last, offset, false)
          const container
            = declaration === undefined
              ? last
              : analysis.declarations[declaration]!.typeName
                ?? analysis.declarations[declaration]!.name
          pushMemberCompletionsForType(
            analysis,
            prefix,
            offset,
            container,
            seen,
            result,
          )
        }
      }
    }
    else {
      pushMemberCompletions(
        analysis,
        prefix,
        offset,
        undefined,
        seen,
        result,
        quoteScope,
      )
    }
  }
  else {
    const quoteScope = quoteScopeAt(analysis, offset)
    for (const declaration of analysis?.declarations ?? []) {
      const scope = declaration.scope
      const atEndOfFileScope = offset === source.length && scope.start === 0 && scope.end === offset
      if (
        !declaration.lexical
        || (!contains(scope, offset) && !atEndOfFileScope)
        || !declaration.name.startsWith(prefix)
        || !quoteScopeVisible(declaration.quoteScope, quoteScope)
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

    for (const completion of completePrelude(prefix)) {
      if (!seen.has(completion.label)) {
        seen.add(completion.label)
        result.push(completion)
      }
    }
    if (!offsetInsideStringOrComment(source, prefixStart)) {
      for (const label of keywordDocs.keys()) {
        if (!seen.has(label) && label.startsWith(prefix)) {
          result.push({ label, kind: CompletionItemKind.Keyword, detail: `keyword ${label}` })
        }
      }
    }
  }

  return result.sort((left, right) => compareText(left.label, right.label))
}

export interface AnnotationCompletionContext {
  at: number
  start: number
  end: number
  prefix: string
}

export function annotationCompletionContextAt(
  source: string,
  offset: number,
): AnnotationCompletionContext | undefined {
  const end = Math.max(0, Math.min(offset, source.length))
  const start = wordPrefixStart(source, end)
  const before = source.slice(0, start).trimEnd()
  if (!before.endsWith('@')) {
    return undefined
  }
  const at = before.length - 1
  if (offsetInsideStringOrComment(source, at)) {
    return undefined
  }
  return {
    at,
    start,
    end,
    prefix: source.slice(start, end),
  }
}

function annotationCompletions(
  analysis: AnalyzeResult | undefined,
  context: AnnotationCompletionContext,
): Completion[] {
  const seen = new Set<string>()
  const result: Completion[] = []
  const push = (
    label: string,
    kind: number,
    detail: string,
  ): void => {
    if (!label.startsWith(context.prefix) || seen.has(label)) {
      return
    }
    seen.add(label)
    result.push({
      label,
      kind,
      detail,
      replacementSpan: {
        start: context.start,
        end: context.end,
      },
    })
  }

  for (const declaration of analysis?.declarations ?? []) {
    if (
      !declaration.lexical
      || declaration.span.start >= context.at
    ) {
      continue
    }
    if (
      !declaration.importSource
      && (
        declaration.kind === 'annotation'
        || declaration.kind === 'macro'
      )
    ) {
      push(declaration.name, declaration.completionKind, declaration.detail)
      continue
    }
    if (declaration.importSource !== 'std' || !declaration.importedName) {
      continue
    }
    if (BUILTIN_ANNOTATIONS.includes(declaration.importedName as typeof BUILTIN_ANNOTATIONS[number])) {
      push(declaration.name, 26, 'imported meta annotation from `std`')
    }
    else if (BUILTIN_MACROS.includes(declaration.importedName as typeof BUILTIN_MACROS[number])) {
      push(declaration.name, 27, 'imported compiler macro from `std`')
    }
  }
  return result.sort((left, right) => compareText(left.label, right.label))
}

export function offsetInsideStringOrComment(
  source: string,
  offset: number,
): boolean {
  let quote: '"' | '\'' | '`' | undefined
  let lineComment = false
  let blockComment = false
  let escaped = false
  for (let index = 0; index < offset; index += 1) {
    const character = source[index]!
    const next = source[index + 1]
    if (lineComment) {
      if (character === '\n' || character === '\r') {
        lineComment = false
      }
      continue
    }
    if (blockComment) {
      if (character === '*' && next === '/') {
        blockComment = false
        index += 1
      }
      continue
    }
    if (quote) {
      if (escaped) {
        escaped = false
      }
      else if (character === '\\') {
        escaped = true
      }
      else if (character === quote) {
        quote = undefined
      }
      continue
    }
    if (character === '/' && next === '/') {
      lineComment = true
      index += 1
    }
    else if (character === '/' && next === '*') {
      blockComment = true
      index += 1
    }
    else if (
      character === '"'
      || character === '\''
      || character === '`'
    ) {
      quote = character
    }
  }
  return Boolean(quote || lineComment || blockComment)
}

export interface ModuleSpecifierContext {
  start: number
  end: number
  prefix: string
  specifier: string
}

export function moduleSpecifierContextAt(
  source: string,
  offset: number,
): ModuleSpecifierContext | undefined {
  const target = Math.max(0, Math.min(offset, source.length))
  let quote: string | undefined
  let quoteStart = -1
  let escaped = false

  for (let index = 0; index < target; index += 1) {
    const character = source[index]!
    if (quote) {
      if (escaped) {
        escaped = false
      }
      else if (character === '\\') {
        escaped = true
      }
      else if (character === quote) {
        quote = undefined
      }
    }
    else if (character === '"' || character === '\'') {
      quote = character
      quoteStart = index
    }
  }

  if (!quote || quoteStart < 0) {
    return undefined
  }

  const beforeQuote = source.slice(0, quoteStart).trimEnd()
  const keyword
    = /([\p{Alphabetic}_$][\p{Alphabetic}\p{Number}_$]*)$/u.exec(
      beforeQuote,
    )?.[1]
  if (
    keyword !== 'from'
    && keyword !== 'import'
    && !/\bimport\s*\(\s*$/u.test(beforeQuote)
  ) {
    return undefined
  }

  let quoteEnd = target
  let closed = false
  escaped = false
  while (quoteEnd < source.length) {
    const character = source[quoteEnd]!
    if (escaped) {
      escaped = false
    }
    else if (character === '\\') {
      escaped = true
    }
    else if (character === quote) {
      closed = true
      break
    }
    else if (character === '\n' || character === '\r') {
      break
    }
    quoteEnd += 1
  }

  const start = quoteStart + 1
  const end = closed ? quoteEnd : target
  const prefix = source.slice(start, target)
  return {
    start,
    end,
    prefix,
    specifier: closed ? source.slice(start, quoteEnd) : prefix,
  }
}

export function namedSpecifierSourceAt(
  source: string,
  offset: number,
): { specifier: string, isTypeOnly: boolean } | undefined {
  const imports = /\b(?:import|export)\s+(?:(type)\s+)?\{/g
  while (true) {
    const match = imports.exec(source)
    if (!match) {
      break
    }
    const braceStart = match.index + match[0].lastIndexOf('{')
    const braceEnd = source.indexOf('}', braceStart + 1)
    if (braceEnd < 0 || offset <= braceStart || offset >= braceEnd) {
      continue
    }
    const from = /^\s*from\s*(["'])([^"'\r\n]*)\1/.exec(
      source.slice(braceEnd + 1),
    )
    if (from?.[2] !== undefined) {
      return {
        specifier: from[2],
        isTypeOnly:
          match[1] !== undefined
          || currentNamedSpecifierIsTypeOnly(
            source,
            braceStart + 1,
            offset,
          ),
      }
    }
  }
  return undefined
}

function currentNamedSpecifierIsTypeOnly(
  source: string,
  clauseStart: number,
  offset: number,
): boolean {
  const clause = source.slice(clauseStart, offset)
  const specifier = clause.slice(clause.lastIndexOf(',') + 1)
  return /^\s*type\b/u.test(specifier)
}

export interface StdMemberReference {
  specifier: string
  exportName: string
}

export function stdMemberReferenceAtWord(
  analysis: AnalyzeResult,
  word: Word,
): StdMemberReference | undefined {
  if (!word.member || !word.receiver) {
    return undefined
  }
  const resolved = resolvePath(analysis, word.receiver, word.span.start)
  if (resolved?.kind !== 'declaration') {
    return undefined
  }
  const declaration = analysis.declarations[resolved.index]
  if (
    declaration?.importKind !== 'namespace'
    || !declaration.importSource
    || !stdModule(declaration.importSource)
  ) {
    return undefined
  }
  return {
    specifier: declaration.importSource,
    exportName: word.text,
  }
}

export interface StdEnumMemberReference {
  specifier: string
  enumName: string
  memberName: string
}

export function stdEnumMemberReferenceAtWord(
  analysis: AnalyzeResult,
  word: Word,
): StdEnumMemberReference | undefined {
  if (!word.member || !word.receiver) {
    return undefined
  }
  const stdEnum = stdEnumAtReceiver(analysis, word.receiver, word.span.start)
  if (!stdEnum || !stdValueEnumMembers(stdEnum.specifier, stdEnum.enumName)
    ?.some(member => member.name === word.text)) {
    return undefined
  }
  return {
    ...stdEnum,
    memberName: word.text,
  }
}

function stdEnumAtReceiver(
  analysis: AnalyzeResult,
  receiver: string,
  offset: number,
): { specifier: string, enumName: string } | undefined {
  const direct = resolveName(analysis, receiver, offset, false)
  if (direct !== undefined) {
    const declaration = analysis.declarations[direct]
    if (
      declaration?.importSource
      && stdModule(declaration.importSource)
      && declaration.importKind !== 'namespace'
    ) {
      const enumName = declaration.importedName ?? declaration.name
      if (!stdEnumMembers(declaration.importSource, enumName)) {
        return undefined
      }
      return {
        specifier: declaration.importSource,
        enumName,
      }
    }
  }

  const segments = receiver.split('.')
  if (segments.length < 2) {
    return undefined
  }
  const namespaceName = segments[0]!
  const enumName = segments.at(-1)!
  const namespaceIndex = resolveName(analysis, namespaceName, offset, false)
  if (namespaceIndex === undefined) {
    return undefined
  }
  const namespaceDeclaration = analysis.declarations[namespaceIndex]
  if (
    namespaceDeclaration?.importKind !== 'namespace'
    || !namespaceDeclaration.importSource
    || !stdModule(namespaceDeclaration.importSource)
  ) {
    return undefined
  }
  if (!stdEnumMembers(namespaceDeclaration.importSource, enumName)) {
    return undefined
  }
  return {
    specifier: namespaceDeclaration.importSource,
    enumName,
  }
}

export function stdValueAtReceiver(
  analysis: AnalyzeResult,
  receiver: string,
  offset: number,
): { specifier: string, exportName: string } | undefined {
  if (isImplicitStdOwner(receiver)) {
    return {
      specifier: 'std',
      exportName: receiver,
    }
  }
  const direct = resolveName(analysis, receiver, offset, false)
  if (direct !== undefined) {
    const declaration = analysis.declarations[direct]
    if (
      declaration?.importSource
      && stdModule(declaration.importSource)
      && declaration.importKind !== 'namespace'
    ) {
      const exportName = declaration.importedName ?? declaration.name
      const exportInfo = stdExport(declaration.importSource, exportName)
      if (exportInfo && exportInfo.kind !== 'type') {
        return {
          specifier: declaration.importSource,
          exportName,
        }
      }
    }
  }

  const segments = receiver.split('.')
  if (segments.length < 2) {
    return undefined
  }
  const namespaceName = segments[0]!
  const exportName = segments.at(-1)!
  const namespaceIndex = resolveName(analysis, namespaceName, offset, false)
  if (namespaceIndex === undefined) {
    return undefined
  }
  const namespaceDeclaration = analysis.declarations[namespaceIndex]
  if (
    namespaceDeclaration?.importKind !== 'namespace'
    || !namespaceDeclaration.importSource
    || !stdModule(namespaceDeclaration.importSource)
  ) {
    return undefined
  }
  const exportInfo = stdExport(
    namespaceDeclaration.importSource,
    exportName,
  )
  if (!exportInfo || exportInfo.kind === 'type') {
    return undefined
  }
  return {
    specifier: namespaceDeclaration.importSource,
    exportName,
  }
}

function stdTypeBaseName(typeText: string): string | undefined {
  const trimmed = typeText.trim()
  const withoutArguments = trimmed.split('<', 1)[0]?.trim()
  if (!withoutArguments) {
    return undefined
  }
  return withoutArguments.split('.').at(-1)
}

function stdContractForTypeText(
  analysis: AnalyzeResult,
  typeText: string,
  offset: number,
  seen = new Set<string>(),
): StdTypeContract | undefined {
  const reference = parseTypeReference(typeText)
  const name = reference ? stdTypeBaseName(reference.name) : undefined
  if (!reference || !name || seen.has(reference.name)) {
    return undefined
  }
  seen.add(reference.name)

  const qualified = reference.name.lastIndexOf('.')
  if (qualified > 0) {
    const namespace = reference.name.slice(0, qualified)
    const exportedName = reference.name.slice(qualified + 1)
    const namespaceIndex = resolveName(analysis, namespace, offset, false)
    const namespaceDeclaration = namespaceIndex === undefined
      ? undefined
      : analysis.declarations[namespaceIndex]
    if (namespaceDeclaration?.importKind === 'namespace') {
      const specifier = namespaceDeclaration.importSource
      const contract = stdTypeContract(exportedName)
      return contract
        && specifier
        && isStdSpecifier(specifier)
        && contract.specifier === specifier
        ? contract
        : undefined
    }
  }

  const resolved = resolveName(analysis, reference.name, offset, false)
  if (resolved === undefined) {
    return stdAstTypeContract(reference.name)
  }

  const declaration = analysis.declarations[resolved]
  if (!declaration) {
    return undefined
  }
  if (declaration.kind === 'type alias') {
    const equals = declaration.detail.indexOf('=')
    const target
      = equals >= 0 ? declaration.detail.slice(equals + 1).trim() : ''
    return target
      ? stdContractForTypeText(analysis, target, offset, seen)
      : undefined
  }

  const specifier = declaration.importSource
  if (!specifier || !isStdSpecifier(specifier)) {
    return undefined
  }
  const exportedName = declaration.importedName ?? declaration.name
  const contract = stdTypeContract(exportedName)
  return contract?.specifier === specifier ? contract : undefined
}

function stdStaticContractAtReceiver(
  analysis: AnalyzeResult,
  receiver: string,
  offset: number,
): StdTypeContract | undefined {
  const stdValue = stdValueAtReceiver(analysis, receiver, offset)
  if (stdValue) {
    return stdTypeContractForExport(
      stdValue.specifier,
      stdValue.exportName,
    )
  }
  return undefined
}

function stdInstanceContractAtReceiver(
  analysis: AnalyzeResult,
  receiver: string,
  offset: number,
): StdTypeContract | undefined {
  const resolved = resolvePath(analysis, receiver, offset)
  if (resolved?.kind !== 'declaration') {
    return undefined
  }
  const declaration = analysis.declarations[resolved.index]
  const typeText = declaration?.typeName
  return typeText
    ? stdContractForTypeText(analysis, typeText, offset)
    : undefined
}

function isImplicitStdOwner(value: string): boolean {
  if (STD_PRELUDE.includes(value)) {
    return true
  }
  const segments = value.split('.')
  if (segments.length < 2 || !STD_PRELUDE.includes(segments[0]!)) {
    return false
  }
  const parent = segments.slice(0, -1).join('.')
  const child = segments.at(-1)!
  try {
    defaultStdDefinitions ??= createStdDefinitionResolver()
    return Boolean(defaultStdDefinitions.resolve('std', parent, child))
  }
  catch {
    return false
  }
}

function stdDefinitionOwnerFromType(typeText: string): string | undefined {
  const reference = parseTypeReference(typeText)
  const owner = reference?.name
  return owner && isImplicitStdOwner(owner) ? owner : undefined
}

function stdDefinitionMemberCompletions(
  owner: string,
  isStatic: boolean,
  prefix: string,
): Completion[] {
  if (!isImplicitStdOwner(owner)) {
    return []
  }
  try {
    defaultStdDefinitions ??= createStdDefinitionResolver()
    return defaultStdDefinitions
      .namespaceMembers('std', owner)
      .filter(member =>
        member.name.startsWith(prefix)
        && (
          isStatic
            ? member.isStatic !== false
            : member.isStatic === false
        ),
      )
      .map(member => ({
        label: member.name,
        kind: member.kind === 'method' || member.kind === 'function'
          ? CompletionItemKind.Method
          : member.kind === 'class'
            ? CompletionItemKind.Class
            : member.kind === 'interface' || member.kind === 'type'
              ? CompletionItemKind.Interface
              : CompletionItemKind.Property,
        detail: stdDefinitionMemberDetail(owner, member.name),
      }))
      .sort((left, right) => compareText(left.label, right.label))
  }
  catch {
    return []
  }
}

function stdDefinitionMemberDetail(owner: string, member: string): string {
  try {
    defaultStdDefinitions ??= createStdDefinitionResolver()
    const target = defaultStdDefinitions.resolve('std', owner, member)
    const document = target && defaultStdDefinitions.documentForUri(target.uri)
    if (!target || !document) {
      return `${owner}.${member}`
    }
    const source = document.getText()
    const lineStart = source.lastIndexOf('\n', target.span.start - 1) + 1
    const lineEnd = source.indexOf('\n', target.span.start)
    return source
      .slice(lineStart, lineEnd < 0 ? undefined : lineEnd)
      .trim()
      .replace(/\s*\{$/, '')
  }
  catch {
    return `${owner}.${member}`
  }
}

export interface StdContractMemberReference {
  contract: StdTypeContract
  member: StdMember
  isStatic: boolean
}

export interface StdDefinitionMemberReference {
  specifier: string
  owner: string
  member: string
  isStatic: boolean
}

export function stdDefinitionMemberReferenceAtWord(
  analysis: AnalyzeResult,
  word: Word,
): StdDefinitionMemberReference | undefined {
  if (!word.member || !word.receiver) {
    return undefined
  }
  if (isImplicitStdOwner(word.receiver)) {
    return {
      specifier: 'std',
      owner: word.receiver,
      member: word.text,
      isStatic: true,
    }
  }
  const resolved = resolvePath(analysis, word.receiver, word.span.start)
  if (resolved?.kind !== 'declaration') {
    return undefined
  }
  const declaration = analysis.declarations[resolved.index]
  const owner = declaration?.typeName
    ? stdDefinitionOwnerFromType(declaration.typeName)
    : undefined
  return owner
    ? {
        specifier: 'std',
        owner,
        member: word.text,
        isStatic: false,
      }
    : undefined
}

export function stdContractMemberReferenceAtWord(
  analysis: AnalyzeResult,
  word: Word,
): StdContractMemberReference | undefined {
  if (!word.member || !word.receiver) {
    return undefined
  }
  const staticContract = stdStaticContractAtReceiver(
    analysis,
    word.receiver,
    word.span.start,
  )
  if (staticContract) {
    const found = stdContractMember(
      staticContract,
      word.text,
      true,
    )
    if (found) {
      return {
        contract: found.contract,
        member: found.member,
        isStatic: true,
      }
    }
  }
  const instanceContract = stdInstanceContractAtReceiver(
    analysis,
    word.receiver,
    word.span.start,
  )
  if (instanceContract) {
    const found = stdContractMember(
      instanceContract,
      word.text,
      false,
    )
    if (found) {
      return {
        contract: found.contract,
        member: found.member,
        isStatic: false,
      }
    }
  }
  return undefined
}

export function wordAt(
  analysis: AnalyzeResult,
  offset: number,
): Word | undefined {
  const words = analysis.words
  let low = 0
  let high = words.length - 1
  let position = -1
  while (low <= high) {
    const middle = (low + high) >> 1
    if (words[middle]!.span.start <= offset) {
      position = middle
      low = middle + 1
    }
    else {
      high = middle - 1
    }
  }
  for (let cursor = position; cursor >= 0; cursor -= 1) {
    const word = words[cursor]!
    if (
      contains(word.span, offset)
      || (word.span.end === offset && word.span.start < offset)
    ) {
      return word
    }
    if (word.span.end < offset) {
      break
    }
  }
  return undefined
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

export function isReservedWord(value: string): boolean {
  return RESERVED_WORDS.has(value)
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

type ResolvedPath
  = | { kind: 'namespace', namespace: string }
    | { kind: 'declaration', index: number }

function resolveLexical(
  analysis: AnalyzeResult,
  name: string,
  offset: number,
  quoteScope?: SourceSpan | null,
): number | undefined {
  return lexicalCandidates(analysis, name, offset, quoteScope)[0]
}

function lexicalCandidates(
  analysis: AnalyzeResult,
  name: string,
  offset: number,
  quoteScope?: SourceSpan | null,
): number[] {
  const scope = effectiveQuoteScope(analysis, offset, quoteScope)
  const named = analysisIndex(analysis).declarationsByName.get(name) ?? []
  const candidates = named
    .map(index => ({ declaration: analysis.declarations[index]!, index }))
    .filter(
      ({ declaration }) =>
        declaration.lexical
        && contains(declaration.scope, offset),
    )
    .filter(({ declaration }) =>
      quoteScopeVisible(declaration.quoteScope, scope),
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
  return candidates.map(candidate => candidate.index)
}

function resolvePath(
  analysis: AnalyzeResult,
  path: string,
  offset: number,
): ResolvedPath | undefined {
  const segments = path.split('.').filter(Boolean)
  const first = segments[0]
  if (!first) {
    return undefined
  }
  let fallback: ResolvedPath | undefined
  for (const index of pathCandidates(analysis, first, offset)) {
    const declaration = analysis.declarations[index]
    if (!declaration) {
      continue
    }
    if (declaration.kind === 'namespace') {
      const namespace = namespacePathForDeclaration(analysis, index)
      if (!namespace) {
        continue
      }
      const resolved = resolveNamespaceSegments(
        analysis,
        namespace,
        segments.slice(1),
        offset,
      )
      if (resolved) {
        if (resolved.kind === 'namespace') {
          return resolved
        }
        fallback ??= resolved
      }
    }
    else if (segments.length === 1) {
      fallback ??= { kind: 'declaration', index }
    }
    else {
      const resolved = resolveDeclarationSegments(
        analysis,
        index,
        segments.slice(1),
        offset,
      )
      if (resolved) {
        fallback ??= resolved
      }
    }
  }
  return fallback
}

function resolveNamespaceSegments(
  analysis: AnalyzeResult,
  namespace: string,
  segments: string[],
  offset: number,
): ResolvedPath | undefined {
  let current = namespace
  for (const [position, segment] of segments.entries()) {
    const index = resolveNamespaceMember(analysis, current, segment, offset)
    if (index === undefined) {
      return undefined
    }
    const declaration = analysis.declarations[index]
    if (!declaration) {
      return undefined
    }
    if (declaration.kind === 'namespace') {
      const path = namespacePathForDeclaration(analysis, index)
      if (!path) {
        return undefined
      }
      current = path
    }
    else {
      return resolveDeclarationSegments(
        analysis,
        index,
        segments.slice(position + 1),
        offset,
      )
    }
  }
  return { kind: 'namespace', namespace: current }
}

function resolveDeclarationSegments(
  analysis: AnalyzeResult,
  start: number,
  segments: string[],
  offset: number,
): ResolvedPath | undefined {
  let current = start
  for (const segment of segments) {
    const declaration = analysis.declarations[current]
    if (!declaration) {
      return undefined
    }
    const next = resolveMember(
      analysis,
      segment,
      offset,
      declaration.typeName ?? declaration.name,
      declaration.quoteScope ?? undefined,
    )
    if (next === undefined) {
      return undefined
    }
    current = next
  }
  return { kind: 'declaration', index: current }
}

function resolveNamespaceMember(
  analysis: AnalyzeResult,
  namespace: string,
  name: string,
  offset: number,
): number | undefined {
  const insideNamespace = offsetInsideNamespace(analysis, namespace, offset)
  const members = analysisIndex(analysis).namespaceMembersByKey.get(`${namespace}\u0000${name}`) ?? []
  let best: number | undefined
  let bestStart = Number.POSITIVE_INFINITY
  for (const member of members) {
    if (!member.exported && !insideNamespace) {
      continue
    }
    const declaration = analysis.declarations[member.declarationIndex]
    if (declaration && declaration.span.start < bestStart) {
      bestStart = declaration.span.start
      best = member.declarationIndex
    }
  }
  return best
}

function namespacePathForDeclaration(
  analysis: AnalyzeResult,
  index: number,
): string | undefined {
  const declaration = analysis.declarations[index]
  if (!declaration || declaration.kind !== 'namespace') {
    return undefined
  }
  return declaration.container
    ? `${declaration.container}.${declaration.name}`
    : declaration.name
}

function offsetInsideNamespace(
  analysis: AnalyzeResult,
  namespace: string,
  offset: number,
): boolean {
  const declarations = analysisIndex(analysis).namespaceDeclarationsByPath.get(namespace)
  if (!declarations) {
    return false
  }
  return declarations.some(
    index => contains(analysis.declarations[index]!.fullSpan, offset),
  )
}

function enclosingNamespacePaths(
  analysis: AnalyzeResult,
  offset: number,
): string[] {
  const containing = containingDeclarationIndexes(
    analysis.declarations,
    analysisIndex(analysis).namespaceSpanIndex,
    true,
    offset,
  )
  const sorted = containing.sort(
    (left, right) =>
      spanLength(analysis.declarations[right]!.fullSpan)
      - spanLength(analysis.declarations[left]!.fullSpan),
  )
  const paths: string[] = []
  for (const index of sorted) {
    const path = namespacePathForDeclaration(analysis, index)
    if (path && !paths.includes(path)) {
      paths.push(path)
    }
  }
  return paths
}

function pathCandidates(
  analysis: AnalyzeResult,
  name: string,
  offset: number,
): number[] {
  const candidates = lexicalCandidates(analysis, name, offset)
  for (const namespace of enclosingNamespacePaths(analysis, offset)) {
    const index = resolveNamespaceMember(analysis, namespace, name, offset)
    if (index !== undefined && !candidates.includes(index)) {
      candidates.push(index)
    }
  }
  return candidates
}

function receiverStartsWithNamespace(
  analysis: AnalyzeResult,
  receiver: string,
  offset: number,
): boolean {
  const first = receiver.split('.')[0]
  if (!first) {
    return false
  }
  return pathCandidates(analysis, first, offset).some(
    index => analysis.declarations[index]?.kind === 'namespace',
  )
}

function pushMemberCompletions(
  analysis: AnalyzeResult,
  prefix: string,
  offset: number,
  container: string | undefined,
  seen: Set<string>,
  result: Completion[],
  quoteScope?: SourceSpan,
): void {
  const scopes: Array<SourceSpan | undefined> = [quoteScope]
  if (quoteScope) {
    scopes.push(undefined)
  }
  for (const scope of scopes) {
    for (const declaration of analysis.declarations) {
      if (
        !declaration.member
        || !declaration.name.startsWith(prefix)
        || !memberMatches(declaration, offset, container)
        || !sameQuoteScope(declaration.quoteScope, scope)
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
}

function pushNamespaceCompletions(
  analysis: AnalyzeResult,
  namespace: string,
  prefix: string,
  offset: number,
  seen: Set<string>,
  result: Completion[],
): void {
  const insideNamespace = offsetInsideNamespace(analysis, namespace, offset)
  for (const member of analysis.namespaceMembers) {
    if (
      member.namespace !== namespace
      || !member.name.startsWith(prefix)
      || (!member.exported && !insideNamespace)
    ) {
      continue
    }
    const declaration = analysis.declarations[member.declarationIndex]
    if (!declaration || seen.has(member.name)) {
      continue
    }
    seen.add(member.name)
    result.push({
      label: member.name,
      kind: declaration.completionKind,
      detail: declaration.detail,
    })
  }
}

function resolveMember(
  analysis: AnalyzeResult,
  name: string,
  offset: number,
  container?: string,
  quoteScope?: SourceSpan,
): number | undefined {
  const named = analysisIndex(analysis).memberDeclarationsByName.get(name) ?? []
  const candidates: number[] = []
  for (const index of named) {
    const declaration = analysis.declarations[index]!
    if (!sameQuoteScope(declaration.quoteScope, quoteScope)) {
      continue
    }
    if (container !== undefined) {
      if (memberMatches(declaration, offset, container)) {
        candidates.push(index)
      }
    }
    else if (
      declaration.containerSpan
      && contains(declaration.containerSpan, offset)
    ) {
      candidates.push(index)
    }
  }

  if (candidates.length === 0 && container !== undefined) {
    for (const index of named) {
      const declaration = analysis.declarations[index]!
      if (
        sameQuoteScope(declaration.quoteScope, quoteScope)
        && declaration.containerSpan !== null
        && contains(declaration.containerSpan, offset)
      ) {
        candidates.push(index)
      }
    }
  }

  let best: number | undefined
  let bestScopeLength = Number.POSITIVE_INFINITY
  for (const index of candidates) {
    const length = spanLength(analysis.declarations[index]!.scope)
    if (length < bestScopeLength) {
      bestScopeLength = length
      best = index
    }
  }
  return best
}

function enclosingContainer(
  analysis: AnalyzeResult,
  offset: number,
): { name: string, quoteScope?: SourceSpan } | undefined {
  const containing = containingDeclarationIndexes(
    analysis.declarations,
    analysisIndex(analysis).typeSpanIndex,
    true,
    offset,
  )
  let declaration: Declaration | undefined
  let bestLength = Number.POSITIVE_INFINITY
  for (const index of containing) {
    const candidate = analysis.declarations[index]!
    const length = spanLength(candidate.fullSpan)
    if (length < bestLength) {
      bestLength = length
      declaration = candidate
    }
  }
  return declaration
    ? {
        name: declaration.name,
        quoteScope: declaration.quoteScope ?? undefined,
      }
    : undefined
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

export function completionReceiver(
  source: string,
  prefixStart: number,
): [member: boolean, receiver: string | undefined] {
  let beforePrefix = source.slice(0, prefixStart).trimEnd()
  if (!beforePrefix.endsWith('.')) {
    return [false, undefined]
  }
  const receiver = receiverBeforeOffset(source, prefixStart)
  if (receiver) {
    return [true, receiver]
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

function receiverBeforeOffset(
  source: string,
  wordStart: number,
): string | undefined {
  let end = wordStart
  const segments: string[] = []
  while (true) {
    if (end > 0 && source[end - 1] === '\n') {
      break
    }
    const before = source.slice(0, end).trimEnd()
    if (!before.endsWith('.')) {
      break
    }
    let expressionEnd = before.length - 1
    const lineStart = source.lastIndexOf('\n', expressionEnd - 1) + 1
    let beforeDot = source.slice(lineStart, expressionEnd).trimEnd()
    expressionEnd = lineStart + beforeDot.length
    if (beforeDot.endsWith('?')) {
      beforeDot = beforeDot.slice(0, -1).trimEnd()
      expressionEnd = lineStart + beforeDot.length
    }
    const start = wordPrefixStart(source, expressionEnd)
    if (start === expressionEnd || start < lineStart) {
      break
    }
    segments.push(source.slice(start, expressionEnd))
    end = start
  }
  segments.reverse()
  if (
    segments.length === 0
    || (segments.length === 1
      && (segments[0] === 'this' || segments[0] === 'super'))
  ) {
    return undefined
  }
  return segments.join('.')
}

export function wordPrefixStart(source: string, offset: number): number {
  let start = Math.min(offset, source.length)
  while (start > 0) {
    const last = source.charCodeAt(start - 1)
    const previous = start >= 2 && last >= 0xDC00 && last <= 0xDFFF ? start - 2 : start - 1
    if (!/^[$\u200C\u200D\p{ID_Continue}]$/u.test(source.slice(previous, start))) {
      break
    }
    start = previous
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

function sameSpan(left: SourceSpan, right: SourceSpan): boolean {
  return left.start === right.start && left.end === right.end
}

export function quoteScopeAt(analysis: AnalyzeResult | undefined, offset: number): SourceSpan | undefined {
  if (!analysis) {
    return undefined
  }
  const scopes: SourceSpan[] = []
  for (const scope of analysis.quoteScopes ?? []) {
    if (
      !contains(scope.span, offset)
      || scope.interpolations.some(interpolation => contains(interpolation, offset))
    ) {
      continue
    }
    scopes.push(scope.span)
  }
  if (scopes.length === 0) {
    for (const declaration of analysis.declarations) {
      if (declaration.quoteScope && contains(declaration.quoteScope, offset)) {
        scopes.push(declaration.quoteScope)
      }
    }
    for (const word of analysis.words) {
      if (word.quoteScope && contains(word.quoteScope, offset)) {
        scopes.push(word.quoteScope)
      }
    }
  }
  scopes.sort((left, right) => spanLength(left) - spanLength(right))
  return scopes[0]
}

function effectiveQuoteScope(
  analysis: AnalyzeResult,
  offset: number,
  quoteScope?: SourceSpan | null,
): SourceSpan | undefined {
  if (quoteScope === null) {
    return undefined
  }
  if (quoteScope !== undefined) {
    return quoteScope
  }
  return quoteScopeAt(analysis, offset)
}

function sameQuoteScope(
  left: SourceSpan | null | undefined,
  right: SourceSpan | null | undefined,
): boolean {
  const a = left ?? undefined
  const b = right ?? undefined
  if (a === undefined || b === undefined) {
    return a === b
  }
  return sameSpan(a, b)
}

function quoteScopeVisible(
  declarationScope: SourceSpan | null | undefined,
  current: SourceSpan | undefined,
): boolean {
  const scope = declarationScope ?? undefined
  if (scope === undefined) {
    return true
  }
  if (current === undefined) {
    return false
  }
  return sameSpan(scope, current)
    || (scope.start <= current.start && current.end <= scope.end)
}

function compareText(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0
}
