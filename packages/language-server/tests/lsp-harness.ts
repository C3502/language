import buffer from 'node:buffer'
import child_process from 'node:child_process'
import path from 'node:path'
import process from 'node:process'

const SERVER_PATH = path.resolve(__dirname, '../dist/bin.cjs')

export interface JsonRpcMessage {
  jsonrpc?: string
  id?: number
  method?: string
  result?: any
  error?: any
  params?: any
}

export interface LspPosition {
  line: number
  character: number
}

/**
 * Minimal JSON-RPC client used by the language-server test suites. It keeps a
 * single server process alive so completion latency can be measured without
 * paying the process start-up cost on every request.
 */
export class LspSession {
  private readonly child: child_process.ChildProcessWithoutNullStreams
  private buffer: buffer.Buffer = buffer.Buffer.alloc(0)
  private readonly pending = new Map<number, (message: JsonRpcMessage) => void>()
  private nextId = 1
  readonly stderr: string[] = []
  readonly notifications: JsonRpcMessage[] = []

  constructor() {
    this.child = child_process.spawn(process.execPath, [SERVER_PATH], {
      stdio: ['pipe', 'pipe', 'pipe'],
    })
    this.child.stderr.on('data', (chunk: buffer.Buffer) => {
      this.stderr.push(chunk.toString())
    })
    this.child.stdout.on('data', (chunk: buffer.Buffer) => {
      this.buffer = buffer.Buffer.concat([this.buffer, chunk])
      this.drain()
    })
  }

  private drain(): void {
    while (true) {
      const headerEnd = this.buffer.indexOf('\r\n\r\n')
      if (headerEnd === -1) {
        break
      }
      const header = this.buffer.subarray(0, headerEnd).toString()
      const length = Number(/Content-Length:\s*(\d+)/i.exec(header)?.[1])
      if (!Number.isFinite(length)) {
        throw new TypeError(`missing Content-Length in ${header}`)
      }
      const bodyStart = headerEnd + 4
      const bodyEnd = bodyStart + length
      if (this.buffer.length < bodyEnd) {
        break
      }
      const message = JSON.parse(
        this.buffer.subarray(bodyStart, bodyEnd).toString(),
      ) as JsonRpcMessage
      this.buffer = this.buffer.subarray(bodyEnd)
      if (message.id !== undefined) {
        const resolve = this.pending.get(message.id)
        if (resolve) {
          this.pending.delete(message.id)
          resolve(message)
        }
      }
      else if (message.method) {
        this.notifications.push(message)
      }
    }
  }

  private write(message: JsonRpcMessage): void {
    const json = JSON.stringify(message)
    this.child.stdin.write(
      `Content-Length: ${buffer.Buffer.byteLength(json)}\r\n\r\n${json}`,
    )
  }

  notify(method: string, params?: unknown): void {
    this.write({ jsonrpc: '2.0', method, ...(params === undefined ? {} : { params }) })
  }

  request(method: string, params?: unknown): Promise<JsonRpcMessage> {
    const id = this.nextId++
    return new Promise((resolve) => {
      this.pending.set(id, resolve)
      this.write({
        jsonrpc: '2.0',
        id,
        method,
        ...(params === undefined ? {} : { params }),
      })
    })
  }

  async initialize(capabilities: unknown = {}): Promise<JsonRpcMessage> {
    const response = await this.request('initialize', {
      capabilities,
      processId: process.pid,
      rootUri: null,
    })
    this.notify('initialized', {})
    return response
  }

  open(uri: string, text: string): void {
    this.notify('textDocument/didOpen', {
      textDocument: { uri, version: 1, languageId: 'tsp', text },
    })
  }

  async completion(uri: string, position: LspPosition): Promise<any[]> {
    const message = await this.request('textDocument/completion', {
      textDocument: { uri },
      position,
    })
    if (message.error) {
      throw new Error(`completion failed: ${JSON.stringify(message.error)}`)
    }
    return message.result?.items ?? []
  }

  async hover(uri: string, position: LspPosition): Promise<string | undefined> {
    const result = await this.hoverResult(uri, position)
    return result?.contents?.value
  }

  async hoverResult(uri: string, position: LspPosition): Promise<any> {
    const message = await this.request('textDocument/hover', {
      textDocument: { uri },
      position,
    })
    if (message.error) {
      throw new Error(`hover failed: ${JSON.stringify(message.error)}`)
    }
    return message.result
  }

  async definition(uri: string, position: LspPosition): Promise<any> {
    const message = await this.request('textDocument/definition', {
      textDocument: { uri },
      position,
    })
    return message.result
  }

  async close(): Promise<void> {
    await this.request('shutdown')
    this.notify('exit', {})
    this.child.kill()
  }
}

export function positionOf(source: string, text: string, occurrence = 0): LspPosition {
  let offset = -1
  for (let index = 0; index <= occurrence; index += 1) {
    offset = source.indexOf(text, offset + 1)
  }
  if (offset < 0) {
    throw new Error(`text ${text} not found in source`)
  }
  const lines = source.slice(0, offset).split('\n')
  return {
    line: lines.length - 1,
    character: lines.at(-1)?.length ?? 0,
  }
}

export function afterText(
  source: string,
  text: string,
  occurrence = 0,
): LspPosition {
  const position = positionOf(source, text, occurrence)
  return {
    line: position.line,
    character: position.character + text.length,
  }
}
