import * as buffer from 'node:buffer'
import child_process from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import url from 'node:url'
import { describe, expect, it } from 'vite-plus/test'

const NodeBuffer = buffer.Buffer
type NodeBufferType = InstanceType<typeof NodeBuffer>
const SERVER_PATH = path.resolve(__dirname, '../dist/bin.cjs')
const STDLIB_ROOT = path.resolve(__dirname, '../../../stdlib')
const URI = 'file:///stdlib-definition-test.tsp'

describe('std definitions over LSP', () => {
  it.each([
    STDLIB_ROOT,
    path.join(STDLIB_ROOT, 'std'),
  ])('jumps to declaration files from --stdlib-dir %s', async (directory) => {
    const source = [
      'import { Array as List } from "std/collections"',
      'import * as Std from "std"',
      'const list: List<Int> = new List()',
      'const target = Std.PlatformTarget.Windows',
      'const length = list.length',
      'const minimum = Std.Int.getMinValue()',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([[URI, source]]),
      request(2, 'textDocument/definition', {
        textDocument: { uri: URI },
        position: positionOf(source, 'List<Int'),
      }),
      request(3, 'textDocument/definition', {
        textDocument: { uri: URI },
        position: positionEndOf(source, 'PlatformTarget.Windows'),
      }),
      request(4, 'textDocument/definition', {
        textDocument: { uri: URI },
        position: positionEndOf(source, 'list.length'),
      }),
      request(5, 'textDocument/definition', {
        textDocument: { uri: URI },
        position: positionEndOf(source, 'Int.getMinValue'),
      }),
      request(6, 'textDocument/definition', {
        textDocument: { uri: URI },
        position: positionOf(source, 'std/collections"'),
      }),
      request(8, 'shutdown'),
      notification('exit', {}),
    ], directory)

    expect(result(output, 2)).toMatchObject({
      uri: fileUri('std/collections.d.tsp'),
      range: rangeOf(fs.readFileSync(file('std/collections.d.tsp'), 'utf8'), 'Array'),
    })
    expect(result(output, 3)).toMatchObject({
      uri: fileUri('index.d.tsp'),
      range: rangeWithin(
        fs.readFileSync(file('index.d.tsp'), 'utf8'),
        'Windows = "windows"',
        'Windows',
      ),
    })
    expect(result(output, 4)).toMatchObject({
      uri: fileUri('std/collections.d.tsp'),
      range: rangeWithin(
        fs.readFileSync(file('std/collections.d.tsp'), 'utf8'),
        'readonly length',
        'length',
      ),
    })
    expect(result(output, 5)).toMatchObject({
      uri: fileUri('index.d.tsp'),
      range: rangeWithin(
        fs.readFileSync(file('index.d.tsp'), 'utf8'),
        'static getMinValue()',
        'getMinValue',
      ),
    })
    expect(result(output, 6)).toEqual({
      uri: fileUri('std/collections.d.tsp'),
      range: {
        start: { line: 0, character: 0 },
        end: { line: 0, character: 0 },
      },
    })
  }, 15_000)

  it('resolves implicit prelude names to the same classes as explicit std exports', async () => {
    const emptyUri = 'file:///stdlib-prelude-empty.tsp'
    const source = [
      'import { String as Text } from "std";',
      'import * as Std from "std";',
      'const text: String = String("abc");',
      'const integer: Int = 1;',
      'const floating: Float = 1.25;',
      'const bool: Boolean = true;',
      'const expression: RegExp = null as RegExp;',
      'let record: Object;',
      'const alias: Text = text;',
      'const qualified: Std.Int = integer;',
      'function useLocal(): void {',
      '  class String {}',
      '  class Int {}',
      '  class Float {}',
      '  class Boolean {}',
      '  class RegExp {}',
      '  class Object {}',
      '  const localString: String = new String();',
      '  const localInt: Int = new Int();',
      '  const localFloat: Float = new Float();',
      '  const localBoolean: Boolean = new Boolean();',
      '  const localRegExp: RegExp = new RegExp();',
      '  const localObject: Object = new Object();',
      '}',
    ].join('\n')
    const names = ['String', 'Int', 'Float', 'Boolean', 'RegExp', 'Object']
    const references = [
      ...names.map(name => [`: ${name}`, name, name] as const),
      ['= String("abc")', 'String', 'String'],
      [': Text = text', 'Text', 'String'],
      ['Std.Int = integer', 'Int', 'Int'],
      ...names.map(name => [`new ${name}()`, name, name] as const),
    ] as const
    const textDocument = { uri: URI }
    const output = await runSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([
        [emptyUri, ''],
        [URI, source],
      ]),
      request(2, 'textDocument/completion', {
        textDocument: { uri: emptyUri },
        position: { line: 0, character: 0 },
      }),
      ...references.flatMap(([context, name], index) => {
        const id = 3 + index * 3
        const position = positionAtOffset(source, source.indexOf(context) + context.indexOf(name))
        return [
          request(id, 'textDocument/definition', { textDocument, position }),
          request(id + 1, 'textDocument/typeDefinition', { textDocument, position }),
          request(id + 2, 'textDocument/hover', { textDocument, position }),
        ]
      }),
      request(100, 'shutdown'),
      notification('exit', {}),
    ], STDLIB_ROOT)

    expect(result(output, 2)).toMatchObject({
      items: expect.arrayContaining(names.map(name => ({
        label: name,
        kind: 7,
        detail: `class ${name}`,
      }))),
    })

    const stdSource = fs.readFileSync(file('index.d.tsp'), 'utf8')
    for (const [index, [context, , className]] of references.entries()) {
      const id = 3 + index * 3
      const target = context.startsWith('new ')
        ? { uri: URI, range: rangeWithin(source, `class ${className} {}`, className) }
        : {
            uri: fileUri('index.d.tsp'),
            range: rangeForClass(stdSource, className),
          }
      expect(result(output, id), context).toEqual(target)
      expect(result(output, id + 1), context).toEqual(target)
      expect(result(output, id + 2), context).toMatchObject({
        contents: { value: expect.stringContaining(`\`\`\`tsp\nclass ${className}\n\`\`\``) },
      })
    }
  }, 15_000)

  it('uses std class declarations for primitive completion, hover and definition', async () => {
    const source = [
      'import { String as Text } from "std";',
      'import * as Std from "std";',
      'const text: Text = "abc";',
      'const amount = 1.25;',
      'const letter = text.charAt(0);',
      'const size = text.length;',
      'const units = text.codeUnits();',
      'const fromAlias = Text.fromCharCode(65);',
      'const fromPrelude = String.fromCharCode(66);',
      'const formatted = amount.toFixed(2);',
      'const finite = amount.isFinite();',
      'const epsilon = Std.Float.getEpsilon();',
      'const enabled: Boolean = true;',
      'const booleanText = enabled.toString();',
      'const integer: Int = 42;',
      'const integerText = integer.toString();',
      'const minimum = Std.Int.getMinValue();',
      'const expression: RegExp = null as RegExp;',
      'const escaped = RegExp.escape("x");',
    ].join('\n')
    const members = [
      ['text.charAt', 'String', 'charAt(index?: Int): String', 2],
      ['text.length', 'String', 'readonly length: Int', 5],
      ['text.codeUnits', 'String', 'codeUnits(): Iterable<Int>', 2],
      ['Text.fromCharCode', 'String', 'static fromCharCode(...codeUnits: Int[]): String', 2],
      ['String.fromCharCode', 'String', 'static fromCharCode(...codeUnits: Int[]): String', 2],
      ['amount.toFixed', 'Float', 'toFixed(fractionDigits?: Int): String', 2],
      ['amount.isFinite', 'Float', 'isFinite(): Boolean', 2],
      ['Std.Float.getEpsilon', 'Float', 'static getEpsilon(): Float', 2],
      ['enabled.toString', 'Boolean', 'toString(): String', 2],
      ['integer.toString', 'Int', 'toString(radix?: Int): String', 2],
      ['Std.Int.getMinValue', 'Int', 'static getMinValue(): Int', 2],
      ['RegExp.escape', 'RegExp', 'static escape(text: String): String', 2],
    ] as const
    const memberRequests = members.flatMap(([expression], index) => {
      const memberStart = source.indexOf(expression) + expression.lastIndexOf('.') + 1
      const textDocument = { uri: URI }
      const position = positionAtOffset(source, memberStart + 1)
      const id = 2 + index * 3
      return [
        request(id, 'textDocument/completion', {
          textDocument,
          position: positionAtOffset(source, memberStart),
        }),
        request(id + 1, 'textDocument/hover', { textDocument, position }),
        request(id + 2, 'textDocument/definition', { textDocument, position }),
      ]
    })
    const output = await runSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([[URI, source]]),
      ...memberRequests,
      request(99, 'textDocument/typeDefinition', {
        textDocument: { uri: URI },
        position: positionOf(source, 'amount ='),
      }),
      request(100, 'shutdown'),
      notification('exit', {}),
    ], STDLIB_ROOT)

    const stdSource = fs.readFileSync(file('index.d.tsp'), 'utf8')
    for (const [index, [expression, owner, signature, kind]] of members.entries()) {
      const id = 2 + index * 3
      const name = expression.slice(expression.lastIndexOf('.') + 1)
      expect(result(output, id), expression).toMatchObject({
        items: expect.arrayContaining([{ label: name, kind, detail: signature }]),
      })
      expect(result(output, id + 1), expression).toMatchObject({
        contents: { value: expect.stringContaining(`\`\`\`tsp\n${signature}\n\`\`\``) },
      })
      const ownerStart = stdSource.indexOf(`class ${owner} {`)
      const signatureStart = stdSource.indexOf(signature, ownerStart)
      const nameStart = signatureStart + signature.indexOf(name)
      expect(result(output, id + 2), expression).toEqual({
        uri: fileUri('index.d.tsp'),
        range: {
          start: positionAtOffset(stdSource, nameStart),
          end: positionAtOffset(stdSource, nameStart + name.length),
        },
      })
    }
    expect(result(output, 99)).toEqual({
      uri: fileUri('index.d.tsp'),
      range: rangeWithin(stdSource, 'export declare class Float', 'Float'),
    })

    for (const [index, forbidden] of [
      [0, ['constructor']],
      [3, ['constructor']],
      [5, ['constructor']],
      [6, ['constructor']],
    ] as const) {
      const completion = result(output, 2 + index * 3) as { items: Array<{ label: string }> }
      for (const label of forbidden) {
        expect(completion.items.map(item => item.label)).not.toContain(label)
      }
    }
  }, 15_000)

  it('resolves merged AST factory members by owner without duplicate JSDoc', async () => {
    const source = [
      'import { CallExpression, Diagnostic, FunctionDeclaration, Identifier } from "std/ast"',
      'export macro Test(node: FunctionDeclaration) {',
      '  const id: Identifier = Identifier.create("test")',
      '  const diagnostic: Diagnostic = Diagnostic.create("msg")',
      '  const call: CallExpression = CallExpression.create(id)',
      '  return node',
      '}',
      '',
    ].join('\n')
    const textDocument = { uri: URI }
    const createPosition = (receiver: string) => positionAtOffset(
      source,
      source.indexOf(`${receiver}.create`) + receiver.length + 1 + 2,
    )
    const output = await runSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([[URI, source]]),
      request(2, 'textDocument/hover', { textDocument, position: createPosition('Identifier') }),
      request(3, 'textDocument/hover', { textDocument, position: createPosition('Diagnostic') }),
      request(4, 'textDocument/hover', { textDocument, position: createPosition('CallExpression') }),
      request(5, 'textDocument/definition', { textDocument, position: createPosition('Identifier') }),
      request(6, 'textDocument/definition', { textDocument, position: createPosition('Diagnostic') }),
      request(7, 'textDocument/definition', { textDocument, position: createPosition('CallExpression') }),
      request(8, 'shutdown'),
      notification('exit', {}),
    ], STDLIB_ROOT)

    const astSource = fs.readFileSync(file('std/ast.d.tsp'), 'utf8')
    const cases = [
      {
        hoverId: 2,
        definitionId: 5,
        signature: 'export function create(name: String, unique?: Boolean): Identifier',
        hoverSignature: 'function Identifier.create(name: String, unique?: Boolean): Identifier',
        jsdoc: 'Creates an identifier node.',
        forbidden: 'Creates a diagnostic value.',
      },
      {
        hoverId: 3,
        definitionId: 6,
        signature: 'export function create(message: String, severity?: DiagnosticSeverity, code?: String, node?: Node): Diagnostic',
        hoverSignature: 'function Diagnostic.create(message: String, severity?: DiagnosticSeverity, code?: String, node?: Node): Diagnostic',
        jsdoc: 'Creates a diagnostic value.',
        forbidden: 'Creates an identifier node.',
      },
      {
        hoverId: 4,
        definitionId: 7,
        signature: 'export function create(callee: Expression, arguments?: Expression[], typeArguments?: TypeNode[]): CallExpression',
        hoverSignature: 'function CallExpression.create(callee: Expression, arguments?: Expression[], typeArguments?: TypeNode[]): CallExpression',
        jsdoc: 'Creates a call expression node.',
        forbidden: 'Creates an identifier node.',
      },
    ] as const
    for (const testCase of cases) {
      const hover = hoverText(output, testCase.hoverId)
      expect(hover).toContain(`\`\`\`tsp\n${testCase.hoverSignature}\n\`\`\``)
      expect(hover.split(testCase.jsdoc), testCase.signature).toHaveLength(2)
      expect(hover).not.toContain(testCase.forbidden)
      expect(result(output, testCase.definitionId), testCase.signature).toEqual({
        uri: fileUri('std/ast.d.tsp'),
        range: rangeWithin(astSource, testCase.signature, 'create'),
      })
    }
  }, 15_000)

  it('resolves Node, Readonly nodes, and async macro declarations', async () => {
    const source = [
      'import { Identifier, Node, ReadonlyIdentifier } from "std/ast"',
      '',
      'export async macro Rewrite(node: Node) {',
      '  const id: ReadonlyIdentifier = Identifier.create("renamed")',
      '  return node',
      '}',
      '',
      '@Rewrite',
      'export function target(): void {}',
      '',
    ].join('\n')
    const textDocument = { uri: URI }
    const output = await runSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([[URI, source]]),
      request(2, 'textDocument/hover', {
        textDocument,
        position: positionAtOffset(source, source.indexOf('node: Node') + 'node: '.length),
      }),
      request(3, 'textDocument/definition', {
        textDocument,
        position: positionAtOffset(source, source.indexOf('node: Node') + 'node: '.length),
      }),
      request(4, 'textDocument/hover', {
        textDocument,
        position: positionAtOffset(source, source.indexOf(': ReadonlyIdentifier') + ': '.length),
      }),
      request(5, 'textDocument/definition', {
        textDocument,
        position: positionAtOffset(source, source.indexOf(': ReadonlyIdentifier') + ': '.length),
      }),
      request(6, 'textDocument/hover', {
        textDocument,
        position: positionAtOffset(source, source.indexOf('macro Rewrite') + 'macro '.length),
      }),
      request(7, 'textDocument/definition', {
        textDocument,
        position: positionAtOffset(source, source.indexOf('@Rewrite') + 1),
      }),
      request(8, 'shutdown'),
      notification('exit', {}),
    ], STDLIB_ROOT)

    const astSource = fs.readFileSync(file('std/ast.d.tsp'), 'utf8')
    const nodeHover = hoverText(output, 2)
    expect(nodeHover).toContain('```tsp\ninterface Node\n```')
    expect(result(output, 3)).toEqual({
      uri: fileUri('std/ast.d.tsp'),
      range: rangeWithin(astSource, 'export interface Node extends Cloneable, ReadonlyNode', 'Node'),
    })
    const readonlyHover = hoverText(output, 4)
    expect(readonlyHover).toContain('```tsp\ninterface ReadonlyIdentifier\n```')
    expect(result(output, 5)).toEqual({
      uri: fileUri('std/ast.d.tsp'),
      range: rangeWithin(astSource, 'export interface ReadonlyIdentifier extends ReadonlyExpression', 'ReadonlyIdentifier'),
    })
    expect(hoverText(output, 6)).toContain('Rewrite')
    expect(result(output, 7)).toEqual({
      uri: URI,
      range: rangeWithin(source, 'export async macro Rewrite', 'Rewrite'),
    })
  }, 15_000)

  it('stays responsive on the large std/ast declaration file', async () => {
    const astSource = fs.readFileSync(file('std/ast.d.tsp'), 'utf8')
    expect(astSource.split('\n').length).toBeGreaterThan(5000)
    const astUri = fileUri('std/ast.d.tsp')
    const createLineOffset = astSource.indexOf('export function create(name: String, unique?: Boolean): Identifier')
    const createPosition = positionAtOffset(
      astSource,
      createLineOffset + 'export function '.length + 2,
    )
    const returnTypePosition = positionAtOffset(
      astSource,
      createLineOffset + 'export function create(name: String, unique?: Boolean): '.length,
    )
    const lastLine = astSource.split('\n').length - 1
    const started = Date.now()
    const output = await runSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([[astUri, astSource]]),
      request(2, 'textDocument/hover', {
        textDocument: { uri: astUri },
        position: createPosition,
      }),
      request(3, 'textDocument/definition', {
        textDocument: { uri: astUri },
        position: returnTypePosition,
      }),
      request(4, 'textDocument/inlayHint', {
        textDocument: { uri: astUri },
        range: {
          start: { line: 0, character: 0 },
          end: { line: lastLine, character: 0 },
        },
      }),
      request(5, 'textDocument/semanticTokens/full', {
        textDocument: { uri: astUri },
      }),
      request(6, 'shutdown'),
      notification('exit', {}),
    ], STDLIB_ROOT, 30_000)
    const elapsed = Date.now() - started

    expect(hoverText(output, 2)).toContain('function create(name: String, unique?: Boolean): Identifier')
    expect(result(output, 3)).toEqual({
      uri: astUri,
      range: rangeWithin(astSource, 'export namespace Identifier {', 'Identifier'),
    })
    expect(Array.isArray(result(output, 4))).toBe(true)
    const semanticTokens = result(output, 5) as { data?: number[] } | null
    expect(semanticTokens?.data?.length).toBeGreaterThan(0)
    expect(elapsed).toBeLessThan(10_000)
  }, 30_000)
})

