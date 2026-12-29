import process from 'node:process'
import fs from 'node:fs'

let releaseManifest
try {
  releaseManifest = JSON.parse(
    fs.readFileSync(new URL('../../../.github/release-artifacts.json', import.meta.url), 'utf8'),
  )
}
catch {
  // Keep standalone bundled script tests usable when only the script fixture is copied.
  releaseManifest = { vscode_targets: {
    'darwin-arm64': 'aarch64-apple-darwin',
    'darwin-x64': 'x86_64-apple-darwin',
    'linux-x64': 'x86_64-unknown-linux-gnu',
    'linux-arm64': 'aarch64-unknown-linux-gnu',
    'linux-armhf': 'armv7-unknown-linux-gnueabihf',
    'alpine-x64': 'x86_64-unknown-linux-musl',
    'alpine-arm64': 'aarch64-unknown-linux-musl',
    'win32-x64': 'x86_64-pc-windows-msvc',
    'win32-arm64': 'aarch64-pc-windows-msvc',
  } }
}

export const VSCODE_TARGET_RUST_TARGETS = Object.freeze(releaseManifest.vscode_targets)

export function inferHostVscodeTarget(runtime = process) {
  if (runtime.platform === 'darwin') {
    if (runtime.arch === 'arm64' || runtime.arch === 'x64') {
      return `darwin-${runtime.arch}`
    }
    return undefined
  }
  if (runtime.platform === 'linux') {
    const libc = isMusl(runtime) ? 'musl' : 'gnu'
    if (runtime.arch === 'x64' || runtime.arch === 'arm64') {
      if (libc === 'musl') {
        return runtime.arch === 'x64' ? 'alpine-x64' : 'alpine-arm64'
      }
      return runtime.arch === 'x64' ? 'linux-x64' : 'linux-arm64'
    }
    if (runtime.arch === 'arm' && libc === 'gnu') {
      return 'linux-armhf'
    }
    return undefined
  }
  if (runtime.platform === 'win32') {
    if (runtime.arch === 'arm64' || runtime.arch === 'x64') {
      return `win32-${runtime.arch}`
    }
    return undefined
  }
  return undefined
}

export function rustTargetFromVscodeTarget(target) {
  return VSCODE_TARGET_RUST_TARGETS[target]
}

function isMusl(runtime) {
  try {
    const header = runtime.report?.getReport?.()?.header
    return Boolean(header) && !header.glibcVersionRuntime
  }
  catch {
    return false
  }
}
