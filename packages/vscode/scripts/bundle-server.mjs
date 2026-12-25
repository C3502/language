import fs from 'node:fs'
import path from 'node:path'
import process from 'node:process'
import url from 'node:url'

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
const options = parseOptions(process.argv.slice(2))

const languageServerEntry = path.join(languageServerRoot, 'bin.cjs')
if (!fs.existsSync(languageServerEntry)) {
  throw new Error(
    `Missing ${languageServerEntry}. Run \`vp run tsp-language-server#build\`.`,
  )
}
assertNoStdlibRuntimeImports(languageServerRoot)

fs.rmSync(serverRoot, { recursive: true, force: true })
fs.mkdirSync(serverRoot, { recursive: true })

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
  fs.cpSync(repositoryStdlib, bundledStdlib, {
    recursive: true,
    dereference: true,
  })
}
else {
  const packageStdlib = path.join(packageRoot, 'node_modules', '@tsp', 'stdlib')
  if (!isFile(path.join(packageStdlib, 'std', 'index.d.tsp'))) {
    throw new Error('Missing @tsp/stdlib std files. Run `pnpm install` first.')
  }
  fs.cpSync(packageStdlib, bundledStdlib, {
    recursive: true,
    dereference: true,
  })
}

console.log(
  `Bundled ${path.basename(rustServer)}, language-server, and stdlib -> ${targetLanguageServer}`,
)

function findRustServerBinary() {
  const configured = options.rustBinary ?? process.env.TSP_LSP_PATH
  const requestedRustTarget = options.rustTarget
  const candidates = [
    configured,
    ...(requestedRustTarget
      ? targetBinaryCandidates('release', requestedRustTarget)
      : []),
    path.resolve(repositoryRoot, 'target', 'release', 'tsp-lsp'),
    path.resolve(repositoryRoot, 'target', 'release', 'tsp-lsp.exe'),
    ...targetBinaryCandidates('release'),
    path.resolve(repositoryRoot, 'target', 'debug', 'tsp-lsp'),
    path.resolve(repositoryRoot, 'target', 'debug', 'tsp-lsp.exe'),
    ...targetBinaryCandidates('debug'),
  ].filter(Boolean)
  const found = candidates.find(isFile)
  if (!found) {
    throw new Error(
      'Missing Rust LSP binary. Build `tsp-lsp`, pass `--rust-binary <path>`, '
      + 'or stage `target/<rust-target>/release/tsp-lsp` before cross-packaging.',
    )
  }
  return found
}

function targetBinaryCandidates(profile, rustTarget) {
  const targetRoot = path.join(repositoryRoot, 'target')
  if (!fs.existsSync(targetRoot)) {
    return []
  }
  if (rustTarget) {
    return binaryNames().map(name =>
      path.join(targetRoot, rustTarget, profile, name),
    )
  }
  const names = binaryNames()
  return fs.readdirSync(targetRoot, { withFileTypes: true })
    .filter(entry => entry.isDirectory())
    .flatMap(entry =>
      names.map(name => path.join(targetRoot, entry.name, profile, name)),
    )
}

function binaryNames() {
  return ['tsp-lsp', 'tsp-lsp.exe']
}

function isFile(candidate) {
  try {
    return fs.statSync(candidate).isFile()
  }
  catch {
    return false
  }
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

function parseOptions(argv) {
  const parsed = {}
  for (let index = 0; index < argv.length; index += 1) {
    const argument = argv[index]
    const equals = argument.indexOf('=')
    const name = equals === -1 ? argument : argument.slice(0, equals)
    let key
    if (name === '--rust-binary') {
      key = 'rustBinary'
    }
    else if (name === '--rust-target') {
      key = 'rustTarget'
    }
    else {
      throw new Error(
        `Unknown option ${argument}. Supported options: `
        + '--rust-binary <path>, --rust-target <triple>.',
      )
    }
    const value = equals === -1 ? argv[++index] : argument.slice(equals + 1)
    if (!value || value.startsWith('--')) {
      throw new Error(`Missing value for ${name}.`)
    }
    if (parsed[key] !== undefined) {
      throw new Error(`Duplicate option ${name}.`)
    }
    parsed[key] = value
  }
  return parsed
}
