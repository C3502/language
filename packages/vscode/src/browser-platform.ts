import type { LanguageClientOptions } from 'vscode-languageclient/browser'
import type { ResolvedCompilationTarget } from './config'
import type {
  CreatedLanguageClient,
  ExtensionPlatform,
} from './extension-shared'
import * as vscode from 'vscode'
import { LanguageClient } from 'vscode-languageclient/browser'
import { parseCompilationTarget } from './config'

const VIRTUAL_SCHEME = 'tsp'
const VIRTUAL_AUTHORITY = 'workspace'
const SKIPPED_DIRECTORIES = new Set([
  '.git',
  'node_modules',
  'target',
  'dist',
  'server',
  'stdlib',
  'packages',
])

interface VirtualWorkspace {
  folders: readonly vscode.WorkspaceFolder[]
  toVirtualUri(uri: vscode.Uri): string
  toCodeUri(uri: string): vscode.Uri
  rootUris(): string[]
  setFile(uri: vscode.Uri, source: string): Promise<void>
  notifyFile(uri: vscode.Uri, type: vscode.FileChangeType): Promise<string>
  readCompilationTarget(): Promise<ResolvedCompilationTarget>
  dispose(): void
}

let currentWorkspace: VirtualWorkspace | undefined

export function createBrowserPlatform(): ExtensionPlatform {
  return {
    createClient: createBrowserClient,
    readCompilationTarget: async () =>
      currentWorkspace?.readCompilationTarget() ?? readConfiguredTarget(),
    notifyWatchedFile: async (uri, type) => ({
      uri: await requireWorkspace().notifyFile(uri, type),
    }),
    isTspConfig,
    shouldRestartForConfiguration: event =>
      event.affectsConfiguration('tsp.platform')
      || event.affectsConfiguration('tsp.architecture')
      || event.affectsConfiguration('tsp.evaluation'),
  }
}

async function createBrowserClient(
  _context: vscode.ExtensionContext,
  _initializationOptions: ResolvedCompilationTarget,
  outputChannel: vscode.LogOutputChannel,
  traceOutputChannel: vscode.LogOutputChannel,
): Promise<CreatedLanguageClient> {
  currentWorkspace?.dispose()
  const worker = new Worker(
    // @ts-expect-error `import.meta.url` is emitted by the browser build only.
    new URL('./browser-worker.mjs', import.meta.url),
    { type: 'module', name: 'tsp-language-server' },
  )
  const workspace = await createVirtualWorkspace(worker)
  currentWorkspace = workspace
  await preloadWorkspace(worker, workspace)
  const browserInitializationOptions = await workspace.readCompilationTarget()

  const clientOptions: LanguageClientOptions = {
    documentSelector: [{ language: 'tsp' }],
    initializationOptions: browserInitializationOptions,
    outputChannel,
    traceOutputChannel,
    synchronize: {
      configurationSection: 'tsp',
    },
    uriConverters: {
      code2Protocol: uri => workspace.toVirtualUri(uri),
      protocol2Code: uri => workspace.toCodeUri(uri),
    },
    middleware: {
      didOpen: async (document, next) => {
        await workspace.setFile(document.uri, document.getText())
        return next(document)
      },
      didChange: async (event, next) => {
        await workspace.setFile(event.document.uri, event.document.getText())
        return next(event)
      },
      didSave: async (document, next) => {
        await workspace.setFile(document.uri, document.getText())
        return next(document)
      },
    },
  }
  return {
    client: new LanguageClient(
      'tsp',
      'TSP Language Server',
      worker,
      clientOptions,
    ),
    description: 'WASI Rust LSP in a module worker',
    dispose: () => {
      worker.terminate()
      if (currentWorkspace === workspace) {
        currentWorkspace = undefined
      }
      workspace.dispose()
    },
  }
}

async function preloadWorkspace(
  worker: Worker,
  workspace: VirtualWorkspace,
): Promise<void> {
  const files = await collectTspFiles(workspace.folders)
  for (const file of files) {
    await sendWorkerRequest(worker, 'tsp/setVirtualFile', {
      uri: workspace.toVirtualUri(file.uri),
      source: file.source,
    })
  }
}

async function createVirtualWorkspace(
  worker: Worker,
): Promise<VirtualWorkspace> {
  const folders = [...(vscode.workspace.workspaceFolders ?? [])]
  const folderByIndex = new Map<number, vscode.WorkspaceFolder>()
  let requestId = 0
  folders.forEach((folder, index) => folderByIndex.set(index, folder))

  const workspace: VirtualWorkspace = {
    folders,
    toVirtualUri: (uri) => {
      const folder = findWorkspaceFolder(uri, folders)
      if (!folder) {
        return uri.toString()
      }
      const index = folders.indexOf(folder)
      return virtualUri(index, relativePath(folder.uri.path, uri.path))
    },
    toCodeUri: (value) => {
      const parsed = vscode.Uri.parse(value)
      if (
        parsed.scheme !== VIRTUAL_SCHEME
        || parsed.authority !== VIRTUAL_AUTHORITY
      ) {
        return parsed
      }
      const parts = parsed.path.split('/').filter(Boolean)
      const index = Number(parts.shift())
      const folder = folderByIndex.get(index)
      if (!folder) {
        return parsed
      }
      return vscode.Uri.joinPath(folder.uri, ...parts.map(decodeUriPart))
    },
    rootUris: () => folders.map((_folder, index) => virtualUri(index, '')),
    setFile: async (uri, source) => {
      await sendWorkerRequest('tsp/setVirtualFile', {
        uri: workspace.toVirtualUri(uri),
        source,
      })
    },
    notifyFile: async (uri, type) => {
      const virtual = workspace.toVirtualUri(uri)
      if (type === vscode.FileChangeType.Deleted) {
        await sendWorkerRequest('tsp/removeVirtualFile', { uri: virtual })
      }
      else {
        const source = await readTextFile(uri)
        await sendWorkerRequest('tsp/setVirtualFile', {
          uri: virtual,
          source,
        })
      }
      return virtual
    },
    readCompilationTarget: async () => {
      const configured = await readConfiguredTarget()
      const fromFile = await readWorkspaceTarget(folders)
      return {
        platform: configured.platform || fromFile?.platform || '',
        architecture: configured.architecture || fromFile?.architecture || '',
        evaluation: configured.evaluation || fromFile?.evaluation || '',
      }
    },
    dispose: () => {},
  }

  async function sendWorkerRequest(
    method: string,
    params: unknown,
  ): Promise<unknown> {
    requestId += 1
    return sendWorkerRequestWithId(worker, `tsp-virtual-${requestId}`, method, params)
  }
  return workspace
}

