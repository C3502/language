import childProcess from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import process from 'node:process'
import url from 'node:url'
import {
  inferHostVscodeTarget,
  rustTargetFromVscodeTarget,
  VSCODE_TARGET_RUST_TARGETS,
} from './platform.mjs'

const { spawnSync } = childProcess

const packageRoot = path.resolve(
  path.dirname(url.fileURLToPath(import.meta.url)),
  '..',
)

export const PACKAGE_OPTIONS = Object.freeze({
  '--target': 'target',
  '--out': 'out',
  '--rust-binary': 'rustBinary',
})

/**
 * Parses `package-vsix.mjs` arguments. Every option accepts both
 * `--name value` and `--name=value`; unknown, duplicate, conflicting,
 * positional, and value-less options are rejected.
 */
export function parsePackageOptions(argv) {
  const parsed = {}
  for (let index = 0; index < argv.length; index += 1) {
    const argument = argv[index]
    if (!argument.startsWith('-')) {
      throw new Error(
        `Unexpected positional argument ${argument}. Supported options: `
        + '--target <target>, --out <path>, --rust-binary <path>.',
      )
    }
    const equals = argument.indexOf('=')
    const name = equals === -1 ? argument : argument.slice(0, equals)
    if (name === '--rust-target') {
      throw new Error(
        'Unsupported option --rust-target: package-vsix derives the Rust '
        + 'target from --target. Pass --target <vscode-target> instead.',
      )
    }
    const key = PACKAGE_OPTIONS[name]
    if (!key) {
      throw new Error(
        `Unknown option ${name}. Supported options: `
        + '--target <target>, --out <path>, --rust-binary <path>.',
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

/**
 * Resolves the packaging plan from parsed flags. `--rust-binary` is resolved
 * against the caller's working directory before it is forwarded to
 * `bundle-server.mjs` (which runs with the package directory as cwd).
 */
export function resolvePackagePlan(
  parsed,
  { hostTarget, cwd = process.cwd(), packageDirectory = packageRoot } = {},
) {
  const target = parsed.target ?? hostTarget ?? inferHostVscodeTarget()
  if (!target) {
    throw new Error(
      'Unable to infer the host VS Code target; pass a supported --target explicitly.',
    )
  }
  const rustTarget = rustTargetFromVscodeTarget(target)
  if (!rustTarget) {
    throw new Error(
      `Unsupported VS Code target ${target}. Pass one of: ${
        Object.keys(VSCODE_TARGET_RUST_TARGETS).join(', ')
      }`,
    )
  }
  const output = parsed.out
    ? path.resolve(packageDirectory, parsed.out)
    : path.join(packageDirectory, `tsp-vscode-${target}.vsix`)
  const rustBinary = parsed.rustBinary
    ? path.resolve(cwd, parsed.rustBinary)
    : undefined
  return { target, rustTarget, output, rustBinary }
}

/** Arguments forwarded to `bundle-server.mjs` for a resolved plan. */
export function bundleServerArgs(plan) {
  const args = ['--rust-target', plan.rustTarget]
  if (plan.rustBinary) {
    args.push('--rust-binary', plan.rustBinary)
  }
  return args
}

function main(argv = process.argv.slice(2)) {
  const plan = resolvePackagePlan(parsePackageOptions(argv))

  run(process.execPath, [
    path.join(packageRoot, 'scripts', 'bundle-server.mjs'),
    ...bundleServerArgs(plan),
  ])

  const vsce = resolveBin('vsce')
  run(vsce, [
    'package',
    '--no-dependencies',
    '--allow-missing-repository',
    '--skip-license',
    '--target',
    plan.target,
    '--out',
    plan.output,
  ])

  console.log(`Packaged ${plan.target} extension -> ${plan.output}`)
}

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

function isMainModule() {
  if (process.argv[1] === undefined) {
    return false
  }
  try {
    return fs.realpathSync(process.argv[1])
      === fs.realpathSync(url.fileURLToPath(import.meta.url))
  }
  catch {
    return false
  }
}

if (isMainModule()) {
  main()
}
