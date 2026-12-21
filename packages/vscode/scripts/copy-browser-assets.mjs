import fs from 'node:fs'
import path from 'node:path'
import url from 'node:url'

const packageRoot = path.resolve(
  path.dirname(url.fileURLToPath(import.meta.url)),
  '..',
)
const repositoryRoot = path.resolve(packageRoot, '..', '..')
const source = path.join(
  repositoryRoot,
  'packages',
  'native',
  'npm',
  'wasm32-wasip1',
  'tsp-native.wasm32-wasip1.wasm',
)
const destination = path.join(
  packageRoot,
  'dist',
  'tsp-native.wasm32-wasip1.wasm',
)

fs.mkdirSync(path.dirname(destination), { recursive: true })
fs.copyFileSync(source, destination)
console.log(`Copied browser WASM -> ${destination}`)