async function collectTspFiles(
  folders: readonly vscode.WorkspaceFolder[],
): Promise<Array<{ uri: vscode.Uri, source: string }>> {
  const files: Array<{ uri: vscode.Uri, source: string }> = []
  for (const folder of folders) {
    await collectDirectory(folder.uri, files)
  }
  return files
}

async function collectDirectory(
  directory: vscode.Uri,
  files: Array<{ uri: vscode.Uri, source: string }>,
): Promise<void> {
  let entries: [string, vscode.FileType][]
  try {
    entries = await vscode.workspace.fs.readDirectory(directory)
  }
  catch {
    return
  }
  for (const [name, type] of entries) {
    const uri = vscode.Uri.joinPath(directory, name)
    if (type === vscode.FileType.Directory) {
      if (!SKIPPED_DIRECTORIES.has(name)) {
        await collectDirectory(uri, files)
      }
    }
    else if (
      type === vscode.FileType.File
      && (name.endsWith('.tsp') || name.endsWith('.d.tsp'))
    ) {
      try {
        files.push({ uri, source: await readTextFile(uri) })
      }
      catch {
        continue
      }
    }
  }
}

async function readTextFile(uri: vscode.Uri): Promise<string> {
  return new TextDecoder().decode(await vscode.workspace.fs.readFile(uri))
}

async function sendWorkerRequest(
  worker: Worker,
  method: string,
  params: unknown,
): Promise<unknown> {
  const id = `tsp-preload-${Math.random().toString(36).slice(2)}`
  return sendWorkerRequestWithId(worker, id, method, params)
}

async function sendWorkerRequestWithId(
  worker: Worker,
  id: string,
  method: string,
  params: unknown,
): Promise<unknown> {
  return new Promise((resolve, reject) => {
    const listener = (event: MessageEvent) => {
      const data = event.data as {
        id?: string | number
        result?: unknown
        error?: { message?: string }
      }
      if (data?.id !== id) {
        return
      }
      worker.removeEventListener('message', listener)
      if (data.error) {
        reject(new Error(data.error.message ?? 'Worker request failed'))
      }
      else {
        resolve(data.result)
      }
    }
    worker.addEventListener('message', listener)
    worker.postMessage({ jsonrpc: '2.0', id, method, params })
  })
}

function requireWorkspace(): VirtualWorkspace {
  if (!currentWorkspace) {
    throw new Error('The browser language server workspace is not initialized')
  }
  return currentWorkspace
}

async function readConfiguredTarget(): Promise<ResolvedCompilationTarget> {
  const configuration = vscode.workspace.getConfiguration('tsp')
  return {
    platform: (configuration.get<string>('platform') ?? '').trim(),
    architecture: (configuration.get<string>('architecture') ?? '').trim(),
    evaluation: (configuration.get<string>('evaluation') ?? '').trim(),
  }
}

async function readWorkspaceTarget(
  folders: readonly vscode.WorkspaceFolder[],
): Promise<ResolvedCompilationTarget | undefined> {
  for (const folder of folders) {
    for (const name of ['tspconfig.json', 'tspconfig.jsonc']) {
      try {
        const source = await readTextFile(vscode.Uri.joinPath(folder.uri, name))
        const target = parseCompilationTarget(source)
        if (target) {
          return {
            platform: target.platform ?? '',
            architecture: target.architecture ?? '',
            evaluation: target.evaluation ?? '',
          }
        }
      }
      catch {
        continue
      }
    }
  }
  return undefined
}

function findWorkspaceFolder(
  uri: vscode.Uri,
  folders: readonly vscode.WorkspaceFolder[],
): vscode.WorkspaceFolder | undefined {
  return folders
    .filter(folder =>
      folder.uri.scheme === uri.scheme
      && folder.uri.authority === uri.authority
      && isPathWithin(folder.uri.path, uri.path))
    .sort((left, right) => right.uri.path.length - left.uri.path.length)[0]
}

function isPathWithin(parent: string, child: string): boolean {
  const normalizedParent = parent.endsWith('/') ? parent.slice(0, -1) : parent
  return child === normalizedParent || child.startsWith(`${normalizedParent}/`)
}

function relativePath(parent: string, child: string): string {
  return child.slice(parent.length).replace(/^\/+/u, '')
}

function virtualUri(index: number, relative: string): string {
  const parts = relative
    .split('/')
    .filter(Boolean)
    .map(part => encodeURIComponent(part))
  return `tsp://${VIRTUAL_AUTHORITY}/${index}/${parts.join('/')}`
}

function decodeUriPart(value: string): string {
  try {
    return decodeURIComponent(value)
  }
  catch {
    return value
  }
}

function isTspConfig(uri: vscode.Uri): boolean {
  const name = uri.path.split('/').pop()
  return name === 'tspconfig.json' || name === 'tspconfig.jsonc'
}
