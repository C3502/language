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

  it('does not resolve transparent enum members as values', () => {
    expect(resolver.resolve('std', 'Optional', 'Undefined')).toBeUndefined()
    expect(resolver.resolve('std', 'Optional', 'undefined')).toBeUndefined()
    expect(resolver.resolve('std', 'Optional.T')).toBeUndefined()
    expect(resolver.resolve('std/async', 'Awaitable', 'Promise')).toBeUndefined()
  })

  it('locates interface and class members', () => {
    const macroContext = resolver.resolve('std/ast', 'MacroContext', 'report')
    expect(sourceText(macroContext!)).toBe('report')
    const typeChecker = resolver.resolve('std/ast', 'TypeChecker', 'getTypeOf')
    expect(sourceText(typeChecker!)).toBe('getTypeOf')
    const abortSignal = resolver.resolve('std/async', 'AbortSignal', 'reason')
    expect(sourceText(abortSignal!)).toBe('reason')
  })

  it('locates namespace declarations and their members', () => {
    expect(sourceText(resolver.resolve('std/process', 'Console')!)).toBe('Console')
    expect(sourceText(resolver.resolve('std/process', 'Console', 'log')!)).toBe('log')
  })

  it('locates SyntaxKind and semantic Type declarations', () => {
    expect(sourceText(resolver.resolve('std/ast', 'SyntaxKind')!)).toBe('SyntaxKind')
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
