import fs from 'node:fs'
import moduleModule from 'node:module'
import path from 'node:path'
import process from 'node:process'
import url from 'node:url'
import { inferHostPlatformPackage } from './platform.mjs'

const packageRoot = path.resolve(
  path.dirname(url.fileURLToPath(import.meta.url)),
  '..',
)
const repositoryRoot = path.resolve(packageRoot, '..', '..')
const serverRoot = path.join(packageRoot, 'server')
const languageServerRoot = path.join(
  repositoryRoot,
  'packages',
  'language-server',
  'dist',
)
const browserWasm = path.join(
  repositoryRoot,
  'packages',
  'native',
  'npm',
  'wasm32-wasip1',
  'tsp-native.wasm32-wasip1.wasm',
)
const nativeRoot = path.join(repositoryRoot, 'packages', 'native')
const requestedPlatformPackage
  = readOption('--platform') ?? inferHostPlatformPackage()
const skipWasi = process.argv.includes('--no-wasi')

if (!fs.existsSync(path.join(languageServerRoot, 'bin.cjs'))) {
  throw new Error(
    `Missing ${path.join(languageServerRoot, 'bin.cjs')}. Run \`vp run tsp-language-server#build\`.`,
  )
}
if (!fs.existsSync(path.join(nativeRoot, 'index.cjs'))) {
  throw new Error(
    `Missing ${path.join(nativeRoot, 'index.cjs')}. Run \`vp run tsp-native#build\`.`,
  )
}
assertNoStdlibRuntimeImports(languageServerRoot)

fs.rmSync(serverRoot, { recursive: true, force: true })
fs.mkdirSync(serverRoot, { recursive: true })

const extensionDist = path.join(packageRoot, 'dist')
if (isFile(browserWasm) && fs.existsSync(extensionDist)) {
  fs.copyFileSync(
    browserWasm,
    path.join(extensionDist, path.basename(browserWasm)),
  )
}

const targetLanguageServer = path.join(serverRoot, 'language-server')
fs.cpSync(languageServerRoot, targetLanguageServer, { recursive: true })

const rustServer = findRustServerBinary()
const bundledRustServer = path.join(
  targetLanguageServer,
  path.basename(rustServer),
)
fs.copyFileSync(rustServer, bundledRustServer)
if (process.platform !== 'win32') {
  fs.chmodSync(bundledRustServer, 0o755)
}

const bundledStdlib = path.join(targetLanguageServer, 'stdlib')
fs.mkdirSync(bundledStdlib, { recursive: true })
const repositoryStdlib = path.join(repositoryRoot, 'stdlib')
if (isFile(path.join(repositoryStdlib, 'std', 'index.d.tsp'))) {
  fs.cpSync(repositoryStdlib, bundledStdlib, { recursive: true })
}
else {
  const packageStdlib = path.join(packageRoot, 'node_modules', '@tsp', 'stdlib')
  if (!isFile(path.join(packageStdlib, 'std', 'index.d.tsp'))) {
    throw new Error('Missing @tsp/stdlib std files. Run `pnpm install` first.')
  }
  fs.cpSync(packageStdlib, bundledStdlib, { recursive: true })
}

const targetNative = path.join(serverRoot, 'native')
fs.mkdirSync(targetNative, { recursive: true })
const nativeRuntimeFiles = [
  'binding.cjs',
  'browser.js',
  'index.cjs',
  'index.d.ts',
  'package.json',
]
for (const file of nativeRuntimeFiles) {
  const source = path.join(nativeRoot, file)
  if (!fs.existsSync(source)) {
    throw new Error(
      `Missing ${source}. Run \`vp run tsp-native#build\` first.`,
    )
  }
  fs.copyFileSync(
    source,
    path.join(targetNative, file),
  )
}

const nativeNodeModules = path.join(targetNative, 'node_modules')
fs.mkdirSync(nativeNodeModules, { recursive: true })

