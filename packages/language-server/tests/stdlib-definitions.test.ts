import fs from 'node:fs'
import path from 'node:path'
import url from 'node:url'
import { describe, expect, it } from 'vite-plus/test'
import { createStdDefinitionResolver } from '../src/stdlib-definitions'

const ROOT = path.resolve(__dirname, '../../../stdlib')

describe('real stdlib definitions', () => {
  const resolver = createStdDefinitionResolver(ROOT)

  it('resolves std modules to real .d.tsp files', () => {
    for (const specifier of ['std', 'std/operator', 'std/collections', 'std/async', 'std/binary', 'std/utils', 'std/ast', 'std/process']) {
      const uri = resolver.resolveModuleUri(specifier)
      const relative = specifier === 'std' ? 'std/index' : specifier
      expect(uri, specifier).toBe(url.pathToFileURL(path.join(ROOT, `${relative}.d.tsp`)).href)
      expect(fs.existsSync(url.fileURLToPath(uri!))).toBe(true)
    }
  })

  it('locates named export declarations', () => {
    const target = resolver.resolve('std/collections', 'Array')
    expect(target?.uri).toBe(url.pathToFileURL(path.join(ROOT, 'std/collections.d.tsp')).href)
    const source = fs.readFileSync(url.fileURLToPath(target!.uri), 'utf8')
    expect(source.slice(target!.span.start, target!.span.end)).toBe('Array')
  })

  it('locates enum members', () => {
    const target = resolver.resolve('std', 'PlatformTarget', 'Windows')
    expect(sourceText(target!)).toBe('Windows')
    expect(sourceText(resolver.resolve('std/operator', 'Ordering', 'Less')!)).toBe('Less')
    expect(sourceText(resolver.resolve('std/collections', 'IteratorResult', 'Yield')!)).toBe('Yield')
  })

  it('does not resolve type alias members as values', () => {
    expect(resolver.resolve('std', 'Optional', 'Undefined')).toBeUndefined()
    expect(resolver.resolve('std', 'Optional', 'undefined')).toBeUndefined()
    expect(resolver.resolve('std', 'Optional.T')).toBeUndefined()
    expect(resolver.resolve('std/types', 'Awaitable', 'Promise')).toBeUndefined()
  })

  it('locates interface and class members', () => {
    const macroContext = resolver.resolve('std/ast', 'MacroContext', 'report')
    expect(sourceText(macroContext!)).toBe('report')
    const typeChecker = resolver.resolve('std/ast', 'TypeChecker', 'typeOf')
    expect(sourceText(typeChecker!)).toBe('typeOf')
    const abortSignal = resolver.resolve('std/async', 'AbortSignal', 'reason')
    expect(sourceText(abortSignal!)).toBe('reason')
  })

  it('distinguishes merged namespace factory members by owner', () => {
    for (const owner of ['Identifier', 'Diagnostic', 'CallExpression']) {
      const target = resolver.resolve('std/ast', owner, 'create')!
      expect(sourceText(target)).toBe('create')
      const source = fs.readFileSync(url.fileURLToPath(target.uri), 'utf8')
      const line = source.slice(source.lastIndexOf('\n', target.span.start - 1) + 1, source.indexOf('\n', target.span.start))
      expect(line).toContain(`export function create(`)
      expect(line).toContain(`): ${owner}`)
      expect(resolver.resolveMember('std/ast', owner, 'create')).toEqual(target)
    }
    expect(resolver.resolveMember('std/ast', 'Identifier', 'create'))
      .not
      .toEqual(resolver.resolveMember('std/ast', 'Diagnostic', 'create'))
    expect(resolver.resolve('std/ast', 'Identifier')).toBeDefined()
    expect(sourceText(resolver.resolve('std/ast', 'Identifier')!)).toBe('Identifier')
  })

  it('locates namespace declarations and their members', () => {
    expect(sourceText(resolver.resolve('std/process', 'Console')!)).toBe('Console')
    expect(sourceText(resolver.resolve('std/process', 'Console', 'log')!)).toBe('log')
  })

  it('indexes primitive static members and nested fixed-width types', () => {
    expect(sourceText(resolver.resolve('std', 'Int', 'getMinValue')!)).toBe('getMinValue')
    expect(sourceText(resolver.resolve('std', 'Float', 'getEpsilon')!)).toBe('getEpsilon')
    expect(sourceText(resolver.resolve('std', 'Int', 'Int8')!)).toBe('Int8')
    expect(sourceText(resolver.resolve('std', 'Int.Int8', 'getMaxValue')!)).toBe('getMaxValue')
    expect(resolver.namespaceMembers('std', 'Float').find(member => member.name === 'getEpsilon')).toMatchObject({
      isStatic: true,
    })
  })

  it('locates readonly and semantic Type declarations', () => {
    expect(sourceText(resolver.resolve('std/ast', 'ReadonlyIdentifier')!)).toBe('ReadonlyIdentifier')
    expect(sourceText(resolver.resolve('std/ast', 'Type')!)).toBe('Type')
  })

  it('locates re-exported value declarations', () => {
    expect(sourceText(resolver.resolve('std/binary', 'Atomics')!)).toBe('Atomics')
    expect(sourceText(resolver.resolve('std/utils', 'Math')!)).toBe('Math')
  })

  it('locates standard library files from module specifiers', () => {
    expect(resolver.resolveModuleUri('"std/collections"')).toBeUndefined()
    expect(resolver.resolveModuleUri('std/collections')).toBe(
      url.pathToFileURL(path.join(ROOT, 'std/collections.d.tsp')).href,
    )
  })
})

function sourceText(target: { uri: string, span: { start: number, end: number } }): string {
  const source = fs.readFileSync(url.fileURLToPath(target.uri), 'utf8')
  return source.slice(target.span.start, target.span.end)
}
