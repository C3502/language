import childProcess from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import process from 'node:process'
import url from 'node:url'

const { spawnSync } = childProcess

const packageRoot = path.resolve(
  path.dirname(url.fileURLToPath(import.meta.url)),
  '..',
)
const repositoryRoot = path.resolve(packageRoot, '..', '..')
const stagingDir = path.join(packageRoot, '.napi-native')
const npmDir = path.join(packageRoot, 'npm')
const napiCli = path.join(
  packageRoot,
  'node_modules',
  '@napi-rs',
  'cli',
  'dist',
  'cli.js',
)
const rawArgs = process.argv.slice(2)
const isDev = rawArgs.includes('--dev')
const napiBuildArgs = rawArgs.filter(arg => arg !== '--dev')

fs.rmSync(stagingDir, { recursive: true, force: true })
fs.mkdirSync(stagingDir, { recursive: true })

for (const file of fs.readdirSync(packageRoot)) {
  if (
    /^tsp-native\..+\.node$/.test(file)
    || /^tsp-native\.(?:wasi|wasm32-wasi)/.test(file)
    || /^wasi-worker.*\.mjs$/.test(file)
    || file === 'tsp-native.native.d.cts'
  ) {
    fs.rmSync(path.join(packageRoot, file), { force: true })
  }
}

const result = spawnSync(
  process.execPath,
  [
    napiCli,
    'build',
    ...napiBuildArgs,
    '--manifest-path',
    path.join(repositoryRoot, 'crates', 'tsp-napi', 'Cargo.toml'),
    '--platform',
    ...(isDev ? [] : ['--release']),
    '--js',
    'binding.cjs',
    '--dts',
    'binding.d.cts',
    '--output-dir',
    stagingDir,
  ],
  {
    cwd: packageRoot,
    env: process.env,
    stdio: 'inherit',
  },
)

if (result.error) {
  throw result.error
}
if (result.status !== 0) {
  throw new Error(`napi build failed with exit code ${result.status}`)
}

const bindingFile = path.join(stagingDir, 'binding.cjs')
if (!fs.existsSync(bindingFile)) {
  throw new Error(`napi build did not generate ${bindingFile}`)
}
fs.copyFileSync(bindingFile, path.join(packageRoot, 'binding.cjs'))

const nativeFile = fs
  .readdirSync(stagingDir)
  .find(file => file.startsWith('tsp-native.') && file.endsWith('.node'))
if (!nativeFile) {
  throw new Error('napi build did not generate a native binding')
}

const prefix = 'tsp-native.'
const platformArchAbi = nativeFile.slice(prefix.length, -'.node'.length)
const platformPackageDir = path.join(npmDir, platformArchAbi)
if (!fs.existsSync(path.join(platformPackageDir, 'package.json'))) {
  throw new Error(
    `Missing ${path.join(platformPackageDir, 'package.json')}. Run \`vp run tsp-native#packages\` first.`,
  )
}

const source = path.join(stagingDir, nativeFile)
const destination = path.join(platformPackageDir, nativeFile)
fs.rmSync(destination, { force: true })
fs.renameSync(source, destination)
fs.rmSync(stagingDir, { recursive: true, force: true })

console.log(`Built ${platformArchAbi} native package -> ${destination}`)
