import bufferModule from 'node:buffer'

import child_process from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import url from 'node:url'
import {
  analyze as nativeAnalyze,
  semanticTokens as nativeSemanticTokens,
  semanticTokenTypes as nativeSemanticTokenTypes,
  signatureHelp as nativeSignatureHelp,
} from 'tsp-native'
import { describe, expect, it } from 'vite-plus/test'
import { keywordDocs, reservedDocs } from '../src/documentation'
import {
  stdContractMember,
  stdEnumMember,
  stdEnumMembers,
  stdExport,
  stdExportHasType,
  stdExportHasValue,
  stdHasEnumMember,
  stdModule,
  stdTypeContract,
} from '../src/stdlib'

const SERVER_PATH = path.resolve(__dirname, '../dist/bin.cjs')
const URI = 'file:///language-server-test.tsp'

describe('tsp language server', () => {
  it('documents every keyword recognized by the Rust lexer', () => {
    const lexer = fs.readFileSync(path.resolve(__dirname, '../../../crates/tsp-core/src/lexer.rs'), 'utf8')
    const keywords = [...lexer.matchAll(/"([a-z]+)" => Self::\w+,/g)].map(match => match[1]!)
    expect(keywords).toContain('function')
    expect(keywords.filter(word => !keywordDocs.has(word) && !reservedDocs.has(word))).toEqual([])
  })

  it('uses checker types for generic calls, callback parameters, destructuring and branch returns', () => {
    const source = [
      'class Box { count: Int = 0 }',
      'function choose(flag: Boolean) { if (flag) { return new Box() } return new Box() }',
      'function identity<T>(value: T): T { return value }',
      'function read(visitor: (item: Box) => Int): void {}',
      'read(item => item.count)',
      'const boxCount = identity(choose(true)).count',
      'declare const pair: [Box, String]',
      'const [first, second] = pair',
      'const mixed = [1, "text"]',
    ].join('\n')
    const analysis = nativeAnalyze(source)
    expect(analysis.diagnostics).toEqual([])
    const typeOf = (name: string) => analysis.declarations.find(item => item.name === name)?.typeName
    expect(analysis.declarations.find(item => item.name === 'choose')?.detail).toContain('): Box')
    expect([typeOf('item'), typeOf('boxCount'), typeOf('first'), typeOf('second')]).toEqual(['Box', 'Int', 'Box', 'String'])
    expect(typeOf('mixed')).toMatch(/^Array<(?:Int \| String|String \| Int)>$/)
  })

  it('completes an unfinished member and offers usable named, default and type-only imports', async () => {
    const libraryUri = 'file:///parts.tsp'
    const library = 'export interface Port {}\nexport default class Portal {}\nexport class Point { x: Int = 0 }\nexport function makePoint() { return new Point() }'
    const queries = [
      ['file:///incomplete.tsp', 'class Box { count: Int = 0 }\nfunction box() { return new Box() }\nbox().', 'box().'],
      ['file:///types.tsp', 'type Alias = Por', '= Por'],
      ['file:///values.tsp', 'const instance = new Por()', 'new Por'],
      ['file:///named.tsp', 'import { Poi } from "./parts"', '{ Poi'],
      ['file:///comparison.tsp', 'const value = 1 < Por', '< Por'],
      ['file:///factory.tsp', 'import { makePoint } from "./parts"\nmakePoint().', 'makePoint().'],
    ] as const
    const output = await runSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([[libraryUri, library], ...queries.map(([uri, source]): [string, string] => [uri, source])]),
      ...queries.map(([uri, source, at], index) => request(index + 2, 'textDocument/completion', {
        textDocument: { uri },
        position: afterText(source, at),
      })),
      request(8, 'shutdown'),
      notification('exit', {}),
    ])
    expect(completionItems(output, 2).map(item => item.label)).toContain('count')
    const importText = (id: number, label: string) => completionItems(output, id).find(item => item.label === label)?.additionalTextEdits?.[0]?.newText
    expect(importText(3, 'Port')).toBe('import type { Port } from "./parts"\n')
    expect(importText(4, 'Portal')).toBe('import Portal from "./parts"\n')
    expect(importText(6, 'Portal')).toBe('import Portal from "./parts"\n')
    expect(importText(4, 'Port')).toBeUndefined()
    expect(completionItems(output, 5)).toContainEqual(expect.objectContaining({ label: 'Point' }))
    expect(completionItems(output, 7).map(item => item.label)).toContain('x')
  })

  it('navigates index access, updates and the full compound operator token', async () => {
    const source = 'let values = [1]\nvalues[0] = 2\nconst read = values[0]\nvalues[0]++\nvalues[0] >>= 1'
    const cases = [
      ['values[', 0, ['IndexWritable']],
      ['values[', 1, ['IndexReadable']],
      ['values[', 2, ['IndexReadable', 'IndexWritable']],
      ['++', 0, ['Addition']],
      ['>>=', 0, ['RightShift']],
    ] as const
    const output = await runSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([[URI, source]]),
      ...cases.map(([needle, occurrence], index) => {
        const position = afterText(source, needle, occurrence)
        return request(index + 2, 'textDocument/definition', { textDocument: { uri: URI }, position: { ...position, character: position.character - 1 } })
      }),
      request(7, 'shutdown'),
      notification('exit', {}),
    ])
    for (const [index, [, , protocols]] of cases.entries()) {
      const result = output.find(message => message.id === index + 2)?.result
      const names = (Array.isArray(result) ? result : [result]).map((location) => {
        const line = fs.readFileSync(url.fileURLToPath(location.uri), 'utf8').split('\n')[location.range.start.line]!
        return line.slice(location.range.start.character, location.range.end.character)
      })
      expect(names).toEqual(protocols)
    }
  })

  it('completes accessible members after narrowing and resolves inherited, indexed and factory member identifiers', async () => {
    const source = [
      'class Base {',
      '  /** The **common** field. */',
      '  shared: String = ""',
      '  protected guard: Int = 1',
      '  private secret: Int = 2',
      '  static build(): Base { return new Base() }',
      '}',
      'class Left extends Base { left: Int = 3; inside() { return this.guard } parent() { return super.guard } }',
      'class Right extends Base { right: Int = 4 }',
      'function make() { return new Left() }',
      'const tuple: [Left, Right] = [new Left(), new Right()]',
      'function inspect(value: Left | Right) {',
      '  value.shared',
      '  if (value instanceof Left) { value.left }',
      '}',
      'const fromFactory = make().shared',
      'const fromIndex = tuple[1].right',
      'const fromClass = Left.build()',
    ].join('\n')
    const sites = ['value.shared', 'value.left', 'make().shared', 'tuple[1].right', 'Left.build', 'this.guard', 'super.guard']
    const textDocument = { uri: URI }
    const output = await runSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([[URI, source]]),
      ...sites.flatMap((site, index) => {
        const position = positionOf(source, site)
        position.character += site.lastIndexOf('.') + 1
        return [
          request(2 + index * 2, 'textDocument/completion', { textDocument, position }),
          request(3 + index * 2, 'textDocument/definition', { textDocument, position }),
        ]
      }),
      request(16, 'textDocument/hover', { textDocument, position: afterText(source, 'make().sh') }),
      request(17, 'shutdown'),
      notification('exit', {}),
    ])
    const labels = (id: number) => completionItems(output, id).map(item => item.label)
    expect(labels(2)).toContain('shared')
    for (const label of ['left', 'right', 'secret', 'guard', 'build']) {
      expect(labels(2)).not.toContain(label)
    }
    expect(labels(4)).toContain('left')
    expect(labels(4)).not.toContain('right')
    expect(labels(6)).toContain('shared')
    expect(labels(8)).toContain('right')
    expect(labels(10)).toContain('build')
    expect(labels(10)).not.toContain('shared')
    expect(labels(12)).toContain('guard')
    expect(labels(12)).not.toContain('secret')
    expect(labels(14)).toContain('guard')
    expect(labels(14)).not.toContain('left')
    for (const [index, [name, declaration]] of [['shared', 'shared:'], ['left', 'left:'], ['shared', 'shared:'], ['right', 'right:'], ['build', 'build():'], ['guard', 'guard:'], ['guard', 'guard:']].entries()) {
      const start = positionOf(source, declaration!)
      expect(output.find(message => message.id === 3 + index * 2)?.result).toEqual({
        uri: URI,
        range: { start, end: { ...start, character: start.character + name!.length } },
      })
    }
    expect(hoverValue(output, 16)).toContain('The **common** field.')
  })

  it('preserves the defining module of inferred generic results and contextual callback parameters', async () => {
    const libUri = 'file:///project-points.tsp'
    const library = [
      'export class Point { axis: Int = 1 }',
      'export function make() { return new Point() }',
      'export function map<T, U>(item: T, callback: (input: T) => U): U { return callback(item) }',
    ].join('\n')
    const text = [
      'import { make, map } from "./project-points"',
      'class Point { unrelated: Boolean = true }',
      'const result = map(make(), input => input)',
      'const length = result.axis',
      'const bad: String = length',
    ].join('\n')
    const textDocument = { uri: URI }
    const output = await runDiagnosticSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([[libUri, library], [URI, text]]),
      request(2, 'textDocument/completion', { textDocument, position: afterText(text, 'result.') }),
      request(3, 'textDocument/definition', { textDocument, position: afterText(text, 'result.') }),
      request(4, 'textDocument/hover', { textDocument, position: afterText(text, 'const len') }),
      request(5, 'textDocument/typeDefinition', { textDocument, position: afterText(text, 'input => inp') }),
      request(6, 'shutdown'),
      notification('exit', {}),
    ])
    const names = completionItems(output, 2).map(item => item.label)
    expect(names).toContain('axis')
    expect(names).not.toContain('unrelated')
    expect(output.find(message => message.id === 3)?.result).toEqual({ uri: libUri, range: rangeOf(library, 'axis') })
    expect(hoverValue(output, 4)).toContain('Int')
    expect(output.find(message => message.id === 5)?.result).toEqual({ uri: libUri, range: rangeOf(library, 'Point') })
    expect(output.filter(message => message.params?.uri === URI).at(-1)?.params.diagnostics).toContainEqual(expect.objectContaining({ code: 'initializer-type-mismatch' }))
  })

  it('completes relative module paths from disk and unsaved buffers with precise replacement ranges', async () => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-complete-path-'))
    const uri = (file: string) => url.pathToFileURL(path.join(root, file)).href
    const text = 'import "./disk-old"\nexport * from "./unsaved-old"\nconst file = import("./nested/old")'
    try {
      fs.writeFileSync(path.join(root, 'disk.d.tsp'), 'export class Disk {}')
      fs.mkdirSync(path.join(root, 'nested'))
      fs.writeFileSync(path.join(root, 'nested', 'child.tsp'), 'export class Child {}')
      const output = await runSession([
        request(1, 'initialize', { capabilities: {} }),
        notification('initialized', {}),
        ...openDocuments([[uri('main.tsp'), text], [uri('unsaved.tsp'), 'export class New {}']]),
        ...['"./di', '"./un', '"./nested/'].map((needle, index) => request(index + 2, 'textDocument/completion', {
          textDocument: { uri: uri('main.tsp') },
          position: afterText(text, needle),
          ...(needle.endsWith('/') ? { context: { triggerKind: 2, triggerCharacter: '/' } } : {}),
        })),
        request(5, 'shutdown'),
        notification('exit', {}),
      ])
      for (const [index, [candidate, original]] of [['./disk', './disk-old'], ['./unsaved', './unsaved-old'], ['./nested/child', './nested/old']].entries()) {
        expect(completionItems(output, index + 2)).toContainEqual(expect.objectContaining({
          label: candidate,
          textEdit: { newText: candidate, range: rangeOf(text, original!) },
        }))
      }
    }
    finally {
      fs.rmSync(root, { recursive: true, force: true })
    }
  })

  it('does not show code completions when typing the slash that starts a documentation comment', async () => {
    const text = '/\nexport function example() {}'
    const output = await runSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([[URI, text]]),
      request(2, 'textDocument/completion', {
        textDocument: { uri: URI },
        position: { line: 0, character: 1 },
        context: { triggerKind: 2, triggerCharacter: '/' },
      }),
      request(3, 'shutdown'),
      notification('exit', {}),
    ])
    expect(output.find(message => message.id === 2)?.result).toEqual({ isIncomplete: false, items: [] })
  })

  it('resolves constrained parameters and unfinished cross-file method chains at the cursor', async () => {
    const library = 'export class Part { label: String = "" }\nexport class Box<T> { item(): T { return null as T } }\nexport function boxes(): Box<Part> { return new Box<Part>() }'
    const source = 'import { boxes, Part } from "./parts"\nfunction use<T extends Part>(input: T) { return input.label }\nboxes().item().'
    const damaged = 'import { boxes } from "./parts"\nboxes().item().label\nconst unfinished = "'
    const libUri = 'file:///parts.tsp'
    const otherUri = 'file:///unfinished-chain.tsp'
    const output = await runSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([[libUri, library], [URI, source], [otherUri, damaged]]),
      request(2, 'textDocument/completion', { textDocument: { uri: URI }, position: afterText(source, 'boxes().item().') }),
      request(3, 'textDocument/completion', { textDocument: { uri: URI }, position: afterText(source, 'input.') }),
      request(4, 'textDocument/definition', { textDocument: { uri: otherUri }, position: afterText(damaged, '.la') }),
      request(5, 'shutdown'),
      notification('exit', {}),
    ])
    expect(completionItems(output, 2).map(item => item.label)).toContain('label')
    expect(completionItems(output, 3).map(item => item.label)).toContain('label')
    expect(output.find(message => message.id === 4)?.result).toEqual({ uri: libUri, range: rangeOf(library, 'label') })
  })

  it('answers from the newest edit and publishes only the settled diagnostic version', async () => {
    const uri = 'untitled:burst.tsp'
    const source = 'class Latest { current: Int = 1 }\nconst use = new Latest().current\nconst bad: String = 1'
    const change = (version: number, text: string) => notification('textDocument/didChange', {
      textDocument: { uri, version },
      contentChanges: [{ text }],
    })
    const output = await runSessionPhases([
      { report: { uri, version: 1 }, messages: [
        request(1, 'initialize', { capabilities: {} }),
        notification('initialized', {}),
        ...openDocuments([[uri, 'class Old {}']]),
      ] },
      { report: { uri, version: 9 }, messages: [
        ...Array.from({ length: 7 }, (_, index) => change(index + 2, `const interim${index} =`)),
        change(9, source),
        request(2, 'textDocument/completion', { textDocument: { uri }, position: afterText(source, 'new Latest().') }),
      ] },
      { report: { uri, version: 10 }, messages: [change(10, source.replace('bad: String', 'bad: Int'))] },
      { messages: [request(3, 'shutdown'), notification('exit', {})] },
    ])
    expect(completionItems(output, 2).map(item => item.label)).toContain('current')
    const reports = output.filter(message => message.method === 'textDocument/publishDiagnostics' && message.params?.uri === uri)
    expect(reports.map(report => report.params.version)).toEqual([1, 9, 10])
    expect(reports[1]?.params.diagnostics).toContainEqual(expect.objectContaining({ code: 'initializer-type-mismatch' }))
    expect(reports[2]?.params.diagnostics).toEqual([])
  })

  it('serves Markdown, import edits, expression completions and operator identifier locations', async () => {
    const library = ['/**', ' * A **Markdown** description.', ' *', ' * ```tsp', ' * Widget()', ' * ```', ' */', 'export class Widget {}', 'export class Gadget {}'].join('\n')
    const libraryUri = 'file:///widgets.tsp'
    const source = [
      'import { Widget } from "./widgets"',
      'class Box { count: Int = 0 }',
      'function box() { return new Box() }',
      'const use = box().count',
      'const widget = new Widget()',
      'const next = new Gadget()',
      'const math = 4 /* + */ + -2 * 8 / 3',
    ].join('\n')
    const query = (id: number, method: string, position: ReturnType<typeof positionOf>) => request(id, `textDocument/${method}`, { textDocument: { uri: URI }, position })
    const results = await runSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([[libraryUri, library], [URI, source]]),
      query(2, 'hover', afterText(source, 'new W')),
      query(3, 'hover', afterText(source, 'fun')),
      query(4, 'completion', afterText(source, 'box().co')),
      query(5, 'completion', afterText(source, 'new Gad')),
      ...['+ -', '-2', '* 8', '/ 3'].map((text, index) => query(index + 6, 'definition', positionOf(source, text))),
      query(10, 'definition', positionOf(source, '+ */')),
      query(11, 'hover', afterText(source, 'function b')),
      request(12, 'textDocument/codeAction', {
        textDocument: { uri: URI },
        range: rangeOf(source, 'Gadget'),
        context: { diagnostics: [{ message: 'cannot find name `Gadget`', code: 'semantic-error', range: rangeOf(source, 'Gadget') }] },
      }),
      request(13, 'shutdown'),
      notification('exit', {}),
    ])
    const result = (id: number) => results.find(response => response.id === id)?.result
    expect(result(2).contents.value).toContain('A **Markdown** description.')
    expect(result(2).contents.value).toContain('```tsp\nWidget()\n```')
    expect(result(3).contents.value).toContain('声明函数')
    expect(result(4).items).toContainEqual(expect.objectContaining({ label: 'count' }))
    const insert = afterText(source, 'import {')
    expect(result(5).items).toContainEqual(expect.objectContaining({
      label: 'Gadget',
      additionalTextEdits: [{ range: { start: insert, end: insert }, newText: ' Gadget,' }],
    }))
    for (const [index, name] of ['Addition', 'Negation', 'Multiplication', 'Division'].entries()) {
      const location = result(index + 6)
      const text = fs.readFileSync(url.fileURLToPath(location.uri), 'utf8')
      expect(location.uri).toMatch(/operator\.d\.tsp$/)
      expect(location.range).toEqual({
        start: positionOf(text, `${name}<`),
        end: afterText(text, `interface ${name}`),
      })
    }
    expect(result(10)).toBeNull()
    expect(result(11).contents.value).toContain('box(): Box')
    expect(result(12)).toContainEqual(expect.objectContaining({
      title: 'Import Gadget from "./widgets"',
      edit: { changes: { [URI]: [{ range: { start: insert, end: insert }, newText: ' Gadget,' }] } },
    }))
  })
  it.each(['rootUri', 'workspaceFolders'] as const)('uses %s for unopened implementations and tracks folder changes', async (option) => {
    const temporary = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-folder-'))
    try {
      const folder = (name: string) => ({ name, uri: url.pathToFileURL(path.join(temporary, name)).href })
      const first = folder('first')
      const second = folder('second')
      const rootSource = 'export interface Contract {}'
      const rootUri = url.pathToFileURL(path.join(temporary, 'contract.tsp')).href
      fs.writeFileSync(url.fileURLToPath(rootUri), rootSource)
      for (const { name, uri } of [first, second]) {
        fs.mkdirSync(url.fileURLToPath(uri))
        fs.writeFileSync(
          path.join(url.fileURLToPath(uri), 'model.tsp'),
          `import { Contract } from "../contract"\nclass Model_${name} implements Contract {}`,
        )
      }
      const implementation = (id: number) => request(id, 'textDocument/implementation', {
        textDocument: { uri: rootUri },
        position: positionOf(rootSource, 'Contract'),
      })
      const output = await runSessionPhases([
        { messages: [
          request(1, 'initialize', {
            capabilities: { workspace: { workspaceFolders: true } },
            rootUri: option === 'rootUri' ? first.uri : second.uri,
            workspaceFolders: option === 'workspaceFolders' ? [first] : null,
          }),
          notification('initialized', {}),
          ...openDocuments([[rootUri, rootSource]]),
          implementation(2),
        ] },
        { messages: [
          notification('workspace/didChangeWorkspaceFolders', { event: { added: [second], removed: [first] } }),
          implementation(3),
          request(4, 'workspace/symbol', { query: 'Model_' }),
        ] },
        { messages: [request(5, 'shutdown'), notification('exit', {})] },
      ])
      const result = (id: number) => output.find(message => message.id === id)?.result
      expect(result(1).capabilities.workspace.workspaceFolders).toMatchObject({ supported: true, changeNotifications: true })
      expect(result(2)).toMatchObject([{ uri: `${first.uri}/model.tsp` }])
      expect(result(3)).toMatchObject([{ uri: `${second.uri}/model.tsp` }])
      expect(result(4)).toMatchObject([{ name: 'Model_second' }])
    }
    finally {
      fs.rmSync(temporary, { recursive: true, force: true })
    }
  })

  it('encodes only complete semantic tokens inside the requested UTF-16 range', async () => {
    const source = 'import { Service } from "./models"\nconst emoji = "🦀"; const value: Service = new Service()\n'
    const textDocument = { uri: URI }
    const range = {
      start: afterText(source, 'const v'),
      end: afterText(source, 'new S'),
    }
    const output = await runSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([['file:///models.tsp', 'export class Service {}'], [URI, source]]),
      request(2, 'textDocument/semanticTokens/full', { textDocument }),
      request(3, 'textDocument/semanticTokens/range', { textDocument, range }),
      request(4, 'textDocument/semanticTokens/range', { textDocument, range: { start: range.end, end: range.end } }),
      request(5, 'shutdown'),
      notification('exit', {}),
    ])
    const legend = output.find(message => message.id === 1)?.result.capabilities.semanticTokensProvider.legend.tokenTypes
    const expected = decodedSemanticTokens(output, 2, legend).filter(token =>
      token.line === range.start.line && token.character >= range.start.character
      && token.character + token.length <= range.end.character,
    )
    expect(expected).toContainEqual(expect.objectContaining({ tokenType: 'class', length: 7 }))
    expect(decodedSemanticTokens(output, 3, legend)).toEqual(expected)
    expect(output.find(message => message.id === 4)?.result).toEqual({ data: [] })
  })

  it('round-trips calls at declarations and call sites across modules', async () => {
    const libUri = 'file:///helpers.tsp'
    const library = 'export function helper<T>(): void {}\nexport class Worker { constructor() {} run(): void {} }'
    const source = [
      'import { helper as invoke, Worker } from "./helpers"',
      'function caller(worker: Worker): void {',
      '  invoke<String>(); worker.run(); invoke<Int>(); new Worker()',
      '}',
      'class Other { run(): void { invoke<String>() } }',
    ].join('\n')
    const prepare = (id: number, uri: string, position: ReturnType<typeof positionOf>) =>
      request(id, 'textDocument/prepareCallHierarchy', { textDocument: { uri }, position })
    const queries: JsonRpcMessage[] = []
    const output = await runSessionPhases([
      {
        messages: [
          request(1, 'initialize', { capabilities: {} }),
          notification('initialized', {}),
          ...openDocuments([[libUri, library], [URI, source]]),
          prepare(2, libUri, positionOf(library, 'helper')),
          prepare(3, URI, positionOf(source, 'invoke<')),
          prepare(4, URI, positionOf(source, 'caller(')),
          prepare(5, URI, positionOf(source, 'run()')),
          prepare(6, URI, afterText(source, 'new ')),
        ],
        after(messages) {
          for (const [id, method, sourceId] of [
            [7, 'callHierarchy/incomingCalls', 3],
            [8, 'callHierarchy/outgoingCalls', 4],
          ] as const) {
            queries.push(request(id, method, { item: messages.find(message => message.id === sourceId)?.result?.[0] }))
          }
        },
      },
      { messages: queries },
      { messages: [request(9, 'shutdown'), notification('exit', {})] },
    ])
    const result = (id: number) => output.find(message => message.id === id)?.result
    expect(result(1).capabilities.callHierarchyProvider).toBe(true)
    expect(result(2)).toMatchObject([{ name: 'helper', uri: libUri, kind: 12, selectionRange: rangeOf(library, 'helper') }])
    expect(result(3)).toEqual(result(2))
    expect(result(5)).toMatchObject([{ name: 'run', uri: libUri, kind: 6 }])
    expect(result(6)).toMatchObject([{ name: 'constructor', uri: libUri, kind: 9 }])
    const repeated = [rangeOf(source, 'invoke<String>()'), rangeOf(source, 'invoke<Int>()')]
    expect(result(7)).toMatchObject([
      { from: result(4)[0], fromRanges: repeated },
      { from: { name: 'run', uri: URI }, fromRanges: [rangeOf(source, 'invoke<String>()', 1)] },
    ])
    expect(result(8)).toEqual([
      { to: result(2)[0], fromRanges: repeated },
      { to: result(6)[0], fromRanges: [rangeOf(source, 'new Worker()')] },
      { to: result(5)[0], fromRanges: [rangeOf(source, 'worker.run()')] },
    ])
  })

  it('round-trips direct class and interface hierarchy across an aliased import', async () => {
    const libUri = 'file:///types.tsp'
    const library = 'export interface Root {}\nexport interface Entity<T> extends Root {}\nexport class Base {}'
    const source = [
      'import { Entity as Contract, Base, Root } from "./types"',
      'class Model<T extends Root> extends Base implements Contract<T> {}',
      'class Child extends Model<Root> {}',
      'class Leaf extends Child {}',
      'interface Specialized extends Contract<String> {}',
    ].join('\n')
    const queries: JsonRpcMessage[] = []
    const output = await runSessionPhases([
      {
        messages: [
          request(1, 'initialize', { capabilities: {} }),
          notification('initialized', {}),
          ...openDocuments([[libUri, library], [URI, source]]),
          ...['Model<T', 'Contract<T'].map((token, index) =>
            request(2 + index, 'textDocument/prepareTypeHierarchy', { textDocument: { uri: URI }, position: positionOf(source, token) }),
          ),
          ...['Model<T', 'Contract<T', 'Leaf extends'].map((token, index) =>
            request(8 + index, 'textDocument/implementation', { textDocument: { uri: URI }, position: positionOf(source, token) }),
          ),
        ],
        after(messages) {
          const model = messages.find(message => message.id === 2)?.result?.[0]
          const entity = messages.find(message => message.id === 3)?.result?.[0]
          queries.push(request(4, 'typeHierarchy/supertypes', { item: model }))
          queries.push(request(5, 'typeHierarchy/subtypes', { item: model }))
          queries.push(request(6, 'typeHierarchy/subtypes', { item: entity }))
        },
      },
      { messages: queries },
      { messages: [request(7, 'shutdown'), notification('exit', {})] },
    ])
    const result = (id: number) => output.find(message => message.id === id)?.result
    expect(result(1).capabilities.typeHierarchyProvider).toBe(true)
    expect(result(2)).toMatchObject([{ name: 'Model', uri: URI, kind: 5 }])
    expect(result(3)).toMatchObject([{ name: 'Entity', uri: libUri, kind: 11 }])
    expect(result(4)).toMatchObject([result(3)[0], { name: 'Base', uri: libUri }])
    expect(result(5)).toMatchObject([{ name: 'Child', uri: URI }])
    expect(result(6)).toMatchObject([result(2)[0], { name: 'Specialized', uri: URI }])
    expect(result(1).capabilities.implementationProvider).toBe(true)
    expect(result(8)).toEqual([{ uri: URI, range: rangeOf(source, 'Child') }])
    expect(result(9)).toEqual(['Model', 'Specialized'].map(name => ({ uri: URI, range: rangeOf(source, name) })))
    expect(result(10)).toEqual([])
  })

  it('advertises spec-aligned Promise static signatures', () => {
    const promise = stdTypeContract('Promise')
    expect(promise).toBeDefined()
    if (!promise) {
      throw new Error('missing Promise contract')
    }
    const methods = promise.members.filter(member => member.isStatic)
    const byName = (name: string) =>
      stdContractMember(promise, name, true)?.member

    for (const method of methods) {
      expect(method.signature).not.toContain(' | ')
      expect(method.signature).toContain('E extends Error = never')
    }

    const resolve = byName('resolve')
    expect(resolve?.signature).toContain('value?: Awaitable<T, E>')
    expect(resolve?.signature).not.toContain('T |')

    const reject = byName('reject')
    expect(reject?.signature).toContain('E extends Error = never')
    expect(reject?.signature).not.toContain('unknown')

    const allSettled = byName('allSettled')
    expect(allSettled?.signature).toContain('PromiseSettledResult<T, E>')
    expect(allSettled?.signature).not.toContain('Awaitable<T, E>')
    expect(allSettled?.returnType).toContain(', never>')
  })

  it('completes built-in and user annotations after @', async () => {
    const platformUri = 'file:///language-server-annotation-platform.tsp'
    const targetUri = 'file:///language-server-annotation-target.tsp'
    const userUri = 'file:///language-server-annotation-user.tsp'
    const platformText = 'import { Platform } from "std"\n@Pl'
    const targetText = 'import { Target } from "std"\n@Target'
    const userText = [
      'annotation Route {',
      '  constructor(public path: String) {}',
      '}',
      'macro Rewrite(declaration: TypeNode): TypeNode {',
      '  return declaration',
      '}',
      '@Rew',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      ...openDocuments([
        [platformUri, platformText],
        [targetUri, targetText],
        [userUri, userText],
      ]),
      request(2, 'textDocument/completion', {
        textDocument: { uri: platformUri },
        position: afterText(platformText, '@Pl'),
      }),
      request(3, 'textDocument/completion', {
        textDocument: { uri: targetUri },
        position: afterText(targetText, '@Target'),
      }),
      request(4, 'textDocument/completion', {
        textDocument: { uri: userUri },
        position: afterText(userText, '@Rew'),
      }),
      request(5, 'shutdown'),
      notification('exit', {}),
    ])

    const triggerCharacters = output.find(
      message => message.id === 1,
    )?.result?.capabilities?.completionProvider?.triggerCharacters ?? []
    expect(triggerCharacters).toContain('@')
    expect(completionItems(output, 2).map(item => item.label)).toEqual([
      'Platform',
    ])
    expect(completionItems(output, 3).map(item => item.label)).toContain(
      'Target',
    )
    expect(completionItems(output, 4).map(item => item.label)).toEqual([
      'Rewrite',
    ])
  }, 15_000)

  it('serves MacroContext members, hover, and signature help', async () => {
    const source = [
      'import type { Diagnostic, TypeNode } from "std/ast"',
      'import { useMacroContext } from "std/ast"',
      'macro M(declaration: TypeNode, diagnostic: Diagnostic): TypeNode {',
      '  const context = useMacroContext()',
      '  const checker = context.getTypeChecker()',
      '  context.report(diagnostic)',
      '  checker.typeOf(declaration)',
      '  return declaration',
      '}',
      '',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text: source,
        },
      }),
      request(2, 'textDocument/completion', {
        textDocument: { uri: URI },
        position: afterText(source, 'context.'),
      }),
      request(3, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: afterText(source, 'context.report'),
      }),
      request(4, 'textDocument/signatureHelp', {
        textDocument: { uri: URI },
        position: afterText(source, 'useMacroContext('),
      }),
      request(5, 'textDocument/signatureHelp', {
        textDocument: { uri: URI },
        position: afterText(source, 'context.report('),
      }),
      request(6, 'textDocument/completion', {
        textDocument: { uri: URI },
        position: afterText(source, 'checker.'),
      }),
      request(7, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: afterText(source, 'checker.typeOf'),
      }),
      request(8, 'textDocument/signatureHelp', {
        textDocument: { uri: URI },
        position: afterText(source, 'checker.typeOf('),
      }),
      request(9, 'shutdown'),
      notification('exit', {}),
    ])

    expect(completionItems(output, 2).map(item => item.label)).toEqual([
      'getArchitectureTarget',
      'getPlatformTarget',
      'getSourceFile',
      'getTypeChecker',
      'report',
    ])
    expect(hoverValue(output, 3)).toContain(
      'MacroContext.report(diagnostic: Diagnostic): void',
    )
    const useContextSignature = output.find(
      message => message.id === 4,
    )?.result?.signatures?.[0]?.label
    const reportSignature = output.find(
      message => message.id === 5,
    )?.result?.signatures?.[0]?.label
    expect(useContextSignature).toBe('useMacroContext(): MacroContext')
    expect(reportSignature).toBe(
      'MacroContext.report(diagnostic: Diagnostic): void',
    )
    expect(completionItems(output, 6).map(item => item.label)).toEqual([
      'getAnnotations',
      'getImportedSourceFile',
      'resolveDeclaration',
      'typeOf',
    ])
    expect(hoverValue(output, 7)).toContain(
      'TypeChecker.typeOf(expression: ReadonlyExpression): Optional<Type>',
    )
    const typeOfSignature = output.find(
      message => message.id === 8,
    )?.result?.signatures?.[0]?.label
    expect(typeOfSignature).toBe(
      'typeOf(expression: ReadonlyExpression): Optional<Type>',
    )
  }, 15_000)

  it('hovers standard members and classifies standard imports semantically', async () => {
    const text = [
      'import { Promise } from "std/async"',
      'import { Array } from "std/collections"',
      'import { Platform } from "std"',
      'import { PlatformTarget } from "std"',
      'import { Console } from "std/process"',
      'const pending: Promise<Int> = Promise.resolve(1)',
      'const items: Array<Int> = [1]',
      'const first = items.at(0)',
      'const next = pending.then(value => value + 1)',
      'Console.log("ready")',
      '@Platform(PlatformTarget.MacOS)',
      'function current(): Int { return 1 }',
      '',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
        initializationOptions: { platform: 'macos' },
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: afterText(text, 'items.'),
      }),
      request(3, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: afterText(text, 'pending.'),
      }),
      request(4, 'textDocument/semanticTokens/full', {
        textDocument: { uri: URI },
      }),
      request(5, 'shutdown'),
      notification('exit', {}),
    ])

    expect(hoverValue(output, 2)).toContain(
      'Array.at(index: Int): Optional<T>',
    )
    expect(hoverValue(output, 3)).toContain(
      'Promise.then<U = T',
    )

    const tokenTypes = output.find(
      message => message.id === 1,
    )?.result?.capabilities?.semanticTokensProvider?.legend?.tokenTypes ?? []
    const tokens = decodedSemanticTokens(output, 4, tokenTypes)
    const tokenAtOffset = (offset: number) => {
      const position = positionAtOffset(text, offset)
      return tokens.find(
        token =>
          token.line === position.line
          && token.character === position.character,
      )
    }
    const tokenAt = (needle: string) => tokenAtOffset(text.indexOf(needle))

    expect(tokenAt('Promise')).toMatchObject({ tokenType: 'class' })
    expect(tokenAt('Array')).toMatchObject({ tokenType: 'class' })
    expect(tokenAt('Platform')).toMatchObject({ tokenType: 'macro' })
    expect(tokenAt('PlatformTarget')).toMatchObject({ tokenType: 'enum' })
    expect(
      tokenAtOffset(text.indexOf('Promise', text.indexOf('Promise') + 1)),
    ).toMatchObject({ tokenType: 'class' })
    expect(
      tokenAtOffset(text.indexOf('Array', text.indexOf('Array') + 1)),
    ).toMatchObject({ tokenType: 'class' })
    expect(tokenAt('Console')).toMatchObject({ tokenType: 'namespace' })
    expect(
      tokenAtOffset(text.indexOf('Console', text.indexOf('Console') + 1)),
    ).toMatchObject({ tokenType: 'namespace' })
    expect(
      tokenAt('Platform(PlatformTarget.MacOS)'),
    ).toMatchObject({ tokenType: 'macro', length: 'Platform'.length })
  }, 15_000)

  it('serves diagnostics and queries over stdio', async () => {
    const output = await runDiagnosticSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text: 'const value = ;',
        },
      }),
      notification('textDocument/didChange', {
        textDocument: {
          uri: URI,
          version: 2,
        },
        contentChanges: [
          {
            range: {
              start: { line: 0, character: 14 },
              end: { line: 0, character: 15 },
            },
            text: '1;\nconst copy = value;\n',
          },
        ],
      }),
      request(2, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: { line: 1, character: 14 },
      }),
      request(3, 'textDocument/references', {
        textDocument: { uri: URI },
        position: { line: 0, character: 7 },
        context: { includeDeclaration: true },
      }),
      request(4, 'shutdown'),
      notification('exit', {}),
    ])

    const initialize = output.find(message => message.id === 1)
    expect(
      initialize?.result?.capabilities?.textDocumentSync?.change,
    ).toBe(2)
    expect(initialize?.result?.serverInfo?.name).toBe(
      'tsp-language-server',
    )

    const diagnostics = output.filter(
      message =>
        message.method === 'textDocument/publishDiagnostics',
    )
    expect(diagnostics).toHaveLength(2)
    expect(diagnostics[0]?.params?.diagnostics?.length).toBeGreaterThan(0)
    expect(
      diagnostics[0]?.params?.diagnostics?.[0]?.data?.phase,
    ).toBe('parse')
    expect(diagnostics[0]?.params?.diagnostics?.[0]?.code).toBe(
      'parse-error',
    )
    expect(diagnostics[1]?.params?.diagnostics).toEqual([])

    const hover = output.find(message => message.id === 2)
    expect(hover?.result?.contents?.value).toContain('value')

    const references = output.find(message => message.id === 3)
    expect(references?.result).toHaveLength(2)

    const shutdown = output.find(message => message.id === 4)
    expect(shutdown?.result).toBeNull()
  }, 15_000)

  it('accepts an optional source path through the native facade', () => {
    const declaration = 'export function create(value: Int): Int'
    const implementation = `${declaration} { return value }`
    const sourcePath = 'types.d.tsp'

    expect(nativeAnalyze(implementation, 'linux', 'x64', 'runtime').diagnostics).toEqual([])
    expect(nativeAnalyze(declaration, null, null, null, sourcePath)).toMatchObject({
      ok: true,
      diagnostics: [],
      declarations: expect.arrayContaining([expect.objectContaining({ name: 'create' })]),
    })
    expect(nativeAnalyze(implementation, null, null, null, sourcePath).diagnostics).toContainEqual(
      expect.objectContaining({ code: 'declaration-context-implementation', phase: 'parse' }),
    )
    const start = declaration.indexOf('create')
    expect(nativeSemanticTokens(declaration, null, null, null, sourcePath)).toContainEqual({
      span: { start, end: start + 'create'.length },
      tokenType: 'function',
    })

    const call = `${implementation}\ncreate(`
    expect(nativeSignatureHelp(call, call.length)?.signatures[0]?.label).toBe(
      'function create(value: Int): Int',
    )
    expect(nativeSignatureHelp(call, call.length, sourcePath)).toBeNull()
  })

  it('uses declaration context for diagnostics, hover, and semantic tokens', async () => {
    const directory = os.tmpdir()
    const validUri = url.pathToFileURL(path.join(directory, 'types.d.tsp')).href.replace('types.d.tsp', 'types%2Ed.tsp')
    const invalidUri = url.pathToFileURL(path.join(directory, 'implementation.d.tsp')).href
    const signature = 'function create(value: Int): String'
    const validSource = `export ${signature}`
    const invalidSource = `export ${signature} { return "value" }`
    const output = await runDiagnosticSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([[validUri, validSource], [invalidUri, invalidSource]]),
      request(2, 'textDocument/hover', {
        textDocument: { uri: validUri },
        position: positionOf(validSource, 'create'),
      }),
      request(3, 'textDocument/semanticTokens/full', {
        textDocument: { uri: validUri },
      }),
      request(4, 'shutdown'),
      notification('exit', {}),
    ])

    const diagnosticsFor = (uri: string) => output.find(message =>
      message.method === 'textDocument/publishDiagnostics' && message.params?.uri === uri,
    )?.params?.diagnostics
    expect(diagnosticsFor(validUri)).toEqual([])
    expect(output.find(message => message.id === 2)?.result?.contents?.value).toContain(signature)
    const legend = output.find(message => message.id === 1)?.result.capabilities.semanticTokensProvider.legend.tokenTypes
    expect(decodedSemanticTokens(output, 3, legend)).toContainEqual({
      ...positionOf(validSource, 'create'),
      length: 'create'.length,
      tokenType: 'function',
      tokenModifiers: 0,
    })
    expect(diagnosticsFor(invalidUri)).toEqual([expect.objectContaining({
      code: 'declaration-context-implementation',
      data: { phase: 'parse' },
    })])
  })

  it('finds definitions in unopened declaration files through extensionless imports', async () => {
    const temporary = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-declarations-'))
    try {
      const typesPath = path.join(temporary, 'types.d.tsp')
      const factoryPath = path.join(temporary, 'factory', 'index.d.tsp')
      const typesSource = 'export const defaultValue: Int'
      const factorySource = 'export function create(value: Int): String'
      fs.mkdirSync(path.dirname(factoryPath))
      fs.writeFileSync(typesPath, typesSource)
      fs.writeFileSync(factoryPath, factorySource)

      const uri = url.pathToFileURL(path.join(temporary, 'main.tsp')).href
      const source = [
        'import { defaultValue } from "./types"',
        'import { create } from "./factory"',
        'const result = create(defaultValue)',
      ].join('\n')
      const output = await runDiagnosticSession([
        request(1, 'initialize', { capabilities: {} }),
        notification('initialized', {}),
        ...openDocuments([[uri, source]]),
        request(2, 'textDocument/definition', {
          textDocument: { uri },
          position: positionOf(source, 'defaultValue)'),
        }),
        request(3, 'textDocument/definition', {
          textDocument: { uri },
          position: positionOf(source, 'create('),
        }),
        request(4, 'shutdown'),
        notification('exit', {}),
      ])

      expect(output.find(message => message.id === 2)?.result).toEqual({
        uri: url.pathToFileURL(typesPath).href,
        range: rangeOf(typesSource, 'defaultValue'),
      })
      expect(output.find(message => message.id === 3)?.result).toEqual({
        uri: url.pathToFileURL(factoryPath).href,
        range: rangeOf(factorySource, 'create'),
      })
      const published = output.find(message =>
        message.method === 'textDocument/publishDiagnostics' && message.params?.uri === uri,
      )
      expect(published?.params?.diagnostics).toEqual([])
    }
    finally {
      fs.rmSync(temporary, { recursive: true, force: true })
    }
  })

  it('publishes stable diagnostic codes and phases', async () => {
    const output = await runDiagnosticSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text: 'const value = { name: "Zero" };\n',
        },
      }),
      request(2, 'shutdown'),
      notification('exit', {}),
    ])

    const diagnostics = output.find(
      message =>
        message.method === 'textDocument/publishDiagnostics',
    )
    expect(diagnostics?.params?.diagnostics?.[0]?.code).toBe(
      'parse-error',
    )
    expect(diagnostics?.params?.diagnostics?.[0]?.message).toBe(
      'expected an expression, found `{`',
    )
    expect(diagnostics?.params?.diagnostics?.[0]?.data?.phase).toBe(
      'parse',
    )
  }, 15_000)

  it('does not serve stale symbols after a parse failure', async () => {
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text: 'const value = 1;\n',
        },
      }),
      notification('textDocument/didChange', {
        textDocument: {
          uri: URI,
          version: 2,
        },
        contentChanges: [
          {
            text: 'const value = "',
          },
        ],
      }),
      request(2, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: { line: 0, character: 7 },
      }),
      request(3, 'textDocument/definition', {
        textDocument: { uri: URI },
        position: { line: 0, character: 7 },
      }),
      request(4, 'textDocument/documentSymbol', {
        textDocument: { uri: URI },
      }),
      request(5, 'textDocument/rename', {
        textDocument: { uri: URI },
        position: { line: 0, character: 7 },
        newName: 'renamed',
      }),
      request(6, 'shutdown'),
      notification('exit', {}),
    ])

    expect(output.find(message => message.id === 2)?.result).toBeNull()
    expect(output.find(message => message.id === 3)?.result).toBeNull()
    expect(output.find(message => message.id === 4)?.result).toEqual([])
    expect(output.find(message => message.id === 5)?.result).toBeNull()
  }, 15_000)

  it('keeps symbol queries for valid declarations after parse failures', async () => {
    const validText = [
      'const marker = 1;',
      'class Box {',
      '  value: Int = marker;',
      '}',
      '',
    ].join('\n')
    const failures = [
      'const marker = 1;\nclass Broken {\n',
      'const marker = 1;\nconst tuple = (\n',
      'const marker = 1;\nconst list = [\n',
      'const marker = 1;\nconst text = `\n',
    ]
    const position = positionOf(validText, 'marker')
    const requestGroups: number[][] = []
    const messages: JsonRpcMessage[] = [
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text: validText,
        },
      }),
    ]

    for (const [index, failure] of failures.entries()) {
      const firstId = 10 + index * 10
      const ids = Array.from(
        { length: 7 },
        (_, offset) => firstId + offset,
      )
      requestGroups.push(ids)
      messages.push(
        notification('textDocument/didChange', {
          textDocument: {
            uri: URI,
            version: index + 2,
          },
          contentChanges: [{ text: failure }],
        }),
        request(ids[0]!, 'textDocument/hover', {
          textDocument: { uri: URI },
          position,
        }),
        request(ids[1]!, 'textDocument/definition', {
          textDocument: { uri: URI },
          position,
        }),
        request(ids[2]!, 'textDocument/references', {
          textDocument: { uri: URI },
          position,
          context: { includeDeclaration: true },
        }),
        request(ids[3]!, 'textDocument/documentHighlight', {
          textDocument: { uri: URI },
          position,
        }),
        request(ids[4]!, 'textDocument/documentSymbol', {
          textDocument: { uri: URI },
        }),
        request(ids[5]!, 'textDocument/rename', {
          textDocument: { uri: URI },
          position,
          newName: 'renamed',
        }),
        request(ids[6]!, 'workspace/symbol', {
          query: '',
        }),
      )
    }

    messages.push(request(999, 'shutdown'), notification('exit', {}))
    const output = await runSession(messages)
    const markerRange = rangeOf(validText, 'marker')

    for (const [firstId, ...remaining] of requestGroups) {
      expect(output.find(message => message.id === firstId)?.result).toMatchObject({
        contents: { value: expect.stringContaining('constant `marker`') },
        range: markerRange,
      })
      expect(output.find(message => message.id === remaining[0])?.result).toEqual({
        uri: URI,
        range: markerRange,
      })
      expect(output.find(message => message.id === remaining[1])?.result).toContainEqual({
        uri: URI,
        range: markerRange,
      })
      expect(output.find(message => message.id === remaining[2])?.result).toContainEqual({
        range: markerRange,
        kind: 3,
      })
      expect(output.find(message => message.id === remaining[3])?.result).toContainEqual(
        expect.objectContaining({ name: 'marker', selectionRange: markerRange }),
      )
      expect(output.find(message => message.id === remaining[4])?.result).toMatchObject({
        changes: {
          [URI]: [{ range: markerRange, newText: 'renamed' }],
        },
      })
      expect(output.find(message => message.id === remaining[5])?.result).toContainEqual(
        expect.objectContaining({ name: 'marker', location: { uri: URI, range: markerRange } }),
      )
    }
  }, 15_000)

  it('keeps ordinary completions clean after a recovered parse failure', async () => {
    const text = [
      'function format(value: Int): String { return "" }',
      'const broken = ;',
      'const after = for',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([[URI, text]]),
      request(2, 'textDocument/completion', {
        textDocument: { uri: URI },
        position: positionAtOffset(text, text.length),
      }),
      request(3, 'shutdown'),
      notification('exit', {}),
    ])

    const labels = completionItems(output, 2).map(item => item.label)
    expect(labels).toContain('format')
    expect(labels.some(label => label.includes('__tspCompletion'))).toBe(false)
  }, 15_000)

  it('keeps analysis available for validation errors', async () => {
    const text = [
      'class Box {',
      '  value: Int;',
      '  value: String;',
      '}',
      'const box = new Box();',
      '',
    ].join('\n')
    const output = await runDiagnosticSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/documentSymbol', {
        textDocument: { uri: URI },
      }),
      request(3, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: positionOf(text, 'Box'),
      }),
      request(4, 'shutdown'),
      notification('exit', {}),
    ])

    const diagnostics = output.find(
      message =>
        message.method === 'textDocument/publishDiagnostics',
    )
    expect(diagnostics?.params?.diagnostics?.[0]?.code).toBe(
      'duplicate-member',
    )
    expect(diagnostics?.params?.diagnostics?.[0]?.data?.phase).toBe(
      'validate',
    )

    const symbols = output.find(message => message.id === 2)
    expect(symbols?.result?.[0]?.name).toBe('Box')
    const hover = output.find(message => message.id === 3)
    expect(hover?.result?.contents?.value).toContain('Box')
  }, 15_000)

  it('resolves type aliases and document highlights', async () => {
    const text = [
      'type Value = Int;',
      'const first: Value = 1;',
      'const copy: Value = first;',
      '',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: positionOf(text, 'Value', 1),
      }),
      request(3, 'textDocument/definition', {
        textDocument: { uri: URI },
        position: positionOf(text, 'Value', 2),
      }),
      request(4, 'textDocument/documentHighlight', {
        textDocument: { uri: URI },
        position: positionOf(text, 'Value', 2),
      }),
      request(5, 'textDocument/documentSymbol', {
        textDocument: { uri: URI },
      }),
      request(6, 'shutdown'),
      notification('exit', {}),
    ])

    const initialize = output.find(message => message.id === 1)
    expect(
      initialize?.result?.capabilities?.documentHighlightProvider,
    ).toBe(true)

    const hover = output.find(message => message.id === 2)
    expect(hover?.result?.contents?.value).toContain('type alias `Value`')

    const definition = output.find(message => message.id === 3)
    expect(definition?.result?.range?.start).toEqual({
      line: 0,
      character: 5,
    })

    const highlights = output.find(message => message.id === 4)
    expect(highlights?.result).toHaveLength(3)
    expect(highlights?.result).toEqual([
      {
        range: rangeOf(text, 'Value'),
        kind: 3,
      },
      {
        range: rangeOf(text, 'Value', 1),
        kind: 2,
      },
      {
        range: rangeOf(text, 'Value', 2),
        kind: 2,
      },
    ])

    const symbols = output.find(message => message.id === 5)
    expect(symbols?.result?.[0]?.name).toBe('Value')
    expect(symbols?.result?.[0]?.kind).toBe(11)
  }, 15_000)

  it('distinguishes reads and writes in document highlights', async () => {
    const text = [
      'let value = 1;',
      'value = 2;',
      'value += 3;',
      'value++;',
      'value--;',
      'const copy = value;',
      '',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/documentHighlight', {
        textDocument: { uri: URI },
        position: positionOf(text, 'value', 5),
      }),
      request(3, 'shutdown'),
      notification('exit', {}),
    ])

    const highlights = output.find(message => message.id === 2)?.result
    expect(highlights).toEqual([
      {
        range: rangeOf(text, 'value', 0),
        kind: 3,
      },
      {
        range: rangeOf(text, 'value', 1),
        kind: 3,
      },
      {
        range: rangeOf(text, 'value', 2),
        kind: 3,
      },
      {
        range: rangeOf(text, 'value', 3),
        kind: 3,
      },
      {
        range: rangeOf(text, 'value', 4),
        kind: 3,
      },
      {
        range: rangeOf(text, 'value', 5),
        kind: 2,
      },
    ])
  }, 15_000)

  it('serves type definitions for values, members, parameters, and annotations', async () => {
    const text = [
      'interface Named { name: String; }',
      'class Model { value: Int = 1; }',
      'enum Mode { On = 0, Off }',
      'type Alias = Int;',
      'class Holder {',
      '  field: Model = new Model();',
      '  method(value: Named, alias: Alias, mode: Mode): void {',
      '    const copy = value;',
      '  }',
      '}',
      'const item: Model = new Model();',
      'const plain = true;',
      '',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/typeDefinition', {
        textDocument: { uri: URI },
        position: positionOf(text, 'item'),
      }),
      request(3, 'textDocument/typeDefinition', {
        textDocument: { uri: URI },
        position: positionOf(text, 'field'),
      }),
      request(4, 'textDocument/typeDefinition', {
        textDocument: { uri: URI },
        position: positionOf(text, 'value', 1),
      }),
      request(5, 'textDocument/typeDefinition', {
        textDocument: { uri: URI },
        position: positionOf(text, 'Alias', 1),
      }),
      request(6, 'textDocument/typeDefinition', {
        textDocument: { uri: URI },
        position: positionOf(text, 'Mode', 1),
      }),
      request(7, 'textDocument/typeDefinition', {
        textDocument: { uri: URI },
        position: positionOf(text, 'plain'),
      }),
      request(8, 'shutdown'),
      notification('exit', {}),
    ])

    const initialize = output.find(message => message.id === 1)
    expect(
      initialize?.result?.capabilities?.typeDefinitionProvider,
    ).toBe(true)
    expect(
      output.find(message => message.id === 2)?.result?.range?.start,
    ).toEqual({ line: 1, character: 6 })
    expect(
      output.find(message => message.id === 3)?.result?.range?.start,
    ).toEqual({ line: 1, character: 6 })
    expect(
      output.find(message => message.id === 4)?.result?.range?.start,
    ).toEqual({ line: 0, character: 10 })
    expect(
      output.find(message => message.id === 5)?.result?.range?.start,
    ).toEqual({ line: 3, character: 5 })
    expect(
      output.find(message => message.id === 6)?.result?.range?.start,
    ).toEqual({ line: 2, character: 5 })
    const corePath = path.resolve(__dirname, '../../../stdlib/std/index.d.tsp')
    const coreSource = fs.readFileSync(corePath, 'utf8')
    const boolean = afterText(coreSource, 'export declare class Boolean')
    expect(output.find(message => message.id === 7)?.result).toEqual({
      uri: url.pathToFileURL(corePath).href,
      range: {
        start: { line: boolean.line, character: boolean.character - 'Boolean'.length },
        end: boolean,
      },
    })
  }, 15_000)

  it('resolves definitions across imported files', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-'))
    const modelsPath = path.join(directory, 'models.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const mainUri = url.pathToFileURL(mainPath).href
    fs.writeFileSync(modelsPath, 'export const answer = 42;\n')
    fs.writeFileSync(
      mainPath,
      'import { answer } from "./models";\nconst copy = answer;\n',
    )

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        notification('textDocument/didOpen', {
          textDocument: {
            uri: mainUri,
            version: 1,
            languageId: 'tsp',
            text: fs.readFileSync(mainPath, 'utf8'),
          },
        }),
        request(2, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: { line: 1, character: 14 },
        }),
        request(3, 'shutdown'),
        notification('exit', {}),
      ])

      const definition = output.find(message => message.id === 2)
      expect(definition?.result?.uri).toBe(url.pathToFileURL(modelsPath).href)
      expect(definition?.result?.range?.start?.line).toBe(0)
      expect(definition?.result?.range?.start?.character).toBe(13)
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('resolves imported type aliases across files', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-types-'))
    const typesPath = path.join(directory, 'types.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const mainUri = url.pathToFileURL(mainPath).href
    const text = [
      'import type { Value } from "./types";',
      'const list: Value<String> = [];',
      '',
    ].join('\n')
    fs.writeFileSync(typesPath, 'export type Value<T> = Array<T>;\n')
    fs.writeFileSync(mainPath, text)

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        notification('textDocument/didOpen', {
          textDocument: {
            uri: mainUri,
            version: 1,
            languageId: 'tsp',
            text,
          },
        }),
        request(2, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(text, 'Value', 1),
        }),
        request(3, 'textDocument/hover', {
          textDocument: { uri: mainUri },
          position: positionOf(text, 'Value', 1),
        }),
        request(4, 'shutdown'),
        notification('exit', {}),
      ])

      const definition = output.find(message => message.id === 2)
      expect(definition?.result?.uri).toBe(url.pathToFileURL(typesPath).href)
      expect(definition?.result?.range?.start).toEqual({
        line: 0,
        character: 12,
      })

      const hover = output.find(message => message.id === 3)
      expect(hover?.result?.contents?.value).toContain('type alias `Value`')
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('resolves imported namespace type members for annotations and inferred factories', async () => {
    const directory = fs.mkdtempSync(
      path.join(os.tmpdir(), 'tsp-lsp-namespace-types-'),
    )
    const depPath = path.join(directory, 'dep.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const depUri = url.pathToFileURL(depPath).href
    const mainUri = url.pathToFileURL(mainPath).href
    const dependency = [
      'export namespace Models {',
      '  export interface User {',
      '    name: String',
      '  }',
      '  class UserImpl implements User {',
      '    name: String = "x"',
      '  }',
      '  export function make(): User {',
      '    return new UserImpl()',
      '  }',
      '}',
      '',
    ].join('\n')
    const text = [
      'import { Models } from "./dep";',
      'const u: Models.User = Models.make();',
      'const inferred = Models.make();',
      'u.name;',
      'inferred.name;',
      '',
    ].join('\n')
    fs.writeFileSync(depPath, dependency)
    fs.writeFileSync(mainPath, text)

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        notification('textDocument/didOpen', {
          textDocument: {
            uri: mainUri,
            version: 1,
            languageId: 'tsp',
            text,
          },
        }),
        request(2, 'textDocument/completion', {
          textDocument: { uri: mainUri },
          position: afterText(text, 'u.'),
        }),
        request(3, 'textDocument/completion', {
          textDocument: { uri: mainUri },
          position: afterText(text, 'inferred.'),
        }),
        request(4, 'textDocument/hover', {
          textDocument: { uri: mainUri },
          position: afterText(text, 'Models.'),
        }),
        request(5, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: afterText(text, 'Models.'),
        }),
        request(6, 'textDocument/typeDefinition', {
          textDocument: { uri: mainUri },
          position: positionOf(text, 'u'),
        }),
        request(7, 'textDocument/hover', {
          textDocument: { uri: mainUri },
          position: afterText(text, 'u.'),
        }),
        request(8, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: afterText(text, 'u.'),
        }),
        request(9, 'textDocument/typeDefinition', {
          textDocument: { uri: mainUri },
          position: positionOf(text, 'inferred'),
        }),
        request(10, 'textDocument/hover', {
          textDocument: { uri: mainUri },
          position: afterText(text, 'inferred.'),
        }),
        request(11, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: afterText(text, 'inferred.'),
        }),
        request(12, 'shutdown'),
        notification('exit', {}),
      ])

      expect(
        completionItems(output, 2).map(item => item.label),
      ).toContain('name')
      expect(
        completionItems(output, 3).map(item => item.label),
      ).toContain('name')

      expect(hoverValue(output, 4)).toContain('interface `User`')
      const userDefinition = output.find(message => message.id === 5)?.result
      expect(userDefinition?.uri).toBe(depUri)
      expect(userDefinition?.range?.start).toEqual({
        line: 1,
        character: 19,
      })

      const explicitTypeDefinition = output.find(
        message => message.id === 6,
      )?.result
      expect(explicitTypeDefinition?.uri).toBe(depUri)
      expect(explicitTypeDefinition?.range?.start).toEqual({
        line: 1,
        character: 19,
      })

      expect(hoverValue(output, 7)).toContain('field `name`')
      const memberDefinition = output.find(message => message.id === 8)?.result
      expect(memberDefinition?.uri).toBe(depUri)
      expect(memberDefinition?.range?.start).toEqual({
        line: 2,
        character: 4,
      })

      const inferredTypeDefinition = output.find(
        message => message.id === 9,
      )?.result
      expect(inferredTypeDefinition?.uri).toBe(depUri)
      expect(inferredTypeDefinition?.range?.start).toEqual({
        line: 1,
        character: 19,
      })

      expect(hoverValue(output, 10)).toContain('field `name`')
      const inferredMemberDefinition = output.find(
        message => message.id === 11,
      )?.result
      expect(inferredMemberDefinition?.uri).toBe(depUri)
      expect(inferredMemberDefinition?.range?.start).toEqual({
        line: 2,
        character: 4,
      })
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('serves cross-file semantic tokens for imported namespace members', async () => {
    const directory = fs.mkdtempSync(
      path.join(os.tmpdir(), 'tsp-lsp-namespace-semantic-tokens-'),
    )
    const depPath = path.join(directory, 'dep.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const mainUri = url.pathToFileURL(mainPath).href
    const dependency = [
      'export namespace Models {',
      '  export interface User {',
      '    name: String',
      '    rename(next: String): void',
      '  }',
      '  class UserImpl implements User {',
      '    name: String = "x"',
      '    rename(next: String): void {}',
      '  }',
      '  export function make(): User {',
      '    return new UserImpl()',
      '  }',
      '}',
      'export class Widget {',
      '  value: Int = 1',
      '}',
      'export type Identifier = String',
      '',
    ].join('\n')
    const text = [
      'import { Models } from "./dep";',
      'import { Widget, Identifier } from "./dep";',
      'Models.make();',
      'const u = Models.make();',
      'u.name',
      'u.rename("y");',
      'const widget: Widget = new Widget();',
      'widget.value',
      'const id: Identifier = "x";',
      '',
    ].join('\n')
    fs.writeFileSync(depPath, dependency)
    fs.writeFileSync(mainPath, text)

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        notification('textDocument/didOpen', {
          textDocument: {
            uri: mainUri,
            version: 1,
            languageId: 'tsp',
            text,
          },
        }),
        request(2, 'textDocument/semanticTokens/full', {
          textDocument: { uri: mainUri },
        }),
        request(3, 'shutdown'),
        notification('exit', {}),
      ])

      const tokenTypes = output.find(
        message => message.id === 1,
      )?.result?.capabilities?.semanticTokensProvider?.legend?.tokenTypes ?? []
      const tokens = decodedSemanticTokens(output, 2, tokenTypes)
      const tokenAt = (needle: string, occurrence = 0) => {
        const position = positionOf(text, needle, occurrence)
        return tokens.find(
          token =>
            token.line === position.line
            && token.character === position.character,
        )
      }

      const expectToken = (
        needle: string,
        occurrence: number,
        tokenType: string,
      ) => {
        expect(tokenAt(needle, occurrence)).toMatchObject({
          ...positionOf(text, needle, occurrence),
          length: needle.length,
          tokenType,
        })
      }

      expectToken('Models', 0, 'namespace')
      expectToken('Models', 1, 'namespace')
      expectToken('make', 0, 'function')
      expectToken('Models', 2, 'namespace')
      expectToken('make', 1, 'function')
      expectToken('u', 0, 'variable')
      expectToken('u', 1, 'variable')
      expectToken('name', 0, 'property')
      expectToken('rename', 0, 'method')
      expectToken('Widget', 0, 'class')
      expectToken('Widget', 1, 'class')
      expectToken('Widget', 2, 'class')
      expectToken('Identifier', 0, 'type')
      expectToken('Identifier', 1, 'type')
      expectToken('value', 0, 'property')

      const spans = tokens.map(
        token => `${token.line}:${token.character}:${token.length}`,
      )
      expect(new Set(spans).size).toBe(spans.length)
      for (let index = 1; index < tokens.length; index += 1) {
        const previous = tokens[index - 1]!
        const current = tokens[index]!
        expect(
          current.line > previous.line
          || (
            current.line === previous.line
            && current.character >= previous.character + previous.length
          ),
        ).toBe(true)
      }
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('completes and navigates imported type members across files', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-members-'))
    const modelsPath = path.join(directory, 'models.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const consumerPath = path.join(directory, 'consumer.tsp')
    const modelsUri = url.pathToFileURL(modelsPath).href
    const mainUri = url.pathToFileURL(mainPath).href
    const consumerUri = url.pathToFileURL(consumerPath).href
    const modelsText = [
      'export interface Entity {',
      '  readonly id: Int;',
      '  describe(prefix: String): String;',
      '}',
      'export interface Named extends Entity {',
      '  name: String;',
      '  rename(next: String): void;',
      '}',
      'export class User implements Named {',
      '  id: Int = 0;',
      '  constructor(id: Int) { this.id = id; }',
      '  name: String = "Zero";',
      '  describe(prefix: String): String { return prefix; }',
      '  rename(next: String): void { this.name = next; }',
      '  static create(id: Int): User { return new User(id); }',
      '}',
      'export enum Role { Admin = 0, Member }',
      'export namespace Space {',
      '  export class Widget {',
      '    title: String = "widget";',
      '    static build(title: String): Widget { return new Widget(); }',
      '  }',
      '  export function open(id: Int): Boolean { return id > 0; }',
      '}',
      '',
    ].join('\n')
    const mainText = [
      'import { Role, User, User as Person } from "./models";',
      'import type { Named } from "./models";',
      'import * as Models from "./models";',
      '',
      'const person = new Person(1);',
      'const created = Person.create(3);',
      'const named: Named = person;',
      'const namedDescription = named.describe("named");',
      'const displayName = person.name;',
      'const role = Role.Admin;',
      'const widget = Models.Space.Widget.build("main");',
      '',
    ].join('\n')
    const consumerText = [
      'import { User as LocalUser } from "./models";',
      'const second = new LocalUser(2);',
      'const secondName = second.name;',
      '',
    ].join('\n')
    fs.writeFileSync(modelsPath, modelsText)
    fs.writeFileSync(mainPath, mainText)
    fs.writeFileSync(consumerPath, consumerText)
    const personFieldPosition = positionOf(mainText, 'person.name')
    const personField = {
      line: personFieldPosition.line,
      character: personFieldPosition.character + 'person.'.length,
    }
    const classPosition = positionOf(modelsText, 'class User')
    const classMemberPosition = {
      line: classPosition.line,
      character: classPosition.character + 'class '.length,
    }
    const fieldPosition = positionOf(modelsText, 'name: String = "Zero"')

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        ...openDocuments([
          [modelsUri, modelsText],
          [mainUri, mainText],
          [consumerUri, consumerText],
        ]),
        request(2, 'textDocument/completion', {
          textDocument: { uri: mainUri },
          position: afterText(mainText, 'person.'),
        }),
        request(3, 'textDocument/completion', {
          textDocument: { uri: mainUri },
          position: afterText(mainText, 'named.'),
        }),
        request(4, 'textDocument/completion', {
          textDocument: { uri: mainUri },
          position: afterText(mainText, 'Person.'),
        }),
        request(5, 'textDocument/completion', {
          textDocument: { uri: mainUri },
          position: afterText(mainText, 'Role.'),
        }),
        request(6, 'textDocument/completion', {
          textDocument: { uri: mainUri },
          position: afterText(mainText, 'Models.'),
        }),
        request(7, 'textDocument/completion', {
          textDocument: { uri: mainUri },
          position: afterText(mainText, 'Models.Space.'),
        }),
        request(8, 'textDocument/completion', {
          textDocument: { uri: mainUri },
          position: afterText(mainText, 'Models.Space.Widget.'),
        }),
        request(9, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: afterText(mainText, 'new '),
        }),
        request(10, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: personField,
        }),
        request(11, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'build'),
        }),
        request(12, 'textDocument/definition', {
          textDocument: { uri: consumerUri },
          position: afterText(consumerText, 'new '),
        }),
        request(13, 'textDocument/references', {
          textDocument: { uri: mainUri },
          position: personField,
          context: { includeDeclaration: true },
        }),
        request(14, 'textDocument/references', {
          textDocument: { uri: modelsUri },
          position: classMemberPosition,
          context: { includeDeclaration: true },
        }),
        request(15, 'shutdown'),
        notification('exit', {}),
      ])

      const personMembers = completionItems(output, 2)
        .map(item => item.label)
      expect(personMembers).toEqual(expect.arrayContaining([
        'id',
        'name',
        'describe',
        'rename',
      ]))
      expect(personMembers).not.toContain('create')

      const namedMembers = completionItems(output, 3)
        .map(item => item.label)
      expect(namedMembers).toEqual(expect.arrayContaining([
        'id',
        'describe',
        'name',
        'rename',
      ]))

      const staticMembers = completionItems(output, 4)
        .map(item => item.label)
      expect(staticMembers).toContain('create')
      expect(staticMembers).not.toContain('name')
      expect(staticMembers).not.toContain('id')

      expect(
        completionItems(output, 5).map(item => item.label),
      ).toEqual(expect.arrayContaining(['Admin', 'Member']))

      const moduleMembers = completionItems(output, 6)
        .map(item => item.label)
      expect(moduleMembers).toEqual(expect.arrayContaining([
        'Entity',
        'Named',
        'User',
        'Role',
        'Space',
      ]))

      expect(
        completionItems(output, 7).map(item => item.label),
      ).toEqual(expect.arrayContaining(['Widget', 'open']))

      const widgetStatics = completionItems(output, 8)
        .map(item => item.label)
      expect(widgetStatics).toContain('build')
      expect(widgetStatics).not.toContain('title')

      expect(output.find(message => message.id === 9)?.result).toEqual({
        uri: modelsUri,
        range: {
          start: classMemberPosition,
          end: {
            line: classMemberPosition.line,
            character: classMemberPosition.character + 'User'.length,
          },
        },
      })
      expect(output.find(message => message.id === 10)?.result).toEqual({
        uri: modelsUri,
        range: {
          start: fieldPosition,
          end: {
            line: fieldPosition.line,
            character: fieldPosition.character + 'name'.length,
          },
        },
      })
      expect(output.find(message => message.id === 11)?.result).toEqual({
        uri: modelsUri,
        range: rangeOf(modelsText, 'build'),
      })
      expect(output.find(message => message.id === 12)?.result).toEqual({
        uri: modelsUri,
        range: {
          start: classMemberPosition,
          end: {
            line: classMemberPosition.line,
            character: classMemberPosition.character + 'User'.length,
          },
        },
      })

      const fieldReferences = referencesResult(output, 13)
      expect(fieldReferences).toEqual(expect.arrayContaining([
        {
          uri: modelsUri,
          range: {
            start: fieldPosition,
            end: {
              line: fieldPosition.line,
              character: fieldPosition.character + 'name'.length,
            },
          },
        },
        {
          uri: mainUri,
          range: {
            start: personField,
            end: {
              line: personField.line,
              character: personField.character + 'name'.length,
            },
          },
        },
        {
          uri: consumerUri,
          range: rangeOf(consumerText, 'name'),
        },
      ]))

      const typeReferences = referencesResult(output, 14)
      expect(typeReferences).toEqual(expect.arrayContaining([
        {
          uri: modelsUri,
          range: {
            start: classMemberPosition,
            end: {
              line: classMemberPosition.line,
              character: classMemberPosition.character + 'User'.length,
            },
          },
        },
        {
          uri: mainUri,
          range: rangeOf(mainText, 'User'),
        },
        {
          uri: mainUri,
          range: rangeOf(mainText, 'User', 1),
        },
        {
          uri: mainUri,
          range: rangeOf(mainText, 'Person'),
        },
        {
          uri: consumerUri,
          range: rangeOf(consumerText, 'User'),
        },
        {
          uri: consumerUri,
          range: rangeOf(consumerText, 'LocalUser'),
        },
      ]))
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('provides signature help for imported functions, constructors, and methods', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-signature-'))
    const modelsPath = path.join(directory, 'models.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const mainUri = url.pathToFileURL(mainPath).href
    const modelsText = [
      'export function format(value: String): String { return value }',
      'export function format(value: String, width: Int): String { return value }',
      'export class User {',
      '  constructor(public id: Int) {}',
      '  rename(next: String, enabled?: Boolean): void {}',
      '  static create(id: Int): User { return new User(id); }',
      '}',
      'export namespace Tools {',
      '  export function parse(text: String, strict: Boolean): Int { return 1; }',
      '}',
      '',
    ].join('\n')
    const mainText = [
      'import { Tools, User, format } from "./models";',
      '',
      'format("x", 10);',
      'const user = new User(1);',
      'user.rename("next", true);',
      'User.create(2);',
      'Tools.parse("text", true);',
      '',
    ].join('\n')
    fs.writeFileSync(modelsPath, modelsText)
    fs.writeFileSync(mainPath, mainText)

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        ...openDocuments([[mainUri, mainText]]),
        request(2, 'textDocument/signatureHelp', {
          textDocument: { uri: mainUri },
          position: afterText(mainText, 'format("x", '),
        }),
        request(3, 'textDocument/signatureHelp', {
          textDocument: { uri: mainUri },
          position: afterText(mainText, 'new User('),
        }),
        request(4, 'textDocument/signatureHelp', {
          textDocument: { uri: mainUri },
          position: afterText(mainText, 'user.rename("next", '),
        }),
        request(5, 'textDocument/signatureHelp', {
          textDocument: { uri: mainUri },
          position: afterText(mainText, 'User.create('),
        }),
        request(6, 'textDocument/signatureHelp', {
          textDocument: { uri: mainUri },
          position: afterText(mainText, 'Tools.parse("text", '),
        }),
        request(7, 'shutdown'),
        notification('exit', {}),
      ])

      const overloads = output.find(message => message.id === 2)?.result
      expect(overloads?.signatures).toHaveLength(2)
      expect(overloads?.activeSignature).toBe(1)
      expect(overloads?.activeParameter).toBe(1)
      expect(overloads?.signatures?.[1]?.label).toContain(
        'format(value: String, width: Int)',
      )

      const constructor = output.find(message => message.id === 3)?.result
      expect(constructor?.activeParameter).toBe(0)
      expect(constructor?.signatures?.[0]?.label).toContain(
        'new User(public id: Int)',
      )

      const method = output.find(message => message.id === 4)?.result
      expect(method?.activeParameter).toBe(1)
      expect(method?.signatures?.[0]?.label).toContain(
        'rename(next: String, enabled?: Boolean)',
      )

      const staticMethod = output.find(message => message.id === 5)?.result
      expect(staticMethod?.activeParameter).toBe(0)
      expect(staticMethod?.signatures?.[0]?.label).toContain(
        'static create(id: Int)',
      )

      const namespaceFunction = output.find(message => message.id === 6)?.result
      expect(namespaceFunction?.activeParameter).toBe(1)
      expect(namespaceFunction?.signatures?.[0]?.label).toContain(
        'parse(text: String, strict: Boolean)',
      )
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('follows default, renamed, and star re-exports', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-reexport-'))
    const basePath = path.join(directory, 'base.tsp')
    const barrelPath = path.join(directory, 'barrel.tsp')
    const starPath = path.join(directory, 'star.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const mainUri = url.pathToFileURL(mainPath).href
    const baseUri = url.pathToFileURL(basePath).href
    const mainText = [
      'import make from "./base";',
      'import { create, renamed } from "./barrel";',
      'import { answer as starred } from "./star";',
      'const values = [renamed, starred];',
      'const created = create;',
      'const direct = make;',
      '',
    ].join('\n')
    fs.writeFileSync(
      basePath,
      'export const answer = 42;\nexport default function create(): Int { return answer; }\n',
    )
    fs.writeFileSync(
      barrelPath,
      'export { answer as renamed } from "./base";\nexport { default as create } from "./base";\n',
    )
    fs.writeFileSync(starPath, 'export * from "./base";\n')
    fs.writeFileSync(mainPath, mainText)

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        notification('textDocument/didOpen', {
          textDocument: {
            uri: mainUri,
            version: 1,
            languageId: 'tsp',
            text: mainText,
          },
        }),
        request(2, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'renamed'),
        }),
        request(3, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'starred'),
        }),
        request(4, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'create'),
        }),
        request(5, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'make'),
        }),
        request(6, 'shutdown'),
        notification('exit', {}),
      ])

      const renamed = output.find(message => message.id === 2)
      expect(renamed?.result?.uri).toBe(baseUri)
      expect(renamed?.result?.range?.start?.line).toBe(0)

      const starred = output.find(message => message.id === 3)
      expect(starred?.result?.uri).toBe(baseUri)
      expect(starred?.result?.range?.start?.line).toBe(0)

      const reexportedDefault = output.find(message => message.id === 4)
      expect(reexportedDefault?.result?.uri).toBe(baseUri)
      expect(reexportedDefault?.result?.range?.start?.line).toBe(1)

      const defaultImport = output.find(message => message.id === 5)
      expect(defaultImport?.result?.uri).toBe(baseUri)
      expect(defaultImport?.result?.range?.start?.line).toBe(1)
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('keeps star re-exports free of defaults and ambiguity', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-star-'))
    const firstPath = path.join(directory, 'first.tsp')
    const secondPath = path.join(directory, 'second.tsp')
    const starPath = path.join(directory, 'star.tsp')
    const conflictPath = path.join(directory, 'conflict.tsp')
    const resolvedPath = path.join(directory, 'resolved.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const mainUri = url.pathToFileURL(mainPath).href
    const firstUri = url.pathToFileURL(firstPath).href
    const mainText = [
      'import starDefault from "./star";',
      'import { shared as conflictShared } from "./conflict";',
      'import { shared as resolvedShared } from "./resolved";',
      'const values = [starDefault, conflictShared, resolvedShared];',
      '',
    ].join('\n')
    fs.writeFileSync(
      firstPath,
      'export const shared = 1;\nexport default function first(): Int { return shared; }\n',
    )
    fs.writeFileSync(secondPath, 'export const shared = 2;\n')
    fs.writeFileSync(starPath, 'export * from "./first";\n')
    fs.writeFileSync(
      conflictPath,
      'export * from "./first";\nexport * from "./second";\n',
    )
    fs.writeFileSync(
      resolvedPath,
      'export * from "./first";\nexport * from "./second";\nexport { shared } from "./first";\n',
    )
    fs.writeFileSync(mainPath, mainText)

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        notification('textDocument/didOpen', {
          textDocument: {
            uri: mainUri,
            version: 1,
            languageId: 'tsp',
            text: mainText,
          },
        }),
        request(2, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'starDefault'),
        }),
        request(3, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'conflictShared'),
        }),
        request(4, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'resolvedShared'),
        }),
        request(5, 'shutdown'),
        notification('exit', {}),
      ])

      expect(output.find(message => message.id === 2)?.result).toBeNull()
      expect(output.find(message => message.id === 3)?.result).toBeNull()
      const resolved = output.find(message => message.id === 4)
      expect(resolved?.result?.uri).toBe(firstUri)
      expect(resolved?.result?.range?.start?.line).toBe(0)
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('finds references across every relative import form', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-refs-'))
    const basePath = path.join(directory, 'base.tsp')
    const barrelPath = path.join(directory, 'barrel.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const consumerPath = path.join(directory, 'consumer.tsp')
    const baseUri = url.pathToFileURL(basePath).href
    const barrelUri = url.pathToFileURL(barrelPath).href
    const mainUri = url.pathToFileURL(mainPath).href
    const consumerUri = url.pathToFileURL(consumerPath).href
    const baseText = [
      'const banner = "😀"; export const answer = 42;',
      'export default function create(): Int { return answer; }',
      '',
    ].join('\n')
    const barrelText = [
      'export { answer as renamed } from "./base";',
      'export { default as make } from "./base";',
      '',
    ].join('\n')
    const mainText = [
      'import { answer } from "./base";',
      'import make from "./base";',
      'import { renamed } from "./barrel";',
      'import * as models from "./barrel";',
      'const values = [answer, make, renamed, models.renamed];',
      '',
    ].join('\n')
    const consumerText = [
      'import { answer as local } from "./base";',
      'const second = local;',
      '',
    ].join('\n')
    fs.writeFileSync(basePath, baseText)
    fs.writeFileSync(barrelPath, barrelText)
    fs.writeFileSync(mainPath, mainText)
    fs.writeFileSync(consumerPath, consumerText)
    const memberStart = positionOf(mainText, 'models.renamed')
    const memberPosition = {
      line: memberStart.line,
      character: memberStart.character + 'models.'.length,
    }

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        ...openDocuments([
          [mainUri, mainText],
          [consumerUri, consumerText],
        ]),
        request(2, 'textDocument/references', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'answer'),
          context: { includeDeclaration: true },
        }),
        request(3, 'textDocument/references', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'make'),
          context: { includeDeclaration: true },
        }),
        request(4, 'textDocument/references', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'renamed'),
          context: { includeDeclaration: true },
        }),
        request(5, 'textDocument/references', {
          textDocument: { uri: mainUri },
          position: memberPosition,
          context: { includeDeclaration: true },
        }),
        request(6, 'textDocument/references', {
          textDocument: { uri: consumerUri },
          position: positionOf(consumerText, 'local', 1),
          context: { includeDeclaration: true },
        }),
        request(7, 'textDocument/references', {
          textDocument: { uri: mainUri },
          position: memberPosition,
          context: { includeDeclaration: false },
        }),
        request(8, 'shutdown'),
        notification('exit', {}),
      ])

      const named = referencesResult(output, 2)
      expect(named).toHaveLength(12)
      expect(named).toContainEqual({
        uri: baseUri,
        range: rangeOf(baseText, 'answer'),
      })
      expect(named).toContainEqual({
        uri: barrelUri,
        range: rangeOf(barrelText, 'answer'),
      })
      expect(named).toContainEqual({
        uri: barrelUri,
        range: rangeOf(barrelText, 'renamed'),
      })
      expect(named).toContainEqual({
        uri: mainUri,
        range: rangeOf(mainText, 'answer'),
      })
      expect(named).toContainEqual({
        uri: mainUri,
        range: rangeOf(mainText, 'renamed'),
      })
      expect(named).toContainEqual({
        uri: consumerUri,
        range: rangeOf(consumerText, 'local', 1),
      })

      const defaultImport = referencesResult(output, 3)
      expect(defaultImport).toHaveLength(5)
      expect(defaultImport).toContainEqual({
        uri: baseUri,
        range: rangeOf(baseText, 'create'),
      })
      expect(defaultImport).toContainEqual({
        uri: barrelUri,
        range: rangeOf(barrelText, 'default'),
      })
      expect(defaultImport).toContainEqual({
        uri: barrelUri,
        range: rangeOf(barrelText, 'make'),
      })
      expect(defaultImport).toContainEqual({
        uri: mainUri,
        range: rangeOf(mainText, 'make'),
      })
      expect(defaultImport).toContainEqual({
        uri: mainUri,
        range: rangeOf(mainText, 'make', 1),
      })

      expect(referencesResult(output, 4)).toEqual(named)

      const namespaceMember = referencesResult(output, 5)
      expect(namespaceMember).toEqual(named)
      expect(namespaceMember).toContainEqual({
        uri: mainUri,
        range: {
          start: memberPosition,
          end: {
            line: memberPosition.line,
            character: memberPosition.character + 'renamed'.length,
          },
        },
      })

      expect(referencesResult(output, 6)).toEqual(named)
      expect(referencesResult(output, 7)).toEqual(
        named.filter(
          location =>
            location.uri !== baseUri
            || location.range.start.character
            !== positionOf(baseText, 'answer').character
            || location.range.start.line !== 0,
        ),
      )
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('renames source exports, aliases, and re-exports across files', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-rename-'))
    const basePath = path.join(directory, 'base.tsp')
    const barrelPath = path.join(directory, 'barrel.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const consumerPath = path.join(directory, 'consumer.tsp')
    const baseUri = url.pathToFileURL(basePath).href
    const barrelUri = url.pathToFileURL(barrelPath).href
    const mainUri = url.pathToFileURL(mainPath).href
    const consumerUri = url.pathToFileURL(consumerPath).href
    const baseText = [
      'const banner = "😀"; export const answer = 42;',
      'export default function create(): Int { return answer; }',
      '',
    ].join('\n')
    const barrelText = [
      'export { answer as renamed } from "./base";',
      'export { default as make } from "./base";',
      '',
    ].join('\n')
    const mainText = [
      'import { answer } from "./base";',
      'import make from "./base";',
      'import { renamed } from "./barrel";',
      'import * as models from "./barrel";',
      'const values = [answer, make, renamed, models.renamed];',
      '',
    ].join('\n')
    const consumerText = [
      'import { answer as local } from "./base";',
      'const second = local;',
      '',
    ].join('\n')
    fs.writeFileSync(basePath, baseText)
    fs.writeFileSync(barrelPath, barrelText)
    fs.writeFileSync(mainPath, mainText)
    fs.writeFileSync(consumerPath, consumerText)

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        ...openDocuments([
          [baseUri, baseText],
          [barrelUri, barrelText],
          [mainUri, mainText],
          [consumerUri, consumerText],
        ]),
        request(2, 'textDocument/rename', {
          textDocument: { uri: baseUri },
          position: positionOf(baseText, 'answer'),
          newName: 'total',
        }),
        request(3, 'textDocument/rename', {
          textDocument: { uri: baseUri },
          position: positionOf(baseText, 'answer'),
          newName: 'create',
        }),
        request(4, 'shutdown'),
        notification('exit', {}),
      ])

      const rename = output.find(message => message.id === 2)
      const changes = rename?.result?.changes
      expect(Object.keys(changes).sort()).toEqual(
        [baseUri, barrelUri, mainUri, consumerUri].sort(),
      )
      expect(changes[baseUri]).toHaveLength(2)
      expect(changes[baseUri]?.[0]?.range).toEqual(
        rangeOf(baseText, 'answer'),
      )
      expect(
        changes[baseUri]?.every(
          (edit: { newText: string }) => edit.newText === 'total',
        ),
      ).toBe(true)
      expect(changes[barrelUri]).toHaveLength(2)
      expect(changes[barrelUri]?.[0]?.range).toEqual(
        rangeOf(barrelText, 'answer'),
      )
      expect(changes[barrelUri]?.[1]?.range).toEqual(
        rangeOf(barrelText, 'renamed'),
      )
      expect(changes[mainUri]).toHaveLength(5)
      expect(changes[consumerUri]).toHaveLength(3)
      expect(
        changes[consumerUri]?.map((edit: { range: unknown }) => edit.range),
      ).toEqual([
        rangeOf(consumerText, 'answer'),
        rangeOf(consumerText, 'local'),
        rangeOf(consumerText, 'local', 1),
      ])

      const conflict = output.find(message => message.id === 3)
      expect(conflict?.result).toBeUndefined()
      expect(conflict?.error?.message).toContain('conflicts')
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('renames namespace members and keeps imported aliases file-scoped', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-ns-rename-'))
    const basePath = path.join(directory, 'base.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const otherPath = path.join(directory, 'other.tsp')
    const baseUri = url.pathToFileURL(basePath).href
    const mainUri = url.pathToFileURL(mainPath).href
    const otherUri = url.pathToFileURL(otherPath).href
    const baseText = [
      'export const answer = 42;',
      'export default function create(): Int { return 1; }',
      '',
    ].join('\n')
    const mainText = [
      'import * as models from "./base";',
      'import make from "./base";',
      'const first = models.answer;',
      'const made = make;',
      '',
    ].join('\n')
    const otherText = [
      'import { answer as local } from "./base";',
      'const second = local;',
      '',
    ].join('\n')
    fs.writeFileSync(basePath, baseText)
    fs.writeFileSync(mainPath, mainText)
    fs.writeFileSync(otherPath, otherText)
    const memberStart = positionOf(mainText, 'models.answer')
    const memberPosition = {
      line: memberStart.line,
      character: memberStart.character + 'models.'.length,
    }

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        ...openDocuments([
          [baseUri, baseText],
          [mainUri, mainText],
          [otherUri, otherText],
        ]),
        request(2, 'textDocument/rename', {
          textDocument: { uri: mainUri },
          position: memberPosition,
          newName: 'amount',
        }),
        request(3, 'textDocument/rename', {
          textDocument: { uri: otherUri },
          position: positionOf(otherText, 'local', 1),
          newName: 'renamedLocal',
        }),
        request(4, 'textDocument/prepareRename', {
          textDocument: { uri: mainUri },
          position: memberPosition,
        }),
        request(5, 'textDocument/rename', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'make', 1),
          newName: 'createLocal',
        }),
        request(6, 'shutdown'),
        notification('exit', {}),
      ])

      const memberRename = output.find(message => message.id === 2)
      expect(memberRename?.result?.changes).toEqual({
        [baseUri]: [
          {
            range: rangeOf(baseText, 'answer'),
            newText: 'amount',
          },
        ],
        [mainUri]: [
          {
            range: {
              start: memberPosition,
              end: {
                line: memberPosition.line,
                character: memberPosition.character + 'answer'.length,
              },
            },
            newText: 'amount',
          },
        ],
        [otherUri]: [
          {
            range: rangeOf(otherText, 'answer'),
            newText: 'amount',
          },
          {
            range: rangeOf(otherText, 'local'),
            newText: 'amount',
          },
          {
            range: rangeOf(otherText, 'local', 1),
            newText: 'amount',
          },
        ],
      })

      const aliasRename = output.find(message => message.id === 3)
      expect(aliasRename?.result?.changes).toEqual({
        [otherUri]: [
          {
            range: rangeOf(otherText, 'local'),
            newText: 'renamedLocal',
          },
          {
            range: rangeOf(otherText, 'local', 1),
            newText: 'renamedLocal',
          },
        ],
      })

      const prepared = output.find(message => message.id === 4)
      expect(prepared?.result).toEqual({
        range: {
          start: memberPosition,
          end: {
            line: memberPosition.line,
            character: memberPosition.character + 'answer'.length,
          },
        },
        placeholder: 'answer',
      })

      const defaultAliasRename = output.find(message => message.id === 5)
      expect(defaultAliasRename?.result?.changes).toEqual({
        [mainUri]: [
          {
            range: rangeOf(mainText, 'make'),
            newText: 'createLocal',
          },
          {
            range: rangeOf(mainText, 'make', 1),
            newText: 'createLocal',
          },
        ],
      })
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('resolves namespace member navigation to the source identity', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-ns-nav-'))
    const basePath = path.join(directory, 'base.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const baseUri = url.pathToFileURL(basePath).href
    const mainUri = url.pathToFileURL(mainPath).href
    const baseText = 'export const answer = 42;\n'
    const mainText = [
      'import * as models from "./base";',
      'import { answer as named } from "./base";',
      'const first = models.answer;',
      'const second = models.answer;',
      'const third = named;',
      '',
    ].join('\n')
    const memberStart = positionOf(mainText, 'models.answer')
    const memberPosition = {
      line: memberStart.line,
      character: memberStart.character + 'models.'.length,
    }
    fs.writeFileSync(basePath, baseText)
    fs.writeFileSync(mainPath, mainText)

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        ...openDocuments([[mainUri, mainText]]),
        request(2, 'textDocument/hover', {
          textDocument: { uri: mainUri },
          position: memberPosition,
        }),
        request(3, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: memberPosition,
        }),
        request(4, 'textDocument/documentHighlight', {
          textDocument: { uri: mainUri },
          position: memberPosition,
        }),
        request(5, 'shutdown'),
        notification('exit', {}),
      ])

      const hover = hoverValue(output, 2)
      expect(hover).toContain('constant `answer`')
      expect(hover).toContain('const answer')

      const definition = output.find(message => message.id === 3)
      expect(definition?.result).toEqual({
        uri: baseUri,
        range: rangeOf(baseText, 'answer'),
      })

      const highlights = output.find(message => message.id === 4)?.result
      expect(highlights).toHaveLength(5)
      expect(highlights).toContainEqual({
        range: rangeOf(mainText, 'answer'),
        kind: 2,
      })
      expect(highlights).toContainEqual({
        range: rangeOf(mainText, 'named'),
        kind: 3,
      })
      expect(highlights).toContainEqual({
        range: rangeOf(mainText, 'answer', 1),
        kind: 2,
      })
      expect(highlights).toContainEqual({
        range: rangeOf(mainText, 'answer', 2),
        kind: 2,
      })
      expect(highlights).toContainEqual({
        range: rangeOf(mainText, 'named', 1),
        kind: 2,
      })
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('rejects rename conflicts with members, locals, and exports', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-conflicts-'))
    const basePath = path.join(directory, 'base.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const baseUri = url.pathToFileURL(basePath).href
    const mainUri = url.pathToFileURL(mainPath).href
    const baseText = [
      'export const answer = 42;',
      'export const amount = 1;',
      'export class User {',
      '  name: String;',
      '  age: Int;',
      '}',
      'function read(user: User): String {',
      '  return user.name;',
      '}',
      'const secret = 1;',
      'export { secret as publicSecret };',
      '',
    ].join('\n')
    const mainText = [
      'import * as models from "./base";',
      'import { User } from "./base";',
      'const user = new User();',
      'const value = models.answer;',
      'function compute(limit: Int) {',
      '  const total = 1;',
      '}',
      '',
    ].join('\n')
    const memberStart = positionOf(mainText, 'models.answer')
    const memberPosition = {
      line: memberStart.line,
      character: memberStart.character + 'models.'.length,
    }
    const fieldStart = positionOf(baseText, 'user.name')
    const fieldPosition = {
      line: fieldStart.line,
      character: fieldStart.character + 'user.'.length,
    }
    fs.writeFileSync(basePath, baseText)
    fs.writeFileSync(mainPath, mainText)

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        ...openDocuments([
          [baseUri, baseText],
          [mainUri, mainText],
        ]),
        request(2, 'textDocument/rename', {
          textDocument: { uri: mainUri },
          position: memberPosition,
          newName: 'amount',
        }),
        request(3, 'textDocument/rename', {
          textDocument: { uri: baseUri },
          position: fieldPosition,
          newName: 'age',
        }),
        request(4, 'textDocument/rename', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'limit'),
          newName: 'total',
        }),
        request(5, 'textDocument/rename', {
          textDocument: { uri: baseUri },
          position: positionOf(baseText, 'publicSecret'),
          newName: 'amount',
        }),
        request(6, 'shutdown'),
        notification('exit', {}),
      ])

      for (const id of [2, 3, 4, 5]) {
        const conflict = output.find(message => message.id === id)
        expect(conflict?.result).toBeUndefined()
        expect(conflict?.error?.message).toContain('conflicts')
      }
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('refreshes external files and clears open-document overrides', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-cache-'))
    const basePath = path.join(directory, 'base.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const baseUri = url.pathToFileURL(basePath).href
    const mainUri = url.pathToFileURL(mainPath).href
    const mainText = [
      'import * as models from "./base";',
      'const first = models.answer;',
      '',
    ].join('\n')
    const initialBase = 'export const answer = 42;\n'
    const changedOnDisk = [
      '// disk-v2',
      'export let answer = "changed";',
      '',
    ].join('\n')
    const unsavedBase = [
      '// unsaved',
      'export let answer = "unsaved";',
      '',
    ].join('\n')
    const diskAfterClose = [
      '// disk-v3',
      'export const answer = "closed";',
      '',
    ].join('\n')
    const latestDisk = [
      '// disk-v4',
      'export let answer = "latest";',
      '',
    ].join('\n')
    const memberStart = positionOf(mainText, 'models.answer')
    const memberPosition = {
      line: memberStart.line,
      character: memberStart.character + 'models.'.length,
    }
    fs.writeFileSync(basePath, initialBase)
    fs.writeFileSync(mainPath, mainText)

    try {
      const output = await runSessionPhases([
        {
          messages: [
            request(1, 'initialize', {
              processId: null,
              rootUri: null,
              capabilities: {},
              workspaceFolders: null,
            }),
            notification('initialized', {}),
            ...openDocuments([[mainUri, mainText]]),
            request(2, 'textDocument/hover', {
              textDocument: { uri: mainUri },
              position: memberPosition,
            }),
          ],
          after: () => fs.writeFileSync(basePath, changedOnDisk),
        },
        {
          messages: [
            ...openDocuments([[baseUri, unsavedBase]]),
            request(3, 'textDocument/hover', {
              textDocument: { uri: mainUri },
              position: memberPosition,
            }),
          ],
          after: () => fs.writeFileSync(basePath, diskAfterClose),
        },
        {
          messages: [
            notification('textDocument/didClose', {
              textDocument: { uri: baseUri },
            }),
            request(4, 'textDocument/definition', {
              textDocument: { uri: mainUri },
              position: memberPosition,
            }),
            request(5, 'textDocument/hover', {
              textDocument: { uri: mainUri },
              position: memberPosition,
            }),
          ],
          after: () => fs.writeFileSync(basePath, latestDisk),
        },
        {
          messages: [
            request(6, 'textDocument/hover', {
              textDocument: { uri: mainUri },
              position: memberPosition,
            }),
            request(7, 'shutdown'),
            notification('exit', {}),
          ],
        },
      ])

      expect(hoverValue(output, 2)).toContain('const answer')
      expect(hoverValue(output, 3)).toContain('let answer')
      expect(output.find(message => message.id === 4)?.result).toEqual({
        uri: baseUri,
        range: rangeOf(diskAfterClose, 'answer'),
      })
      expect(hoverValue(output, 5)).toContain('const answer')
      expect(hoverValue(output, 6)).toContain('let answer')
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('prefers unsaved modules for cross-file language services', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-unsaved-'))
    const modelsPath = path.join(directory, 'models.tsp')
    const scratchPath = path.join(directory, 'scratch.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const modelsUri = url.pathToFileURL(modelsPath).href
    const scratchUri = url.pathToFileURL(scratchPath).href
    const mainUri = url.pathToFileURL(mainPath).href
    const diskModelsText = 'export const answer = "stale";\n'
    const unsavedModelsText = [
      'export const unrelated = 0;',
      'export function answer(): Int { return 42; }',
      '',
    ].join('\n')
    const unsavedScratchText = 'export const scratch = "memory";\n'
    const mainText = [
      'import { answer } from "./models";',
      'import { scratch } from "./scratch";',
      'const first = answer;',
      'const second = scratch;',
      'const alias = first;',
      '',
    ].join('\n')
    const answerUse = positionOf(mainText, 'answer', 1)
    const scratchUse = positionOf(mainText, 'scratch', 2)
    const answerDeclaration = positionOf(unsavedModelsText, 'answer')
    fs.writeFileSync(modelsPath, diskModelsText)

    try {
      expect(fs.existsSync(scratchPath)).toBe(false)
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        ...openDocuments([
          [mainUri, mainText],
          [modelsUri, unsavedModelsText],
          [scratchUri, unsavedScratchText],
        ]),
        request(2, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: answerUse,
        }),
        request(3, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: scratchUse,
        }),
        request(4, 'textDocument/references', {
          textDocument: { uri: modelsUri },
          position: answerDeclaration,
          context: { includeDeclaration: true },
        }),
        request(5, 'textDocument/rename', {
          textDocument: { uri: modelsUri },
          position: answerDeclaration,
          newName: 'result',
        }),
        request(6, 'textDocument/hover', {
          textDocument: { uri: mainUri },
          position: answerUse,
        }),
        request(7, 'textDocument/documentLink', {
          textDocument: { uri: mainUri },
        }),
        request(8, 'textDocument/references', {
          textDocument: { uri: scratchUri },
          position: positionOf(unsavedScratchText, 'scratch'),
          context: { includeDeclaration: true },
        }),
        request(9, 'textDocument/rename', {
          textDocument: { uri: scratchUri },
          position: positionOf(unsavedScratchText, 'scratch'),
          newName: 'memoryValue',
        }),
        request(10, 'shutdown'),
        notification('exit', {}),
      ])

      expect(output.find(message => message.id === 2)?.result).toEqual({
        uri: modelsUri,
        range: rangeOf(unsavedModelsText, 'answer'),
      })
      expect(output.find(message => message.id === 3)?.result).toEqual({
        uri: scratchUri,
        range: rangeOf(unsavedScratchText, 'scratch'),
      })

      const references = referencesResult(output, 4)
      expect(references).toHaveLength(3)
      expect(references).toContainEqual({
        uri: modelsUri,
        range: rangeOf(unsavedModelsText, 'answer'),
      })
      expect(references).toContainEqual({
        uri: mainUri,
        range: rangeOf(mainText, 'answer'),
      })
      expect(references).toContainEqual({
        uri: mainUri,
        range: rangeOf(mainText, 'answer', 1),
      })

      const changes = output.find(message => message.id === 5)?.result?.changes
      expect(Object.keys(changes).sort()).toEqual(
        [mainUri, modelsUri].sort(),
      )
      expect(changes[modelsUri]).toHaveLength(1)
      expect(changes[modelsUri]?.[0]?.range).toEqual(
        rangeOf(unsavedModelsText, 'answer'),
      )
      expect(changes[mainUri]).toHaveLength(2)
      expect(changes[mainUri]?.map((edit: any) => edit.range)).toEqual([
        rangeOf(mainText, 'answer'),
        rangeOf(mainText, 'answer', 1),
      ])

      expect(hoverValue(output, 6)).toContain('function answer')

      expect(output.find(message => message.id === 7)?.result).toEqual([])

      expect(referencesResult(output, 8)).toEqual(
        expect.arrayContaining([
          {
            uri: scratchUri,
            range: rangeOf(unsavedScratchText, 'scratch'),
          },
          {
            uri: mainUri,
            range: rangeOf(mainText, 'scratch'),
          },
          {
            uri: mainUri,
            range: rangeOf(mainText, 'scratch', 2),
          },
        ]),
      )
      expect(referencesResult(output, 8)).toHaveLength(3)

      const scratchChanges
        = output.find(message => message.id === 9)?.result?.changes
      expect(Object.keys(scratchChanges).sort()).toEqual(
        [mainUri, scratchUri].sort(),
      )
      expect(scratchChanges[scratchUri]).toHaveLength(1)
      expect(scratchChanges[scratchUri]?.[0]?.range).toEqual(
        rangeOf(unsavedScratchText, 'scratch'),
      )
      expect(scratchChanges[mainUri]?.map((edit: any) => edit.range)).toEqual([
        rangeOf(mainText, 'scratch'),
        rangeOf(mainText, 'scratch', 2),
      ])
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('provides folding ranges without import/export document links', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-links-'))
    const modulePath = path.join(directory, 'module.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const mainUri = url.pathToFileURL(mainPath).href
    const text = [
      'import { value } from "./module";',
      '',
      'class Box {',
      '  method(): Int {',
      '    return value;',
      '  }',
      '}',
      '',
    ].join('\n')
    fs.writeFileSync(modulePath, 'export const value = 1;\n')
    fs.writeFileSync(mainPath, text)

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        notification('textDocument/didOpen', {
          textDocument: {
            uri: mainUri,
            version: 1,
            languageId: 'tsp',
            text,
          },
        }),
        request(2, 'textDocument/foldingRange', {
          textDocument: { uri: mainUri },
        }),
        request(3, 'textDocument/documentLink', {
          textDocument: { uri: mainUri },
        }),
        request(4, 'textDocument/selectionRange', {
          textDocument: { uri: mainUri },
          positions: [{ line: 4, character: 12 }],
        }),
        request(5, 'shutdown'),
        notification('exit', {}),
      ])

      const initialize = output.find(message => message.id === 1)
      expect(initialize?.result?.capabilities?.foldingRangeProvider).toBe(true)
      expect(initialize?.result?.capabilities?.selectionRangeProvider).toBe(true)
      expect(
        initialize?.result?.capabilities?.documentLinkProvider,
      ).toEqual({ resolveProvider: false })

      const folding = output.find(message => message.id === 2)
      expect(folding?.result).toContainEqual({
        startLine: 2,
        endLine: 6,
        kind: 'region',
      })
      expect(folding?.result).toContainEqual({
        startLine: 3,
        endLine: 5,
        kind: 'region',
      })

      const links = output.find(message => message.id === 3)
      expect(links?.result).toEqual([])

      const selection = output.find(message => message.id === 4)
      expect(selection?.result?.[0]?.range?.start).toEqual({
        line: 4,
        character: 11,
      })
      expect(selection?.result?.[0]?.parent?.range).toBeDefined()
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('offers std import quick fixes with minimal edits', async () => {
    const text = [
      'import { TypeNode } from "std/ast"',
      'import type { setTimeout } from "std/async"',
      'import { Arra } from "std/collections"',
      'const marker = 1',
      '',
    ].join('\n')
    const importTypeRange = rangeOf(text, 'type')
    importTypeRange.end.character += 1
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/codeAction', {
        textDocument: { uri: URI },
        range: {
          start: { line: 0, character: 0 },
          end: { line: 4, character: 0 },
        },
        context: {
          diagnostics: [
            {
              range: rangeOf(text, 'TypeNode'),
              severity: 1,
              source: 'tsp',
              code: 'std-type-only-import',
              message: 'type-only export',
            },
            {
              range: rangeOf(text, 'setTimeout'),
              severity: 1,
              source: 'tsp',
              code: 'std-value-only-type-import',
              message: 'value-only export',
            },
            {
              range: rangeOf(text, 'Arra'),
              severity: 1,
              source: 'tsp',
              code: 'unknown-std-export',
              message: 'unknown export',
            },
          ],
        },
      }),
      request(3, 'shutdown'),
      notification('exit', {}),
    ])

    const initialize = output.find(message => message.id === 1)
    expect(
      initialize?.result?.capabilities?.codeActionProvider,
    ).toEqual({ codeActionKinds: [expect.any(String)] })

    const actions = output.find(message => message.id === 2)?.result ?? []
    expect(actions).toHaveLength(3)
    expect(actions[0]?.title).toBe('Add `type` to import')
    expect(
      actions[0]?.edit?.changes?.[URI]?.[0],
    ).toEqual({
      range: {
        start: positionOf(text, 'TypeNode'),
        end: positionOf(text, 'TypeNode'),
      },
      newText: 'type ',
    })
    expect(actions[1]?.title).toBe('Remove `type` from import')
    expect(
      actions[1]?.edit?.changes?.[URI]?.[0],
    ).toEqual({
      range: importTypeRange,
      newText: '',
    })
    expect(actions[2]?.title).toBe('Replace with `Array`')
    expect(
      actions[2]?.edit?.changes?.[URI]?.[0],
    ).toEqual({
      range: rangeOf(text, 'Arra'),
      newText: 'Array',
    })
  }, 15_000)

  it('offers await using quick fixes only in await contexts', async () => {
    const text = [
      'import { Promise } from "std/async"',
      '',
      'class AsyncResource {',
      '  dispose(): Promise<void> {',
      '    return Promise.resolve()',
      '  }',
      '}',
      '',
      'class InvalidResource {',
      '  dispose(): Int {',
      '    return 1',
      '  }',
      '}',
      '',
      'async function topLevelAsync(): Promise<void> {',
      '  using asyncResource = new AsyncResource()',
      '  function nestedSync(): void {',
      '    using nestedSyncOnlyResource = new AsyncResource()',
      '  }',
      '}',
      '',
      'function syncFunction(): void {',
      '  using syncOnlyResource = new AsyncResource()',
      '  const runAsync = async (): Promise<void> => {',
      '    using arrowResource = new AsyncResource()',
      '  }',
      '}',
      '',
      'class Owner {',
      '  async run(): Promise<void> {',
      '    using methodResource = new AsyncResource()',
      '  }',
      '}',
      '',
      'class ScopedOwner {',
      '  constructor() {',
      '    using constructorResource = new AsyncResource()',
      '  }',
      '  static {',
      '    using staticResource = new AsyncResource()',
      '  }',
      '  field = async (): Promise<void> => {',
      '    using fieldResource = new AsyncResource()',
      '  }',
      '}',
      '',
      'class FieldMatchOwner {',
      '  value = match (1) {',
      '    _ => {',
      '      using fieldMatchResource = new AsyncResource()',
      '    }',
      '  }',
      '}',
      '',
      'async function matchAsync(value: Int): Promise<void> {',
      '  match (value) {',
      '    _ => {',
      '      using matchResource = new AsyncResource()',
      '    }',
      '  }',
      '}',
      '',
      'function matchSync(value: Int): void {',
      '  match (value) {',
      '    _ => {',
      '      using matchSyncOnlyResource = new AsyncResource()',
      '    }',
      '  }',
      '}',
      '',
      'namespace Resources {',
      '  using namespaceResource = new AsyncResource()',
      '}',
      '',
      'async function invalidContext(): Promise<void> {',
      '  using invalidResource = new InvalidResource()',
      '}',
      '',
      'async function alreadyAsync(): Promise<void> {',
      '  await using alreadyResource = new AsyncResource()',
      '}',
      '',
      'using moduleResource = new AsyncResource()',
      '',
    ].join('\n')
    const asyncMessage = 'using resource type `AsyncResource` only '
      + 'supports an asynchronous `dispose()` result'
    const invalidMessage = 'using resource type `InvalidResource` does not '
      + 'provide a compatible public `dispose()` method'
    const diagnostics = [
      ['asyncResource', asyncMessage],
      ['syncOnlyResource', asyncMessage],
      ['arrowResource', asyncMessage],
      ['nestedSyncOnlyResource', asyncMessage],
      ['methodResource', asyncMessage],
      ['constructorResource', asyncMessage],
      ['staticResource', asyncMessage],
      ['fieldResource', asyncMessage],
      ['fieldMatchResource', asyncMessage],
      ['matchResource', asyncMessage],
      ['matchSyncOnlyResource', asyncMessage],
      ['namespaceResource', asyncMessage],
      ['invalidResource', invalidMessage],
      ['alreadyResource', asyncMessage],
      ['moduleResource', asyncMessage],
    ].map(([name, message]) => ({
      range: rangeOf(text, name!),
      severity: 1,
      source: 'tsp',
      code: 'using-resource-type',
      message: message!,
    }))
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/codeAction', {
        textDocument: { uri: URI },
        range: {
          start: { line: 0, character: 0 },
          end: positionAtOffset(text, text.length),
        },
        context: { diagnostics },
      }),
      request(3, 'shutdown'),
      notification('exit', {}),
    ])

    const actions = output.find(message => message.id === 2)?.result ?? []
    expect(actions, JSON.stringify(actions)).toHaveLength(7)
    const expected = [
      'asyncResource',
      'arrowResource',
      'methodResource',
      'fieldResource',
      'matchResource',
      'namespaceResource',
      'moduleResource',
    ]
    for (const [index, name] of expected.entries()) {
      const action = actions[index]
      expect(action?.title).toBe('Change to `await using`')
      expect(action?.kind).toBe('quickfix')
      expect(action?.isPreferred).toBe(true)
      expect(action?.diagnostics?.[0]?.code).toBe('using-resource-type')
      const using = positionOf(text, `using ${name}`)
      expect(action?.edit?.changes?.[URI]?.[0]).toEqual({
        range: {
          start: using,
          end: using,
        },
        newText: 'await ',
      })
    }
  }, 15_000)

  it('offers override and exhaustive-match quick fixes', async () => {
    const source = [
      'class Base { greet(): void {} }',
      'class Child extends Base {',
      '  @override',
      '  public   override',
      '  missing(): void {}',
      '}',
      'enum Direction { Up = 0, Down = 1 }',
      'function choose(value: Direction): Int {',
      '  return match (value) {',
      '    Direction.Up => 1',
      '  }',
      '}',
      'function chooseFlag(flag: Boolean): Int {',
      '  return match (flag) {',
      '    true => 1',
      '  }',
      '}',
      'import { AnnotationTarget } from "std"',
      'function chooseTarget(target: AnnotationTarget): Int {',
      '  return match (target) {',
      '    AnnotationTarget.ClassDeclaration => 1',
      '  }',
      '}',
      '',
    ].join('\n')
    const diagnostics = [
      {
        range: rangeOf(source, 'override', 1),
        severity: 1,
        source: 'tsp',
        code: 'override-member-not-found',
        message: '`override` member `missing` does not exist on a base class',
      },
      {
        range: rangeOf(source, 'match (value)'),
        severity: 1,
        source: 'tsp',
        code: 'non-exhaustive-match',
        message: 'match is not exhaustive; missing `Direction.Down`',
      },
      {
        range: rangeOf(source, 'match (flag)'),
        severity: 1,
        source: 'tsp',
        code: 'non-exhaustive-match',
        message: 'match is not exhaustive; missing `false`',
      },
      {
        range: rangeOf(source, 'match (target)'),
        severity: 1,
        source: 'tsp',
        code: 'non-exhaustive-match',
        message: 'match is not exhaustive; missing `AnnotationTarget.FunctionDeclaration`',
      },
    ]
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text: source,
        },
      }),
      request(2, 'textDocument/codeAction', {
        textDocument: { uri: URI },
        range: {
          start: { line: 0, character: 0 },
          end: positionAtOffset(source, source.length),
        },
        context: { diagnostics },
      }),
      request(3, 'shutdown'),
      notification('exit', {}),
    ])

    const actions = output.find(message => message.id === 2)?.result ?? []
    expect(actions).toHaveLength(4)
    expect(actions[0]?.title).toBe('Remove `override` modifier')
    expect(actions[0]?.edit?.changes?.[URI]?.[0]).toEqual({
      range: {
        start: positionOf(source, 'override', 1),
        end: positionAtOffset(
          source,
          source.indexOf('override', source.indexOf('override') + 1)
          + 'override\n  '.length,
        ),
      },
      newText: '',
    })
    expect(
      actions.slice(1).map((action: { title?: string }) => action.title),
    ).toEqual([
      'Add missing match arm',
      'Add missing match arm',
      'Add missing match arm',
    ])
    expect(
      actions.slice(1).map(
        (action: any) => action.edit?.changes?.[URI]?.[0]?.newText,
      ),
    ).toEqual([
      '    Direction.Down => {},\n',
      '    false => {},\n',
      '    AnnotationTarget.FunctionDeclaration => {},\n',
    ])
  }, 15_000)

  it('offers relative module import quick fixes', async () => {
    const directory = fs.mkdtempSync(
      path.join(os.tmpdir(), 'tsp-lsp-module-quick-fixes-'),
    )
    const modelsPath = path.join(directory, 'models.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const mainUri = url.pathToFileURL(mainPath).href
    const text = [
      'import { Plain, runtimeValu } from "./models"',
      'import type { calculate } from "./models"',
      '',
    ].join('\n')
    fs.writeFileSync(
      modelsPath,
      [
        'export interface Plain {}',
        'export const runtimeValue = 1',
        'export function calculate(): Int { return 1 }',
        '',
      ].join('\n'),
    )
    fs.writeFileSync(mainPath, text)

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: url.pathToFileURL(directory).href,
          capabilities: {},
          workspaceFolders: [{
            uri: url.pathToFileURL(directory).href,
            name: 'quick-fixes',
          }],
        }),
        notification('initialized', {}),
        notification('textDocument/didOpen', {
          textDocument: {
            uri: mainUri,
            version: 1,
            languageId: 'tsp',
            text,
          },
        }),
        request(2, 'textDocument/codeAction', {
          textDocument: { uri: mainUri },
          range: {
            start: { line: 0, character: 0 },
            end: { line: 2, character: 0 },
          },
          context: {
            diagnostics: [
              {
                range: rangeOf(text, 'Plain'),
                severity: 1,
                source: 'tsp',
                code: 'module-export-kind',
                message:
                  '`Plain` from `models.tsp` is not exported as a value export for import `Plain`',
              },
              {
                range: rangeOf(text, 'runtimeValu'),
                severity: 1,
                source: 'tsp',
                code: 'module-export-missing',
                message:
                  'module `models.tsp` does not export `runtimeValu` for import `runtimeValu`',
              },
              {
                range: rangeOf(text, 'calculate'),
                severity: 1,
                source: 'tsp',
                code: 'module-export-kind',
                message:
                  '`calculate` from `models.tsp` is not exported as a type export for import `calculate`',
              },
            ],
          },
        }),
        request(3, 'shutdown'),
        notification('exit', {}),
      ])

      const actions = output.find(message => message.id === 2)?.result ?? []
      expect(actions).toHaveLength(3)
      expect(actions[0]?.title).toBe('Add `type` to import')
      expect(actions[0]?.edit?.changes?.[mainUri]?.[0]).toEqual({
        range: {
          start: positionOf(text, 'Plain'),
          end: positionOf(text, 'Plain'),
        },
        newText: 'type ',
      })
      expect(actions[1]?.title).toBe('Replace with `runtimeValue`')
      expect(actions[1]?.edit?.changes?.[mainUri]?.[0]).toEqual({
        range: rangeOf(text, 'runtimeValu'),
        newText: 'runtimeValue',
      })
      expect(actions[2]?.title).toBe('Remove `type` from import')
      expect(actions[2]?.edit?.changes?.[mainUri]?.[0]).toEqual({
        range: {
          start: positionOf(text, 'type { calculate }'),
          end: positionOf(text, '{ calculate }'),
        },
        newText: '',
      })
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('links and defines literal dynamic imports without opening targets', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-dynamic-'))
    const modulePath = path.join(directory, 'module.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const mainUri = url.pathToFileURL(mainPath).href
    const moduleUri = url.pathToFileURL(modulePath).href
    const text = [
      'const loaded = import("./module")',
      'type Loaded = typeof import("./module")',
      'const missing = import("./missing")',
      'const invalid = import(name)',
      '',
    ].join('\n')
    fs.writeFileSync(modulePath, 'export const value = 1\n')
    fs.writeFileSync(mainPath, text)

    try {
      const output = await runDiagnosticSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        notification('textDocument/didOpen', {
          textDocument: {
            uri: mainUri,
            version: 1,
            languageId: 'tsp',
            text,
          },
        }),
        request(2, 'textDocument/documentLink', {
          textDocument: { uri: mainUri },
        }),
        request(3, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(text, './module'),
        }),
        request(4, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(text, './module', 1),
        }),
        request(5, 'shutdown'),
        notification('exit', {}),
      ])

      const links = output.find(message => message.id === 2)?.result ?? []
      expect(links).toHaveLength(3)
      expect(links.map((link: any) => link.target)).toEqual([
        moduleUri,
        moduleUri,
        undefined,
      ])
      expect(links[0]?.tooltip).toBe('Dynamic module reference')
      expect(links[1]?.tooltip).toBe('Type-only module reference')
      expect(links[2]?.tooltip).toBe('Dynamic module reference')
      expect(links.map((link: any) => link.range.start)).toEqual([
        positionOf(text, './module'),
        positionOf(text, './module', 1),
        positionOf(text, './missing'),
      ])

      for (const id of [3, 4]) {
        const definition = output.find(message => message.id === id)?.result
        expect(definition?.uri).toBe(moduleUri)
        expect(definition?.range?.start).toEqual({
          line: 0,
          character: 0,
        })
      }

      const diagnostics = output
        .filter(message =>
          message.method === 'textDocument/publishDiagnostics'
          && message.params?.uri === mainUri,
        )
        .flatMap(message => message.params?.diagnostics ?? [])
      expect(
        diagnostics.some(
          (diagnostic: any) => diagnostic.code === 'module-not-found',
        ),
      ).toBe(true)
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('rechecks project diagnostics after watched files change', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-watch-'))
    const modulePath = path.join(directory, 'module.tsp')
    const moduleUri = url.pathToFileURL(modulePath).href
    const mainPath = path.join(directory, 'main.tsp')
    const mainUri = url.pathToFileURL(mainPath).href
    const text = [
      'import { value } from "./module"',
      'const result: Int = value',
      '',
    ].join('\n')
    const invalid = '/* 🌲 */ export const value = {}\n'
    fs.writeFileSync(mainPath, text)

    try {
      const output = await runDiagnosticPhases([
        {
          messages: [
            request(1, 'initialize', {
              processId: null,
              rootUri: url.pathToFileURL(directory).href,
              capabilities: {},
              workspaceFolders: [{
                uri: url.pathToFileURL(directory).href,
                name: 'fixture',
              }],
            }),
            notification('initialized', {}),
            notification('textDocument/didOpen', {
              textDocument: {
                uri: mainUri,
                version: 1,
                languageId: 'tsp',
                text,
              },
            }),
            request(2, 'textDocument/documentLink', {
              textDocument: { uri: mainUri },
            }),
          ],
          after() {
            fs.writeFileSync(
              modulePath,
              'export const value: Int = 1\n',
            )
          },
        },
        {
          messages: [
            notification('workspace/didChangeWatchedFiles', {
              changes: [{ uri: moduleUri, type: 1 }],
            }),
            request(3, 'textDocument/documentLink', {
              textDocument: { uri: mainUri },
            }),
          ],
          after() {
            fs.writeFileSync(modulePath, invalid)
          },
        },
        {
          messages: [
            notification('workspace/didChangeWatchedFiles', {
              changes: [{ uri: moduleUri, type: 2 }],
            }),
            request(4, 'textDocument/documentLink', {
              textDocument: { uri: mainUri },
            }),
          ],
          after() {
            fs.writeFileSync(modulePath, 'export const value = 2\n')
          },
        },
        {
          messages: [
            notification('workspace/didChangeWatchedFiles', {
              changes: [{ uri: moduleUri, type: 2 }],
            }),
            request(7, 'textDocument/documentLink', {
              textDocument: { uri: mainUri },
            }),
          ],
          after() {
            fs.rmSync(modulePath)
          },
        },
        {
          messages: [
            notification('workspace/didChangeWatchedFiles', {
              changes: [{ uri: moduleUri, type: 3 }],
            }),
            request(5, 'textDocument/documentLink', {
              textDocument: { uri: mainUri },
            }),
          ],
        },
        {
          messages: [
            request(6, 'shutdown'),
            notification('exit', {}),
          ],
        },
      ])

      const published = output
        .filter(message =>
          message.method === 'textDocument/publishDiagnostics'
          && message.params?.uri === mainUri,
        )
        .map(message =>
          (message.params?.diagnostics ?? []).map(
            (diagnostic: any) => diagnostic.code,
          ),
        )
      expect(published[0]).toContain('module-not-found')
      expect(published[1]).toEqual([])
      expect(published[2]).toEqual([])
      expect(published[3]).toEqual([])
      expect(published.at(-1)).toContain('module-not-found')
      const dependency = output
        .filter(message =>
          message.method === 'textDocument/publishDiagnostics'
          && message.params?.uri === moduleUri,
        )
        .map(message => message.params?.diagnostics)
      const brace = invalid.indexOf('{')
      expect(dependency).toEqual([
        [expect.objectContaining({
          code: 'parse-error',
          message: 'expected an expression, found `{`',
          range: {
            start: { line: 0, character: brace },
            end: { line: 0, character: brace + 1 },
          },
        })],
        [],
      ])
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('provides signature help for unfinished calls', async () => {
    const text = [
      'function greet(name: String, times?: Int): void {}',
      'greet(',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/signatureHelp', {
        textDocument: { uri: URI },
        position: { line: 1, character: 6 },
      }),
      request(3, 'shutdown'),
      notification('exit', {}),
    ])

    const initialize = output.find(message => message.id === 1)
    expect(
      initialize?.result?.capabilities?.signatureHelpProvider
        ?.triggerCharacters,
    ).toEqual(['(', ','])

    const signature = output.find(message => message.id === 2)
    expect(signature?.result?.activeSignature).toBe(0)
    expect(signature?.result?.activeParameter).toBe(0)
    expect(signature?.result?.signatures?.[0]?.label).toContain(
      'greet(name: String',
    )
  }, 15_000)

  it('selects the overload that accepts the active parameter', async () => {
    const text = [
      'function format(value: String): String { return value }',
      'function format(value: String, width: Int): String { return value }',
      'format("x", ',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/signatureHelp', {
        textDocument: { uri: URI },
        position: { line: 2, character: 'format("x", '.length },
      }),
      request(3, 'shutdown'),
      notification('exit', {}),
    ])

    const signature = output.find(message => message.id === 2)
    expect(signature?.result?.signatures).toHaveLength(2)
    expect(signature?.result?.activeSignature).toBe(1)
    expect(signature?.result?.activeParameter).toBe(1)
  }, 15_000)

  it('publishes interface contract diagnostics', async () => {
    const text = [
      'interface Entity { id: Int }',
      'class User implements Entity {}',
      '',
    ].join('\n')
    const output = await runDiagnosticSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'shutdown'),
      notification('exit', {}),
    ])

    const diagnostics = output.find(
      message =>
        message.method === 'textDocument/publishDiagnostics',
    )
    expect(
      diagnostics?.params?.diagnostics?.[0]?.code,
    ).toBe('implements-member-missing')
  }, 15_000)

  it('publishes access-control and exhaustiveness diagnostics', async () => {
    const text = [
      'class Vault {',
      '  private secret: Int = 1',
      '}',
      'const vault = new Vault()',
      'vault.secret',
      'enum Direction { Up, Down }',
      'function pick(direction: Direction): Int {',
      '  return match (direction) { Direction.Up => 1 }',
      '}',
      '',
    ].join('\n')
    const output = await runDiagnosticSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'shutdown'),
      notification('exit', {}),
    ])

    const diagnostics = output.find(
      message =>
        message.method === 'textDocument/publishDiagnostics',
    )
    const codes = diagnostics?.params?.diagnostics?.map(
      (diagnostic: { code?: string }) => diagnostic.code,
    )
    expect(codes).toContain('private-member-access')
    expect(codes).toContain('non-exhaustive-match')
  }, 15_000)

  it('resolves qualified namespace members with export visibility', async () => {
    const text = [
      'namespace Models {',
      '  export class User {',
      '    name: String;',
      '  }',
      '  class Hidden {}',
      '}',
      'namespace Models {',
      '  export const version = 1;',
      '  export namespace Nested {',
      '    export class Setting {}',
      '  }',
      '}',
      'namespace Models.Admin {',
      '  export class Role {}',
      '}',
      'const user: Models.User = new Models.User();',
      'const role: Models.Admin.Role = new Models.Admin.Role();',
      'type Missing = Models.Hidden;',
      'type NestedConfiguration = Models.Nested.Setting;',
      '',
    ].join('\n')
    const userStart = positionOf(text, 'Models.User')
    const userPosition = {
      line: userStart.line,
      character: userStart.character + 'Models.'.length,
    }
    const hiddenStart = positionOf(text, 'Models.Hidden')
    const hiddenPosition = {
      line: hiddenStart.line,
      character: hiddenStart.character + 'Models.'.length,
    }
    const roleStart = positionOf(text, 'Models.Admin.Role')
    const rolePosition = {
      line: roleStart.line,
      character: roleStart.character + 'Models.Admin.'.length,
    }
    const nestedStart = positionOf(text, 'Models.Nested.Setting')
    const nestedPosition = {
      line: nestedStart.line,
      character: nestedStart.character + 'Models.Nested.'.length,
    }

    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/completion', {
        textDocument: { uri: URI },
        position: userPosition,
      }),
      request(3, 'textDocument/definition', {
        textDocument: { uri: URI },
        position: userPosition,
      }),
      request(4, 'textDocument/definition', {
        textDocument: { uri: URI },
        position: hiddenPosition,
      }),
      request(5, 'textDocument/completion', {
        textDocument: { uri: URI },
        position: rolePosition,
      }),
      request(6, 'textDocument/definition', {
        textDocument: { uri: URI },
        position: nestedPosition,
      }),
      request(7, 'shutdown'),
      notification('exit', {}),
    ])

    const labels = output
      .find(message => message.id === 2)
      ?.result
      ?.items
      ?.map((item: { label: string }) => item.label)
    expect(labels).toContain('User')
    expect(labels).toContain('version')
    expect(labels).toContain('Admin')
    expect(labels).toContain('Nested')
    expect(labels).not.toContain('Hidden')

    const definition = output.find(message => message.id === 3)
    expect(definition?.result?.range?.start).toEqual({
      line: 1,
      character: 15,
    })

    expect(output.find(message => message.id === 4)?.result).toBeNull()

    const roleLabels = output
      .find(message => message.id === 5)
      ?.result
      ?.items
      ?.map((item: { label: string }) => item.label)
    expect(roleLabels).toContain('Role')

    const nested = output.find(message => message.id === 6)
    expect(nested?.result?.range?.start).toEqual({
      line: 9,
      character: 17,
    })
  }, 15_000)

  it('defines precise standard enum members and export identities', () => {
    const enumExports = [
      ['std/operator', 'Ordering', [0, 0]],
      ['std', 'AnnotationTarget', [0, 0]],
      ['std', 'EvaluationTarget', [0, 0]],
      ['std', 'PlatformTarget', [0, 0]],
      ['std', 'ArchitectureTarget', [0, 0]],
      ['std/collections', 'IteratorResult', [1, 2]],
    ] as const

    for (const [specifier, name, typeParameters] of enumExports) {
      const exportInfo = stdExport(specifier, name)
      expect(exportInfo).toBeDefined()
      expect(exportInfo?.kind).toBe('type-and-value')
      expect(exportInfo?.typeParameters).toEqual(typeParameters)
      expect(exportInfo?.enumMembers?.length).toBeGreaterThan(0)
      expect(stdExportHasValue(exportInfo!)).toBe(true)
      expect(stdExportHasType(exportInfo!)).toBe(true)
      expect(stdExportHasValue(specifier, name)).toBe(true)
      expect(stdExportHasType(specifier, name)).toBe(true)
    }

    const typeAliasExports = [
      ['std/types', 'Optional', [1, 1]],
      ['std/types', 'Nullable', [1, 1]],
      ['std/types', 'Nullish', [1, 1]],
      ['std/types', 'Awaitable', [1, 2]],
    ] as const

    for (const [specifier, name, typeParameters] of typeAliasExports) {
      const exportInfo = stdExport(specifier, name)
      expect(exportInfo).toBeDefined()
      expect(exportInfo?.kind).toBe('type-and-value')
      expect(exportInfo?.typeParameters).toEqual(typeParameters)
      expect(exportInfo?.enumMembers).toBeUndefined()
      expect(stdExportHasValue(exportInfo!)).toBe(true)
      expect(stdExportHasType(exportInfo!)).toBe(true)
    }

    expect(stdExport('std', 'Awaitable')).toBeUndefined()
    expect(stdExport('std/types', 'Awaitable')).toBeDefined()
    expect(stdExport('std', 'Optional')).toBeUndefined()
    expect(stdExport('std', 'Union')).toBeUndefined()
    expect(stdExport('std', 'Intersection')).toBeUndefined()
    expect(stdExport('std/async', 'Union')).toBeUndefined()
    expect(stdExport('std/async', 'IteratorResult')).toBeUndefined()

    expect(stdExport('std', 'Ordering')).toBeUndefined()
    expect(stdEnumMembers('std/operator', 'Ordering')).toEqual([
      { name: 'Less', kind: 'constant', value: 0 },
      { name: 'Equal', kind: 'constant', value: 1 },
      { name: 'Greater', kind: 'constant', value: 2 },
      { name: 'Unordered', kind: 'constant', value: 3 },
    ])
    expect(stdEnumMembers('std', 'AnnotationTarget')).toEqual([
      { name: 'ClassDeclaration', kind: 'constant', value: 0 },
      { name: 'ClassMethodDeclaration', kind: 'constant', value: 1 },
      { name: 'ClassMethodParameterDeclaration', kind: 'constant', value: 2 },
      { name: 'ClassGetterDeclaration', kind: 'constant', value: 3 },
      { name: 'ClassSetterDeclaration', kind: 'constant', value: 4 },
      { name: 'ClassFieldDeclaration', kind: 'constant', value: 5 },
      { name: 'InterfaceDeclaration', kind: 'constant', value: 6 },
      { name: 'InterfaceMethodDeclaration', kind: 'constant', value: 7 },
      { name: 'InterfaceMethodParameterDeclaration', kind: 'constant', value: 8 },
      { name: 'InterfaceGetterDeclaration', kind: 'constant', value: 9 },
      { name: 'InterfaceSetterDeclaration', kind: 'constant', value: 10 },
      { name: 'InterfaceFieldDeclaration', kind: 'constant', value: 11 },
      { name: 'EnumDeclaration', kind: 'constant', value: 12 },
      { name: 'FunctionDeclaration', kind: 'constant', value: 13 },
      { name: 'FunctionParameterDeclaration', kind: 'constant', value: 14 },
    ])
    expect(stdEnumMembers('std', 'EvaluationTarget')).toEqual([
      { name: 'CompileTime', kind: 'constant', value: 0 },
      { name: 'Runtime', kind: 'constant', value: 1 },
    ])
    expect(stdEnumMembers('std', 'PlatformTarget')).toEqual([
      { name: 'Windows', kind: 'constant', value: 0 },
      { name: 'MacOS', kind: 'constant', value: 1 },
      { name: 'Linux', kind: 'constant', value: 2 },
      { name: 'Android', kind: 'constant', value: 3 },
      { name: 'IOS', kind: 'constant', value: 4 },
      { name: 'HarmonyOS', kind: 'constant', value: 5 },
      { name: 'OpenHarmony', kind: 'constant', value: 6 },
      { name: 'FreeBSD', kind: 'constant', value: 7 },
    ])
    expect(stdEnumMembers('std', 'ArchitectureTarget')).toEqual([
      { name: 'X64', kind: 'constant', value: 0 },
      { name: 'ARM64', kind: 'constant', value: 1 },
      { name: 'X86', kind: 'constant', value: 2 },
      { name: 'ARM', kind: 'constant', value: 3 },
      { name: 'RISCV64', kind: 'constant', value: 4 },
      { name: 'WASM32', kind: 'constant', value: 5 },
      { name: 'WASM64', kind: 'constant', value: 6 },
    ])
    expect(stdEnumMembers('std/types', 'Awaitable')).toBeUndefined()
    expect(stdEnumMembers('std', 'Union')).toBeUndefined()
    expect(stdEnumMembers('std', 'Intersection')).toBeUndefined()
    expect(stdEnumMembers('std/collections', 'IteratorResult')).toEqual([
      {
        name: 'Yield',
        kind: 'tagged',
        fields: [{ name: 'value', typeName: 'T' }],
      },
      {
        name: 'Done',
        kind: 'tagged',
        fields: [{ name: 'value', typeName: 'R' }],
      },
    ])

    expect(stdHasEnumMember('std/operator', 'Ordering', 'Less')).toBe(true)
    expect(stdHasEnumMember('std/operator', 'Ordering', 'Ascending')).toBe(false)
    expect(stdEnumMember('std/operator', 'Ordering', 'Ascending')).toBeUndefined()
    expect(stdEnumMembers('std/types', 'Optional')).toBeUndefined()

    expect(stdExportHasValue('std/types', 'Optional')).toBe(true)
    expect(stdExportHasType('std/types', 'Optional')).toBe(true)
    expect(stdExportHasValue('std/async', 'setTimeout')).toBe(true)
    expect(stdExportHasType('std/async', 'setTimeout')).toBe(false)
    expect(stdExportHasValue('std', 'Missing')).toBeUndefined()
    expect(stdExportHasType('std', 'Missing')).toBeUndefined()
  })

  it('mirrors the Rust std/ast table and std/async arity', () => {
    const rustAstSource = fs.readFileSync(
      path.resolve(
        __dirname,
        '../../../crates/tsp-core/src/stdlib/ast.rs',
      ),
      'utf8',
    )
    const rustCanonicalAstSource = fs.readFileSync(
      path.resolve(
        __dirname,
        '../../../crates/tsp-core/src/ast.rs',
      ),
      'utf8',
    )
    const astModule = stdModule('std/ast')
    expect(astModule).toBeDefined()
    expect(
      astModule?.exports.map(exportInfo => ({
        name: exportInfo.name,
        kind: exportInfo.kind,
      })),
    ).toEqual(rustAstExports(rustAstSource, rustCanonicalAstSource))

    expect(stdExport('std', 'Transparent')).toBeUndefined()
    expect(stdExport('std/ast', 'Transparent')).toBeUndefined()
    expect(stdExport('std', 'Platform')).toMatchObject({
      kind: 'builtin-macro',
    })
    expect(stdExportHasValue('std', 'Platform')).toBe(true)
    expect(stdExportHasType('std', 'Platform')).toBe(false)

    for (const name of ['Awaited', 'AwaitedError'] as const) {
      expect(stdExport('std/types', name)).toMatchObject({
        name,
        kind: 'type',
        typeParameters: [1, 1],
      })
      expect(stdExportHasType('std/types', name)).toBe(true)
      expect(stdExportHasValue('std/types', name)).toBe(false)
    }
  })

  it('keeps enum member metadata aligned with the Rust table', () => {
    const rustSource = fs.readFileSync(
      path.resolve(
        __dirname,
        '../../../crates/tsp-core/src/stdlib.rs',
      ),
      'utf8',
    )
    const enumTables = [
      ['std/operator', 'Ordering', 'ORDERING_MEMBERS'],
      ['std', 'AnnotationTarget', 'ANNOTATION_TARGET_MEMBERS'],
      ['std', 'EvaluationTarget', 'EVALUATION_TARGET_MEMBERS'],
      ['std', 'PlatformTarget', 'PLATFORM_TARGET_MEMBERS'],
      ['std', 'ArchitectureTarget', 'ARCHITECTURE_TARGET_MEMBERS'],
      [
        'std/async',
        'PromiseSettledResult',
        'PROMISE_SETTLED_RESULT_MEMBERS',
      ],
      ['std/collections', 'IteratorResult', 'ITERATOR_RESULT_MEMBERS'],
    ] as const

    for (const [specifier, name, tableName] of enumTables) {
      expect(nodeEnumMembers(specifier, name)).toEqual(
        rustEnumMembers(rustSource, tableName),
      )
    }
  })

  it('completes standard library exports, modules, and boundaries', async () => {
    const moduleCases = [
      {
        specifier: 'std',
        expected: {
          label: 'Int',
          kind: 7,
          detail: 'type and value export from "std"',
        },
        absent: ['Array', 'Promise'],
      },
      {
        specifier: 'std/collections',
        expected: {
          label: 'Array',
          kind: 7,
          detail: 'type and value export from "std/collections"',
        },
        absent: ['Error', 'Promise'],
      },
      {
        specifier: 'std/async',
        expected: {
          label: 'Promise',
          kind: 7,
          detail: 'type and value export from "std/async"',
        },
        absent: ['Array', 'Math'],
      },
      {
        specifier: 'std/binary',
        expected: {
          label: 'Uint8Array',
          kind: 7,
          detail: 'type and value export from "std/binary"',
        },
        absent: ['Math', 'TypeNode'],
      },
      {
        specifier: 'std/utils',
        expected: {
          label: 'Math',
          kind: 9,
          detail: 'namespace export from "std/utils"',
        },
        absent: ['Promise', 'Array'],
      },
      {
        specifier: 'std/ast',
        typeOnly: true,
        expected: {
          label: 'TypeNode',
          kind: 8,
          detail: 'type export from "std/ast"',
        },
        absent: ['Array', 'Promise'],
      },
    ]
    const messages: JsonRpcMessage[] = [
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
    ]

    for (const [index, testCase] of moduleCases.entries()) {
      const text = `import ${'typeOnly' in testCase ? 'type ' : ''}{  } from "${testCase.specifier}";\n`
      messages.push(
        notification('textDocument/didOpen', {
          textDocument: {
            uri: `file:///std-module-${index}.tsp`,
            version: 1,
            languageId: 'tsp',
            text,
          },
        }),
        request(100 + index, 'textDocument/completion', {
          textDocument: { uri: `file:///std-module-${index}.tsp` },
          position: { line: 0, character: text.indexOf('{') + 2 },
        }),
      )
    }

    const namespaceText = [
      'import * as Std from "std/collections";',
      'Std.',
      '',
    ].join('\n')
    const namespaceUri = 'file:///std-namespace.tsp'
    messages.push(
      notification('textDocument/didOpen', {
        textDocument: {
          uri: namespaceUri,
          version: 1,
          languageId: 'tsp',
          text: namespaceText,
        },
      }),
      request(200, 'textDocument/completion', {
        textDocument: { uri: namespaceUri },
        position: { line: 1, character: 'Std.'.length },
      }),
    )

    const unknownText = 'import {  } from "std/unknown";\n'
    const unknownUri = 'file:///std-unknown.tsp'
    messages.push(
      notification('textDocument/didOpen', {
        textDocument: {
          uri: unknownUri,
          version: 1,
          languageId: 'tsp',
          text: unknownText,
        },
      }),
      request(201, 'textDocument/completion', {
        textDocument: { uri: unknownUri },
        position: { line: 0, character: 'import { '.length },
      }),
    )

    const moduleText = 'import {  } from "std";\n'
    const moduleUri = 'file:///std-module-specifier.tsp'
    const moduleString = positionOf(moduleText, '"std"')
    messages.push(
      notification('textDocument/didOpen', {
        textDocument: {
          uri: moduleUri,
          version: 1,
          languageId: 'tsp',
          text: moduleText,
        },
      }),
      request(202, 'textDocument/completion', {
        textDocument: { uri: moduleUri },
        position: {
          line: moduleString.line,
          character: moduleString.character + '"std'.length,
        },
      }),
    )

    const preludeUri = 'file:///std-prelude.tsp'
    messages.push(
      notification('textDocument/didOpen', {
        textDocument: {
          uri: preludeUri,
          version: 1,
          languageId: 'tsp',
          text: '',
        },
      }),
      request(203, 'textDocument/completion', {
        textDocument: { uri: preludeUri },
        position: { line: 0, character: 0 },
      }),
      request(999, 'shutdown'),
      notification('exit', {}),
    )

    const output = await runSession(messages)

    for (const [index, testCase] of moduleCases.entries()) {
      const items = completionItems(output, 100 + index)
      const labels = items.map((item: { label: string }) => item.label)
      const expected = items.find(
        (item: { label: string }) => item.label === testCase.expected.label,
      )
      expect(expected).toBeDefined()
      expect(expected.kind).toBe(testCase.expected.kind)
      expect(expected.detail).toContain(testCase.expected.detail)
      for (const absent of testCase.absent) {
        expect(labels).not.toContain(absent)
      }
    }

    const namespaceItems = completionItems(output, 200)
    const namespaceArray = namespaceItems.find(
      (item: { label: string }) => item.label === 'Array',
    )
    const namespaceReadonlyArray = namespaceItems.find(
      (item: { label: string }) => item.label === 'ReadonlyArray',
    )
    expect(namespaceArray?.kind).toBe(7)
    expect(namespaceReadonlyArray?.kind).toBe(8)
    expect(
      namespaceItems.map((item: { label: string }) => item.label),
    ).not.toContain('Promise')

    expect(completionItems(output, 201)).toEqual([])

    const moduleItems = completionItems(output, 202)
    expect(
      moduleItems.map((item: { label: string }) => item.label),
    ).toEqual([
      'std',
      'std/ast',
      'std/async',
      'std/binary',
      'std/collections',
      'std/operator',
      'std/process',
      'std/types',
      'std/utils',
    ])
    const collectionsModule = moduleItems.find(
      (item: { label: string }) => item.label === 'std/collections',
    )
    expect(collectionsModule?.kind).toBe(9)
    expect(collectionsModule?.detail).toContain('standard library module')
    expect(collectionsModule?.textEdit?.newText).toBe('std/collections')

    const preludeItems = completionItems(output, 203)
    expect(preludeItems).toContainEqual(expect.objectContaining({ label: 'function', kind: 14, documentation: expect.objectContaining({ kind: 'markdown' }) }))
    expect(
      preludeItems.filter(item => item.kind !== 14).map(item => item.label),
    ).toEqual([
      'Boolean',
      'Float',
      'Int',
      'Object',
      'RegExp',
      'String',
    ])
  }, 15_000)

  it('filters standard library completions by inline type modifiers', async () => {
    const cases = [
      {
        text: 'import { type  } from "std/async";\n',
        position: afterText('import { type  } from "std/async";\n', 'type '),
        present: ['Promise', 'PromiseResolve'],
        absent: ['setTimeout', 'Awaited'],
      },
      {
        text: 'import { type Promise,  } from "std/async";\n',
        position: afterText('import { type Promise,  } from "std/async";\n', ','),
        present: ['Promise', 'setTimeout'],
        absent: ['Awaited'],
      },
      {
        text: 'import { setTimeout, type  } from "std/async";\n',
        position: afterText('import { setTimeout, type  } from "std/async";\n', 'type '),
        present: ['Promise', 'PromiseResolve'],
        absent: ['setTimeout', 'Awaited'],
      },
      {
        text: 'export { type  } from "std/ast";\n',
        position: afterText('export { type  } from "std/ast";\n', 'type '),
        present: ['TypeNode'],
        absent: ['useMacroContext'],
      },
      {
        text: 'import {  } from "std/ast";\n',
        position: afterText('import {  } from "std/ast";\n', '{ '),
        present: ['useMacroContext'],
        absent: ['TypeNode'],
      },
    ]
    const messages: JsonRpcMessage[] = [
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
    ]
    for (const [index, testCase] of cases.entries()) {
      const uri = `file:///std-inline-type-${index}.tsp`
      messages.push(
        notification('textDocument/didOpen', {
          textDocument: {
            uri,
            version: 1,
            languageId: 'tsp',
            text: testCase.text,
          },
        }),
        request(100 + index, 'textDocument/completion', {
          textDocument: { uri },
          position: testCase.position,
        }),
      )
    }
    messages.push(request(999, 'shutdown'), notification('exit', {}))

    const output = await runSession(messages)
    for (const [index, testCase] of cases.entries()) {
      const labels = completionItems(output, 100 + index).map(
        item => item.label,
      )
      for (const label of testCase.present) {
        expect(labels).toContain(label)
      }
      for (const label of testCase.absent) {
        expect(labels).not.toContain(label)
      }
    }
  }, 15_000)

  it('surfaces std/process Console members for completion, hover, and definitions', async () => {
    const source = [
      'import { Console } from "std/process"',
      'Console.log("hi")',
      '',
    ].join('\n')
    const uri = 'file:///std-process.tsp'
    const importUri = 'file:///std-process-import.tsp'
    const importSource = 'import {  } from "std/process"'
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      ...openDocuments([
        [uri, source],
        [importUri, importSource],
      ]),
      request(2, 'textDocument/completion', {
        textDocument: { uri },
        position: afterText(source, 'Console.'),
      }),
      request(3, 'textDocument/hover', {
        textDocument: { uri },
        position: positionOf(source, 'Console', 1),
      }),
      request(4, 'textDocument/definition', {
        textDocument: { uri },
        position: positionOf(source, 'log'),
      }),
      request(5, 'textDocument/hover', {
        textDocument: { uri },
        position: positionOf(source, 'log'),
      }),
      request(6, 'textDocument/completion', {
        textDocument: { uri: importUri },
        position: afterText(importSource, 'import { '),
      }),
      request(7, 'shutdown'),
      notification('exit', {}),
    ])

    const labels = completionItems(output, 2).map(
      (item: { label: string }) => item.label,
    )
    expect(labels).toContain('log')
    const namespaceHover = hoverValue(output, 3)
    expect(namespaceHover).toContain('Standard output')
    expect(namespaceHover).toContain('namespace Console')
    const memberHover = hoverValue(output, 5)
    expect(memberHover).toContain('log(message: String): void')
    expect(memberHover).toContain('Writes one line of text to standard output.')
    expect(memberHover).toContain('function Console.log(message: String): void')
    const consoleExport = completionItems(output, 6).find(
      (item: { label: string }) => item.label === 'Console',
    )
    expect(consoleExport?.kind).toBe(9)
    expect(consoleExport?.detail).toContain('namespace export')

    const processPath = path.resolve(__dirname, '../../../stdlib/std/process.d.tsp')
    const processSource = fs.readFileSync(processPath, 'utf8')
    expect(output.find(message => message.id === 4)?.result).toEqual({
      uri: url.pathToFileURL(processPath).href,
      range: rangeOf(processSource, 'log', 1),
    })
  }, 15_000)

  it('completes dynamic imports and export-from specifiers', async () => {
    const dynamicText = 'const loaded = import("std/a");\n'
    const exportText = 'export type {  } from "std/ast";\n'
    const dynamicUri = 'file:///dynamic-import-completion.tsp'
    const exportUri = 'file:///export-from-completion.tsp'
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      ...openDocuments([
        [dynamicUri, dynamicText],
        [exportUri, exportText],
      ]),
      request(2, 'textDocument/completion', {
        textDocument: { uri: dynamicUri },
        position: {
          line: 0,
          character: dynamicText.indexOf('std/a') + 'std/a'.length,
        },
      }),
      request(3, 'textDocument/completion', {
        textDocument: { uri: exportUri },
        position: {
          line: 0,
          character: 'export type { '.length,
        },
      }),
      request(4, 'shutdown'),
      notification('exit', {}),
    ])

    const modules = completionItems(output, 2)
    expect(modules.map(item => item.label)).toEqual([
      'std/ast',
      'std/async',
    ])
    expect(
      modules.every(item => item.kind === 9),
    ).toBe(true)
    expect(
      modules.find(item => item.label === 'std/ast')?.textEdit?.newText,
    ).toBe('std/ast')

    const exports = completionItems(output, 3)
    const typeNode = exports.find(item => item.label === 'TypeNode')
    expect(typeNode).toMatchObject({
      kind: 8,
    })
    expect(typeNode?.detail).toContain('type export from "std/ast"')
    expect(exports.map(item => item.label)).not.toContain('Array')
  }, 15_000)

  it('hovers standard library imports and namespace members', async () => {
    const text = [
      'import { Array } from "std/collections";',
      'import * as Std from "std/ast";',
      'Std.TypeNode;',
      '',
    ].join('\n')
    const moduleString = positionOf(text, '"std/ast"')
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: positionOf(text, 'Array'),
      }),
      request(3, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: positionOf(text, 'Std'),
      }),
      request(4, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: positionOf(text, 'TypeNode'),
      }),
      request(5, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: {
          line: moduleString.line,
          character: moduleString.character + 2,
        },
      }),
      request(6, 'shutdown'),
      notification('exit', {}),
    ])

    const imported = hoverValue(output, 2)
    expect(imported).toContain('```tsp')
    expect(imported).toContain('Array')
    expect(imported).not.toContain('standard type and value export')

    const namespace = hoverValue(output, 3)
    expect(namespace).toContain('module "std/ast"')

    const member = hoverValue(output, 4)
    expect(member).toContain('interface TypeNode')

    expect(hoverValue(output, 5)).toContain('```tsp\nmodule "std/ast"\n```')
  }, 15_000)

  it('completes and hovers standard enum members', async () => {
    const text = [
      'import { Ordering } from "std/operator";',
      'import * as Std from "std/operator";',
      'const direct = Ordering.Le',
      'const qualified = Std.Ordering.Le',
      'const value = Ordering.Less;',
      '',
    ].join('\n')
    const textDocument = { uri: URI }
    const output = await runSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([[URI, text]]),
      request(2, 'textDocument/completion', {
        textDocument,
        position: afterText(text, 'direct = Ordering.Le'),
      }),
      request(3, 'textDocument/completion', {
        textDocument,
        position: afterText(text, 'Std.Ordering.Le'),
      }),
      request(4, 'textDocument/hover', {
        textDocument,
        position: positionOf(text, 'Less'),
      }),
      request(5, 'shutdown'),
      notification('exit', {}),
    ])

    expect(completionItems(output, 2).map(item => item.label)).toEqual([
      'Less',
    ])
    expect(completionItems(output, 3).map(item => item.label)).toEqual([
      'Less',
    ])
    const hover = hoverValue(output, 4)
    expect(hover).toContain('(enum member) Ordering.Less = 0')
  }, 15_000)

  it('exposes only value-bearing enum members in completions, definitions and workspace symbols', async () => {
    const text = [
      'import { Optional } from "std"',
      'import * as Core from "std"',
      'import * as Async from "std/async"',
      'import { IteratorResult } from "std/collections"',
      'import { Ordering } from "std/operator"',
      'type Scalar = Int | String',
      'enum Code { Ready = 1 }',
      'enum Reply { Ok(value: Int), Empty() }',
      'const a = Optional.Undefined',
      'const b = Core.Optional.T',
      'const c = Async.Awaitable.Promise',
      'const d = Scalar.Int',
      'const e = Code.Ready',
      'const f = Reply.Empty()',
      'const g = IteratorResult.Yield(1)',
      'const h = Ordering.Less',
    ].join('\n')
    const stdFile = (name: string) =>
      url.pathToFileURL(path.resolve(__dirname, '../../../stdlib/std', name)).href
    const cases = [
      ['Optional', 'Undefined', null],
      ['Core.Optional', 'T', null],
      ['Async.Awaitable', 'Promise', null],
      ['Scalar', 'Int', null],
      ['Code', 'Ready', URI],
      ['Reply', 'Empty', URI],
      ['IteratorResult', 'Yield', stdFile('collections.d.tsp')],
      ['Ordering', 'Less', stdFile('operator.d.tsp')],
    ] as const
    const textDocument = { uri: URI }
    const output = await runSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([[URI, text]]),
      request(2, 'workspace/symbol', { query: '' }),
      ...cases.flatMap(([owner, name], index) => {
        const position = afterText(text, `${owner}.${name[0]}`)
        const id = 3 + index * 3
        return [
          request(id, 'textDocument/completion', { textDocument, position }),
          request(id + 1, 'textDocument/definition', { textDocument, position }),
          request(id + 2, 'textDocument/hover', { textDocument, position }),
        ]
      }),
      request(100, 'shutdown'),
      notification('exit', {}),
    ])
    const symbols = output.find(message => message.id === 2)?.result
    expect(symbols).toEqual(expect.any(Array))
    for (const [index, [owner, name, definitionUri]] of cases.entries()) {
      const id = 3 + index * 3
      const expression = `${owner}.${name}`
      const items = output.find(message => message.id === id)?.result?.items
      const definition = output.find(message => message.id === id + 1)?.result
      const containerName = owner.split('.').at(-1)
      const symbol = expect.objectContaining({ name, kind: 22, containerName })
      if (definitionUri === null) {
        expect(items, expression).toEqual([])
        expect(definition, expression).toBeNull()
        expect(output.find(message => message.id === id + 2)?.result, expression).toBeNull()
        expect(symbols, expression).not.toContainEqual(symbol)
        continue
      }
      expect(items, expression).toContainEqual(expect.objectContaining({ label: name, kind: 20 }))
      expect(definition?.uri, expression).toBe(definitionUri)
      const source = definitionUri === URI ? text : fs.readFileSync(url.fileURLToPath(definitionUri), 'utf8')
      const { start, end } = definition.range
      expect(source.split('\n')[start.line]?.slice(start.character, end.character), expression).toBe(name)
      expect(hoverValue(output, id + 2), expression).toContain(name)
      expect(symbols, expression).toContainEqual(symbol)
    }
  }, 15_000)

  it('rejects reserved words in rename', async () => {
    const text = 'const value = 1;\nclass User {}\n'
    const valuePosition = positionOf(text, 'value')
    const classPosition = positionOf(text, 'class')
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/prepareRename', {
        textDocument: { uri: URI },
        position: valuePosition,
      }),
      request(3, 'textDocument/prepareRename', {
        textDocument: { uri: URI },
        position: {
          line: classPosition.line,
          character: classPosition.character + 1,
        },
      }),
      request(4, 'textDocument/rename', {
        textDocument: { uri: URI },
        position: valuePosition,
        newName: 'class',
      }),
      request(5, 'textDocument/rename', {
        textDocument: { uri: URI },
        position: valuePosition,
        newName: 'type',
      }),
      request(6, 'shutdown'),
      notification('exit', {}),
    ])

    expect(output.find(message => message.id === 2)?.result?.range?.start).toEqual(
      valuePosition,
    )
    expect(output.find(message => message.id === 3)?.result).toBeNull()

    const rejected = output.find(message => message.id === 4)
    expect(rejected?.error?.message).toContain('reserved')

    const contextual = output.find(message => message.id === 5)
    expect(contextual?.result?.changes?.[URI]).toHaveLength(1)
  }, 15_000)

  it('serves semantic tokens for declarations and references', async () => {
    const text = [
      'namespace Models {',
      '  export enum Kind { User = 0, Admin }',
      '  export type Id = Int',
      '  export interface Person<T> {',
      '    id: T',
      '    name: String',
      '  }',
      '  export class User implements Person<Id> {',
      '    id: Id = 1',
      '    name: String = "Zero"',
      '    rename(next: String): void {',
      '      this.name = next',
      '    }',
      '  }',
      '}',
      'function makeUser(id: Models.Id): Models.User {',
      '  return new Models.User()',
      '}',
      'const user = makeUser(1)',
      'const displayName = user.name',
      '',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/semanticTokens/full', {
        textDocument: { uri: URI },
      }),
      request(3, 'shutdown'),
      notification('exit', {}),
    ])

    const provider = output.find(
      message => message.id === 1,
    )?.result?.capabilities?.semanticTokensProvider
    expect(provider?.full).toBe(true)
    expect(provider?.range).toBe(true)
    expect(provider?.legend?.tokenTypes).toEqual(
      nativeSemanticTokenTypes(),
    )

    const tokens = decodedSemanticTokens(
      output,
      2,
      provider?.legend?.tokenTypes ?? [],
    )
    const tokenAt = (needle: string, occurrence = 0) => {
      const position = positionOf(text, needle, occurrence)
      return tokens.find(
        token =>
          token.line === position.line
          && token.character === position.character,
      )
    }

    expect(tokenAt('Models')).toMatchObject({
      line: 0,
      character: 10,
      length: 6,
      tokenType: 'namespace',
    })
    expect(tokenAt('Kind')).toMatchObject({
      line: 1,
      character: 14,
      length: 4,
      tokenType: 'enum',
    })
    expect(tokenAt('User')).toMatchObject({
      line: 1,
      character: 21,
      length: 4,
      tokenType: 'enumMember',
    })
    expect(tokenAt('Id')).toMatchObject({
      line: 2,
      character: 14,
      length: 2,
      tokenType: 'type',
    })
    expect(tokenAt('Person')).toMatchObject({
      line: 3,
      character: 19,
      length: 6,
      tokenType: 'interface',
    })
    expect(tokenAt('Person', 1)).toMatchObject({
      tokenType: 'interface',
    })
    expect(tokenAt('T')).toMatchObject({
      tokenType: 'typeParameter',
    })
    expect(tokenAt('T', 1)).toMatchObject({
      tokenType: 'typeParameter',
    })
    expect(tokenAt('name', 1)).toMatchObject({
      tokenType: 'property',
    })
    expect(tokenAt('User', 1)).toMatchObject({
      tokenType: 'class',
    })
    expect(tokenAt('rename')).toMatchObject({
      tokenType: 'method',
    })
    expect(tokenAt('next')).toMatchObject({
      tokenType: 'parameter',
    })
    expect(tokenAt('name', 4)).toMatchObject({
      tokenType: 'property',
    })
    expect(tokenAt('makeUser')).toMatchObject({
      tokenType: 'function',
    })
    expect(tokenAt('user')).toMatchObject({
      tokenType: 'variable',
    })
    expect(tokenAt('displayName')).toMatchObject({
      tokenType: 'variable',
    })
    expect(tokenAt('namespace')).toBeUndefined()
    expect(tokenAt('function')).toBeUndefined()
    expect(tokenAt('return')).toBeUndefined()
    expect(tokenAt('const')).toBeUndefined()

    for (let index = 1; index < tokens.length; index += 1) {
      const previous = tokens[index - 1]!
      const current = tokens[index]!
      expect(
        current.line > previous.line
        || (
          current.line === previous.line
          && current.character >= previous.character + previous.length
        ),
      ).toBe(true)
    }

    const expectedTokens = nativeSemanticTokens(
      text,
      'linux',
      'x64',
    ).map((token) => {
      const start = positionAtOffset(text, token.span.start)
      const end = positionAtOffset(text, token.span.end)
      return {
        line: start.line,
        character: start.character,
        length: end.character - start.character,
        tokenType: token.tokenType,
      }
    })
    expectedTokens.push(
      { ...positionOf(text, 'Int'), length: 'Int'.length, tokenType: 'class' },
      ...[0, 1, 2].map(occurrence => ({
        ...positionOf(text, 'String', occurrence),
        length: 'String'.length,
        tokenType: 'class',
      })),
    )
    expectedTokens.sort((left, right) => left.line - right.line || left.character - right.character)
    expect(
      tokens.map(({ line, character, length, tokenType }) => ({
        line,
        character,
        length,
        tokenType,
      })),
    ).toEqual(expectedTokens)
  }, 15_000)

  it('encodes semantic token columns in UTF-16 after emoji', async () => {
    const text = 'const note = "😀"; const value = 1;\nconst copy = value;\n'
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/semanticTokens/full', {
        textDocument: { uri: URI },
      }),
      request(3, 'shutdown'),
      notification('exit', {}),
    ])

    const tokenTypes = output.find(
      message => message.id === 1,
    )?.result?.capabilities?.semanticTokensProvider?.legend?.tokenTypes ?? []
    const tokens = decodedSemanticTokens(output, 2, tokenTypes)
    const valuePosition = positionOf(text, 'value')

    expect(valuePosition).toEqual({ line: 0, character: 25 })
    expect(tokens).toContainEqual({
      ...valuePosition,
      length: 5,
      tokenType: 'variable',
      tokenModifiers: 0,
    })
    expect(
      tokens.some(
        token => token.line === 0 && token.character === 24,
      ),
    ).toBe(false)
    expect(tokens).toContainEqual({
      line: 1,
      character: 13,
      length: 5,
      tokenType: 'variable',
      tokenModifiers: 0,
    })
  }, 15_000)

  it('classifies removed statement words as properties and methods when used as member names', async () => {
    const text = [
      'class Box {',
      '  switch: Int = 1;',
      '  delete(): Int { return this.switch }',
      '}',
      'const box = new Box();',
      'const selected = box.switch;',
      '',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/semanticTokens/full', {
        textDocument: { uri: URI },
      }),
      request(3, 'shutdown'),
      notification('exit', {}),
    ])

    const tokenTypes = output.find(
      message => message.id === 1,
    )?.result?.capabilities?.semanticTokensProvider?.legend?.tokenTypes ?? []
    const tokens = decodedSemanticTokens(output, 2, tokenTypes)
    const tokenAt = (needle: string, occurrence = 0) => {
      const position = positionOf(text, needle, occurrence)
      return tokens.find(
        token =>
          token.line === position.line
          && token.character === position.character,
      )
    }

    expect(tokenAt('switch', 0)).toMatchObject({
      tokenType: 'property',
    })
    expect(tokenAt('delete')).toMatchObject({
      tokenType: 'method',
    })
    expect(tokenAt('switch', 1)).toMatchObject({
      tokenType: 'property',
    })
    expect(tokenAt('switch', 2)).toMatchObject({
      tokenType: 'property',
    })
  }, 15_000)

  it('keeps semantic tokens available when parsing can recover', async () => {
    const output = await runSessionPhases([
      {
        messages: [
          request(1, 'initialize', {
            processId: null,
            rootUri: null,
            capabilities: {},
            workspaceFolders: null,
          }),
          notification('initialized', {}),
          notification('textDocument/didOpen', {
            textDocument: {
              uri: URI,
              version: 1,
              languageId: 'tsp',
              text: 'const value = 1;\n',
            },
          }),
          request(2, 'textDocument/semanticTokens/full', {
            textDocument: { uri: URI },
          }),
        ],
      },
      {
        messages: [
          notification('textDocument/didChange', {
            textDocument: {
              uri: URI,
              version: 2,
            },
            contentChanges: [
              {
                text: 'class Broken {\n',
              },
            ],
          }),
          request(3, 'textDocument/semanticTokens/full', {
            textDocument: { uri: URI },
          }),
          request(4, 'shutdown'),
          notification('exit', {}),
        ],
      },
    ])

    expect(
      output.find(message => message.id === 2)?.result?.data?.length,
    ).toBeGreaterThan(0)
    expect(
      output.find(message => message.id === 3)?.result?.data?.length,
    ).toBeGreaterThan(0)
  }, 15_000)

  it('serves type-aware bindings and std signature help', async () => {
    const text = [
      'import type {  } from "std/async";',
      'import {  } from "std/async";',
      'import { Promise } from "std/async";',
      'import { IteratorResult } from "std/collections";',
      'interface Named {',
      '  name: String;',
      '}',
      'interface Aged {',
      '  age: Int;',
      '}',
      'interface Payload {',
      '  label: String;',
      '}',
      'interface User {',
      '  name: String;',
      '}',
      'interface Resource {',
      '  label: String;',
      '  dispose(): void;',
      '}',
      'type Both<A, B> = A & B',
      'enum Result<T, E> {',
      '  Ok(value: T),',
      '  Err(error: E),',
      '}',
      'function inspectTypes(both: Named & Aged, generic: Both<Named, Aged>): String {',
      '  both.__both',
      '  generic.__generic',
      '  return both.name',
      '}',
      'const result: Result<Payload, String> = Result.Ok(new Payload())',
      'match (result) {',
      '  Result.Ok(value) => {',
      '    value.__payload',
      '    const label = value.label',
      '  }',
      '  Result.Err(error) => {',
      '    const message = error',
      '  }',
      '}',
      'const numeric: Result<Int, String> = Result.Ok(1)',
      'match (numeric) {',
      '  Result.Ok(numberValue) => {',
      '    const amount = numberValue',
      '  }',
      '  Result.Err(error) => {}',
      '}',
      'const users: Array<User> = []',
      'for (const user of users) {',
      '  user.__user',
      '  const name = user.name',
      '}',
      'async function run(pending: Array<Promise<User>>, pendingUser: Promise<User>): Promise<void> {',
      '  for await (const user of pending) {',
      '    user.__forAwait',
      '    const name = user.name',
      '  }',
      '  const resolved = await pendingUser',
      '  resolved.__await',
      '  const name = resolved.name',
      '  await using resource = new Resource()',
      '  resource.__resource',
      '  const label = resource.label',
      '}',
      'Promise.__static',
      'const resolvedPromise = Promise.resolve(1)',
      'const yielded = IteratorResult.Yield(1)',
      '',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/completion', {
        textDocument: { uri: URI },
        position: positionOf(text, '__both'),
      }),
      request(3, 'textDocument/completion', {
        textDocument: { uri: URI },
        position: positionOf(text, '__generic'),
      }),
      request(4, 'textDocument/definition', {
        textDocument: { uri: URI },
        position: afterText(text, 'both.', 1),
      }),
      request(5, 'textDocument/rename', {
        textDocument: { uri: URI },
        position: afterText(text, 'both.', 1),
        newName: 'fullName',
      }),
      request(6, 'textDocument/completion', {
        textDocument: { uri: URI },
        position: positionOf(text, '__payload'),
      }),
      request(7, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: positionOf(text, 'value.label'),
      }),
      request(8, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: positionOf(text, 'numberValue'),
      }),
      request(9, 'textDocument/completion', {
        textDocument: { uri: URI },
        position: positionOf(text, '__user'),
      }),
      request(10, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: positionOf(text, 'user.name'),
      }),
      request(11, 'textDocument/completion', {
        textDocument: { uri: URI },
        position: positionOf(text, '__forAwait'),
      }),
      request(12, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: positionOf(text, 'user.name', 1),
      }),
      request(13, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: positionOf(text, 'resolved.name'),
      }),
      request(14, 'textDocument/completion', {
        textDocument: { uri: URI },
        position: positionOf(text, '__resource'),
      }),
      request(15, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: positionOf(text, 'resource.label'),
      }),
      request(16, 'textDocument/documentSymbol', {
        textDocument: { uri: URI },
      }),
      request(17, 'textDocument/completion', {
        textDocument: { uri: URI },
        position: afterText(text, 'import type {'),
      }),
      request(18, 'textDocument/completion', {
        textDocument: { uri: URI },
        position: afterText(text, 'import {'),
      }),
      request(19, 'textDocument/completion', {
        textDocument: { uri: URI },
        position: positionOf(text, '__static'),
      }),
      request(20, 'textDocument/signatureHelp', {
        textDocument: { uri: URI },
        position: afterText(text, 'Promise.resolve('),
      }),
      request(21, 'textDocument/signatureHelp', {
        textDocument: { uri: URI },
        position: afterText(text, 'IteratorResult.Yield('),
      }),
      request(22, 'shutdown'),
      notification('exit', {}),
    ])

    for (const id of [2, 3]) {
      const labels = completionItems(output, id).map(item => item.label)
      expect(labels).toContain('name')
      expect(labels).toContain('age')
    }

    const expectedName = positionOf(text, 'name: String')
    expect(
      output.find(message => message.id === 4)?.result?.range?.start,
    ).toEqual(expectedName)
    const renameEdits = output
      .find(message => message.id === 5)
      ?.result
      ?.changes?.[URI] ?? []
    expect(renameEdits).toHaveLength(2)
    expect(
      renameEdits.map(
        (edit: { range?: { start?: unknown } }) => edit.range?.start,
      ),
    ).toEqual(
      expect.arrayContaining([
        expectedName,
        afterText(text, 'both.', 1),
      ]),
    )
    expect(
      renameEdits.every(
        (edit: { newText?: string }) => edit.newText === 'fullName',
      ),
    ).toBe(true)

    expect(
      completionItems(output, 6).map(item => item.label),
    ).toContain('label')
    expect(hoverValue(output, 7)).toContain('Payload')
    expect(hoverValue(output, 8)).toContain('Int')

    expect(
      completionItems(output, 9).map(item => item.label),
    ).toContain('name')
    expect(hoverValue(output, 10)).toContain('User')
    expect(
      completionItems(output, 11).map(item => item.label),
    ).toContain('name')
    expect(hoverValue(output, 12)).toContain('User')
    expect(hoverValue(output, 13)).toContain('User')

    const resourceLabels = completionItems(output, 14).map(
      item => item.label,
    )
    expect(resourceLabels).toContain('label')
    expect(resourceLabels).toContain('dispose')
    const resourceHover = hoverValue(output, 15)
    expect(resourceHover).toContain('await using')
    expect(resourceHover).toContain('Resource')

    const runSymbol = output
      .find(message => message.id === 16)
      ?.result
      ?.find((symbol: { name?: string }) => symbol.name === 'run')
    const resourceSymbol = runSymbol?.children?.find(
      (symbol: { name?: string }) => symbol.name === 'resource',
    )
    expect(resourceSymbol?.detail).toContain('await using')

    const typeImportLabels = completionItems(output, 17).map(
      item => item.label,
    )
    expect(typeImportLabels).toContain('Promise')
    expect(typeImportLabels).toContain('PromiseResolve')
    expect(typeImportLabels).not.toContain('Awaited')
    expect(typeImportLabels).not.toContain('setTimeout')
    const valueImportLabels = completionItems(output, 18).map(
      item => item.label,
    )
    expect(valueImportLabels).toContain('Promise')
    expect(valueImportLabels).not.toContain('Awaited')
    expect(valueImportLabels).toContain('setTimeout')

    const staticLabels = completionItems(output, 19).map(
      item => item.label,
    )
    expect(staticLabels).toContain('resolve')
    expect(staticLabels).toContain('reject')
    expect(staticLabels).toContain('all')
    expect(
      output
        .find(message => message.id === 20)
        ?.result
        ?.signatures?.[0]
        ?.label,
    ).toMatch(/^Promise\.resolve/)
    expect(
      output
        .find(message => message.id === 21)
        ?.result
        ?.signatures?.[0]
        ?.label,
    ).toBe('IteratorResult.Yield(value: T)')
  }, 15_000)

  it('publishes project diagnostics on the importing document and clears them on close', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-project-'))
    const modelsPath = path.join(directory, 'models.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const modelsUri = url.pathToFileURL(modelsPath).href
    const mainUri = url.pathToFileURL(mainPath).href
    const modelsText = 'export const answer = 42;\n'
    const mainText = 'import { missing } from "./models";\nconst value = missing;\n'
    fs.writeFileSync(modelsPath, modelsText)
    fs.writeFileSync(mainPath, mainText)

    try {
      const output = await runDiagnosticSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        ...openDocuments([
          [modelsUri, modelsText],
          [mainUri, mainText],
        ]),
        notification('textDocument/didSave', {
          textDocument: { uri: mainUri },
          text: mainText,
        }),
        notification('textDocument/didClose', {
          textDocument: { uri: mainUri },
        }),
        request(2, 'shutdown'),
        notification('exit', {}),
      ])

      const mainDiagnostics = output.filter(
        message =>
          message.method === 'textDocument/publishDiagnostics'
          && message.params?.uri === mainUri,
      )
      const missing = mainDiagnostics
        .flatMap(message => message.params?.diagnostics ?? [])
        .find(
          (diagnostic: { code?: string }) =>
            diagnostic.code === 'module-export-missing',
        )
      expect(missing).toBeDefined()
      expect(missing.data?.phase).toBe('project')
      expect(missing.range?.start?.line).toBe(0)

      expect(mainDiagnostics.at(-1)?.params?.diagnostics).toEqual([])
      expect(
        output
          .filter(
            message =>
              message.method === 'textDocument/publishDiagnostics'
              && message.params?.uri === modelsUri,
          )
          .flatMap(message => message.params?.diagnostics ?? []),
      ).toEqual([])
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('loads unopened disk dependencies for project diagnostics', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-project-disk-'))
    const modelsPath = path.join(directory, 'models.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const mainUri = url.pathToFileURL(mainPath).href
    const mainText = 'import { missing } from "./models";\nconst value = missing;\n'
    fs.writeFileSync(modelsPath, 'export const answer = 42;\n')
    fs.writeFileSync(mainPath, mainText)

    try {
      const output = await runDiagnosticSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        ...openDocuments([[mainUri, mainText]]),
        request(2, 'shutdown'),
        notification('exit', {}),
      ])

      const diagnostics = output
        .filter(
          message =>
            message.method === 'textDocument/publishDiagnostics'
            && message.params?.uri === mainUri,
        )
        .flatMap(message => message.params?.diagnostics ?? [])
      expect(
        diagnostics.some(
          (diagnostic: { code?: string }) =>
            diagnostic.code === 'module-export-missing',
        ),
      ).toBe(true)
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it.each([
    { target: 'valid', text: 'export const value = 1' },
    { target: 'invalid', text: 'export const =' },
  ])('loads an unopened computed import with a $target target through an imported constant', async ({ target, text }) => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-computed-import-'))
    const uri = (name: string) => url.pathToFileURL(path.join(directory, name)).href
    const main = 'import { path } from "./paths"\nconst loaded = await import(path)'
    try {
      fs.writeFileSync(path.join(directory, 'main.tsp'), main)
      fs.writeFileSync(path.join(directory, 'paths.tsp'), 'export const path = "./dep"')
      fs.writeFileSync(path.join(directory, 'dep.tsp'), text)
      fs.writeFileSync(path.join(directory, 'unrelated.tsp'), 'const =')
      const output = await runDiagnosticSession([
        request(1, 'initialize', { capabilities: {}, rootUri: null, workspaceFolders: null }),
        notification('initialized', {}),
        ...openDocuments([[uri('main.tsp'), main]]),
        request(2, 'shutdown'),
        notification('exit', {}),
      ])
      const diagnostics = (name: string) => output.find(message =>
        message.method === 'textDocument/publishDiagnostics' && message.params?.uri === uri(name),
      )?.params?.diagnostics
      expect(diagnostics('unrelated.tsp')).toBeUndefined()
      if (target === 'invalid') {
        expect(diagnostics('dep.tsp')).toEqual(expect.arrayContaining([
          expect.objectContaining({ data: { phase: 'parse' } }),
        ]))
      }
      else {
        expect(diagnostics('dep.tsp')).toBeUndefined()
      }
      expect(diagnostics('main.tsp')).toEqual([])
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  })

  it('indexes relative dependencies and deduplicates workspace symbols', async () => {
    const directory = fs.mkdtempSync(
      path.join(os.tmpdir(), 'tsp-lsp-workspace-symbols-'),
    )
    const nestedPath = path.join(directory, 'nested.tsp')
    const dependencyPath = path.join(directory, 'dependency.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const nestedUri = url.pathToFileURL(nestedPath).href
    const dependencyUri = url.pathToFileURL(dependencyPath).href
    const mainUri = url.pathToFileURL(mainPath).href
    const nestedText = [
      'export function nestedExport(): String {',
      '  return "nested"',
      '}',
      '',
    ].join('\n')
    const dependencyText = [
      'export { nestedExport } from "./nested"',
      'export const dependencyExport = 1',
      '',
    ].join('\n')
    const mainText = [
      'import { nestedExport } from "./dependency"',
      'const value = nestedExport()',
      '',
    ].join('\n')
    fs.writeFileSync(nestedPath, nestedText)
    fs.writeFileSync(dependencyPath, dependencyText)
    fs.writeFileSync(mainPath, mainText)

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        notification('textDocument/didOpen', {
          textDocument: {
            uri: mainUri,
            version: 1,
            languageId: 'tsp',
            text: mainText,
          },
        }),
        request(2, 'workspace/symbol', {
          query: 'dependencyExport',
        }),
        request(3, 'workspace/symbol', {
          query: 'nestedExport',
        }),
        request(4, 'workspace/symbol', {
          query: '',
        }),
        request(5, 'shutdown'),
        notification('exit', {}),
      ])

      const dependencySymbols = output.find(
        message => message.id === 2,
      )?.result ?? []
      expect(dependencySymbols).toHaveLength(1)
      expect(dependencySymbols[0]?.name).toBe('dependencyExport')
      expect(dependencySymbols[0]?.location?.uri).toBe(dependencyUri)

      const reexportedSymbols = output.find(
        message => message.id === 3,
      )?.result ?? []
      expect(reexportedSymbols).toHaveLength(1)
      expect(reexportedSymbols[0]?.name).toBe('nestedExport')
      expect(reexportedSymbols[0]?.location?.uri).toBe(nestedUri)

      const allSymbols = output.find(
        message => message.id === 4,
      )?.result ?? []
      const identities = allSymbols.map(
        (symbol: {
          name: string
          location: {
            uri: string
            range: {
              start: { line: number, character: number }
              end: { line: number, character: number }
            }
          }
        }) =>
          [
            symbol.location.uri,
            symbol.location.range.start.line,
            symbol.location.range.start.character,
            symbol.location.range.end.line,
            symbol.location.range.end.character,
          ].join(':'),
      )
      expect(new Set(identities).size).toBe(allSymbols.length)
      expect(
        allSymbols.filter(
          (symbol: { name: string }) => symbol.name === 'nestedExport',
        ),
      ).toHaveLength(1)
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('applies compilation targets and refreshes diagnostics after configuration changes', async () => {
    const uri = 'file:///language-server-target.tsp'
    const source = [
      'import { Platform } from "std"',
      'import { PlatformTarget } from "std"',
      '@Platform(PlatformTarget.Windows)',
      'import { missing } from "./missing"',
      '',
      '@Platform(PlatformTarget.Windows)',
      'function platformName(): Int {',
      '  return "windows"',
      '}',
      '',
      '@Platform(PlatformTarget.Linux)',
      'function platformName(): Int {',
      '  return 1',
      '}',
      '',
      'platformName()',
      '',
    ].join('\n')
    const output = await runDiagnosticPhases([
      {
        messages: [
          request(1, 'initialize', {
            processId: null,
            rootUri: null,
            capabilities: {},
            workspaceFolders: null,
            initializationOptions: {
              platform: 'linux',
              architecture: 'x64',
            },
          }),
          notification('initialized', {}),
          notification('textDocument/didOpen', {
            textDocument: {
              uri,
              version: 1,
              languageId: 'tsp',
              text: source,
            },
          }),
          request(2, 'textDocument/documentSymbol', {
            textDocument: { uri },
          }),
        ],
      },
      {
        messages: [
          notification('workspace/didChangeConfiguration', {
            settings: {
              tsp: {
                platform: 'windows',
                architecture: 'x64',
              },
            },
          }),
          request(3, 'textDocument/documentSymbol', {
            textDocument: { uri },
          }),
        ],
      },
      {
        messages: [
          request(4, 'shutdown'),
          notification('exit', {}),
        ],
      },
    ])

    const reports = output.filter(
      message =>
        message.method === 'textDocument/publishDiagnostics'
        && message.params?.uri === uri,
    )
    expect(reports.length).toBeGreaterThanOrEqual(2)
    expect(reports[0]?.params?.diagnostics).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ code: 'unused-import' }),
        expect.objectContaining({ code: 'inactive-target' }),
      ]),
    )
    const diagnostics = reports.at(-1)?.params?.diagnostics ?? []
    expect(
      diagnostics.some(
        (diagnostic: { code?: string }) =>
          diagnostic.code === 'return-type-mismatch',
      ),
    ).toBe(true)
    expect(
      diagnostics.some(
        (diagnostic: { code?: string }) =>
          diagnostic.code === 'module-not-found',
      ),
    ).toBe(true)
  }, 15_000)

  it('filters inactive target declarations from symbols and completions', async () => {
    const uri = 'file:///language-server-target-symbols.tsp'
    const source = [
      'import { Platform } from "std"',
      'import { PlatformTarget } from "std"',
      '@Platform(PlatformTarget.Windows)',
      'import { missing } from "./missing"',
      '',
      '@Platform(PlatformTarget.Windows)',
      'function windowsOnly(): Int { return 1 }',
      '',
      '@Platform(PlatformTarget.Linux)',
      'function linuxOnly(): Int { return 2 }',
      '',
      '// win',
      '// lin',
      '',
    ].join('\n')
    const output = await runDiagnosticPhases([
      {
        messages: [
          request(1, 'initialize', {
            processId: null,
            rootUri: null,
            capabilities: {},
            workspaceFolders: null,
            initializationOptions: {
              platform: 'linux',
              architecture: 'x64',
            },
          }),
          notification('initialized', {}),
          notification('textDocument/didOpen', {
            textDocument: {
              uri,
              version: 1,
              languageId: 'tsp',
              text: source,
            },
          }),
          request(2, 'textDocument/documentSymbol', {
            textDocument: { uri },
          }),
          request(3, 'textDocument/completion', {
            textDocument: { uri },
            position: afterText(source, '// win'),
          }),
        ],
      },
      {
        messages: [
          notification('workspace/didChangeConfiguration', {
            settings: {
              tsp: {
                platform: 'windows',
                architecture: 'x64',
              },
            },
          }),
          request(4, 'textDocument/documentSymbol', {
            textDocument: { uri },
          }),
          request(5, 'textDocument/completion', {
            textDocument: { uri },
            position: afterText(source, '// lin'),
          }),
        ],
      },
      {
        messages: [
          notification('workspace/didChangeConfiguration', {
            settings: {
              tsp: {
                platform: 'linux',
                architecture: 'x64',
              },
            },
          }),
          request(6, 'shutdown'),
          notification('exit', {}),
        ],
      },
    ])

    const symbolNames = (id: number) =>
      (output.find(message => message.id === id)?.result ?? [])
        .map((symbol: { name: string }) => symbol.name)
    expect(symbolNames(2)).toContain('linuxOnly')
    expect(symbolNames(2)).not.toContain('windowsOnly')
    expect(symbolNames(2)).not.toContain('missing')
    expect(symbolNames(4)).toContain('windowsOnly')
    expect(symbolNames(4)).not.toContain('linuxOnly')

    expect(
      completionItems(output, 3).map(item => item.label),
    ).not.toContain('windowsOnly')
    expect(
      completionItems(output, 5).map(item => item.label),
    ).not.toContain('linuxOnly')

    const reports = output.filter(
      message =>
        message.method === 'textDocument/publishDiagnostics'
        && message.params?.uri === uri,
    )
    expect(reports[0]?.params?.diagnostics).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ code: 'unused-import' }),
        expect.objectContaining({ code: 'inactive-target' }),
      ]),
    )
    expect(
      reports.some(
        report =>
          report.params?.diagnostics?.some(
            (diagnostic: { code?: string }) =>
              diagnostic.code === 'module-not-found',
          ),
      ),
    ).toBe(true)
    expect(reports.at(-1)?.params?.diagnostics).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ code: 'unused-import' }),
        expect.objectContaining({ code: 'inactive-target' }),
      ]),
    )
  }, 15_000)

  it('applies platform and evaluation targets to every analysis surface', async () => {
    const uri = 'file:///language-server-target-surfaces.tsp'
    const source = [
      'import { Evaluation, Platform } from "std"',
      'import { EvaluationTarget, PlatformTarget } from "std"',
      '@Platform(PlatformTarget.Windows)',
      'import { missing } from "./missing"',
      '',
      '@Evaluation(EvaluationTarget.CompileTime)',
      'import { compileOnly } from "./compile-only"',
      '',
      '@Platform(PlatformTarget.Windows)',
      'function native(): Int {',
      '  const windowsOnly = 1',
      '  return windowsOnly',
      '}',
      '',
      '@Platform(PlatformTarget.Linux)',
      'function native(): Int {',
      '  const linuxOnly = 2',
      '  return linuxOnly',
      '}',
      '',
      'native()',
      'const selected = native',
      '',
    ].join('\n')
    const output = await runDiagnosticPhases([
      {
        messages: [
          request(1, 'initialize', {
            processId: null,
            rootUri: null,
            capabilities: {},
            workspaceFolders: null,
            initializationOptions: {
              platform: 'linux',
              architecture: 'x64',
              evaluation: 'runtime',
            },
          }),
          notification('initialized', {}),
          notification('textDocument/didOpen', {
            textDocument: {
              uri,
              version: 1,
              languageId: 'tsp',
              text: source,
            },
          }),
          request(2, 'textDocument/documentSymbol', {
            textDocument: { uri },
          }),
          request(3, 'textDocument/completion', {
            textDocument: { uri },
            position: afterText(source, 'native', 3),
          }),
          request(4, 'textDocument/semanticTokens/full', {
            textDocument: { uri },
          }),
          request(5, 'textDocument/rename', {
            textDocument: { uri },
            position: positionOf(source, 'native()', 2),
            newName: 'renamedNative',
          }),
          request(6, 'workspace/symbol', {
            query: 'windowsOnly',
          }),
          request(7, 'textDocument/documentHighlight', {
            textDocument: { uri },
            position: positionOf(source, 'windowsOnly'),
          }),
          request(8, 'textDocument/references', {
            textDocument: { uri },
            position: positionOf(source, 'native()', 2),
            context: { includeDeclaration: true },
          }),
        ],
      },
      {
        messages: [
          notification('workspace/didChangeConfiguration', {
            settings: {
              tsp: {
                platform: 'linux',
                architecture: 'x64',
                evaluation: 'compile-time',
              },
            },
          }),
          request(9, 'shutdown'),
          notification('exit', {}),
        ],
      },
    ])

    const symbolNames = (
      output.find(message => message.id === 2)?.result ?? []
    ).map((symbol: { name: string }) => symbol.name)
    expect(
      symbolNames.filter((name: string) => name === 'native'),
    ).toHaveLength(1)
    expect(symbolNames).not.toContain('windowsOnly')

    const labels = completionItems(output, 3)
      .map(item => item.label)
    expect(labels).toContain('native')
    expect(labels).not.toContain('windowsOnly')

    const tokenTypes = output.find(
      message => message.id === 1,
    )?.result?.capabilities?.semanticTokensProvider?.legend?.tokenTypes ?? []
    const tokens = decodedSemanticTokens(output, 4, tokenTypes)
    const tokenTextAt = (needle: string, occurrence = 0) => {
      const position = positionOf(source, needle, occurrence)
      return tokens.find(
        token =>
          token.line === position.line
          && token.character === position.character,
      )
    }
    expect(tokenTextAt('linuxOnly')).toBeDefined()
    expect(tokenTextAt('windowsOnly')).toBeUndefined()
    expect(
      tokens.filter(
        token =>
          token.length === 'native'.length
          && token.tokenType === 'function',
      ),
    ).toHaveLength(3)

    const rename = output.find(message => message.id === 5)?.result
    expect(rename?.changes?.[uri]).toHaveLength(3)
    expect(output.find(message => message.id === 6)?.result).toEqual([])
    expect(output.find(message => message.id === 7)?.result).toBeNull()
    expect(output.find(message => message.id === 8)?.result).toHaveLength(3)

    const reports = output.filter(
      message =>
        message.method === 'textDocument/publishDiagnostics'
        && message.params?.uri === uri,
    )
    const runtimeCodes = (reports[0]?.params?.diagnostics ?? [])
      .map((diagnostic: { code?: string }) => diagnostic.code)
    expect(runtimeCodes).not.toContain('module-not-found')

    const compileTimeReports = reports.slice(1)
    expect(
      compileTimeReports.some(
        report =>
          report.params?.diagnostics?.some(
            (diagnostic: { code?: string }) =>
              diagnostic.code === 'module-not-found',
          ),
      ),
    ).toBe(true)
  }, 15_000)

  it('does not treat shadowed user annotations as target builtins', async () => {
    const uri = 'file:///language-server-shadowed-target-annotation.tsp'
    const source = [
      'annotation Platform {',
      '  constructor() {}',
      '}',
      '',
      '@Platform',
      'function customAnnotated(): Int {',
      '  return 1',
      '}',
      '',
      'customAnnotated()',
      '',
    ].join('\n')
    const output = await runDiagnosticSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
        initializationOptions: {
          platform: 'linux',
          architecture: 'x64',
          evaluation: 'runtime',
        },
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri,
          version: 1,
          languageId: 'tsp',
          text: source,
        },
      }),
      request(2, 'textDocument/documentSymbol', {
        textDocument: { uri },
      }),
      request(3, 'shutdown'),
      notification('exit', {}),
    ])

    const reports = output.filter(
      message =>
        message.method === 'textDocument/publishDiagnostics'
        && message.params?.uri === uri,
    )
    expect(
      reports.flatMap(report => report.params?.diagnostics ?? []),
    ).toEqual([])
    expect(
      (output.find(message => message.id === 2)?.result ?? [])
        .map((symbol: { name: string }) => symbol.name),
    ).toContain('customAnnotated')
  }, 15_000)

  it('serves navigation, completion and signature help inside quote bodies', async () => {
    const source = [
      'import { Console } from "std/process"',
      'class User { name: String = "" }',
      'function helper(): void {}',
      'macro Test(): ExportDeclaration {',
      '  return quote {',
      '    class User { age: Int = 0 }',
      '    function helper(x: String): void {}',
      '    function test(text: String) {',
      '      const u: User = new User()',
      '      helper(text)',
      '      u.',
      '    }',
      '  }',
      '}',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([[URI, source]]),
      request(2, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: afterText(source, 'helper(', 2),
      }),
      request(3, 'textDocument/definition', {
        textDocument: { uri: URI },
        position: afterText(source, 'new '),
      }),
      request(4, 'textDocument/completion', {
        textDocument: { uri: URI },
        position: afterText(source, 'u.'),
      }),
      request(5, 'textDocument/signatureHelp', {
        textDocument: { uri: URI },
        position: afterText(source, 'helper(', 2),
      }),
      request(6, 'textDocument/documentSymbol', {
        textDocument: { uri: URI },
      }),
      request(7, 'textDocument/references', {
        textDocument: { uri: URI },
        position: afterText(source, 'class User'),
        context: { includeDeclaration: true },
      }),
      request(8, 'textDocument/references', {
        textDocument: { uri: URI },
        position: afterText(source, 'new '),
        context: { includeDeclaration: true },
      }),
      request(9, 'textDocument/semanticTokens/full', {
        textDocument: { uri: URI },
      }),
      request(10, 'shutdown'),
      notification('exit', {}),
    ])

    expect(hoverValue(output, 2)).toContain('parameter `text`')
    const definition = output.find(message => message.id === 3)?.result
    expect(definition?.uri).toBe(URI)
    expect(definition?.range?.start).toEqual({ line: 5, character: 10 })

    const completionLabels = completionItems(output, 4).map(item => item.label)
    expect(completionLabels).toContain('age')
    expect(completionLabels).not.toContain('name')

    const signature = output.find(message => message.id === 5)?.result
    expect(signature?.signatures?.[0]?.label).toBe('function helper(x: String): void')
    expect(signature?.signatures?.[0]?.parameters?.[0]?.label).toBe('x: String')

    const symbols = output.find(message => message.id === 6)?.result ?? []
    const symbolNames = symbols.map((symbol: { name: string }) => symbol.name)
    expect(symbolNames).toContain('Test')
    expect(symbolNames).not.toContain('test')
    expect(symbolNames).not.toContain('age')
    expect(symbolNames).toContain('User')

    const moduleReferences = referencesResult(output, 7)
      .map((location: any) => location.range.start.line)
    expect(moduleReferences).toEqual([1])
    const quoteReferences = referencesResult(output, 8)
      .map((location: any) => location.range.start.line)
    expect(quoteReferences).toEqual([5, 8, 8])

    const tokenTypes = output.find(
      message => message.id === 1,
    )?.result?.capabilities?.semanticTokensProvider?.legend?.tokenTypes ?? []
    const tokens = decodedSemanticTokens(output, 9, tokenTypes)
    const tokenAt = (needle: string, occurrence = 0) => {
      const position = positionOf(source, needle, occurrence)
      return tokens.find(
        token => token.line === position.line && token.character === position.character,
      )
    }
    expect(tokenAt('test')?.tokenType).toBe('function')
    expect(tokenAt('text')?.tokenType).toBe('parameter')
    const offset = source.indexOf('const u:') + 'const '.length
    const position = positionAtOffset(source, offset)
    expect(
      tokens.find(
        token => token.line === position.line && token.character === position.character,
      )?.tokenType,
    ).toBe('variable')
  }, 15_000)

  it('recovers unfinished quote bodies for member completion', async () => {
    const source = [
      'import { Console } from "std/process"',
      'macro Test(): ExportDeclaration {',
      '  return quote {',
      '    Console.',
      '  }',
      '}',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([[URI, source]]),
      request(2, 'textDocument/completion', {
        textDocument: { uri: URI },
        position: afterText(source, 'Console.'),
      }),
      request(3, 'shutdown'),
      notification('exit', {}),
    ])
    expect(completionItems(output, 2).map(item => item.label)).toContain('log')
  }, 15_000)

  it('hovers and defines import/export module specifiers without document links', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-module-hover-'))
    const uri = (name: string) => url.pathToFileURL(path.join(directory, name)).href
    const mainUri = uri('main.tsp')
    const localUri = uri('local.tsp')
    const diskUri = uri('disk.tsp')
    const localSource = [
      '/**',
      ' * Local module documentation.',
      ' */',
      '',
      'export const value = 1',
      '',
    ].join('\n')
    const diskSource = [
      '// This comment must not appear in module hover.',
      'export const value = 2',
      '',
    ].join('\n')
    const source = [
      'import { Console } from "std/process"',
      'import { setTimeout } from "std/async"',
      'import { PlatformTarget } from "std"',
      'import { value } from "./local"',
      'import { value as diskValue } from "./disk"',
      'export { value } from "./local"',
      'const result = value + diskValue',
    ].join('\n')
    fs.writeFileSync(path.join(directory, 'disk.tsp'), diskSource)

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        ...openDocuments([
          [mainUri, source],
          [localUri, localSource],
        ]),
        request(2, 'textDocument/hover', {
          textDocument: { uri: mainUri },
          position: positionOf(source, 'std/process'),
        }),
        request(3, 'textDocument/hover', {
          textDocument: { uri: mainUri },
          position: positionOf(source, '"std"'),
        }),
        request(4, 'textDocument/hover', {
          textDocument: { uri: mainUri },
          position: positionOf(source, './local'),
        }),
        request(5, 'textDocument/hover', {
          textDocument: { uri: mainUri },
          position: positionOf(source, './disk'),
        }),
        request(6, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(source, 'std/process'),
        }),
        request(7, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(source, '"std"'),
        }),
        request(8, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(source, './local'),
        }),
        request(9, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(source, './disk'),
        }),
        request(10, 'textDocument/documentLink', {
          textDocument: { uri: mainUri },
        }),
        request(11, 'shutdown'),
        notification('exit', {}),
      ])

      expect(hoverValue(output, 2)).toContain('```tsp\nmodule "std/process"\n```')
      expect(hoverValue(output, 2)).toContain('Process standard library module')
      expect(hoverValue(output, 3)).toContain('```tsp\nmodule "std"\n```')
      expect(hoverValue(output, 3)).toContain('Core standard library module')
      expect(hoverValue(output, 4)).toContain('```tsp\nmodule "./local"\n```')
      expect(hoverValue(output, 4)).toContain('Local module documentation.')
      expect(hoverValue(output, 5)).toContain('```tsp\nmodule "./disk"\n```')
      expect(hoverValue(output, 5)).not.toContain('This comment must not appear')

      expect(output.find(message => message.id === 6)?.result?.uri).toBe(
        url.pathToFileURL(path.resolve(__dirname, '../../../stdlib/std/process.d.tsp')).href,
      )
      expect(output.find(message => message.id === 7)?.result?.uri).toBe(
        url.pathToFileURL(path.resolve(__dirname, '../../../stdlib/std/index.d.tsp')).href,
      )
      expect(output.find(message => message.id === 8)?.result).toEqual({
        uri: localUri,
        range: { start: { line: 0, character: 0 }, end: { line: 0, character: 0 } },
      })
      expect(output.find(message => message.id === 9)?.result).toEqual({
        uri: diskUri,
        range: { start: { line: 0, character: 0 }, end: { line: 0, character: 0 } },
      })
      expect(output.find(message => message.id === 10)?.result).toEqual([])
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('publishes unused imports as unnecessary hints and keeps used imports clear', async () => {
    const uri = 'file:///language-server-unused-imports.tsp'
    const declarationUri = 'file:///language-server-unused-imports.d.tsp'
    const source = [
      'import { Console } from "std/process"',
      'import { setTimeout } from "std/async"',
      'Console.log("ready")',
      '',
    ].join('\n')
    const declarationSource = 'import { Console } from "std/process"\n'
    const output = await runDiagnosticSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      ...openDocuments([
        [uri, source],
        [declarationUri, declarationSource],
      ]),
      request(2, 'shutdown'),
      notification('exit', {}),
    ])

    const diagnosticsFor = (documentUri: string) =>
      output
        .filter(message =>
          message.method === 'textDocument/publishDiagnostics'
          && message.params?.uri === documentUri,
        )
        .at(-1)
        ?.params
        ?.diagnostics ?? []
    const unused = diagnosticsFor(uri).filter(
      (diagnostic: { code?: string }) => diagnostic.code === 'unused-import',
    )
    expect(unused).toEqual([
      {
        range: rangeOf(source, 'setTimeout'),
        severity: 4,
        tags: [1],
        source: 'tsp',
        code: 'unused-import',
        message: '`setTimeout` is declared but its value is never read',
      },
    ])
    expect(diagnosticsFor(uri).some(
      (diagnostic: { code?: string, message?: string }) => diagnostic.code === 'unused-import'
        && diagnostic.message?.includes('Console'),
    )).toBe(false)
    expect(diagnosticsFor(declarationUri).some(
      (diagnostic: { code?: string }) => diagnostic.code === 'unused-import',
    )).toBe(false)
  }, 15_000)

  it('publishes inactive platform, architecture and evaluation spans for the host target', async () => {
    const uri = 'file:///language-server-inactive-targets.tsp'
    const platform = process.platform === 'darwin'
      ? { active: 'MacOS', inactive: 'Windows', normalized: 'macos' }
      : process.platform === 'win32'
        ? { active: 'Windows', inactive: 'MacOS', normalized: 'windows' }
        : { active: 'Linux', inactive: 'Windows', normalized: 'linux' }
    const architecture = process.arch === 'arm64'
      ? { active: 'ARM64', inactive: 'X64', normalized: 'arm64' }
      : { active: 'X64', inactive: 'ARM64', normalized: 'x64' }
    const source = [
      'import { Architecture, ArchitectureTarget, Evaluation, EvaluationTarget, Platform, PlatformTarget } from "std"',
      '',
      `@Platform(PlatformTarget.${platform.inactive})`,
      'function inactivePlatform(): Int { return 1 }',
      `@Platform(PlatformTarget.${platform.active})`,
      'function activePlatform(): Int { return 2 }',
      '',
      `@Architecture(ArchitectureTarget.${architecture.inactive})`,
      'function inactiveArchitecture(): Int { return 3 }',
      `@Architecture(ArchitectureTarget.${architecture.active})`,
      'function activeArchitecture(): Int { return 4 }',
      '',
      '@Evaluation(EvaluationTarget.CompileTime)',
      'function inactiveEvaluation(): Int { return 5 }',
      '@Evaluation(EvaluationTarget.Runtime)',
      'function activeEvaluation(): Int { return 6 }',
      '',
    ].join('\n')
    const output = await runDiagnosticSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      ...openDocuments([[uri, source]]),
      request(2, 'shutdown'),
      notification('exit', {}),
    ])

    const diagnostics = output
      .filter(message =>
        message.method === 'textDocument/publishDiagnostics'
        && message.params?.uri === uri,
      )
      .at(-1)
      ?.params
      ?.diagnostics ?? []
    const inactive = diagnostics.filter(
      (diagnostic: { code?: string }) => diagnostic.code === 'inactive-target',
    )
    expect(inactive).toHaveLength(3)
    expect(inactive.every((diagnostic: any) => {
      return diagnostic.severity === 4
        && diagnostic.tags?.[0] === 1
        && diagnostic.source === 'tsp'
        && diagnostic.message === `code is inactive for target ${platform.normalized}/${architecture.normalized}`
    })).toBe(true)
    expect(inactive.map((diagnostic: any) => diagnostic.range.start.line)).toEqual([
      2,
      7,
      12,
    ])
    expect(diagnostics.some(
      (diagnostic: any) => diagnostic.range.start.line === 4
        || diagnostic.range.start.line === 9
        || diagnostic.range.start.line === 14,
    )).toBe(false)
  }, 15_000)
})

