import type {
  AnalyzeResult,
  Declaration,
  OutlineSymbol,
  SourceSpan,
} from 'tsp-native'
import process from 'node:process'

export interface CompilationTarget {
  platform: string
  architecture: string
  evaluation: 'compile-time' | 'runtime'
}

interface ConditionalSet {
  explicit: boolean
  platforms?: Set<string>
  architectures?: Set<string>
  evaluations?: Set<string>
}

interface ConditionalCandidate {
  declarationIndex: number
  declaration: Declaration
  condition: ConditionalSet
}

type AnnotationKind = 'Platform' | 'Architecture' | 'Evaluation'

const PLATFORM_ALIASES: Readonly<Record<string, string>> = {
  win32: 'windows',
  windows: 'windows',
  darwin: 'macos',
  macos: 'macos',
  osx: 'macos',
  linux: 'linux',
  android: 'android',
  ios: 'ios',
  harmony: 'harmonyos',
  harmonyos: 'harmonyos',
  ohos: 'openharmony',
  openharmony: 'openharmony',
  freebsd: 'freebsd',
}

const ARCHITECTURE_ALIASES: Readonly<Record<string, string>> = {
  amd64: 'x64',
  arm64: 'arm64',
  aarch64: 'arm64',
  i386: 'x86',
  i686: 'x86',
  armv7: 'arm',
  armv7l: 'arm',
  riscv64: 'riscv64',
  wasm32: 'wasm32',
  wasm64: 'wasm64',
  x64: 'x64',
  x86: 'x86',
  x8664: 'x64',
}

const MODIFIER = /\b(?:abstract|async|declare|default|export|private|protected|public|readonly|static)\s*$/u
const IDENTIFIER = /^[$_\p{ID_Start}][$\u200C\u200D\p{ID_Continue}]*$/u

export function compilationTargetFrom(
  platform: string | undefined,
  architecture: string | undefined,
  evaluation?: string,
): CompilationTarget {
  return {
    platform: normalizePlatform(platform) ?? hostPlatform(),
    architecture: normalizeArchitecture(architecture) ?? hostArchitecture(),
    evaluation: normalizeEvaluation(evaluation) ?? 'runtime',
  }
}

function normalizeEvaluation(value: string | undefined): CompilationTarget['evaluation'] | undefined {
  const normalized = value?.trim().toLowerCase().replaceAll('_', '-')
  if (normalized === 'compile-time' || normalized === 'compiletime') {
    return 'compile-time'
  }
  if (normalized === 'runtime') {
    return 'runtime'
  }
  return undefined
}

