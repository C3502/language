import type { SourceSpan } from 'tsp-native'
import fs from 'node:fs'
import path from 'node:path'
import process from 'node:process'
import url from 'node:url'
import { TextDocument } from 'vscode-languageserver-textdocument'
import { stdEnumMembers, stdValueEnumMembers } from './stdlib'

export interface StdDefinitionTarget {
  uri: string
  span: SourceSpan
}

export interface StdDeclarationRecord {
  name: string
  kind: string
  span: SourceSpan
  start: number
}

export interface StdNamespaceMemberRecord {
  name: string
  kind: string
  exported: boolean
  isStatic?: boolean
  span: SourceSpan
  start: number
}

interface StdDefinitionModule {
  uri: string
  document: TextDocument
  source: string
  declarations: Map<string, SourceSpan>
  declarationKinds: Map<string, string>
  declarationsByName: Map<string, StdDeclarationRecord[]>
  exportedClasses: ReadonlySet<string>
  members: Map<string, SourceSpan>
  namespaceMembers: Map<string, SourceSpan>
  namespaceMemberLists: Map<string, StdNamespaceMemberRecord[]>
}

// Only top-level declarations start at column 0. Nested declarations inside
// namespaces/interfaces are always indented and must not enter the module
// declaration table (otherwise a namespace member such as `create` would
// overwrite unrelated top-level lookups and cut namespace regions short).
const DECLARATION_PATTERN
  = /^export\s+(?:declare\s+)?(?:abstract\s+)?(class|interface|enum|function|macro|annotation|type|namespace)\s+([A-Za-z_$][\w$]*)/gm
const ENUM_MEMBER_PATTERN
  = /^([ \t]*)([A-Z_$][\w$]*)(?:\s*\([^)]*\))?\s*(?:[=,:]|$)/i