interface StdEnumMemberSnapshot {
  name: string
  kind: 'constant' | 'tagged'
  value?: number | string
  fields?: Array<[string, string]>
}

function nodeEnumMembers(
  specifier: string,
  name: string,
): StdEnumMemberSnapshot[] {
  const members = stdEnumMembers(specifier, name)
  if (!members) {
    throw new Error(`missing enum ${specifier}.${name}`)
  }
  return members.map((member) => {
    switch (member.kind) {
      case 'constant':
        if (member.value === undefined) {
          throw new Error(`missing value for ${specifier}.${name}.${member.name}`)
        }
        return {
          name: member.name,
          kind: member.kind,
          value: member.value,
        }
      case 'tagged':
        if (!member.fields) {
          throw new Error(`missing fields for ${specifier}.${name}.${member.name}`)
        }
        return {
          name: member.name,
          kind: member.kind,
          fields: member.fields.map(
            (field): [string, string] => [field.name, field.typeName],
          ),
        }
      default:
        throw new Error(`unknown enum member kind for ${specifier}.${name}`)
    }
  })
}

function rustEnumMembers(
  source: string,
  constantName: string,
): StdEnumMemberSnapshot[] {
  const body = new RegExp(
    `const ${constantName}: &\\[StdEnumMember\\] = &\\[([\\s\\S]*?)\\n\\];`,
  ).exec(source)?.[1]
  if (body === undefined) {
    throw new Error(`missing Rust enum table ${constantName}`)
  }

  const members: StdEnumMemberSnapshot[] = []
  for (const rawLine of body.split('\n')) {
    const line = rawLine.trim()
    if (!line) {
      continue
    }

    const number = /^StdEnumMember::number\("([^"]+)",\s*(-?\d+)\),?$/.exec(line)
    if (number) {
      members.push({
        name: number[1]!,
        kind: 'constant',
        value: Number(number[2]),
      })
      continue
    }

    const string = /^StdEnumMember::string\("([^"]+)",\s*"([^"]+)"\),?$/.exec(line)
    if (string) {
      members.push({
        name: string[1]!,
        kind: 'constant',
        value: string[2]!,
      })
      continue
    }

    const tagged = /^StdEnumMember::tagged\("([^"]+)",\s*&\[(.*)\]\),?$/.exec(line)
    if (tagged) {
      members.push({
        name: tagged[1]!,
        kind: 'tagged',
        fields: [...(tagged[2] ?? '').matchAll(
          /StdEnumField::new\("([^"]+)",\s*"([^"]+)"\)/g,
        )].map((field): [string, string] => [field[1]!, field[2]!]),
      })
      continue
    }

    throw new Error(`unrecognized Rust enum member in ${constantName}: ${line}`)
  }
  return members
}