export function filterAnalysisForTarget(
  analysis: AnalyzeResult,
  source: string,
  target: CompilationTarget,
): AnalyzeResult {
  const shadowedBuiltins = new Set(
    analysis.declarations
      .filter(declaration =>
        declaration.container === null
        && declaration.detail.startsWith('annotation '),
      )
      .map(declaration => declaration.name),
  )
  const conditions = new Map<number, ConditionalSet>()
  for (const [index, declaration] of analysis.declarations.entries()) {
    conditions.set(
      index,
      conditionalSet(
        leadingAnnotations(source, declaration),
        shadowedBuiltins,
      ),
    )
  }

  const removed = new Set<number>()
  const removedSpans: SourceSpan[] = []
  const functionGroups = new Map<string, ConditionalCandidate[]>()

  for (const [index, declaration] of analysis.declarations.entries()) {
    if (!isConditionalFunction(declaration)) {
      continue
    }
    const key = [
      declaration.container ?? '',
      declaration.name,
      declaration.detail,
    ].join('\0')
    const candidates = functionGroups.get(key) ?? []
    candidates.push({
      declarationIndex: index,
      declaration,
      condition: conditions.get(index)!,
    })
    functionGroups.set(key, candidates)
  }

  for (const candidates of functionGroups.values()) {
    if (!candidates.some(candidate => candidate.condition.explicit)) {
      continue
    }
    const selected = selectImplementation(candidates, target)
    if (selected === undefined) {
      for (const candidate of candidates) {
        removed.add(candidate.declarationIndex)
        removedSpans.push(candidate.declaration.fullSpan)
      }
      continue
    }
    for (const candidate of candidates) {
      if (candidate.declarationIndex !== selected) {
        removed.add(candidate.declarationIndex)
        removedSpans.push(candidate.declaration.fullSpan)
      }
    }
  }

  const importSpans = new Map<string, SourceSpan>()
  for (const [index, declaration] of analysis.declarations.entries()) {
    if (!declaration.importSource) {
      continue
    }
    if (conditions.get(index)!.explicit && !matchesCondition(
      conditions.get(index)!,
      target,
    )) {
      removed.add(index)
      importSpans.set(spanKey(declaration.fullSpan), declaration.fullSpan)
    }
  }
  removedSpans.push(...importSpans.values())

  if (removed.size === 0) {
    return analysis
  }

  const declarationMapping = new Map<number, number>()
  const declarations: Declaration[] = []
  for (const [index, declaration] of analysis.declarations.entries()) {
    if (isRemovedDeclaration(index, declaration, removed, removedSpans)) {
      continue
    }
    declarationMapping.set(index, declarations.length)
    declarations.push(declaration)
  }

  const exports = analysis.exports.flatMap((binding) => {
    if (binding.declarationIndex === null) {
      return [binding]
    }
    const mapped = declarationMapping.get(binding.declarationIndex)
    return mapped === undefined
      ? []
      : [{ ...binding, declarationIndex: mapped }]
  })
  const namespaceMembers = analysis.namespaceMembers.flatMap((member) => {
    const mapped = declarationMapping.get(member.declarationIndex)
    return mapped === undefined
      ? []
      : [{ ...member, declarationIndex: mapped }]
  })

  return {
    ...analysis,
    declarations,
    exports,
    namespaceMembers,
    outline: filterOutline(analysis.outline, removedSpans),
    foldingRanges: analysis.foldingRanges.filter(
      range => !insideRemoved(range.span, removedSpans),
    ),
    moduleReferences: analysis.moduleReferences.filter(
      reference => !insideRemoved(reference.span, removedSpans),
    ),
    words: analysis.words.filter(
      word => !insideRemoved(word.span, removedSpans),
    ),
  }
}

function isConditionalFunction(declaration: Declaration): boolean {
  return declaration.kind === 'function'
    && /\bfunction\b/u.test(declaration.detail)
}

function isRemovedDeclaration(
  index: number,
  declaration: Declaration,
  removed: Set<number>,
  removedSpans: SourceSpan[],
): boolean {
  return removed.has(index) || insideRemoved(declaration.fullSpan, removedSpans)
}

function filterOutline(
  outline: OutlineSymbol[],
  removedSpans: SourceSpan[],
): OutlineSymbol[] {
  return outline.flatMap((symbol) => {
    if (insideRemoved(symbol.span, removedSpans)) {
      return []
    }
    return [{
      ...symbol,
      children: filterOutline(symbol.children, removedSpans),
    }]
  })
}

function selectImplementation(
  candidates: ConditionalCandidate[],
  target: CompilationTarget,
): number | undefined {
  const active = candidates.filter(candidate =>
    matchesCondition(candidate.condition, target),
  )
  const defaults = active.filter(candidate => !candidate.condition.explicit)
  if (defaults.length > 1) {
    return undefined
  }
  const conditional = active.filter(candidate => candidate.condition.explicit)
  if (conditional.length > 0) {
    const mostSpecific = conditional.filter(candidate =>
      !conditional.some(
        other =>
          other.declarationIndex !== candidate.declarationIndex
          && strictlyMoreSpecific(other.condition, candidate.condition),
      ),
    )
    return mostSpecific.length === 1
      ? mostSpecific[0]?.declarationIndex
      : undefined
  }
  return defaults.length === 1
    ? defaults[0]?.declarationIndex
    : undefined
}

