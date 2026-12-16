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

interface StdDefinitionModule {
  uri: string
  document: TextDocument
  source: string
  declarations: Map<string, SourceSpan>
  declarationKinds: Map<string, string>
  exportedClasses: ReadonlySet<string>
  members: Map<string, SourceSpan>
}

const DECLARATION_PATTERN
  = /^[ \t]*export\s+(?:declare\s+)?(?:abstract\s+)?(class|interface|enum|function|macro|annotation|type|namespace)\s+([A-Za-z_$][\w$]*)/gm
const DECLARATION_START_PATTERN
  = /^[ \t]*export\s+(?:declare\s+)?(?:abstract\s+)?(?:class|interface|enum|function|macro|annotation|type|namespace)\b/gm
const ENUM_MEMBER_PATTERN
  = /^([ \t]*)([A-Z_$][\w$]*)(?:\s*\([^)]*\))?\s*(?:[=,:]|$)/i
const RE_EXPORT_PATTERN = /^export\s+\{\s*([A-Za-z_$][\w$]*)\s*\}\s*(?:;\s*)?$/gm
const CONSTANT_PATTERN = /^[ \t]*(?:export\s+)?declare\s+const\s+([A-Za-z_$][\w$]*)\b/gm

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

  return {
    rootDirectory,
    documentForUri(uri: string): TextDocument | undefined {
      for (const module of modules.values()) {
        if (module?.uri === uri) {
          return module.document
        }
      }
      return undefined
    },
    resolveModuleUri(specifier: string): string | undefined {
      return loadModule(specifier)?.uri
    },
    exportedClasses(specifier: string): ReadonlySet<string> | undefined {
      return loadModule(specifier)?.exportedClasses
    },
    resolve(specifier: string, name: string, member?: string): StdDefinitionTarget | undefined {
      const module = loadModule(specifier)
      if (!module) {
        return undefined
      }
      let span = member
        ? module.members.get(`${name}.${member}`)
        : module.declarations.get(name) ?? module.members.get(name)
      if (!span && member) {
        if (name === member) {
          span = module.declarations.get(name)
        }
        else if (!stdEnumMembers(specifier, name) && module.declarationKinds.get(name) !== 'type') {
          span = module.declarations.get(`${name}.${member}`)
            ?? module.declarations.get(member) ?? module.declarations.get(name)
        }
      }
      return span ? { uri: module.uri, span } : undefined
    },
  }

  function loadModule(specifier: string): StdDefinitionModule | undefined {
    if (modules.has(specifier)) {
      return modules.get(specifier) ?? undefined
    }
    const relativeFile = resolveStdlibSpecifier(specifier)
    if (!relativeFile) {
      modules.set(specifier, null)
      return undefined
    }
    const filePath = path.join(directory, relativeFile)
    let source: string
    try {
      source = fs.readFileSync(filePath, 'utf8')
    }
    catch {
      modules.set(specifier, null)
      return undefined
    }
    const uri = url.pathToFileURL(filePath).href
    const document = TextDocument.create(uri, 'tsp', 0, source)
    const { declarations, declarationKinds, exportedClasses } = indexDeclarations(source)
    const members = indexMembers(specifier, source, declarations)
    const module: StdDefinitionModule = {
      uri,
      document,
      source,
      declarations,
      declarationKinds,
      exportedClasses,
      members,
    }
    modules.set(specifier, module)
    return module
  }
}

export type StdDefinitionResolver = ReturnType<typeof createStdDefinitionResolver>

function indexDeclarations(source: string) {
  const declarations = new Map<string, SourceSpan>()
  const declarationKinds = new Map<string, string>()
  const exportedClasses = new Set<string>()
  for (const match of source.matchAll(DECLARATION_PATTERN)) {
    const [, kind, name] = match
    if (!name || !kind) {
      continue
    }
    const start = match.index + match[0].lastIndexOf(name)
    declarations.set(name, { start, end: start + name.length })
    declarationKinds.set(name, kind)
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
    declarations.set(name, { start, end: start + name.length })
  }
  return { declarations, declarationKinds, exportedClasses }
}

