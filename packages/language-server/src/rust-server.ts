import child_process from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import process from 'node:process'

const RUST_SERVER_ENVIRONMENT_VARIABLES = [
  'TSP_LSP_PATH',
  'TSP_RUST_LSP_PATH',
] as const

export function startServer(): void {
  const server = resolveRustServer()
  if (!server) {
    process.stderr.write(
      'Unable to find the Rust TSP language server. Set TSP_LSP_PATH or bundle tsp-lsp next to this launcher.\n',
    )
    process.exitCode = 1
    return
  }

  const { args, environment } = server.cli
    ? cliArguments(process.argv.slice(2))
    : { args: process.argv.slice(2), environment: process.env }
  const child = child_process.spawn(server.path, args, {
    stdio: 'inherit',
    env: environment,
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

interface RustServer {
  path: string
  cli: boolean
}

function resolveRustServer(): RustServer | undefined {
  for (const variable of RUST_SERVER_ENVIRONMENT_VARIABLES) {
    const configured = process.env[variable]?.trim()
    if (configured && isFilePath(configured)) {
      return {
        path: configured,
        cli: path.basename(configured).replace(/\.exe$/u, '') === 'tsp',
      }
    }
  }

  const lspBinaryName = process.platform === 'win32' ? 'tsp-lsp.exe' : 'tsp-lsp'
  const cliBinaryName = process.platform === 'win32' ? 'tsp.exe' : 'tsp'
  const candidates = [
    { path: path.join(__dirname, lspBinaryName), cli: false },
    { path: path.join(__dirname, cliBinaryName), cli: true },
    { path: path.resolve(__dirname, '../../../target/debug', lspBinaryName), cli: false },
    { path: path.resolve(__dirname, '../../../target/debug', cliBinaryName), cli: true },
    { path: path.resolve(__dirname, '../../../target/release', lspBinaryName), cli: false },
    { path: path.resolve(__dirname, '../../../target/release', cliBinaryName), cli: true },
  ]
  return candidates.find(isFile)
}

function isFile(candidate: { path: string }): boolean {
  return isFilePath(candidate.path)
}

function isFilePath(candidate: string): boolean {
  try {
    return fs.statSync(candidate).isFile()
  }
  catch {
    return false
  }
}

function cliArguments(input: string[]): {
  args: string[]
  environment: NodeJS.ProcessEnv
} {
  const environment = { ...process.env }
  const args = ['lsp']
  for (let index = 0; index < input.length; index += 1) {
    const argument = input[index]
    if (argument === undefined) {
      continue
    }
    if (argument === '--stdlib-dir') {
      const directory = input[index + 1]
      if (directory !== undefined) {
        environment.TSP_STDLIB_DIR = directory
        index += 1
      }
      continue
    }
    if (argument.startsWith('--stdlib-dir=')) {
      environment.TSP_STDLIB_DIR = argument.slice('--stdlib-dir='.length)
      continue
    }
    args.push(argument)
  }
  return { args, environment }
}
