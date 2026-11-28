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
const stagingDir = path.join(packageRoot, '.napi-universal')
const npmDir = path.join(packageRoot, 'npm')
const napiCli = path.join(
  packageRoot,
  'node_modules',
  '@napi-rs',
  'cli',
  'dist',
  'cli.js',
)

fs.rmSync(stagingDir, { recursive: true, force: true })
fs.mkdirSync(stagingDir, { recursive: true })

for (const target of ['x86_64-apple-darwin', 'aarch64-apple-darwin']) {
  run(process.execPath, [
    napiCli,
    'build',
    '--target',
    target,
    '--manifest-path',
    path.join(repositoryRoot, 'crates', 'tsp-napi', 'Cargo.toml'),
    '--platform',
    '--release',
    '--js',
    'binding.cjs',
    '--dts',
    'binding.d.cts',
    '--output-dir',
    stagingDir,
  ])
}

run(process.execPath, [
  napiCli,
  'universalize',
  '--cwd',
  packageRoot,
  '--output-dir',
  stagingDir,
])

const bindingFile = path.join(stagingDir, 'binding.cjs')
if (!fs.existsSync(bindingFile)) {
  throw new Error(`napi build did not generate ${bindingFile}`)
}
fs.copyFileSync(bindingFile, path.join(packageRoot, 'binding.cjs'))

const universalFile = path.join(
  stagingDir,
  'tsp-native.darwin-universal.node',
)
if (!fs.existsSync(universalFile)) {
  throw new Error(`napi universalize did not generate ${universalFile}`)
}

const platformPackageDir = path.join(npmDir, 'darwin-universal')
if (!fs.existsSync(path.join(platformPackageDir, 'package.json'))) {
  throw new Error(
    `Missing ${path.join(platformPackageDir, 'package.json')}. Run \`vp run tsp-native#packages\` first.`,
  )
}

const destination = path.join(
  platformPackageDir,
  'tsp-native.darwin-universal.node',
)
fs.rmSync(destination, { force: true })
fs.renameSync(universalFile, destination)
fs.rmSync(stagingDir, { recursive: true, force: true })

console.log(`Built universal macOS native package -> ${destination}`)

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