function indexMembers(
  specifier: string,
  source: string,
  declarations: ReadonlyMap<string, SourceSpan>,
): Map<string, SourceSpan> {
  const result = new Map<string, SourceSpan>()
  const regions = declarationRegions(source, declarations)
  for (let index = 0; index < regions.length; index += 1) {
    const region = regions[index]!
    const next = regions[index + 1]?.start ?? source.length
    const body = source.slice(region.start, next)
    const isEnum = /^export\s+(?:declare\s+)?enum\b/.test(body)
    const isNamespace = /^export\s+(?:declare\s+)?namespace\b/.test(body)
    const valueMembers = isEnum ? stdValueEnumMembers(specifier, region.name) : undefined
    const braceStart = body.indexOf('{')
    const braceEnd = body.lastIndexOf('}')
    const memberBody = braceStart >= 0 && braceEnd > braceStart
      ? body.slice(braceStart + 1, braceEnd)
      : ''
    let lineOffset = 0
    for (const line of memberBody.split('\n')) {
      const trimmed = line.trim()
      if (trimmed === '' || trimmed.startsWith('//') || trimmed.startsWith('/*') || trimmed.startsWith('*')) {
        lineOffset += line.length + 1
        continue
      }
      const match = isEnum
        ? enumMemberMatch(line)
        : isNamespace
          ? namespaceMemberMatch(line)
          : typeMemberMatch(line)
      const member = match?.name
      if (
        !member
        || member === 'constructor'
        || (valueMembers && !valueMembers.some(value => value.name === member))
      ) {
        lineOffset += line.length + 1
        continue
      }
      const start = region.start + braceStart + 1 + lineOffset + match.index
      result.set(`${region.name}.${member}`, {
        start,
        end: start + member.length,
      })
      lineOffset += line.length + 1
    }
  }
  return result
}

function enumMemberMatch(line: string): MemberMatch | null {
  const match = ENUM_MEMBER_PATTERN.exec(line)
  if (!match?.[2]) {
    return null
  }
  return { indent: match[1] ?? '', name: match[2], index: match.index + (match[1]?.length ?? 0) }
}

function typeMemberMatch(line: string): MemberMatch | null {
  const match = /^([ \t]*)(?:(?:public|private|protected|static|abstract|readonly|get|set)\s+)*([A-Za-z_$][\w$]*)\??\s*(?:[(:<=]|$)/.exec(line)
  const indent = match?.[1]
  const name = match?.[2]
  if (!indent || !name) {
    return null
  }
  const prefixEnd = indent.length + line.slice(indent.length).indexOf(name)
  return { indent, name, index: prefixEnd }
}

function namespaceMemberMatch(line: string): MemberMatch | null {
  const match = /^([ \t]*)(?:(?:export|declare)\s+)*(?:abstract\s+)?(?:function|const|let|var|class|interface|enum|type|namespace)\s+([A-Za-z_$][\w$]*)/.exec(line)
  const indent = match?.[1]
  const name = match?.[2]
  if (!indent || !name) {
    return null
  }
  const prefixEnd = indent.length + line.slice(indent.length).indexOf(name)
  return { indent, name, index: prefixEnd }
}

function declarationRegions(
  source: string,
  declarations: ReadonlyMap<string, SourceSpan>,
): DeclarationRegion[] {
  const regions: DeclarationRegion[] = []
  for (const match of source.matchAll(DECLARATION_START_PATTERN)) {
    const tail = source.slice(match.index + match[0].length)
    const name = /^\s+([A-Z_$][\w$]*)/i.exec(tail)?.[1]
    if (!name || !declarations.has(name)) {
      continue
    }
    regions.push({ name, start: match.index })
  }
  return regions.sort((left, right) => left.start - right.start)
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
