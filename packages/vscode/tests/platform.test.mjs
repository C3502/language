import assert from 'node:assert/strict'
import childProcess from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import url from 'node:url'
import {
  bundleServerArgs,
  parsePackageOptions,
  resolvePackagePlan,
} from '../scripts/package-vsix.mjs'
import {
  inferHostVscodeTarget,
  rustTargetFromVscodeTarget,
  VSCODE_TARGET_RUST_TARGETS,
} from '../scripts/platform.mjs'

const { it } = process.env.VITEST
  ? await import('vite-plus/test')
  : await import('node:test')

const packageRoot = path.resolve(
  path.dirname(url.fileURLToPath(import.meta.url)),
  '..',
)
const repositoryRoot = path.resolve(packageRoot, '..', '..')
const releaseArtifacts = readJson(
  path.join(repositoryRoot, '.github', 'release-artifacts.json'),
)
const expectedVsixTargets = [
  'alpine-arm64',
  'alpine-x64',
  'darwin-arm64',
  'darwin-x64',
  'linux-arm64',
  'linux-armhf',
  'linux-x64',
  'win32-arm64',
  'win32-x64',
].sort()

it('maps every VS Code target to its Rust target triple', () => {
  assert.deepEqual(VSCODE_TARGET_RUST_TARGETS, {
    'darwin-arm64': 'aarch64-apple-darwin',
    'darwin-x64': 'x86_64-apple-darwin',
    'linux-x64': 'x86_64-unknown-linux-gnu',
    'linux-arm64': 'aarch64-unknown-linux-gnu',
    'linux-armhf': 'armv7-unknown-linux-gnueabihf',
    'alpine-x64': 'x86_64-unknown-linux-musl',
    'alpine-arm64': 'aarch64-unknown-linux-musl',
    'win32-x64': 'x86_64-pc-windows-msvc',
    'win32-arm64': 'aarch64-pc-windows-msvc',
  })
  for (const [target, rustTarget] of Object.entries(
    VSCODE_TARGET_RUST_TARGETS,
  )) {
    assert.equal(rustTargetFromVscodeTarget(target), rustTarget)
  }
  assert.equal(rustTargetFromVscodeTarget('web'), undefined)
  assert.equal(rustTargetFromVscodeTarget('linux-arm'), undefined)
})

it('host target inference handles glibc, musl, and armv7', () => {
  const glibcReport = {
    getReport: () => ({ header: { glibcVersionRuntime: '2.31' } }),
  }
  const muslReport = {
    getReport: () => ({ header: {} }),
  }

  assert.equal(
    inferHostVscodeTarget({
      platform: 'darwin',
      arch: 'arm64',
    }),
    'darwin-arm64',
  )
  assert.equal(
    inferHostVscodeTarget({
      platform: 'darwin',
      arch: 'x64',
    }),
    'darwin-x64',
  )
  assert.equal(
    inferHostVscodeTarget({
      platform: 'linux',
      arch: 'x64',
      report: glibcReport,
    }),
    'linux-x64',
  )
  assert.equal(
    inferHostVscodeTarget({
      platform: 'linux',
      arch: 'arm64',
      report: muslReport,
    }),
    'alpine-arm64',
  )
  assert.equal(
    inferHostVscodeTarget({
      platform: 'linux',
      arch: 'arm',
      report: glibcReport,
    }),
    'linux-armhf',
  )
  assert.equal(
    inferHostVscodeTarget({
      platform: 'win32',
      arch: 'x64',
    }),
    'win32-x64',
  )
  assert.equal(
    inferHostVscodeTarget({
      platform: 'linux',
      arch: 'arm',
      report: muslReport,
    }),
    undefined,
  )
})

it('declares semanticTokenScopes for TSP standard library tokens', () => {
  const vscodePackageJson = readJson(path.join(packageRoot, 'package.json'))
  assert.deepEqual(vscodePackageJson.contributes.semanticTokenScopes, [
    {
      language: 'tsp',
      scopes: {
        'enum.defaultLibrary': [
          'support.type.enum.tsp',
          'support.type',
        ],
        'namespace.defaultLibrary': [
          'support.class.namespace.tsp',
          'support.class',
        ],
      },
    },
  ])
})