function rustAstExports(
  source: string,
  canonicalSource: string,
): Array<{ name: string, kind: 'type' | 'type-and-value' | 'value' | 'builtin-macro' }> {
  const canonicalBody = /const AST_NODE_TYPE_NAMES: &\[&str\] = &\[([\s\S]*?)\n\];/
    .exec(canonicalSource)?.[1]
  if (canonicalBody === undefined) {
    throw new Error('missing Rust canonical AST type table')
  }
  const readonlyBody = /const AST_READONLY_NODE_TYPE_NAMES: &\[&str\] = &\[([\s\S]*?)\n\];/
    .exec(canonicalSource)?.[1]
  if (readonlyBody === undefined) {
    throw new Error('missing Rust canonical readonly AST type table')
  }
  const abstractBody = /const AST_ABSTRACT_NODE_NAMES: &\[&str\] = &\[([\s\S]*?)\n\];/
    .exec(source)?.[1]
  if (abstractBody === undefined) {
    throw new Error('missing Rust abstract AST node table')
  }
  const body = /const AST_AUXILIARY_EXPORTS: &\[StdExport\] = &\[([\s\S]*?)\n\];/
    .exec(source)?.[1]
  if (body === undefined) {
    throw new Error('missing Rust AST auxiliary export table')
  }

  const namesFromTable = (table: string, label: string): string[] =>
    table
      .split('\n')
      .map(rawLine => rawLine.trim())
      .filter(Boolean)
      .map((line) => {
        const name = /^"([^"]+)",?$/.exec(line)?.[1]
        if (name === undefined) {
          throw new Error(`unrecognized Rust ${label}: ${line}`)
        }
        return name
      })

  const abstractNames = new Set(namesFromTable(abstractBody, 'abstract AST node'))
  const exports: Array<{ name: string, kind: 'type' | 'type-and-value' | 'value' | 'builtin-macro' }>
    = namesFromTable(canonicalBody, 'canonical AST type')
      .map(name => ({
        name,
        kind: abstractNames.has(name) ? 'type' as const : 'type-and-value' as const,
      }))
  for (const name of namesFromTable(readonlyBody, 'canonical readonly AST type')) {
    exports.push({ name, kind: 'type' })
  }
  for (const rawLine of body.split('\n')) {
    const line = rawLine.trim()
    if (!line) {
      continue
    }

    const type = /^StdExport::type_only\("([^"]+)"\),?$/.exec(line)
    if (type) {
      exports.push({ name: type[1]!, kind: 'type' })
      continue
    }

    const typeAndValue = /^StdExport::type_and_value\("([^"]+)"\),?$/.exec(line)
    if (typeAndValue) {
      exports.push({ name: typeAndValue[1]!, kind: 'type-and-value' })
      continue
    }

    const value = /^StdExport::value\("([^"]+)"\),?$/.exec(line)
    if (value) {
      exports.push({ name: value[1]!, kind: 'value' })
      continue
    }

    const builtinMacro = /^StdExport::builtin_macro\("([^"]+)", "([^"]+)"\),?$/.exec(line)
    if (builtinMacro) {
      expect(builtinMacro[2]).toMatch(/^std\/ast:BuiltinMacro\./)
      exports.push({ name: builtinMacro[1]!, kind: 'builtin-macro' })
      continue
    }

    throw new Error(`unrecognized Rust AST export: ${line}`)
  }
  return exports
}

