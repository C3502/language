'use strict'

const fs = require('node:fs')
const path = require('node:path')
const process = require('node:process')

const packageDir = __dirname
const stdPath = path.join(packageDir, 'std')
const sourcePath = path.join(packageDir, '..', '..', 'stdlib', 'std')

if (process.argv[2] === 'prepare') {
  const stat = fs.lstatSync(stdPath)
  if (!stat.isSymbolicLink()) {
    throw new Error(`expected ${stdPath} to be a symlink before packing`)
  }
  fs.rmSync(stdPath, { recursive: true, force: true })
  fs.cpSync(sourcePath, stdPath, { recursive: true })
}
else if (process.argv[2] === 'restore') {
  fs.rmSync(stdPath, { recursive: true, force: true })
  fs.symlinkSync('../../stdlib/std', stdPath, 'dir')
}
else {
  throw new Error('expected prepare or restore')
}