const RE_EXPORT_PATTERN = /^export\s+\{\s*([A-Za-z_$][\w$]*)\s*\}\s*(?:;\s*)?$/gm
const CONSTANT_PATTERN = /^declare\s+const\s+([A-Za-z_$][\w$]*)\b/gm
const TYPE_MEMBER_PATTERN = /^([ \t]*)(?:(?:public|private|protected|static|abstract|readonly|get|set)\s+)*([A-Za-z_$][\w$]*)\??\s*(?:[(:<=]|$)/
const NAMESPACE_MEMBER_PATTERN = /^([ \t]*)(?:(?:export|declare)\s+)*(?:abstract\s+)?(?:function|const|let|var|class|interface|enum|type|namespace)\s+([A-Za-z_$][\w$]*)/

interface DeclarationRegion {
  name: string
  start: number
}

interface MemberMatch {
  indent: string
  name: string
  index: number
}

export function stdlibDirectory(): string {
  const optionIndex = process.argv.indexOf('--stdlib-dir')
  const inlineOption = process.argv.find(argument =>
    argument.startsWith('--stdlib-dir='),
  )
  const configured = inlineOption
    ? inlineOption.slice('--stdlib-dir='.length)
    : optionIndex === -1
      ? undefined
      : process.argv[optionIndex + 1]
  const directory = configured?.trim() || process.env.TSP_STDLIB_DIR?.trim()
  if (directory) {
    return path.isAbsolute(directory)
      ? directory
      : path.resolve(process.cwd(), directory)
  }
  const bundledDirectory = path.resolve(__dirname, 'stdlib')
  if (fs.existsSync(path.join(bundledDirectory, 'std', 'index.d.tsp'))) {
    return bundledDirectory
  }
  const discovered = discoverStdlibDirectory()
  if (discovered) {
    return discovered
  }
  throw new Error(
    'Unable to locate TSP standard library files. '
    + 'Pass --stdlib-dir or set TSP_STDLIB_DIR.',
  )
}

export function createStdDefinitionResolver(rootDirectory = stdlibDirectory()) {
  const nestedDirectory = path.join(rootDirectory, 'std')
  const directory = fs.existsSync(path.join(nestedDirectory, 'index.d.tsp'))
    || !fs.existsSync(path.join(rootDirectory, 'index.d.tsp'))
    ? nestedDirectory
    : rootDirectory
  const modules = new Map<string, StdDefinitionModule | null>()
  const moduleFiles = new Map<string, { filePath: string, uri: string } | null>()
  const modulesByUri = new Map<string, StdDefinitionModule>()

  return {
    rootDirectory,
    documentForSpecifier(specifier: string): TextDocument | undefined {
      return loadModule(specifier)?.document
    },
    documentForUri(uri: string): TextDocument | undefined {
      return modulesByUri.get(uri)?.document
    },
    resolveModuleUri(specifier: string): string | undefined {
      return moduleFile(specifier)?.uri
    },
    exportedClasses(specifier: string): ReadonlySet<string> | undefined {
      return loadModule(specifier)?.exportedClasses
    },
    resolveMember(specifier: string, owner: string, member: string): StdDefinitionTarget | undefined {
      const module = loadModule(specifier)
      const span = module ? resolveMemberSpan(module, specifier, owner, member) : undefined
      return span && module ? { uri: module.uri, span } : undefined
    },
    resolve(specifier: string, name: string, member?: string): StdDefinitionTarget | undefined {
      const module = loadModule(specifier)
      if (!module) {
        return undefined
      }
      const span = member
        ? resolveMemberSpan(module, specifier, name, member)
        ?? (name === member ? module.declarations.get(name) : undefined)
        : module.declarations.get(name) ?? module.members.get(name)
      return span ? { uri: module.uri, span } : undefined
    },
    declarations(specifier: string, name: string): readonly StdDeclarationRecord[] {
      return loadModule(specifier)?.declarationsByName.get(name) ?? []
    },
    hasNamespace(specifier: string, name: string): boolean {
      return Boolean(loadModule(specifier)?.declarationsByName.get(name)?.some(record => record.kind === 'namespace'))
    },
    resolveDeclaration(
      specifier: string,
      name: string,
      kinds?: readonly string[],
    ): StdDefinitionTarget | undefined {
      const module = loadModule(specifier)
      const records = module?.declarationsByName.get(name) ?? []
      const record = kinds?.length
        ? records.find(candidate => kinds.includes(candidate.kind))
        : records[0]
      return record && module ? { uri: module.uri, span: record.span } : undefined
    },
    namespaceMembers(specifier: string, owner: string): readonly StdNamespaceMemberRecord[] {
      return loadModule(specifier)?.namespaceMemberLists.get(owner) ?? []
    },
    namespaceMember(
      specifier: string,
      owner: string,
      member: string,
    ): StdNamespaceMemberRecord | undefined {
      return loadModule(specifier)?.namespaceMemberLists.get(owner)?.find(candidate => candidate.name === member)
    },
    declarationRecord(specifier: string, name: string, member?: string): StdDeclarationRecord | undefined {
      const module = loadModule(specifier)
      if (!module) {
        return undefined
      }
      if (member) {
        const namespaceRecord = module.namespaceMemberLists.get(name)?.find(candidate => candidate.name === member)
        if (namespaceRecord) {
          return namespaceRecord
        }
      }
      return module.declarationsByName.get(name)?.find(record => record.kind !== 'namespace')
        ?? module.declarationsByName.get(name)?.[0]
    },
  }

  function moduleFile(specifier: string): { filePath: string, uri: string } | undefined {
    if (moduleFiles.has(specifier)) {
      return moduleFiles.get(specifier) ?? undefined
    }
    const relativeFile = resolveStdlibSpecifier(specifier)
    if (!relativeFile) {
      moduleFiles.set(specifier, null)
      return undefined
    }
    const filePath = path.join(directory, relativeFile)
    try {
      if (!fs.statSync(filePath).isFile()) {
        moduleFiles.set(specifier, null)
        return undefined
      }
    }
    catch {
      moduleFiles.set(specifier, null)
      return undefined
    }
    const info = { filePath, uri: url.pathToFileURL(filePath).href }
    moduleFiles.set(specifier, info)
    return info
  }

  function loadModule(specifier: string): StdDefinitionModule | undefined {
    if (modules.has(specifier)) {
      return modules.get(specifier) ?? undefined
    }
    const file = moduleFile(specifier)
    if (!file) {
      modules.set(specifier, null)
      return undefined
    }
    let source: string
    try {
      source = fs.readFileSync(file.filePath, 'utf8')
    }
    catch {
      modules.set(specifier, null)
      return undefined
    }
    const uri = file.uri
    const document = TextDocument.create(uri, 'tsp', 0, source)
    const { declarations, declarationKinds, declarationsByName, exportedClasses, regions } = indexDeclarations(source)
    const { members, namespaceMembers, namespaceMemberLists } = indexMembers(specifier, source, declarations, regions)
    const module: StdDefinitionModule = {
      uri,
      document,
      source,
      declarations,
      declarationKinds,
      declarationsByName,
      exportedClasses,
      members,
      namespaceMembers,
      namespaceMemberLists,
    }
    modules.set(specifier, module)
    modulesByUri.set(uri, module)
    return module
  }
}

export type StdDefinitionResolver = ReturnType<typeof createStdDefinitionResolver>

function indexDeclarations(source: string) {
  const declarations = new Map<string, SourceSpan>()
  const declarationKinds = new Map<string, string>()
  const declarationsByName = new Map<string, StdDeclarationRecord[]>()
  const exportedClasses = new Set<string>()
  const regions: DeclarationRegion[] = []
  const addRecord = (name: string, kind: string, start: number, declarationStart: number) => {
    const list = declarationsByName.get(name) ?? []
    list.push({ name, kind, span: { start, end: start + name.length }, start: declarationStart })
    declarationsByName.set(name, list)
  }
  for (const match of source.matchAll(DECLARATION_PATTERN)) {
    const [, kind, name] = match
    if (!name || !kind) {
      continue
    }
    const start = match.index + match[0].lastIndexOf(name)
    addRecord(name, kind, start, match.index)
    const previousKind = declarationKinds.get(name)
    if (!declarations.has(name) || (previousKind === 'namespace' && kind !== 'namespace')) {
      declarations.set(name, { start, end: start + name.length })
      declarationKinds.set(name, kind)
    }
    regions.push({ name, start: match.index })
    if (kind === 'class') {
      exportedClasses.add(name)
    }
  }
  for (const match of source.matchAll(RE_EXPORT_PATTERN)) {
    const name = match[1]
    if (!name || declarations.has(name)) {
      continue
    }
    const lineStart = match.index
    const start = lineStart + match[0].indexOf(name)
    declarations.set(name, { start, end: start + name.length })
  }
  for (const match of source.matchAll(CONSTANT_PATTERN)) {
    const name = match[1]
    if (!name || declarations.has(name)) {
      continue
    }
    const start = match.index + match[0].indexOf(name)
    addRecord(name, 'const', start, match.index)
    declarations.set(name, { start, end: start + name.length })
  }
  return { declarations, declarationKinds, declarationsByName, exportedClasses, regions }
}

function resolveMemberSpan(
  module: StdDefinitionModule,
  specifier: string,
  owner: string,
  member: string,
): SourceSpan | undefined {
  const key = `${owner}.${member}`
  const span = module.namespaceMembers.get(key) ?? module.members.get(key)
  if (span) {
    return span
  }
  if (owner === member) {
    return module.declarations.get(owner)
  }
  if (stdEnumMembers(specifier, owner) || module.declarationKinds.get(owner) === 'type') {
    return undefined
  }
  return undefined
}

function indexMembers(
  specifier: string,
  source: string,
  declarations: ReadonlyMap<string, SourceSpan>,
  regions: DeclarationRegion[],
): {
  members: Map<string, SourceSpan>
  namespaceMembers: Map<string, SourceSpan>
  namespaceMemberLists: Map<string, StdNamespaceMemberRecord[]>
} {
  const result = new Map<string, SourceSpan>()
  const namespaceMembers = new Map<string, SourceSpan>()
  const namespaceMemberLists = new Map<string, StdNamespaceMemberRecord[]>()

  const addMember = (
    owner: string,
    name: string,
    kind: string,
    exported: boolean,
    start: number,
    isStatic?: boolean,
  ): void => {
    const span = { start, end: start + name.length }
    result.set(`${owner}.${name}`, span)
    namespaceMembers.set(`${owner}.${name}`, span)
    const list = namespaceMemberLists.get(owner) ?? []
    const existing = list.find(member => member.name === name && member.isStatic === isStatic)
    if (!existing) {
      list.push({
        name,
        kind,
        exported,
        isStatic,
        span,
        start,
      })
      namespaceMemberLists.set(owner, list)
    }
  }

  for (let index = 0; index < regions.length; index += 1) {
    const region = regions[index]!
    const next = regions[index + 1]?.start ?? source.length
    const declaration = source.slice(region.start, next)
    const kind = declarationKindAt(declaration)
    indexRegion(
      region.name,
      region.start,
      next,
      kind,
      true,
    )
  }

  function indexRegion(
    owner: string,
    declarationStart: number,
    limit: number,
    kind: string,
    exported: boolean,
  ): void {
    const braceStart = findOpeningBrace(source, declarationStart, limit)
    if (braceStart < 0) {
      return
    }
    const braceEnd = findMatchingBrace(source, braceStart, limit)
    if (braceEnd < 0) {
      return
    }
    const memberBody = source.slice(braceStart + 1, braceEnd)
    let lineOffset = 0
    for (const line of memberBody.split('\n')) {
      const absoluteLineStart = braceStart + 1 + lineOffset
      const trimmed = line.trim()
      if (
        trimmed === ''
        || trimmed.startsWith('//')
        || trimmed.startsWith('/*')
        || trimmed.startsWith('*')
      ) {
        lineOffset += line.length + 1
        continue
      }

      const isEnum = kind === 'enum'
      const isNamespace = kind === 'namespace'
      const match = isEnum
        ? enumMemberMatch(line)
        : isNamespace
          ? namespaceMemberMatch(line)
          : typeMemberMatch(line)
      const member = match?.name
      if (!member || member === 'constructor') {
        lineOffset += line.length + 1
        continue
      }

      const memberStart = absoluteLineStart + match.index
      const memberKind = isEnum
        ? 'const'
        : /\b(function|const|let|var|class|interface|enum|type|namespace)\b/.exec(trimmed)?.[1]
          ?? (kind === 'class' || kind === 'interface' ? 'method' : 'const')
      const nested = isNamespace
        ? namespaceMemberMatch(line)
        : undefined
      const nestedKind = nested
        ? /\b(class|interface|enum|type|namespace)\b/.exec(trimmed)?.[1]
        : undefined
      const memberExported = isNamespace
        ? /^\s*export\b/.test(line)
        : exported
      const memberIsStatic = kind === 'class' || kind === 'interface'
        ? /\bstatic\b/.test(trimmed)
        : undefined

      if (isEnum) {
        const valueMemberList = stdValueEnumMembers(specifier, owner)
        if (valueMemberList && !valueMemberList.some(value => value.name === member)) {
          lineOffset += line.length + 1
          continue
        }
      }

      addMember(
        owner,
        member,
        memberKind,
        memberExported,
        memberStart,
        memberIsStatic,
      )

      if (nestedKind) {
        const nestedLimit = findMatchingBrace(
          source,
          findOpeningBrace(source, memberStart, braceEnd),
          braceEnd,
        )
        if (nestedLimit >= 0) {
          indexRegion(
            `${owner}.${member}`,
            memberStart,
            nestedLimit + 1,
            nestedKind,
            memberExported,
          )
        }
      }
      lineOffset += line.length + 1
    }
  }

  return { members: result, namespaceMembers, namespaceMemberLists }
}

function declarationKindAt(declaration: string): string {
  return /^\s*export\s+(?:declare\s+)?(?:abstract\s+)?([a-z]+)/.exec(declaration)?.[1] ?? ''
}

function findOpeningBrace(source: string, start: number, limit: number): number {
  for (let index = start; index < limit; index += 1) {
    if (source[index] === '{') {
      return index
    }
  }
  return -1
}

function findMatchingBrace(source: string, start: number, limit: number): number {
  if (start < 0 || start >= limit || source[start] !== '{') {
    return -1
  }
  let depth = 0
  let quote: '"' | '\'' | '`' | undefined
  let lineComment = false
  let blockComment = false
  for (let index = start; index < limit; index += 1) {
    const current = source[index]!
    const next = source[index + 1]
    if (lineComment) {
      if (current === '\n') {
        lineComment = false
      }
      continue
    }
    if (blockComment) {
      if (current === '*' && next === '/') {
        blockComment = false
        index += 1
      }
      continue
    }
    if (quote) {
      if (current === '\\') {
        index += 1
      }
      else if (current === quote) {
        quote = undefined
      }
      continue
    }
    if (current === '/' && next === '/') {
      lineComment = true
      index += 1
      continue
    }
    if (current === '/' && next === '*') {
      blockComment = true
      index += 1
      continue
    }
    if (current === '"' || current === '\'' || current === '`') {
      quote = current
      continue
    }
    if (current === '{') {
      depth += 1
    }
    else if (current === '}') {
      depth -= 1
      if (depth === 0) {
        return index
      }
    }
  }
  return -1
}

function enumMemberMatch(line: string): MemberMatch | null {
  const match = ENUM_MEMBER_PATTERN.exec(line)
  if (!match?.[2]) {
    return null
  }
  return { indent: match[1] ?? '', name: match[2], index: match.index + (match[1]?.length ?? 0) }
}

function typeMemberMatch(line: string): MemberMatch | null {
  const match = TYPE_MEMBER_PATTERN.exec(line)
  const indent = match?.[1]
  const name = match?.[2]
  if (!indent || !name) {
    return null
  }
  const prefixEnd = indent.length + line.slice(indent.length).indexOf(name)
  return { indent, name, index: prefixEnd }
}

function namespaceMemberMatch(line: string): MemberMatch | null {
  const match = NAMESPACE_MEMBER_PATTERN.exec(line)
  const indent = match?.[1]
  const name = match?.[2]
  if (!indent || !name) {
    return null
  }
  const prefixEnd = indent.length + line.slice(indent.length).indexOf(name)
  return { indent, name, index: prefixEnd }
}

function discoverStdlibDirectory(): string | undefined {
  const candidates = [
    path.join(process.cwd(), 'stdlib'),
    path.resolve(__dirname, '..', '..', '..', 'stdlib'),
    path.resolve(__dirname, '..', '..', 'stdlib'),
  ]
  return candidates.find(candidate =>
    fs.existsSync(path.join(candidate, 'std', 'index.d.tsp')),
  )
}

function resolveStdlibSpecifier(specifier: string): string | undefined {
  if (specifier === 'std') {
    return 'index.d.tsp'
  }
  const prefix = 'std/'
  if (!specifier.startsWith(prefix)) {
    return undefined
  }
  const relative = specifier.slice(prefix.length)
  if (
    relative.length === 0
    || relative.split('/').some(segment =>
      segment === '' || segment === '.' || segment === '..',
    )
  ) {
    return undefined
  }
  return `${relative}.d.tsp`
}
