import bufferModule from 'node:buffer'

import child_process from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import url from 'node:url'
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

  it('publishes stable diagnostic codes and phases', async () => {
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
          text: 'const value = maybe!;\n',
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
      'removed-syntax',
    )
    expect(diagnostics?.params?.diagnostics?.[0]?.data?.phase).toBe(
      'parse',
    )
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
      'export const answer = 42;\nexport default function create(): Number { return answer; }\n',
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
})

function positionOf(source: string, text: string): {
  line: number
  character: number
} {
  const offset = source.indexOf(text)
  const lines = source.slice(0, offset).split('\n')
  return {
    line: lines.length - 1,
    character: lines.at(-1)?.length ?? 0,
  }
}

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
