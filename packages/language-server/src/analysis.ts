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
    && !analysis.diagnostics.some(diagnostic => diagnostic.phase === 'parse')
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
      result = resolveTypeDeclarationIndices(analysis, target, offset, seen)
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
    const member = resolveMember(analysis, name, offset, declaration.name)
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
    )
  }
}

function dedupeIndices(indices: number[]): number[] {
  return indices.filter((index, position) => indices.indexOf(index) === position)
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
      if (receiver === 'this' || receiver === 'super') {
        pushMemberCompletions(
          analysis,
          prefix,
          offset,
          enclosingContainer(analysis, offset),
          seen,
          result,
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
      )
    }
  }
  else {
    for (const declaration of analysis?.declarations ?? []) {
      const scope = declaration.scope
      const atEndOfFileScope = offset === source.length && scope.start === 0 && scope.end === offset
      if (
        !declaration.lexical
        || (!contains(scope, offset) && !atEndOfFileScope)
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

export interface StdContractMemberReference {
  contract: StdTypeContract
  member: StdMember
  isStatic: boolean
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
): number | undefined {
  return lexicalCandidates(analysis, name, offset)[0]
}

function lexicalCandidates(
  analysis: AnalyzeResult,
  name: string,
  offset: number,
): number[] {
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
  const [candidate] = analysis.namespaceMembers
    .filter(
      member =>
        member.namespace === namespace
        && member.name === name
        && (member.exported || insideNamespace),
    )
    .flatMap((member) => {
      const declaration = analysis.declarations[member.declarationIndex]
      return declaration ? [{ member, declaration }] : []
    })
    .sort(
      (left, right) =>
        left.declaration.span.start - right.declaration.span.start,
    )
  return candidate?.member.declarationIndex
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
  return analysis.declarations.some(
    (declaration, index) =>
      declaration.kind === 'namespace'
      && contains(declaration.fullSpan, offset)
      && namespacePathForDeclaration(analysis, index) === namespace,
  )
}

function enclosingNamespacePaths(
  analysis: AnalyzeResult,
  offset: number,
): string[] {
  const paths = analysis.declarations
    .map((declaration, index) => ({ declaration, index }))
    .filter(
      ({ declaration }) =>
        declaration.kind === 'namespace'
        && contains(declaration.fullSpan, offset),
    )
    .sort(
      (left, right) =>
        spanLength(right.declaration.fullSpan)
        - spanLength(left.declaration.fullSpan),
    )
    .flatMap(({ index }) => {
      const path = namespacePathForDeclaration(analysis, index)
      return path ? [path] : []
    })
  return paths.filter((path, index) => paths.indexOf(path) === index)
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
): void {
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
    const before = source.slice(0, end).trimEnd()
    if (!before.endsWith('.')) {
      break
    }
    let beforeDot = before.slice(0, -1).trimEnd()
    if (beforeDot.endsWith('?')) {
      beforeDot = beforeDot.slice(0, -1).trimEnd()
    }
    const start = wordPrefixStart(source, beforeDot.length)
    if (start === beforeDot.length) {
      break
    }
    segments.push(source.slice(start, beforeDot.length))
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

function compareText(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0
}