function completionItems(
  output: JsonRpcMessage[],
  id: number,
): any[] {
  const message = output.find(candidate => candidate.id === id)
  const result = message?.result
  return result?.items ?? []
}

function hoverValue(
  output: JsonRpcMessage[],
  id: number,
): string | undefined {
  const message = output.find(candidate => candidate.id === id)
  const result = message?.result
  const contents = result?.contents
  return contents?.value
}

interface DecodedSemanticToken {
  line: number
  character: number
  length: number
  tokenType: string
  tokenModifiers: number
}

function decodedSemanticTokens(
  output: JsonRpcMessage[],
  id: number,
  tokenTypes: string[],
): DecodedSemanticToken[] {
  const data = output.find(message => message.id === id)?.result?.data
  if (!Array.isArray(data)) {
    return []
  }

  const tokens: DecodedSemanticToken[] = []
  let line = 0
  let character = 0
  for (let index = 0; index + 4 < data.length; index += 5) {
    const deltaLine = data[index] as number
    const deltaStart = data[index + 1] as number
    line += deltaLine
    character = deltaLine === 0
      ? character + deltaStart
      : deltaStart
    tokens.push({
      line,
      character,
      length: data[index + 2] as number,
      tokenType: tokenTypes[data[index + 3] as number] ?? 'unknown',
      tokenModifiers: data[index + 4] as number,
    })
  }
  return tokens
}