function hoverText(output: JsonRpcMessage[], id: number): string {
  const message = output.find(candidate => candidate.id === id)
  const contents = (message?.result as { contents?: { value?: string } } | null)?.contents
  return contents?.value ?? ''
}

function file(relative: string): string {
  if (relative.startsWith('std/')) {
    return path.join(STDLIB_ROOT, relative)
  }
  return path.join(STDLIB_ROOT, 'std', relative)
}

function fileUri(relative: string): string {
  return url.pathToFileURL(file(relative)).href
}

function result(output: JsonRpcMessage[], id: number): unknown {
  return output.find(message => message.id === id)?.result
}

function positionOf(source: string, text: string): { line: number, character: number } {
  const offset = source.indexOf(text)
  if (offset < 0) {
    throw new Error(`Missing ${text}`)
  }
  return positionAtOffset(source, offset)
}

function positionEndOf(source: string, text: string): { line: number, character: number } {
  const offset = source.indexOf(text)
  if (offset < 0) {
    throw new Error(`Missing ${text}`)
  }
  return positionAtOffset(source, offset + text.length - 1)
}

function positionAtOffset(source: string, offset: number): { line: number, character: number } {
  const before = source.slice(0, offset)
  return {
    line: before.split('\n').length - 1,
    character: offset - (before.lastIndexOf('\n') + 1),
  }
}

