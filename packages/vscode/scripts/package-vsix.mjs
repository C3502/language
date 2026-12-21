import childProcess from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import process from 'node:process'
import url from 'node:url'
import {
  inferHostPlatformPackage,
  vscodeTargetFromPlatform,
} from './platform.mjs'

const { spawnSync } = childProcess

const packageRoot = path.resolve(
  path.dirname(url.fileURLToPath(import.meta.url)),
  '..',
)
const platform = readOption('--platform') ?? inferHostPlatformPackage()
const target = readOption('--target') ?? (platform
  ? vscodeTargetFromPlatform(platform)
  : undefined)
const web = target === 'web'

if (!platform && !web) {
  throw new Error(
    'Unable to infer the host platform; pass it with --platform.',
  )
}

if (!target) {
  throw new Error(
    `No VS Code target is available for ${platform ?? 'web'}. Pass a supported --target explicitly.`,
  )
}
const requestedOutput = readOption('--out')
const output = requestedOutput
  ? path.resolve(packageRoot, requestedOutput)
  : path.join(packageRoot, `tsp-vscode-${target}.vsix`)

if (web) {
  fs.rmSync(path.join(packageRoot, 'server'), { recursive: true, force: true })
}
else {
  run(process.execPath, [
    path.join(packageRoot, 'scripts', 'bundle-server.mjs'),
    '--platform',
    platform,
  ])
}

const vsce = resolveBin('vsce')
run(vsce, [
  'package',
  '--no-dependencies',
  '--allow-missing-repository',
  '--skip-license',
  '--target',
  target,
  '--out',
  output,
])

console.log(`Packaged ${target} extension -> ${output}`)

function run(command, args) {
  const result = spawnSync(command, args, {
    cwd: packageRoot,
    env: process.env,
    stdio: 'inherit',
  })
  if (result.error) {
    throw result.error
  }
  if (result.status !== 0) {
    throw new Error(
      `${path.basename(command)} failed with exit code ${result.status}`,
    )
  }
}

function resolveBin(name) {
  const executable = process.platform === 'win32' ? `${name}.cmd` : name
  const candidates = [
    path.join(packageRoot, 'node_modules', '.bin', executable),
    path.resolve(packageRoot, '..', '..', 'node_modules', '.bin', executable),
  ]
  const found = candidates.find(candidate => fs.existsSync(candidate))
  if (!found) {
    throw new Error(`Unable to find ${name}. Run \`pnpm install\` first.`)
  }
  return found
}

function readOption(name) {
  const inline = process.argv.find(argument => argument.startsWith(`${name}=`))
  if (inline) {
    return inline.slice(name.length + 1)
  }
  const index = process.argv.indexOf(name)
  return index === -1 ? undefined : process.argv[index + 1]
}