function positionOf(source: string, text: string, occurrence = 0): {
  line: number
  character: number
} {
  let offset = -1
  for (let index = 0; index <= occurrence; index += 1) {
    offset = source.indexOf(text, offset + 1)
  }
  const lines = source.slice(0, offset).split('\n')
  return {
    line: lines.length - 1,
    character: lines.at(-1)?.length ?? 0,
  }
}

function positionAtOffset(source: string, offset: number): {
  line: number
  character: number
} {
  const prefix = source.slice(0, offset)
  const lines = prefix.split('\n')
  return {
    line: lines.length - 1,
    character: lines.at(-1)?.length ?? 0,
  }
}

function afterText(
  source: string,
  text: string,
  occurrence = 0,
): {
  line: number
  character: number
} {
  const position = positionOf(source, text, occurrence)
  return {
    line: position.line,
    character: position.character + text.length,
  }
}

function rangeOf(
  source: string,
  text: string,
  occurrence = 0,
): {
  start: { line: number, character: number }
  end: { line: number, character: number }
} {
  const start = positionOf(source, text, occurrence)
  return {
    start,
    end: {
      line: start.line,
      character: start.character + text.length,
    },
  }
}

function referencesResult(
  output: JsonRpcMessage[],
  id: number,
): any[] {
  return output.find(message => message.id === id)?.result ?? []
}

