import type { LanguageClientOptions, ServerOptions } from 'vscode-languageclient/node'
import type { ResolvedCompilationTarget } from './config'
import type {
  CreatedLanguageClient,
  ExtensionPlatform,
} from './extension-shared'
import fs from 'node:fs'
import * as path from 'node:path'
import process from 'node:process'
import * as vscode from 'vscode'
import {
  LanguageClient,
  TransportKind,
} from 'vscode-languageclient/node'
import {
  mergeCompilationTargets,
} from './config'
import { findCompilationTarget } from './config-node'

export const LANGUAGE_SERVER_ENVIRONMENT_VARIABLES = [
  'TSP_LANGUAGE_SERVER_PATH',
  'TSP_LSP_PATH',
  'TSP_RUST_LSP_PATH',
] as const

export function createNodePlatform(): ExtensionPlatform {
  return {
    createClient: createNodeClient,
    readCompilationTarget,
    notifyWatchedFile: async (uri, _type) => ({
      uri: uri.toString(),
    }),
    isTspConfig,
    shouldRestartForConfiguration: event =>
      event.affectsConfiguration('tsp.server'),
  }
}

async function createNodeClient(
  context: vscode.ExtensionContext,
  initializationOptions: ResolvedCompilationTarget,
  outputChannel: vscode.LogOutputChannel,
  traceOutputChannel: vscode.LogOutputChannel,
): Promise<CreatedLanguageClient> {
  const trusted = vscode.workspace.isTrusted
  const server = resolveServer(context, trusted, outputChannel)
  if (!server) {
    throw new Error(
      'The bundled TSP language server was not found. Run `vp run tsp-vscode#bundle`, or set `tsp.server.path`.',
    )
  }

  const environment = { ...process.env }
  if (!trusted) {
    // Restricted Mode must not allow a host-provided Rust binary to replace
    // the packaged server.  The launcher and rust-server inspect all three
    // legacy override variables, so remove every one before spawning.
    for (const variable of LANGUAGE_SERVER_ENVIRONMENT_VARIABLES) {
      delete environment[variable]
    }
    environment.TSP_BUNDLED_ONLY = '1'
  }
  if (process.versions.electron) {
    environment.ELECTRON_RUN_AS_NODE = '1'
  }
  const serverOptions: ServerOptions = {
    command: server.command,
    args: server.args,
    transport: TransportKind.stdio,
    options: {
      cwd: server.cwd,
      env: environment,
    },
  }
  const clientOptions: LanguageClientOptions = {
    documentSelector: [
      { scheme: 'file', language: 'tsp' },
      { scheme: 'untitled', language: 'tsp' },
    ],
    initializationOptions,
    outputChannel,
    traceOutputChannel,
    synchronize: {
      configurationSection: 'tsp',
    },
  }
  return {
    client: new LanguageClient(
      'tsp',
      'TSP Language Server',
      serverOptions,
      clientOptions,
    ),
    description: `${server.command} ${server.args.join(' ')}`,
  }
}

async function readCompilationTarget(): Promise<ResolvedCompilationTarget> {
  const configuration = vscode.workspace.getConfiguration('tsp')
  const configured = {
    platform: (configuration.get<string>('platform') ?? '').trim() || undefined,
    architecture:
      (configuration.get<string>('architecture') ?? '').trim() || undefined,
    evaluation:
      (configuration.get<string>('evaluation') ?? '').trim() || undefined,
  }
  const workspaceFolders = (vscode.workspace.workspaceFolders ?? [])
    .map(folder => folder.uri.fsPath)
  return mergeCompilationTargets(
    configured,
    await findCompilationTarget(workspaceFolders),
  )
}

interface ResolvedServer {
  command: string
  args: string[]
  cwd: string
}

function stdlibArgs(context: vscode.ExtensionContext): string[] {
  const bundled = path.join(
    context.extensionPath,
    'server',
    'language-server',
    'stdlib',
  )
  if (isFile(path.join(bundled, 'std', 'index.d.tsp'))) {
    return ['--stdlib-dir', bundled]
  }
  const development = path.resolve(
    context.extensionPath,
    '..',
    '..',
    'stdlib',
  )
  return isFile(path.join(development, 'std', 'index.d.tsp'))
    ? ['--stdlib-dir', development]
    : []
}

export function resolveServer(
  context: vscode.ExtensionContext,
  trusted = vscode.workspace.isTrusted,
  outputChannel?: vscode.LogOutputChannel,
): ResolvedServer | undefined {
  const workspaceFolders = vscode.workspace.workspaceFolders ?? []
  const cwd = workspaceFolders[0]?.uri.fsPath ?? context.extensionPath
  const configuration = vscode.workspace.getConfiguration('tsp')
  const extraArgs = trusted
    ? configuration.get<string[]>('server.args', [])
    : []
  const configuredPath = trusted
    ? configuration.get<string | null>('server.path')?.trim()
    : undefined

  if (!trusted) {
    outputChannel?.appendLine(
      '[security] Untrusted workspace: ignoring tsp.server.path and tsp.server.args; using bundled server only.',
    )
  }

  if (configuredPath) {
    const configured = resolveConfiguredServer(
      configuredPath,
      cwd,
      context.extensionPath,
      [...extraArgs, ...stdlibArgs(context)],
    )
    if (configured) return configured
    throw new Error(
      `Configured tsp.server.path could not be resolved: ${configuredPath}`,
    )
  }

  if (trusted) {
    for (const variable of LANGUAGE_SERVER_ENVIRONMENT_VARIABLES) {
      const environmentPath = process.env[variable]?.trim()
      if (!environmentPath) {
        continue
      }
      const configured = resolveConfiguredServer(
        environmentPath,
        cwd,
        context.extensionPath,
        [...extraArgs, ...stdlibArgs(context)],
      )
      if (configured) {
        return configured
      }
    }
  }

  const bundled = path.join(
    context.extensionPath,
    'server',
    'language-server',
    'bin.cjs',
  )
  if (isFile(bundled)) {
    return nodeServer(bundled, [...extraArgs, ...stdlibArgs(context)], cwd)
  }

  const development = path.resolve(
    context.extensionPath,
    '..',
    'language-server',
    'dist',
    'bin.cjs',
  )
  if (isFile(development)) {
    return nodeServer(development, [...extraArgs, ...stdlibArgs(context)], cwd)
  }
  return undefined
}

function resolveConfiguredServer(
  configured: string,
  workspaceRoot: string,
  extensionPath: string,
  extraArgs: string[],
): ResolvedServer | undefined {
  const candidates = [
    path.isAbsolute(configured)
      ? configured
      : path.resolve(workspaceRoot, configured),
    path.resolve(extensionPath, configured),
    configured,
  ]
  for (const candidate of candidates) {
    if (!isFile(candidate)) {
      continue
    }
    if (/\.[cm]?js$/i.test(candidate)) {
      return nodeServer(candidate, extraArgs, workspaceRoot)
    }
    return {
      command: candidate,
      args: extraArgs,
      cwd: workspaceRoot,
    }
  }
  return undefined
}

function nodeServer(entry: string, args: string[], cwd: string): ResolvedServer {
  return {
    command: process.execPath,
    args: [entry, ...args],
    cwd,
  }
}

function isFile(candidate: string): boolean {
  try {
    return fs.statSync(candidate).isFile()
  }
  catch {
    return false
  }
}

function isTspConfig(uri: vscode.Uri): boolean {
  const name = path.basename(uri.fsPath)
  return name === 'tspconfig.json' || name === 'tspconfig.jsonc'
}