function rangeOf(source: string, text: string): unknown {
  const offset = source.indexOf(text)
  if (offset < 0) {
    throw new Error(`Missing ${text}`)
  }
  return rangeAtOffset(source, offset, text.length)
}

function rangeWithin(source: string, context: string, text: string): unknown {
  const contextOffset = source.indexOf(context)
  if (contextOffset < 0) {
    throw new Error(`Missing ${context}`)
  }
  const offset = contextOffset + context.indexOf(text)
  return rangeAtOffset(source, offset, text.length)
}

function rangeForClass(source: string, className: string): unknown {
  const match = new RegExp(`^export declare class ${className}(?![\\w$])`, 'm').exec(source)
  if (!match) {
    throw new Error(`Missing class ${className}`)
  }
  const offset = match.index + match[0].lastIndexOf(className)
  return rangeAtOffset(source, offset, className.length)
}

function rangeAtOffset(source: string, offset: number, length: number): unknown {
  const start = positionAtOffset(source, offset)
  return {
    start,
    end: { line: start.line, character: start.character + length },
  }
}

function request(id: number, method: string, params?: unknown): JsonRpcMessage {
  return { jsonrpc: '2.0', id, method, ...(params === undefined ? {} : { params }) }
}

function notification(method: string, params?: unknown): JsonRpcMessage {
  return { jsonrpc: '2.0', method, ...(params === undefined ? {} : { params }) }
}

