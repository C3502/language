import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import process from 'node:process'
import url from 'node:url'
import { Targets } from '@vscode/vsce/out/package.js'
import {
  inferHostPlatformPackage,
  NATIVE_PACKAGE_VSCODE_TARGETS,
  vscodeTargetFromPlatform,
} from '../scripts/platform.mjs'

const { it } = process.env.VITEST
  ? await import('vite-plus/test')
  : await import('node:test')

const packageRoot = path.resolve(
  path.dirname(url.fileURLToPath(import.meta.url)),
  '..',
)
const repositoryRoot = path.resolve(packageRoot, '..', '..')
const nativeRoot = path.join(repositoryRoot, 'packages', 'native')
const releaseArtifacts = readJson(
  path.join(repositoryRoot, '.github', 'release-artifacts.json'),
)
const expectedMatrixTargets = [
  'alpine-arm64',
  'alpine-x64',
  'darwin-arm64',
  'darwin-x64',
  'linux-arm64',
  'linux-armhf',
  'linux-x64',
  'win32-arm64',
  'win32-x64',
  'web',
].sort()

it('native package names map to current vsce targets', () => {
  const expectedMappings = {
    'tsp-native-darwin-arm64': 'darwin-arm64',
    'tsp-native-darwin-x64': 'darwin-x64',
    'tsp-native-linux-arm-gnueabihf': 'linux-armhf',
    'tsp-native-linux-arm64-gnu': 'linux-arm64',
    'tsp-native-linux-arm64-musl': 'alpine-arm64',
    'tsp-native-linux-x64-gnu': 'linux-x64',
    'tsp-native-linux-x64-musl': 'alpine-x64',
    'tsp-native-win32-arm64-msvc': 'win32-arm64',
    'tsp-native-win32-x64-msvc': 'win32-x64',
  }

  assert.deepEqual(NATIVE_PACKAGE_VSCODE_TARGETS, expectedMappings)
  const nativePackageJson = readJson(path.join(nativeRoot, 'package.json'))
  for (const [nativePackage, target] of Object.entries(expectedMappings)) {
    assert.equal(vscodeTargetFromPlatform(nativePackage), target)
    assert.ok(Targets.has(target), `${target} must be accepted by @vscode/vsce`)
    assert.ok(
      Object.hasOwn(nativePackageJson.optionalDependencies, nativePackage),
      `${nativePackage} must be declared as an optional native dependency`,
    )
  }
  assert.ok(Targets.has('web'), 'web must be accepted by @vscode/vsce')
  assert.equal(
    vscodeTargetFromPlatform('tsp-native-linux-arm-musleabihf'),
    undefined,
  )
  assert.equal(
    vscodeTargetFromPlatform('tsp-native-win32-x64-gnu'),
    undefined,
  )
})

