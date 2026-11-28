import process from 'node:process'

export const NATIVE_PACKAGE_VSCODE_TARGETS = Object.freeze({
  'tsp-native-darwin-arm64': 'darwin-arm64',
  'tsp-native-darwin-x64': 'darwin-x64',
  'tsp-native-linux-arm-gnueabihf': 'linux-armhf',
  'tsp-native-linux-arm64-gnu': 'linux-arm64',
  'tsp-native-linux-arm64-musl': 'alpine-arm64',
  'tsp-native-linux-x64-gnu': 'linux-x64',
  'tsp-native-linux-x64-musl': 'alpine-x64',
  'tsp-native-win32-arm64-msvc': 'win32-arm64',
  'tsp-native-win32-x64-msvc': 'win32-x64',
})

export function inferHostPlatformPackage(runtime = process) {
  if (runtime.platform === 'darwin') {
    if (runtime.arch === 'arm64' || runtime.arch === 'x64') {
      return `tsp-native-darwin-${runtime.arch}`
    }
    return undefined
  }
  if (runtime.platform === 'linux') {
    const libc = isMusl(runtime) ? 'musl' : 'gnu'
    if (runtime.arch === 'arm64' || runtime.arch === 'x64') {
      return `tsp-native-linux-${runtime.arch}-${libc}`
    }
    if (runtime.arch === 'arm' && libc === 'gnu') {
      return 'tsp-native-linux-arm-gnueabihf'
    }
    return undefined
  }
  if (runtime.platform === 'win32') {
    if (runtime.arch === 'arm64' || runtime.arch === 'x64') {
      return `tsp-native-win32-${runtime.arch}-msvc`
    }
    return undefined
  }
  return undefined
}

export function vscodeTargetFromPlatform(name) {
  return NATIVE_PACKAGE_VSCODE_TARGETS[name]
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