function openDocuments(
  documents: Array<[uri: string, text: string]>,
): JsonRpcMessage[] {
  return documents.map(([uri, text]) =>
    notification('textDocument/didOpen', {
      textDocument: {
        uri,
        version: 1,
        languageId: 'tsp',
        text,
      },
    }),
  )
}

interface JsonRpcMessage {
  jsonrpc?: string
  id?: number
  method?: string
  result?: any
  error?: any
  params?: any
}

function request(
  id: number,
  method: string,
  params?: unknown,
): JsonRpcMessage {
  return {
    jsonrpc: '2.0',
    id,
    method,
    ...(params === undefined ? {} : { params }),
  }
}

function notification(
  method: string,
  params?: unknown,
): JsonRpcMessage {
  return {
    jsonrpc: '2.0',
    method,
    ...(params === undefined ? {} : { params }),
  }
}

async function runSession(
  messages: JsonRpcMessage[],
): Promise<JsonRpcMessage[]> {
  return runSessionPhases([{ messages }])
}

interface SessionPhase {
  messages: JsonRpcMessage[]
  report?: { uri: string, version: number }
  after?(output: JsonRpcMessage[]): void
}

function runDiagnosticSession(messages: JsonRpcMessage[]) {
  return runDiagnosticPhases([{ messages }])
}

