import process from 'node:process'

export function inferHostPlatformPackage() {
  if (process.platform === 'darwin') {
    if (process.arch === 'arm64' || process.arch === 'x64') {
      return `tsp-native-darwin-${process.arch}`
    }
    return undefined
  }
  if (process.platform === 'linux') {
    if (process.arch === 'arm64' || process.arch === 'x64') {
      return `tsp-native-linux-${process.arch}-gnu`
    }
    return undefined
  }
  if (process.platform === 'win32') {
    if (process.arch === 'arm64' || process.arch === 'x64') {
      return `tsp-native-win32-${process.arch}-msvc`
    }
    return undefined
  }
  return undefined
}

export function vscodeTargetFromPlatform(name) {
  return name
    .replace(/^tsp-native-/, '')
    .replace(/-(?:gnu|musl|msvc)$/, '')
}
