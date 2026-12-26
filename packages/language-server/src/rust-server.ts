import child_process from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import process from 'node:process'

export const RUST_SERVER_ENVIRONMENT_VARIABLES = [
  'TSP_LANGUAGE_SERVER_PATH',
  'TSP_LSP_PATH',
  'TSP_RUST_LSP_PATH',
] as const

export function startServer(): void {
  const server = resolveRustServer()
  if ('error' in server) {
    process.stderr.write(`${server.error}\n`)
    process.exitCode = 1
    return
  }

  const child = child_process.spawn(server.path, process.argv.slice(2), {
    stdio: 'inherit',
    env: process.env,
  })
  let forwardingSignal = false

  for (const signal of ['SIGINT', 'SIGTERM', 'SIGHUP'] as const) {
    process.once(signal, () => {
      forwardingSignal = true
      child.kill(signal)
    })
  }

  child.once('error', (error) => {
    process.stderr.write(`Failed to start Rust TSP language server: ${error.message}\n`)
    process.exitCode = 1
  })
  child.once('exit', (code, signal) => {
    if (forwardingSignal && signal) {
      process.kill(process.pid, signal)
      return
    }
    process.exitCode = code ?? 1
  })
}

type RustServerResolution
  = | { path: string }
    | { error: string }

function resolveRustServer(): RustServerResolution {
  const bundledOnly = process.env.TSP_BUNDLED_ONLY === '1'
  for (const variable of bundledOnly ? [] : RUST_SERVER_ENVIRONMENT_VARIABLES) {
    const configured = process.env[variable]?.trim()
    if (!configured || !isFilePath(configured)) {
      continue
    }
    // `TSP_LANGUAGE_SERVER_PATH` may point at the Node launcher (this script)
    // or another JavaScript wrapper. Spawning it here would recurse or fail;
    // let the next variable or bundled `tsp-lsp` candidate win instead.
    if (isJavaScriptEntry(configured) || isCurrentScript(configured)) {
      continue
    }
    if (isTspCliBinary(configured)) {
      return {
        error:
          `${variable} points to the tsp CLI binary, which has no "lsp" subcommand. `
          + 'Point it at the tsp-lsp language server binary (or set TSP_LSP_PATH / TSP_RUST_LSP_PATH).',
      }
    }
    return { path: configured }
  }

  const lspBinaryName = process.platform === 'win32' ? 'tsp-lsp.exe' : 'tsp-lsp'
  const candidates = [
    path.join(__dirname, lspBinaryName),
    path.resolve(__dirname, '../../../target/debug', lspBinaryName),
    path.resolve(__dirname, '../../../target/release', lspBinaryName),
  ]
  const found = candidates.find(isFilePath)
  if (found) {
    return { path: found }
  }
  return {
    error:
      'Unable to find the Rust TSP language server (tsp-lsp). Set TSP_LANGUAGE_SERVER_PATH, '
      + 'TSP_LSP_PATH, or TSP_RUST_LSP_PATH to a tsp-lsp binary, or bundle tsp-lsp next to this launcher.',
  }
}

function isJavaScriptEntry(candidate: string): boolean {
  return /\.[cm]?js$/iu.test(candidate)
}

function isCurrentScript(candidate: string): boolean {
  try {
    return fs.realpathSync(candidate) === fs.realpathSync(__filename)
  }
  catch {
    return path.resolve(candidate) === path.resolve(__filename)
  }
}

function isTspCliBinary(candidate: string): boolean {
  return path.basename(candidate).replace(/\.exe$/iu, '') === 'tsp'
}

function isFilePath(candidate: string): boolean {
  try {
    return fs.statSync(candidate).isFile()
  }
  catch {
    return false
  }
}