it('host platform inference handles glibc, musl, and armv7', () => {
  const glibcReport = {
    getReport: () => ({ header: { glibcVersionRuntime: '2.31' } }),
  }
  const muslReport = {
    getReport: () => ({ header: {} }),
  }

  assert.equal(
    inferHostPlatformPackage({
      platform: 'linux',
      arch: 'x64',
      report: glibcReport,
    }),
    'tsp-native-linux-x64-gnu',
  )
  assert.equal(
    inferHostPlatformPackage({
      platform: 'linux',
      arch: 'arm64',
      report: muslReport,
    }),
    'tsp-native-linux-arm64-musl',
  )
  assert.equal(
    inferHostPlatformPackage({
      platform: 'linux',
      arch: 'arm',
      report: glibcReport,
    }),
    'tsp-native-linux-arm-gnueabihf',
  )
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

  const browserPlatform = fs.readFileSync(
    path.join(packageRoot, 'src', 'browser-platform.ts'),
    'utf8',
  )
  assert.match(browserPlatform, /vscode-languageclient\/browser/u)
  assert.match(browserPlatform, /VIRTUAL_SCHEME = 'tsp'/u)
  assert.match(browserPlatform, /VIRTUAL_AUTHORITY = 'workspace'/u)
  assert.match(browserPlatform, /new Worker\(/u)
})

it('activates for TSP documents without package scripts', () => {
  const vscodePackageJson = readJson(path.join(packageRoot, 'package.json'))

  assert.deepEqual(vscodePackageJson.activationEvents, [
    'onLanguage:tsp',
    'onCommand:tsp.restartServer',
    'onCommand:tsp.showServerOutput',
  ])
  assert.equal(Object.hasOwn(vscodePackageJson, 'scripts'), false)
})

it('CI VSIX matrix matches native packages and target binaries', () => {
  const nativePackageJson = readJson(path.join(nativeRoot, 'package.json'))
  const workflow = fs.readFileSync(
    path.join(repositoryRoot, '.github', 'workflows', 'CI.yml'),
    'utf8',
  )
  const matrix = readJobMatrix(workflow, 'package-vscode')
  const nativeBuildMatrix = readJobMatrix(workflow, 'build-native')
  const targets = matrix.map(entry => entry.target).sort()

  assert.deepEqual(targets, expectedMatrixTargets)
  for (const entry of matrix) {
    if (entry.target === 'web') {
      assert.equal(entry.web, 'true')
      assert.ok(Targets.has('web'))
      continue
    }
    assert.equal(vscodeTargetFromPlatform(entry.native_package), entry.target)
    assert.ok(Targets.has(entry.target))
    assert.ok(
      Object.hasOwn(nativePackageJson.optionalDependencies, entry.native_package),
      `${entry.native_package} must be an optional native dependency`,
    )
    assert.ok(
      nativePackageJson.napi.targets.includes(entry.rust_target),
      `${entry.rust_target} must be declared in tsp-native napi targets`,
    )
    const nativeBuildEntry = nativeBuildMatrix.find(
      candidate => candidate.target === entry.rust_target,
    )
    assert.ok(
      nativeBuildEntry,
      `${entry.rust_target} must be built by the build-native matrix`,
    )
    assert.equal(nativeBuildEntry.npm_dir, entry.npm_dir)

    const platformManifest = readJson(
      path.join(nativeRoot, 'npm', entry.npm_dir, 'package.json'),
    )
    assert.equal(platformManifest.name, entry.native_package)
    assert.equal(platformManifest.main, entry.native_binary)
  }
})

it('release artifact manifest matches CI platform matrices', () => {
  const workflow = fs.readFileSync(
    path.join(repositoryRoot, '.github', 'workflows', 'CI.yml'),
    'utf8',
  )
  const cliMatrix = readJobMatrix(workflow, 'build-cli')
  const nativeBuildMatrix = readJobMatrix(workflow, 'build-native')
  const vsixMatrix = readJobMatrix(workflow, 'package-vscode')

  const expectedCli = [
    ...cliMatrix.map(entry => `tsp-cli-${entry.target}`),
    'tsp-cli-universal-apple-darwin',
  ].sort()
  const expectedNapi = [
    ...nativeBuildMatrix.map(entry => `bindings-${entry.target}`),
    'bindings-universal-apple-darwin',
  ].sort()
  const expectedVsix = vsixMatrix
    .map(entry => `vsix-${entry.target}`)
    .sort()

  assertArtifactSet(releaseArtifacts.cli, expectedCli, 'CLI', 25)
  assertArtifactSet(releaseArtifacts.napi, expectedNapi, 'NAPI', 25)
  assertArtifactSet(releaseArtifacts.vsix, expectedVsix, 'VSIX', 10)
  assert.deepEqual(releaseArtifacts.support, ['tsp-native-loader'])
})

it('Node and VS Code requirements cover the WASI runtime floor', () => {
  const rootPackageJson = readJson(path.join(repositoryRoot, 'package.json'))
  const vscodePackageJson = readJson(path.join(packageRoot, 'package.json'))
  const nativePackageJson = readJson(path.join(nativeRoot, 'package.json'))
  const languageServerPackageJson = readJson(
    path.join(repositoryRoot, 'packages', 'language-server', 'package.json'),
  )
  const wasiPackages = ['wasm32-wasi', 'wasm32-wasip1'].map(directory =>
    readJson(path.join(nativeRoot, 'npm', directory, 'package.json')),
  )

  assert.equal(
    rootPackageJson.engines.node,
    '^22.18.0 || ^24.11.0 || >=26.0.0',
  )
  assert.equal(vscodePackageJson.engines.vscode, '^1.101.0')
  assert.equal(vscodePackageJson.engines.node, '>=22.13.0')
  assert.equal(vscodePackageJson.devDependencies['@types/vscode'], '1.101.0')
  assert.equal(nativePackageJson.engines.node, '>=22.13.0')
  assert.equal(languageServerPackageJson.engines.node, '>=22.13.0')
  for (const wasiPackageJson of wasiPackages) {
    assert.match(wasiPackageJson.engines.node, />=22\.13\.0/)
  }
})

it('native platform manifests share the WASI-compatible Node floor', () => {
  const platformDirectories = fs.readdirSync(path.join(nativeRoot, 'npm'), {
    withFileTypes: true,
  })

  for (const directory of platformDirectories) {
    if (!directory.isDirectory() || directory.name.startsWith('.')) {
      continue
    }
    const platformPackageJson = readJson(
      path.join(nativeRoot, 'npm', directory.name, 'package.json'),
    )
    assert.match(
      platformPackageJson.engines.node,
      />=22\.13\.0/,
      `${platformPackageJson.name} must require Node.js >=22.13.0`,
    )
  }
})

function readJobMatrix(workflow, jobName) {
  const jobStart = workflow.indexOf(`\n  ${jobName}:`)
  assert.notEqual(jobStart, -1, `${jobName} job must exist`)

  const job = workflow.slice(jobStart)
  const matrixStart = job.indexOf('        include:\n')
  const stepsStart = job.indexOf('\n    steps:', matrixStart)
  assert.notEqual(matrixStart, -1, 'VSIX matrix must exist')
  assert.notEqual(stepsStart, -1, 'VSIX job steps must exist')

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
