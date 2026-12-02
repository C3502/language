import assert from 'node:assert/strict'
import * as buffer from 'node:buffer'
import childProcess from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import process from 'node:process'
import url from 'node:url'

const Buffer = buffer.Buffer
const testRoot = path.dirname(url.fileURLToPath(import.meta.url))
const packageRoot = path.resolve(testRoot, '..')
const bundledServer = path.join(packageRoot, 'server')
const entry = path.join(bundledServer, 'language-server', 'bin.cjs')
const timeoutMs = 15_000

void main().catch((error) => {
  console.error(error instanceof Error ? error.stack : error)
  process.exitCode = 1
})

async function main() {
  assert.ok(
    fs.existsSync(entry),
    `Missing ${entry}. Run \`vp run tsp-vscode#bundle\` first.`,
  )

  const temporaryRoot = fs.mkdtempSync(
    path.join(os.tmpdir(), 'tsp-language-server-smoke-'),
  )
  const isolatedServer = path.join(temporaryRoot, 'server')
  let child

  try {
    fs.cpSync(bundledServer, isolatedServer, { recursive: true })
    const isolatedEntry = path.join(
      isolatedServer,
      'language-server',
      'bin.cjs',
    )
    const isolatedStdlib = path.join(
      isolatedServer,
      'language-server',
      'stdlib',
    )
    const environment = { ...process.env }
    delete environment.NODE_PATH
    delete environment.NAPI_RS_FORCE_WASI
    delete environment.NAPI_RS_NATIVE_LIBRARY_PATH
    delete environment.NAPI_RS_WASI_FLAVOR
    delete environment.TSP_NATIVE_MODULE
    delete environment.TSP_STDLIB_DIR

    child = childProcess.spawn(
      process.execPath,
      [isolatedEntry, '--stdlib-dir', isolatedStdlib],
      {
        cwd: temporaryRoot,
        env: environment,
        stdio: ['pipe', 'pipe', 'pipe'],
      },
    )

    const session = createSession(child)
    const initialized = await session.request(1, 'initialize', {
      capabilities: {},
    })
    assert.ok(
      initialized.capabilities,
      'Language server did not return initialization capabilities.',
    )
    session.notify('initialized', {})
    await waitForStderr(
      () => session.stderr(),
      output => output.includes('[tsp-language-server] native backend: native'),
      'native backend startup',
    )

    const uri = 'file:///server-smoke.tsp'
    session.notify('textDocument/didOpen', {
      textDocument: {
        uri,
        languageId: 'tsp',
        version: 1,
        text: [
          'import { Array as List } from "std/collections"',
          'const list: List<Number> = new List()',
        ].join('\n'),
      },
    })

    const definition = await session.request(2, 'textDocument/definition', {
      textDocument: { uri },
      position: { line: 1, character: 13 },
    })
    const target = Array.isArray(definition) ? definition[0] : definition
    assert.equal(
      target?.uri,
      url.pathToFileURL(
        path.join(isolatedStdlib, 'std', 'collections.d.tsp'),
      ).href,
      'Definition did not resolve to the bundled standard library.',
    )
    assert.doesNotMatch(
      session.stderr(),
      /Unable to load tsp-native|native backend: wasm32-/u,
      'The isolated server did not use the packaged native binding.',
    )

    await session.request(3, 'shutdown')
    session.notify('exit')
    const exitCode = await session.closed
    assert.equal(exitCode, 0, `Language server exited with ${exitCode}.`)
    process.stdout.write(
      '[server-smoke] isolated language server started and resolved stdlib\n',
    )
  }
  finally {
    if (child && child.exitCode === null && child.signalCode === null) {
      child.kill('SIGKILL')
    }
    fs.rmSync(temporaryRoot, { recursive: true, force: true })
  }
}

function createSession(serverProcess) {
  let buffer = Buffer.alloc(0)
  let stderr = ''
  const pending = new Map()
  let closed
  const closePromise = new Promise((resolve) => {
    closed = resolve
  })

  serverProcess.stderr.on('data', (chunk) => {
    stderr += chunk.toString()
  })
  serverProcess.stdout.on('data', (chunk) => {
    buffer = Buffer.concat([buffer, chunk])
    readMessages()
  })
  serverProcess.on('error', (error) => {
    rejectAll(error)
  })
  serverProcess.on('close', (code) => {
    rejectAll(
      new Error(
        `Language server exited before completing the session (${code}).\n${stderr}`,
      ),
    )
    closed(code)
  })

  return {
    closed: closePromise,
    stderr() {
      return stderr
    },
    notify(method, params) {
      send({ jsonrpc: '2.0', method, params })
    },
    request(id, method, params) {
      return new Promise((resolve, reject) => {
        const timer = setTimeout(() => {
          pending.delete(id)
          reject(
            new Error(
              `Language server timed out during ${method}.\n${stderr}`,
            ),
          )
        }, timeoutMs)
        pending.set(id, {
          reject(error) {
            clearTimeout(timer)
            reject(error)
          },
          resolve(value) {
            clearTimeout(timer)
            resolve(value)
          },
        })
        send({ jsonrpc: '2.0', id, method, params })
      })
    },
  }

  function readMessages() {
    while (true) {
      const headerEnd = buffer.indexOf('\r\n\r\n')
      if (headerEnd < 0) {
        return
      }
      const length = Number(
        /Content-Length:\s*(\d+)/i
          .exec(buffer.subarray(0, headerEnd).toString())?.[1],
      )
      assert.ok(Number.isFinite(length), 'Invalid LSP Content-Length.')
      const bodyStart = headerEnd + 4
      if (buffer.length < bodyStart + length) {
        return
      }
      const message = JSON.parse(
        buffer.subarray(bodyStart, bodyStart + length).toString(),
      )
      buffer = buffer.subarray(bodyStart + length)
      if (message.id === undefined || !pending.has(message.id)) {
        continue
      }
      const waiter = pending.get(message.id)
      pending.delete(message.id)
      if (message.error) {
        waiter.reject(new Error(message.error.message))
      }
      else {
        waiter.resolve(message.result)
      }
    }
  }

  function rejectAll(error) {
    for (const waiter of pending.values()) {
      waiter.reject(error)
    }
    pending.clear()
  }

  function send(message) {
    const body = JSON.stringify(message)
    serverProcess.stdin.write(
      `Content-Length: ${Buffer.byteLength(body)}\r\n\r\n${body}`,
    )
  }
}

async function waitForStderr(read, predicate, description) {
  const deadline = Date.now() + timeoutMs
  while (Date.now() < deadline) {
    if (predicate(read())) {
      return
    }
    await new Promise(resolve => setTimeout(resolve, 50))
  }
  throw new Error(`Timed out waiting for ${description}.\n${read()}`)
}
