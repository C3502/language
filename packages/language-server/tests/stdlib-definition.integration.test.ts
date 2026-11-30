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
      'const list: List<Number> = new List()',
      'const target = Std.PlatformTarget.Windows',
      'const length = list.length',
      'const report = Std.Object.is(1, 1)',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', { capabilities: {} }),
      notification('initialized', {}),
      ...openDocuments([[URI, source]]),
      request(2, 'textDocument/definition', {
        textDocument: { uri: URI },
        position: positionOf(source, 'List<Number'),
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
        position: positionEndOf(source, 'Object.is'),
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
      range: rangeOf(fs.readFileSync(file('index.d.tsp'), 'utf8'), 'Windows'),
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
        'static is(',
        'is',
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
})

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
    }, 10_000)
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