const packageJson = JSON.parse(
  fs.readFileSync(path.join(nativeRoot, 'package.json'), 'utf8'),
)
const copied = new Set()
const queue = [
  ...Object.keys(packageJson.dependencies ?? {}).map(name => ({
    name,
    from: nativeRoot,
    optional: false,
  })),
  ...Object.keys(packageJson.optionalDependencies ?? {}).map(name => ({
    name,
    from: nativeRoot,
    optional: true,
  })),
]

while (queue.length > 0) {
  const item = queue.shift()
  if (!item || copied.has(item.name)) {
    continue
  }
  const { name } = item
  const wasmPackage = isWasiPackage(name)
  const nativePlatformPackage = name.startsWith('tsp-native-') && !wasmPackage
  if (skipWasi && wasmPackage) {
    copied.add(name)
    continue
  }
  if (
    nativePlatformPackage
    && requestedPlatformPackage
    && name !== requestedPlatformPackage
  ) {
    copied.add(name)
    continue
  }

  let source
  try {
    source = resolvePackageSource(item.from, name)
  }
  catch (error) {
    if (item.optional) {
      console.warn(`Skipping optional native package ${name}: ${formatError(error)}`)
      continue
    }
    throw error
  }

  const dependencyPackage = JSON.parse(
    fs.readFileSync(path.join(source, 'package.json'), 'utf8'),
  )
  const mainFile = typeof dependencyPackage.main === 'string'
    ? path.join(source, dependencyPackage.main)
    : undefined
  if (
    (nativePlatformPackage || wasmPackage)
    && mainFile
    && !fs.existsSync(mainFile)
  ) {
    if (name === requestedPlatformPackage) {
      throw new Error(
        `Missing ${mainFile}. Build the platform package before creating the VSIX.`,
      )
    }
    copied.add(name)
    console.warn(`Skipping unbuilt optional native package ${name}`)
    continue
  }

  copied.add(name)
  const destination = path.join(nativeNodeModules, ...name.split('/'))
  fs.cpSync(source, destination, {
    recursive: true,
    filter(candidate) {
      const relative = path.relative(source, candidate)
      const segments = relative.split(path.sep)
      return (
        relative === ''
        || (
          !segments.includes('node_modules')
          && !segments.some(segment =>
            segment.startsWith('.napi-rs-filesystem-transaction'))
          && !candidate.endsWith('.debug.wasm')
        )
      )
    },
  })

  const dependencies = [
    ...Object.keys(dependencyPackage.dependencies ?? {}),
    ...Object.keys(dependencyPackage.optionalDependencies ?? {}),
  ]
  for (const dependency of dependencies) {
    if (!copied.has(dependency)) {
      queue.push({
        name: dependency,
        from: source,
        optional: Object.hasOwn(dependencyPackage.optionalDependencies ?? {}, dependency),
      })
    }
  }
}

if (requestedPlatformPackage && !copied.has(requestedPlatformPackage)) {
  throw new Error(`Unable to bundle ${requestedPlatformPackage}`)
}

console.log(
  `Bundled ${path.basename(rustServer)} and language-server -> ${targetLanguageServer}\nBundled tsp-native root loader and ${copied.size} platform/runtime packages -> ${targetNative}`,
)

function resolvePackageSource(from, name) {
  if (name.startsWith('tsp-native-')) {
    const directory = path.join(
      nativeRoot,
      'npm',
      name.slice('tsp-native-'.length),
    )
    if (fs.existsSync(path.join(directory, 'package.json'))) {
      return directory
    }
  }
  return resolvePackageDirectory(from, name)
}