function matchesCondition(
  condition: ConditionalSet,
  target: CompilationTarget,
): boolean {
  return (
    (condition.platforms === undefined
      || condition.platforms.has(target.platform))
    && (condition.architectures === undefined
      || condition.architectures.has(target.architecture))
    && (condition.evaluations === undefined
      ? target.evaluation === 'runtime'
      : condition.evaluations.has(target.evaluation))
  )
}

function strictlyMoreSpecific(
  candidate: ConditionalSet,
  other: ConditionalSet,
): boolean {
  return isSubsetOf(candidate, other) && !sameApplicability(candidate, other)
}

function isSubsetOf(candidate: ConditionalSet, other: ConditionalSet): boolean {
  return setSubset(candidate.platforms, other.platforms)
    && setSubset(candidate.architectures, other.architectures)
    && setSubset(effectiveEvaluations(candidate), effectiveEvaluations(other))
}

function setSubset(
  candidate: Set<string> | undefined,
  other: Set<string> | undefined,
): boolean {
  if (other === undefined) {
    return true
  }
  if (candidate === undefined) {
    return false
  }
  return [...candidate].every(value => other.has(value))
}

function sameApplicability(
  left: ConditionalSet,
  right: ConditionalSet,
): boolean {
  return sameSet(left.platforms, right.platforms)
    && sameSet(left.architectures, right.architectures)
    && sameSet(effectiveEvaluations(left), effectiveEvaluations(right))
}

function sameSet(
  left: Set<string> | undefined,
  right: Set<string> | undefined,
): boolean {
  if (left === undefined || right === undefined) {
    return left === right
  }
  return left.size === right.size && [...left].every(value => right.has(value))
}

function effectiveEvaluations(condition: ConditionalSet): Set<string> {
  return condition.evaluations ?? new Set(['runtime'])
}

function conditionalSet(
  annotations: string[],
  shadowedBuiltins: ReadonlySet<string>,
): ConditionalSet {
  const condition: ConditionalSet = { explicit: false }
  for (const annotation of annotations) {
    const parsed = parseAnnotation(annotation)
    if (!parsed || shadowedBuiltins.has(parsed.name)) {
      continue
    }
    const values = annotationValues(parsed.name, parsed.arguments)
    if (!values) {
      continue
    }
    condition.explicit = true
    if (parsed.name === 'Platform') {
      const set = condition.platforms ?? new Set<string>()
      for (const value of values) {
        set.add(value)
      }
      condition.platforms = set
    }
    else if (parsed.name === 'Architecture') {
      const set = condition.architectures ?? new Set<string>()
      for (const value of values) {
        set.add(value)
      }
      condition.architectures = set
    }
    else {
      const set = condition.evaluations ?? new Set<string>()
      for (const value of values) {
        set.add(value)
      }
      condition.evaluations = set
    }
  }
  return condition
}

function parseAnnotation(
  text: string,
): { name: AnnotationKind, arguments: string } | undefined {
  const match = /^@(Platform|Architecture|Evaluation)(?:\(([\s\S]*)\))?$/u.exec(
    text.trim(),
  )
  if (!match) {
    return undefined
  }
  return {
    name: match[1] as AnnotationKind,
    arguments: match[2] ?? '',
  }
}

function annotationValues(
  name: AnnotationKind,
  text: string,
): string[] | undefined {
  if (!text.trim()) {
    return []
  }
  const values = text.split(',').map(part => part.trim()).filter(Boolean)
  const enumName = name === 'Platform'
    ? 'PlatformTarget'
    : name === 'Architecture'
      ? 'ArchitectureTarget'
      : 'EvaluationTarget'
  const result: string[] = []
  for (const value of values) {
    const match = new RegExp(`(?:^|\\.)${enumName}\\.([A-Za-z_$][\\w$]*)$`, 'u').exec(
      value,
    )
    if (!match?.[1]) {
      continue
    }
    const normalized = normalizeConditionValue(name, match[1])
    if (normalized) {
      result.push(normalized)
    }
  }
  return result
}

