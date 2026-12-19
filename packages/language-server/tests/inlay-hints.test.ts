import bufferModule from 'node:buffer'

import child_process from 'node:child_process'
import path from 'node:path'
import process from 'node:process'
import { describe, expect, it } from 'vite-plus/test'

const SERVER_PATH = path.resolve(__dirname, '../dist/bin.cjs')
const URI = 'file:///inlay-hints.tsp'
const INVALID_URI = 'file:///inlay-hints-invalid.tsp'
const MISSING_URI = 'file:///inlay-hints-missing.tsp'

interface Position {
  line: number
  character: number
}

interface Range {
  start: Position
  end: Position
}

interface JsonRpcMessage {
  jsonrpc?: string
  id?: number
  method?: string
  result?: unknown
  error?: unknown
  params?: unknown
}

interface InlayHint {
  position: Position
  label: string
  kind?: number
  paddingRight?: boolean
}

describe('tsp language server inlay hints', () => {
  it('shows macro body inference in signatures and at the end of the parameter list', async () => {
    const source = [
      'import type { NamespaceDeclaration, FunctionDeclaration } from "std/ast"',
      '/* 😀 */ export macro Describe(target: NamespaceDeclaration) { return target }',
      'macro Keep<T extends FunctionDeclaration>(target: T) { const copy = target; return copy }',
      `macro Splice<T extends FunctionDeclaration>(target: T) { return quote { \${target} } }`,
      'macro Switch<T extends FunctionDeclaration>(target: T, keep: Boolean) { if (keep) { return target }; return quote { class Replacement {} } }',
      'macro Drop(target: FunctionDeclaration) {}',
      'macro Pick(target: FunctionDeclaration, keep: Boolean) { if (keep) { return target }; return quote { class Replacement {} } }',
      'macro Typed(target: FunctionDeclaration): FunctionDeclaration { return target }',
      'macro Nested(target: FunctionDeclaration) { const make = () => quote { class Inner {} }; const block = () => { return quote { class Other {} } }; return target }',
      '@Describe export namespace Kept {}',
    ].join('\n')
    const textDocument = { uri: URI }
    const output = await runSession([
      initialize(1),
      notification('initialized', {}),
      openDocument(URI, source),
      request(2, 'textDocument/inlayHint', { textDocument, range: fullRange(source) }),
      request(3, 'textDocument/hover', { textDocument, position: endOf(source, '@Desc') }),
      request(4, 'shutdown'),
      notification('exit', {}),
    ])
    const hints = result(output, 2) as InlayHint[]
    for (const [signature, type] of [
      ['Describe(target: NamespaceDeclaration)', 'NamespaceDeclaration'],
      ['Keep<T extends FunctionDeclaration>(target: T)', 'T'],
      ['Splice<T extends FunctionDeclaration>(target: T)', 'T'],
      ['Switch<T extends FunctionDeclaration>(target: T, keep: Boolean)', 'Declaration'],
      ['Drop(target: FunctionDeclaration)', 'void'],
      ['Pick(target: FunctionDeclaration, keep: Boolean)', 'Declaration'],
      ['Nested(target: FunctionDeclaration)', 'FunctionDeclaration'],
      ['const make = ()', 'Expression'],
      ['const block = ()', 'Expression'],
    ] as const) {
      expect(hints).toContainEqual({ position: endOf(source, signature), label: `: ${type}`, kind: 1 })
    }
    expect(hints.map(hint => hint.position)).not.toContainEqual(endOf(source, 'Typed(target: FunctionDeclaration)'))
    expect(result(output, 3)).toMatchObject({ contents: { value: expect.stringContaining('Describe(target: NamespaceDeclaration): NamespaceDeclaration') } })
  })

  it('shows inferred callback returns and propagates them through then chains', async () => {
    const source = [
      'import { Promise } from "std/async"',
      'const empty = new Promise().then((value) => {})',
      'const mapped = Promise.resolve(1).then((number) => { return "text" })',
      'const chained = mapped.then(text => text.length)',
      'const explicit = mapped.then((text): Int => text.length)',
      'function map<T, U>(item: T, callback: (arg: T) => U): U { return callback(item) }',
      'const lifted = map(1, async (item) => { return item })',
    ].join('\n')
    const output = await runSession([
      initialize(1),
      notification('initialized', {}),
      openDocument(URI, source),
      request(2, 'textDocument/inlayHint', { textDocument: { uri: URI }, range: fullRange(source) }),
      request(3, 'shutdown'),
      notification('exit', {}),
    ])
    const hints = result(output, 2) as InlayHint[]
    for (const [needle, type] of [
      ['(value)', 'void'],
      ['(number)', 'String'],
      ['mapped.then(text', 'Int'],
      ['const empty', 'Promise<void, never>'],
      ['const mapped', 'Promise<String, never>'],
      ['const chained', 'Promise<Int, never>'],
      ['async (item)', 'Promise<Int, never>'],
      ['const lifted', 'Promise<Int, never>'],
    ] as const) {
      expect(hints).toContainEqual({ position: endOf(source, needle), label: `: ${type}`, kind: 1 })
    }
    expect(hints.map(hint => hint.position)).not.toContainEqual(endOf(source, '(text)'))
  })

  it('serves inferred let and const types with UTF-16 positions', async () => {
    const source = [
      'const count = 1; const emoji = "😀"; let after = count;',
      'let explicit: Int = 1;',
      '',
    ].join('\n')
    const countEnd = endOf(source, 'count')
    const emojiEnd = endOf(source, 'emoji')
    const afterEnd = endOf(source, 'after')

    const output = await runSession([
      initialize(1),
      notification('initialized', {}),
      openDocument(URI, source),
      request(2, 'textDocument/inlayHint', {
        textDocument: { uri: URI },
        range: fullRange(source),
      }),
      request(3, 'textDocument/inlayHint', {
        textDocument: { uri: URI },
        range: {
          start: positionAtOffset(source, source.indexOf('let explicit')),
          end: positionAtOffset(source, source.length),
        },
      }),
      request(4, 'shutdown'),
      notification('exit', {}),
    ])

    expect(result(output, 1)).toMatchObject({
      capabilities: {
        inlayHintProvider: true,
      },
    })

    const hints = result(output, 2) as InlayHint[]
    expect(hints.map(hint => hint.label)).toEqual([
      ': Int',
      ': String',
      ': Int',
    ])
    expect(hints.map(hint => hint.kind)).toEqual([1, 1, 1])
    expect(hints[0]?.position).toEqual(countEnd)
    expect(hints[1]?.position).toEqual(emojiEnd)
    expect(hints[2]?.position).toEqual(afterEnd)
    expect(hints.some(hint => hint.position.line === 1)).toBe(false)
    expect(result(output, 3)).toEqual([])
  }, 15_000)

  it('serves parameter names for calls and skips spreads', async () => {
    const source = [
      'function format(value: Int, prefix?: String, ...rest: Boolean[]): String { return "" }',
      'format(1, "x", true, false)',
      'class Box {',
      '  constructor(value: Int = 1, label?: String) {}',
      '  render(value: Int, suffix?: String) {}',
      '}',
      'new Box(1, "x")',
      'const box: Box = new Box()',
      'box.render(1, "x")',
      'function execute(callback: () => void): void { callback() }',
      'execute(() => {})',
      'execute {',
      '}',
      'function pair(first: Int, second: Int): void {}',
      'const values: Int[] = [1, 2]',
      'pair(...values)',
      'pair(1, 2)',
      'class Service {',
      '  run(callback: () => void): void { callback() }',
      '}',
      'const service: Service = new Service()',
      'service.run {',
      '}',
      '',
    ].join('\n')
    const output = await runSession([
      initialize(1),
      notification('initialized', {}),
      openDocument(URI, source),
      request(2, 'textDocument/inlayHint', {
        textDocument: { uri: URI },
        range: fullRange(source),
      }),
      request(3, 'shutdown'),
      notification('exit', {}),
    ])

    const hints = result(output, 2) as InlayHint[]
    expect(hints.map(hint => hint.label)).toEqual([
      'value:',
      'prefix:',
      'rest:',
      'rest:',
      'value:',
      'label:',
      'value:',
      'suffix:',
      'callback:',
      'callback:',
      'first:',
      'second:',
      'callback:',
    ])
    expect(hints.every(hint => hint.kind === 2)).toBe(true)
    expect(hints.every(hint => hint.paddingRight === true)).toBe(true)
    expect(hints.map(hint => hint.position)).toEqual([
      positionAtOffset(source, source.indexOf('format(1') + 'format('.length),
      positionAtOffset(source, nthOffset(source, '"x"', 0)),
      positionAtOffset(source, nthOffset(source, 'true', 0)),
      positionAtOffset(source, nthOffset(source, 'false', 0)),
      positionAtOffset(source, source.indexOf('new Box(1') + 'new Box('.length),
      positionAtOffset(source, nthOffset(source, '"x"', 1)),
      positionAtOffset(source, source.indexOf('render(1') + 'render('.length),
      positionAtOffset(source, nthOffset(source, '"x"', 2)),
      positionAtOffset(source, source.indexOf('execute(() =>') + 'execute('.length),
      positionAtOffset(source, source.indexOf('execute {') + 'execute '.length),
      positionAtOffset(source, source.indexOf('pair(1') + 'pair('.length),
      positionAtOffset(source, source.indexOf('pair(1') + 'pair('.length + 3),
      positionAtOffset(
        source,
        source.indexOf('service.run {') + 'service.run '.length,
      ),
    ])
  }, 15_000)

  it('returns no hints for parse failures, missing, and closed documents', async () => {
    const source = 'const count = 1;\n'
    const output = await runSession([
      initialize(1),
      notification('initialized', {}),
      openDocument(URI, source),
      openDocument(INVALID_URI, 'const broken = ;\n'),
      request(2, 'textDocument/inlayHint', {
        textDocument: { uri: INVALID_URI },
        range: fullRange('const broken = ;\n'),
      }),
      request(3, 'textDocument/inlayHint', {
        textDocument: { uri: MISSING_URI },
        range: {
          start: { line: 0, character: 0 },
          end: { line: 0, character: 0 },
        },
      }),
      notification('textDocument/didClose', {
        textDocument: { uri: URI },
      }),
      request(4, 'textDocument/inlayHint', {
        textDocument: { uri: URI },
        range: fullRange(source),
      }),
      request(5, 'shutdown'),
      notification('exit', {}),
    ])

    expect(result(output, 2)).toEqual([])
    expect(result(output, 3)).toEqual([])
    expect(result(output, 4)).toEqual([])
  }, 15_000)

  it('keeps previous inlay hints while the current line is incomplete', async () => {
    const source = [
      'function format(value: Int): String { return "" }',
      'const answer = format(1)',
      '',
    ].join('\n')
    const incomplete = `${source}const`
    const output = await runSession([
      initialize(1),
      notification('initialized', {}),
      openDocument(URI, source),
      request(2, 'textDocument/inlayHint', {
        textDocument: { uri: URI },
        range: fullRange(source),
      }),
      notification('textDocument/didChange', {
        textDocument: { uri: URI, version: 2 },
        contentChanges: [{ text: incomplete }],
      }),
      request(3, 'textDocument/inlayHint', {
        textDocument: { uri: URI },
        range: fullRange(incomplete),
      }),
      request(4, 'shutdown'),
      notification('exit', {}),
    ])

    const labels = (id: number) =>
      (result(output, id) as InlayHint[]).map(hint => hint.label)
    expect(labels(2)).toEqual([': String', 'value:'])
    expect(labels(3)).toEqual([': String', 'value:'])
  }, 15_000)
})