it('exposes the evaluation target to the language client', () => {
  const vscodePackageJson = readJson(path.join(packageRoot, 'package.json'))
  const evaluation = vscodePackageJson.contributes.configuration.properties[
    'tsp.evaluation'
  ]
  assert.deepEqual(evaluation.enum, ['compile-time', 'runtime'])
  assert.equal(evaluation.default, 'runtime')

  const nodePlatform = fs.readFileSync(
    path.join(packageRoot, 'src', 'node-platform.ts'),
    'utf8',
  )
  assert.match(nodePlatform, /get<string>\('evaluation'\)/u)
  assert.match(nodePlatform, /findCompilationTarget\(workspaceFolders\)/u)
  assert.match(nodePlatform, /mergeCompilationTargets\(/u)
  assert.match(nodePlatform, /initializationOptions,/u)
})

it('activates for TSP documents without package scripts', () => {
  const vscodePackageJson = readJson(path.join(packageRoot, 'package.json'))

  assert.deepEqual(vscodePackageJson.activationEvents, [
    'onLanguage:tsp',
    'onCommand:tsp.restartServer',
    'onCommand:tsp.showServerOutput',
  ])
  assert.equal(Object.hasOwn(vscodePackageJson, 'scripts'), false)
  assert.equal(Object.hasOwn(vscodePackageJson, 'browser'), false)
})

it('CI VSIX matrix matches the Rust cross-compile matrix', () => {
  const workflow = fs.readFileSync(
    path.join(repositoryRoot, '.github', 'workflows', 'CI.yml'),
    'utf8',
  )
  const matrix = readJobMatrix(workflow, 'package-vscode')
  const cliMatrix = readJobMatrix(workflow, 'build-cli')
  const cliTargets = new Set(cliMatrix.map(entry => entry.target))
  const targets = matrix.map(entry => entry.target).sort()

  assert.deepEqual(targets, expectedVsixTargets)
  assert.equal(matrix.length, Object.keys(VSCODE_TARGET_RUST_TARGETS).length)
  for (const entry of matrix) {
    assert.equal(
      entry.rust_target,
      VSCODE_TARGET_RUST_TARGETS[entry.target],
      `${entry.target} must target ${VSCODE_TARGET_RUST_TARGETS[entry.target]}`,
    )
    assert.ok(
      cliTargets.has(entry.rust_target),
      `${entry.rust_target} must be built by the build-cli matrix`,
    )
    assert.equal(entry.web, undefined)
    assert.equal(entry.native_package, undefined)
  }
})

it('release artifact manifest matches CI platform matrices', () => {
  const workflow = fs.readFileSync(
    path.join(repositoryRoot, '.github', 'workflows', 'CI.yml'),
    'utf8',
  )
  const cliMatrix = readJobMatrix(workflow, 'build-cli')
  const vsixMatrix = readJobMatrix(workflow, 'package-vscode')

  const expectedCli = [
    ...cliMatrix.map(entry => `tsp-cli-${entry.target}`),
    'tsp-cli-universal-apple-darwin',
  ].sort()
  const expectedVsix = vsixMatrix
    .map(entry => `vsix-${entry.target}`)
    .sort()

  assert.deepEqual(Object.keys(releaseArtifacts).sort(), ['cli', 'vsix', 'vscode_targets'].sort())
  assertArtifactSet(releaseArtifacts.cli, expectedCli, 'CLI', 25)
  assertArtifactSet(releaseArtifacts.vsix, expectedVsix, 'VSIX', 9)
})

it('Node and VS Code requirements cover the extension host runtime', () => {
  const rootPackageJson = readJson(path.join(repositoryRoot, 'package.json'))
  const vscodePackageJson = readJson(path.join(packageRoot, 'package.json'))
  const languageServerPackageJson = readJson(
    path.join(repositoryRoot, 'packages', 'language-server', 'package.json'),
  )

  assert.equal(
    rootPackageJson.engines.node,
    '^22.18.0 || ^24.11.0 || >=26.0.0',
  )
  assert.equal(vscodePackageJson.engines.vscode, '^1.101.0')
  assert.equal(vscodePackageJson.engines.node, '>=22.13.0')
  assert.equal(vscodePackageJson.devDependencies['@types/vscode'], '1.101.0')
  assert.equal(languageServerPackageJson.engines.node, '>=22.13.0')
})

it('package-vsix accepts supported flags in space and equals forms', () => {
  assert.deepEqual(parsePackageOptions([]), {})
  assert.deepEqual(
    parsePackageOptions([
      '--target',
      'linux-x64',
      '--out',
      'out/tsp-linux.vsix',
      '--rust-binary',
      '/tmp/tsp-lsp',
    ]),
    {
      target: 'linux-x64',
      out: 'out/tsp-linux.vsix',
      rustBinary: '/tmp/tsp-lsp',
    },
  )
  assert.deepEqual(
    parsePackageOptions([
      '--target=darwin-arm64',
      '--out=out/tsp-darwin.vsix',
      '--rust-binary=/tmp/tsp-lsp',
    ]),
    {
      target: 'darwin-arm64',
      out: 'out/tsp-darwin.vsix',
      rustBinary: '/tmp/tsp-lsp',
    },
  )
})

it('package-vsix rejects unknown, duplicate, missing, positional and conflicting flags', () => {
  assert.throws(
    () => parsePackageOptions(['--platform', 'linux-x64']),
    /Unknown option --platform/,
  )
  assert.throws(
    () => parsePackageOptions(['--rust-target', 'x86_64-unknown-linux-gnu']),
    /derives the Rust target from --target/,
  )
  assert.throws(
    () => parsePackageOptions(['--rust-target=x86_64-unknown-linux-gnu']),
    /derives the Rust target from --target/,
  )
  assert.throws(
    () => parsePackageOptions(['--target']),
    /Missing value for --target/,
  )
  assert.throws(
    () => parsePackageOptions(['--target=']),
    /Missing value for --target/,
  )
  assert.throws(
    () => parsePackageOptions(['--target', '--out', 'out.vsix']),
    /Missing value for --target/,
  )
  assert.throws(
    () => parsePackageOptions(['--target', 'linux-x64', '--target=darwin-arm64']),
    /Duplicate option --target/,
  )
  assert.throws(
    () => parsePackageOptions(['linux-x64']),
    /Unexpected positional argument linux-x64/,
  )
})

it('package-vsix derives the Rust target and forwards --rust-binary', () => {
  const plan = resolvePackagePlan(
    parsePackageOptions([
      '--target',
      'linux-x64',
      '--out',
      'out/tsp-linux.vsix',
      '--rust-binary',
      'stage/linux/tsp-lsp',
    ]),
    { cwd: repositoryRoot },
  )
  assert.equal(plan.target, 'linux-x64')
  assert.equal(plan.rustTarget, 'x86_64-unknown-linux-gnu')
  assert.equal(plan.output, path.join(packageRoot, 'out', 'tsp-linux.vsix'))
  assert.equal(
    plan.rustBinary,
    path.join(repositoryRoot, 'stage', 'linux', 'tsp-lsp'),
  )
  assert.deepEqual(bundleServerArgs(plan), [
    '--rust-target',
    'x86_64-unknown-linux-gnu',
    '--rust-binary',
    path.join(repositoryRoot, 'stage', 'linux', 'tsp-lsp'),
  ])

  const stagedPlan = resolvePackagePlan(
    parsePackageOptions(['--target=win32-arm64']),
    { packageDirectory: '/tmp/tsp-package' },
  )
  assert.equal(stagedPlan.rustTarget, 'aarch64-pc-windows-msvc')
  assert.equal(
    stagedPlan.output,
    path.join('/tmp/tsp-package', 'tsp-vscode-win32-arm64.vsix'),
  )
  assert.equal(stagedPlan.rustBinary, undefined)
  assert.deepEqual(bundleServerArgs(stagedPlan), [
    '--rust-target',
    'aarch64-pc-windows-msvc',
  ])

  const hostPlan = resolvePackagePlan(
    parsePackageOptions([]),
    { hostTarget: 'darwin-x64', packageDirectory: '/tmp/tsp-package' },
  )
  assert.equal(hostPlan.target, 'darwin-x64')
  assert.equal(hostPlan.rustTarget, 'x86_64-apple-darwin')
  assert.throws(
    () => resolvePackagePlan(
      parsePackageOptions(['--target=web']),
      { packageDirectory: '/tmp/tsp-package' },
    ),
    /Unsupported VS Code target web/,
  )
})

function readJobMatrix(workflow, jobName) {
  const jobStart = workflow.indexOf(`\n  ${jobName}:`)
  assert.notEqual(jobStart, -1, `${jobName} job must exist`)

  const job = workflow.slice(jobStart)
  const matrixStart = job.indexOf('        include:\n')
  const stepsStart = job.indexOf('\n    steps:', matrixStart)
  assert.notEqual(matrixStart, -1, `${jobName} matrix must exist`)
  assert.notEqual(stepsStart, -1, `${jobName} job steps must exist`)

  const entries = []
  let current
  for (const line of job.slice(matrixStart, stepsStart).split('\n')) {
    const entryMatch = line.match(/^ {10}- ([a-z_]+): (.+)$/)
    if (entryMatch) {
      current = { [entryMatch[1]]: entryMatch[2] }
      entries.push(current)
      continue
    }
    const fieldMatch = line.match(/^ {12}([a-z_]+): (.+)$/)
    if (fieldMatch && current) {
      current[fieldMatch[1]] = fieldMatch[2]
    }
  }
  return entries
}

function readJson(file) {
  return JSON.parse(fs.readFileSync(file, 'utf8'))
}

function assertArtifactSet(actual, expected, kind, count) {
  assert.equal(actual.length, count, `${kind} artifact count`)
  assert.equal(
    new Set(actual).size,
    actual.length,
    `${kind} artifacts must be unique`,
  )
  assert.deepEqual([...actual].sort(), expected)
}

it('bundles local debug ahead of stale release and preserves explicit release packaging', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-bundle-server-'))
  try {
    const scripts = path.join(root, 'packages/vscode/scripts')
    function write(relative, contents) {
      const file = path.join(root, relative)
      fs.mkdirSync(path.dirname(file), { recursive: true })
      fs.writeFileSync(file, contents)
    }
    for (const script of ['bundle-server.mjs', 'platform.mjs']) {
      write(`packages/vscode/scripts/${script}`, fs.readFileSync(path.join(packageRoot, 'scripts', script)))
    }
    write('packages/language-server/dist/bin.cjs', '')
    write('stdlib/std/index.d.tsp', '')
    const executable = process.platform === 'win32' ? 'tsp-lsp.exe' : 'tsp-lsp'
    write(`target/release/${executable}`, 'stale release')
    write(`target/debug/${executable}`, 'fresh debug')
    write('target/aarch64-unknown-linux-gnu/release/tsp-lsp', 'target release')
    const run = (...args) => childProcess.execFileSync(process.execPath, [path.join(scripts, 'bundle-server.mjs'), ...args], {
      env: { ...process.env, TSP_LSP_PATH: '' },
    })
    const bundled = name => fs.readFileSync(path.join(root, 'packages/vscode/server/language-server', name), 'utf8')
    run()
    assert.equal(bundled(executable), 'fresh debug')
    run('--rust-target', 'aarch64-unknown-linux-gnu')
    assert.equal(bundled('tsp-lsp'), 'target release')
    run('--rust-binary', path.join(root, `target/release/${executable}`))
    assert.equal(bundled(executable), 'stale release')
  }
  finally {
    fs.rmSync(root, { recursive: true, force: true })
  }
})