function openDocuments(documents: Array<[string, string]>): JsonRpcMessage[] {
  return documents.map(([uri, text]) => notification('textDocument/didOpen', {
    textDocument: { uri, languageId: 'tsp', version: 1, text },
  }))
}

async function runSession(
  messages: JsonRpcMessage[],
  stdlibRoot: string,
  timeoutMs = 10_000,
): Promise<JsonRpcMessage[]> {
  const child = child_process.spawn(
    process.execPath,
    [SERVER_PATH, '--stdlib-dir', stdlibRoot],
    { stdio: ['pipe', 'pipe', 'pipe'] },
  )
  const output: JsonRpcMessage[] = []
  let buffer = NodeBuffer.alloc(0)
  let stderr = ''
  child.stderr.on('data', (chunk: NodeBufferType) => {
    stderr += chunk.toString()
  })
  child.stdout.on('data', (chunk: NodeBufferType) => {
    buffer = NodeBuffer.concat([buffer, chunk])
    while (true) {
      const headerEnd = buffer.indexOf('\r\n\r\n')
      if (headerEnd < 0) {
        break
      }
      const length = Number(/Content-Length:\s*(\d+)/i.exec(buffer.subarray(0, headerEnd).toString())?.[1])
      if (!Number.isFinite(length)) {
        break
      }
      const bodyStart = headerEnd + 4
      if (buffer.length < bodyStart + length) {
        break
      }
      output.push(JSON.parse(buffer.subarray(bodyStart, bodyStart + length).toString()) as JsonRpcMessage)
      buffer = buffer.subarray(bodyStart + length)
    }
  })
  for (const message of messages) {
    child.stdin.write(encode(message))
  }
  const code = await new Promise<number | null>((resolve, reject) => {
    const timeout = setTimeout(() => {
      child.kill('SIGKILL')
      reject(new Error(`language server timed out: ${stderr}`))
    }, timeoutMs)
    child.on('error', reject)
    child.on('close', (value) => {
      clearTimeout(timeout)
      resolve(value)
    })
  })
  expect(code, stderr).toBe(0)
  return output
}

function encode(message: JsonRpcMessage): NodeBufferType {
  const body = JSON.stringify(message)
  return NodeBuffer.from(`Content-Length: ${NodeBuffer.byteLength(body)}\r\n\r\n${body}`)
}

interface JsonRpcMessage {
  jsonrpc: string
  id?: number
  method?: string
  params?: unknown
  result?: unknown
}