function initialize(id: number): JsonRpcMessage {
  return request(id, 'initialize', {
    processId: null,
    rootUri: null,
    capabilities: {},
    workspaceFolders: null,
  })
}

function openDocument(uri: string, text: string): JsonRpcMessage {
  return notification('textDocument/didOpen', {
    textDocument: {
      uri,
      version: 1,
      languageId: 'tsp',
      text,
    },
  })
}

function fullRange(source: string): Range {
  return {
    start: { line: 0, character: 0 },
    end: positionAtOffset(source, source.length),
  }
}

function endOf(source: string, text: string): Position {
  return positionAtOffset(source, source.indexOf(text) + text.length)
}

function positionAtOffset(source: string, offset: number): Position {
  const lines = source.slice(0, offset).split('\n')
  return {
    line: lines.length - 1,
    character: lines.at(-1)?.length ?? 0,
  }
}

function nthOffset(
  source: string,
  text: string,
  occurrence: number,
): number {
  let offset = -1
  for (let index = 0; index <= occurrence; index += 1) {
    offset = source.indexOf(text, offset + 1)
  }
  return offset
}

function result(output: JsonRpcMessage[], id: number): unknown {
  return output.find(message => message.id === id)?.result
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
  const child = child_process.spawn(process.execPath, [SERVER_PATH], {
    stdio: ['pipe', 'pipe', 'pipe'],
  })
  const output: JsonRpcMessage[] = []
  const stderr: bufferModule.Buffer[] = []
  const waiters = new Map<number, (message: JsonRpcMessage) => void>()
  let buffer = bufferModule.Buffer.alloc(0)
  let parseError: Error | undefined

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
        if (message.id !== undefined) {
          waiters.get(message.id)?.(message)
          waiters.delete(message.id)
        }
      }
    }
    catch (error) {
      parseError = error instanceof Error ? error : new Error(String(error))
      child.kill()
    }
  })

  for (const message of messages) {
    child.stdin.write(encodeMessage(message))
  }
  await Promise.all(
    messages.flatMap(message =>
      message.id === undefined || message.method === 'shutdown'
        ? []
        : [waitForResponse(message.id)],
    ),
  )

  const exit = await waitForExit(child)
  expect(exit.code, bufferModule.Buffer.concat(stderr).toString()).toBe(0)
  if (parseError) {
    throw parseError
  }
  return output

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
      waiters.set(id, (message) => {
        clearTimeout(timeout)
        resolve(message)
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