function runDiagnosticPhases(phases: SessionPhase[]) {
  return runSessionPhases(phases, true)
}

async function runSessionPhases(
  phases: SessionPhase[],
  awaitDiagnostics = false,
): Promise<JsonRpcMessage[]> {
  const child = child_process.spawn(process.execPath, [SERVER_PATH], {
    stdio: ['pipe', 'pipe', 'pipe'],
  })
  const output: JsonRpcMessage[] = []
  const stderr: bufferModule.Buffer[] = []
  const waiters = new Map<
    number,
    (_message: JsonRpcMessage) => void
  >()
  let buffer = bufferModule.Buffer.alloc(0)
  let parseError: Error | undefined
  let onReport: ((message: JsonRpcMessage) => void) | undefined
  const openUris = new Set<string>()

  child.stderr.on('data', (chunk: bufferModule.Buffer) => stderr.push(chunk))
  child.stdout.on('data', (chunk: bufferModule.Buffer) => {
    buffer = bufferModule.Buffer.concat([buffer, chunk])
    try {
      while (true) {
        const headerEnd = buffer.indexOf('\r\n\r\n')
        if (headerEnd === -1) {
          break
        }
        const header = buffer.subarray(0, headerEnd).toString()
        const length = Number(
          /Content-Length:\s*(\d+)/i.exec(header)?.[1],
        )
        if (!Number.isFinite(length)) {
          throw new TypeError(`missing Content-Length in ${header}`)
        }
        const bodyStart = headerEnd + 4
        const bodyEnd = bodyStart + length
        if (buffer.length < bodyEnd) {
          break
        }
        const message = JSON.parse(
          buffer.subarray(bodyStart, bodyEnd).toString(),
        ) as JsonRpcMessage
        buffer = buffer.subarray(bodyEnd)
        output.push(message)
        if (message.method === 'textDocument/publishDiagnostics') {
          onReport?.(message)
        }
        if (message.id !== undefined) {
          const resolve = waiters.get(message.id)
          if (resolve) {
            waiters.delete(message.id)
            resolve(message)
          }
        }
      }
    }
    catch (error) {
      parseError = error instanceof Error
        ? error
        : new Error(String(error))
      child.kill()
    }
  })

  for (const phase of phases) {
    const settled = phase.report && waitForReport(phase.report.uri, phase.report.version)
    for (const message of phase.messages) {
      const uri = message.params?.textDocument?.uri
      if (message.method === 'textDocument/didOpen') {
        openUris.add(uri)
      }
      if (message.method === 'textDocument/didClose') {
        openUris.delete(uri)
      }
      const changed = /^(?:textDocument\/did(?:Open|Change|Save|Close)|workspace\/didChange(?:WatchedFiles|Configuration))$/u.test(message.method ?? '')
      const reportUri = uri ?? openUris.values().next().value
      const report = awaitDiagnostics && changed && reportUri
        ? waitForReport(reportUri, message.params?.textDocument?.version)
        : undefined
      child.stdin.write(encodeMessage(message))
      if (report) {
        await report
      }
      if (message.method === 'shutdown' && message.id !== undefined) {
        await waitForResponse(message.id)
      }
    }
    await Promise.all(
      phase.messages.flatMap(message =>
        message.id === undefined || message.method === 'shutdown'
          ? []
          : [waitForResponse(message.id)],
      ),
    )
    await settled
    phase.after?.(output)
  }

  const exit = await waitForExit(child)
  expect(exit.code, bufferModule.Buffer.concat(stderr).toString()).toBe(0)
  if (parseError) {
    throw parseError
  }
  return output

  function waitForReport(uri: string, version?: number): Promise<void> {
    return new Promise((resolve, reject) => {
      const timeout = setTimeout(() => {
        child.kill()
        reject(new Error(`Missing diagnostics for ${uri} at version ${version ?? 'any'}`))
      }, 10_000)
      onReport = (report) => {
        if (report.params?.uri === uri && (version === undefined || version === report.params.version)) {
          clearTimeout(timeout)
          onReport = undefined
          resolve()
        }
      }
    })
  }

  function waitForResponse(id: number): Promise<JsonRpcMessage> {
    const existing = output.find(message => message.id === id)
    if (existing) {
      return Promise.resolve(existing)
    }
    return new Promise((resolve, reject) => {
      const timeout = setTimeout(() => {
        waiters.delete(id)
        reject(new Error(
          `language server did not respond to request ${id}\n${
            bufferModule.Buffer.concat(stderr).toString()
          }`,
        ))
      }, 10_000)
      waiters.set(id, (_message) => {
        clearTimeout(timeout)
        resolve(_message)
      })
    })
  }
}

function waitForExit(
  child: child_process.ChildProcessWithoutNullStreams,
): Promise<{ code: number | null }> {
  return new Promise((resolve, reject) => {
    const timeout = setTimeout(() => {
      child.kill('SIGKILL')
      reject(new Error('language server did not exit within 10 seconds'))
    }, 10_000)
    child.on('error', (error) => {
      clearTimeout(timeout)
      reject(error)
    })
    child.on('close', (code) => {
      clearTimeout(timeout)
      resolve({ code })
    })
  })
}

function encodeMessage(message: JsonRpcMessage): bufferModule.Buffer {
  const body = JSON.stringify(message)
  return bufferModule.Buffer.from(
    `Content-Length: ${bufferModule.Buffer.byteLength(body)}\r\n\r\n${body}`,
  )
}
