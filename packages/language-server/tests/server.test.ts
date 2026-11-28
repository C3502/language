import bufferModule from 'node:buffer'

import child_process from 'node:child_process'
import path from 'node:path'
import { describe, expect, it } from 'vite-plus/test'

const SERVER_PATH = path.resolve(__dirname, '../dist/bin.cjs')
const URI = 'file:///language-server-test.tsp'

describe('tsp language server', () => {
  it('serves diagnostics and queries over stdio', async () => {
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
            text: 'const value = 1;\nconst copy = value;\n',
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
    ).toBe(1)
    expect(initialize?.result?.serverInfo?.name).toBe(
      'tsp-language-server',
    )

    const diagnostics = output.filter(
      message =>
        message.method === 'textDocument/publishDiagnostics',
    )
    expect(diagnostics).toHaveLength(2)
    expect(diagnostics[0]?.params?.diagnostics?.length).toBeGreaterThan(0)
    expect(diagnostics[1]?.params?.diagnostics).toEqual([])

    const hover = output.find(message => message.id === 2)
    expect(hover?.result?.contents?.value).toContain('value')

    const references = output.find(message => message.id === 3)
    expect(references?.result).toHaveLength(2)

    const shutdown = output.find(message => message.id === 4)
    expect(shutdown?.result).toBeNull()
  }, 15_000)
})

interface JsonRpcMessage {
  jsonrpc?: string
  id?: number
  method?: string
  result?: any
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
  const child = child_process.spawn(process.execPath, [SERVER_PATH], {
    stdio: ['pipe', 'pipe', 'pipe'],
  })
  const output = collectMessages(child)
  const stderr: bufferModule.Buffer[] = []
  child.stderr.on('data', (chunk: bufferModule.Buffer) => stderr.push(chunk))

  for (const message of messages) {
    child.stdin.write(encodeMessage(message))
  }

  const exit = await waitForExit(child)
  expect(exit.code, bufferModule.Buffer.concat(stderr).toString()).toBe(0)
  return output
}

function collectMessages(
  child: child_process.ChildProcessWithoutNullStreams,
): Promise<JsonRpcMessage[]> {
  return new Promise((resolve, reject) => {
    const chunks: bufferModule.Buffer[] = []
    child.stdout.on('data', (chunk: bufferModule.Buffer) => chunks.push(chunk))
    child.on('error', reject)
    child.on('close', () => {
      try {
        resolve(parseMessages(bufferModule.Buffer.concat(chunks)))
      }
      catch (error) {
        reject(error)
      }
    })
  })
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

function parseMessages(buffer: bufferModule.Buffer): JsonRpcMessage[] {
  const messages: JsonRpcMessage[] = []
  let offset = 0
  while (offset < buffer.length) {
    const headerEnd = buffer.indexOf('\r\n\r\n', offset)
    if (headerEnd === -1) {
      throw new Error('missing LSP header terminator')
    }
    const header = buffer.subarray(offset, headerEnd).toString()
    const length = Number(
      /Content-Length:\s*(\d+)/i.exec(header)?.[1],
    )
    if (!Number.isFinite(length)) {
      throw new TypeError(`missing Content-Length in ${header}`)
    }
    const bodyStart = headerEnd + 4
    const bodyEnd = bodyStart + length
    messages.push(
      JSON.parse(buffer.subarray(bodyStart, bodyEnd).toString()),
    )
    offset = bodyEnd
  }
  return messages
}