function findRustServerBinary() {
  const configured = readOption('--rust-binary') ?? process.env.TSP_LSP_PATH
  const candidates = [
    configured,
    path.resolve(repositoryRoot, 'target', 'debug', 'tsp-lsp'),
    path.resolve(repositoryRoot, 'target', 'debug', 'tsp-lsp.exe'),
    path.resolve(repositoryRoot, 'target', 'debug', 'tsp'),
    path.resolve(repositoryRoot, 'target', 'debug', 'tsp.exe'),
    path.resolve(repositoryRoot, 'target', 'release', 'tsp-lsp'),
    path.resolve(repositoryRoot, 'target', 'release', 'tsp-lsp.exe'),
    path.resolve(repositoryRoot, 'target', 'release', 'tsp'),
    path.resolve(repositoryRoot, 'target', 'release', 'tsp.exe'),
    ...targetBinaryCandidates(),
  ].filter(Boolean)
  const found = candidates.find(isFile)
  if (!found) {
    throw new Error(
      'Missing Rust LSP binary. Build `tsp-lsp` or `tsp-cli`, or pass `--rust-binary <path>`.',
    )
  }
  return found
}

function targetBinaryCandidates() {
  const targetRoot = path.join(repositoryRoot, 'target')
  if (!fs.existsSync(targetRoot)) {
    return []
  }
  return fs.readdirSync(targetRoot, { withFileTypes: true })
    .filter(entry => entry.isDirectory())
    .flatMap(entry => [
      path.join(targetRoot, entry.name, 'release', 'tsp-lsp'),
      path.join(targetRoot, entry.name, 'release', 'tsp-lsp.exe'),
      path.join(targetRoot, entry.name, 'release', 'tsp'),
      path.join(targetRoot, entry.name, 'release', 'tsp.exe'),
    ])
}

function resolvePackageDirectory(from, name) {
  const require = moduleModule.createRequire(path.join(from, 'package.json'))
  const entry = require.resolve(name)
  let directory = path.dirname(entry)
  while (directory !== path.dirname(directory)) {
    const manifest = path.join(directory, 'package.json')
    if (fs.existsSync(manifest)) {
      const candidate = JSON.parse(fs.readFileSync(manifest, 'utf8'))
      if (candidate.name === name) {
        return directory
      }
    }
    directory = path.dirname(directory)
  }
  throw new Error(`Unable to locate the package directory for ${name}`)
}

function formatError(error) {
  return error instanceof Error ? error.message : String(error)
}

function isFile(candidate) {
  try {
    return fs.statSync(candidate).isFile()
  }
  catch {
    return false
  }
}

function isWasiPackage(name) {
  return (
    name === 'tsp-native-wasm32-wasi'
    || name === 'tsp-native-wasm32-wasip1'
  )
}

function assertNoStdlibRuntimeImports(directory) {
  const references = []
  const runtimeImports = [
    /\b(?:require|__require|import)\s*\(\s*['"]@tsp\/stdlib(?:\/[^'"]*)?['"]/,
    /\bfrom\s+['"]@tsp\/stdlib(?:\/[^'"]*)?['"]/,
    /^\s*import\s+['"]@tsp\/stdlib(?:\/[^'"]*)?['"]/,
  ]

  for (const file of listJavaScriptFiles(directory)) {
    const source = fs.readFileSync(file, 'utf8')
    for (const [index, line] of source.split(/\r?\n/).entries()) {
      if (runtimeImports.some(pattern => pattern.test(line))) {
        references.push(
          `${path.relative(directory, file)}:${index + 1}: ${line.trim()}`,
        )
      }
    }
  }

  if (references.length > 0) {
    throw new Error(
      `Bundled language server still imports @tsp/stdlib at runtime. The standard library must be copied as data instead:\n${references.join('\n')}`,
    )
  }
}

function listJavaScriptFiles(directory) {
  return fs.readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const candidate = path.join(directory, entry.name)
    if (entry.isDirectory()) {
      return listJavaScriptFiles(candidate)
    }
    return entry.isFile() && /\.(?:cjs|js|mjs)$/.test(entry.name)
      ? [candidate]
      : []
  })
}

function readOption(name) {
  const inline = process.argv.find(argument => argument.startsWith(`${name}=`))
  if (inline) {
    return inline.slice(name.length + 1)
  }
  const index = process.argv.indexOf(name)
  return index === -1 ? undefined : process.argv[index + 1]
}
