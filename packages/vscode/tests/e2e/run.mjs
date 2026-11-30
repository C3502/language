import childProcess from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import process from 'node:process'
import url from 'node:url'
import {
  downloadAndUnzipVSCode,
  runTests,
} from '@vscode/test-electron'

const { spawnSync } = childProcess
const testRoot = path.dirname(url.fileURLToPath(import.meta.url))
const packageRoot = path.resolve(testRoot, '..', '..')
const extensionDevelopmentPath = process.argv[2]
  ? path.resolve(process.argv[2])
  : packageRoot
const fixtureWorkspace = path.join(testRoot, 'fixtures', 'workspace')
const extensionTestsPath = path.join(testRoot, 'suite', 'index.cjs')

if (process.platform === 'linux' && !hasDisplay()) {
  relaunchUnderXvfb()
}

void main().catch((error) => {
  console.error('VS Code extension host E2E failed.')
  console.error(error instanceof Error ? error.stack : error)
  process.exitCode = 1
})

async function main() {
  verifyBuildArtifacts()
  const vscodeExecutablePath = await resolveVSCodeExecutable()
  log(`VS Code executable: ${vscodeExecutablePath}`)
  log(`extension: ${extensionDevelopmentPath}`)
  log(`workspace: ${fixtureWorkspace}`)

  const configuredProfile = process.env.TSP_VSCODE_PROFILE_DIR?.trim()
  const profileRoot
    = configuredProfile
      || fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-vscode-e2e-'))
  const launchArgs = [
    fixtureWorkspace,
    '--disable-extensions',
    '--disable-workspace-trust',
    '--skip-welcome',
    '--skip-release-notes',
    '--disable-updates',
    '--disable-telemetry',
    `--extensions-dir=${path.join(profileRoot, 'extensions')}`,
    `--user-data-dir=${path.join(profileRoot, 'user-data')}`,
  ]
  if (process.platform === 'linux') {
    launchArgs.push('--disable-gpu', '--disable-dev-shm-usage')
    if (process.getuid?.() === 0) {
      launchArgs.push('--no-sandbox')
    }
  }
  log(`profile: ${profileRoot}`)

  let exitCode
  try {
    exitCode = await runTests({
      vscodeExecutablePath,
      extensionDevelopmentPath,
      extensionTestsPath,
      extensionTestsEnv: {
        NODE_PATH: '',
        TSP_E2E: '1',
        TSP_LANGUAGE_SERVER_PATH: '',
        TSP_NATIVE_MODULE: '',
        TSP_STDLIB_DIR: '',
      },
      launchArgs,
      reuseMachineInstall: false,
    })
  }
  finally {
    if (!configuredProfile) {
      try {
        fs.rmSync(profileRoot, { recursive: true, force: true })
      }
      catch (error) {
        console.warn(
          `Unable to remove temporary E2E profile ${profileRoot}: ${error instanceof Error ? error.message : error}`,
        )
      }
    }
  }
  if (exitCode !== 0) {
    throw new Error(`Extension host exited with code ${exitCode}.`)
  }
}

async function resolveVSCodeExecutable() {
  const configured = process.env.TSP_VSCODE_EXECUTABLE?.trim()
  if (configured) {
    if (!fs.existsSync(configured)) {
      throw new Error(
        `TSP_VSCODE_EXECUTABLE does not exist: ${configured}`,
      )
    }
    return configured
  }

  return downloadAndUnzipVSCode({
    version: process.env.TSP_VSCODE_VERSION?.trim() || 'stable',
    cachePath:
      process.env.TSP_VSCODE_CACHE?.trim()
      || path.join(os.tmpdir(), 'tsp-vscode-test-electron'),
  })
}

function verifyBuildArtifacts() {
  const required = [
    'package.json',
    'dist/extension.cjs',
    'server/language-server/bin.cjs',
    'server/native/index.cjs',
  ]
  const missing = required.filter(
    relative => !fs.existsSync(path.join(extensionDevelopmentPath, relative)),
  )
  if (missing.length > 0) {
    throw new Error(
      `Missing extension host artifacts in ${extensionDevelopmentPath}: ${missing.join(', ')}.`,
    )
  }
}

function hasDisplay() {
  return Boolean(process.env.DISPLAY || process.env.WAYLAND_DISPLAY)
}

function log(message) {
  process.stdout.write(`[e2e] ${message}\n`)
}

function relaunchUnderXvfb() {
  if (process.env.TSP_E2E_XVFB_ACTIVE === '1') {
    throw new Error(
      'No DISPLAY or WAYLAND_DISPLAY is available inside xvfb-run.',
    )
  }
  const probe = spawnSync('xvfb-run', ['--help'], {
    encoding: 'utf8',
    stdio: 'ignore',
  })
  if (probe.error?.code === 'ENOENT') {
    throw new Error(
      'No display is available and `xvfb-run` was not found. '
      + 'Install Xvfb or provide DISPLAY before running the E2E suite.',
    )
  }

  const result = spawnSync(
    'xvfb-run',
    [
      '-a',
      process.execPath,
      url.fileURLToPath(import.meta.url),
      ...process.argv.slice(2),
    ],
    {
      env: {
        ...process.env,
        TSP_E2E_XVFB_ACTIVE: '1',
      },
      stdio: 'inherit',
    },
  )
  if (result.error) {
    throw result.error
  }
  process.exit(result.status ?? 1)
}