function normalizeConditionValue(
  name: AnnotationKind,
  value: string,
): string | undefined {
  if (name === 'Platform') {
    return platformMember(value)
  }
  if (name === 'Architecture') {
    return architectureMember(value)
  }
  if (value === 'CompileTime') {
    return 'compile-time'
  }
  if (value === 'Runtime') {
    return 'runtime'
  }
  return undefined
}

function platformMember(value: string): string | undefined {
  const normalized = value.toLowerCase()
  return PLATFORM_ALIASES[normalized]
}

function architectureMember(value: string): string | undefined {
  return ARCHITECTURE_ALIASES[value.toLowerCase()]
}

function leadingAnnotations(source: string, declaration: Declaration): string[] {
  const annotations: string[] = []
  let cursor = declaration.fullSpan.start
  while (cursor > 0) {
    cursor = skipWhitespaceBackward(source, cursor)
    const modifier = MODIFIER.exec(source.slice(0, cursor))
    if (modifier) {
      cursor = modifier.index
      continue
    }
    const annotation = trailingAnnotation(source, cursor)
    if (!annotation) {
      break
    }
    annotations.push(annotation.text)
    cursor = annotation.start
  }
  return annotations.reverse()
}

function trailingAnnotation(
  source: string,
  end: number,
): { start: number, text: string } | undefined {
  if (end <= 0) {
    return undefined
  }
  if (source[end - 1] === ')') {
    const open = matchingOpenParen(source, end - 1)
    if (open === undefined) {
      return undefined
    }
    const nameEnd = skipWhitespaceBackward(source, open)
    const name = identifierBackward(source, nameEnd)
    if (!name || source[name.start - 1] !== '@') {
      return undefined
    }
    return {
      start: name.start - 1,
      text: source.slice(name.start - 1, end),
    }
  }
  const name = identifierBackward(source, end)
  if (!name || source[name.start - 1] !== '@') {
    return undefined
  }
  return {
    start: name.start - 1,
    text: source.slice(name.start - 1, end),
  }
}

function matchingOpenParen(source: string, close: number): number | undefined {
  let depth = 0
  let quote: string | undefined
  let escaped = false
  for (let index = close; index >= 0; index -= 1) {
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
      continue
    }
    if (character === '"' || character === '\'') {
      quote = character
    }
    else if (character === ')') {
      depth += 1
    }
    else if (character === '(') {
      depth -= 1
      if (depth === 0) {
        return index
      }
    }
  }
  return undefined
}

function identifierBackward(
  source: string,
  end: number,
): { start: number } | undefined {
  let start = end
  while (start > 0 && IDENTIFIER.test(source[start - 1]!)) {
    start -= 1
  }
  return start === end ? undefined : { start }
}

function skipWhitespaceBackward(source: string, end: number): number {
  let cursor = end
  while (cursor > 0 && /\s/u.test(source[cursor - 1]!)) {
    cursor -= 1
  }
  return cursor
}

function insideRemoved(span: SourceSpan, removed: SourceSpan[]): boolean {
  return removed.some(
    candidate =>
      candidate.start <= span.start
      && span.end <= candidate.end,
  )
}

function spanKey(span: SourceSpan): string {
  return `${span.start}:${span.end}`
}

function normalizePlatform(value: string | undefined): string | undefined {
  if (!value) {
    return undefined
  }
  return PLATFORM_ALIASES[value.trim().toLowerCase()]
}

function normalizeArchitecture(value: string | undefined): string | undefined {
  if (!value) {
    return undefined
  }
  return ARCHITECTURE_ALIASES[value.trim().toLowerCase()]
}

function hostPlatform(): string {
  switch (process.platform) {
    case 'win32':
      return 'windows'
    case 'darwin':
      return 'macos'
    case 'android':
      return 'android'
    case 'freebsd':
      return 'freebsd'
    default:
      return 'linux'
  }
}

function hostArchitecture(): string {
  switch (process.arch) {
    case 'x64':
      return 'x64'
    case 'arm64':
      return 'arm64'
    case 'ia32':
      return 'x86'
    case 'arm':
      return 'arm'
    case 'riscv64':
      return 'riscv64'
    default:
      return 'x64'
  }
}
