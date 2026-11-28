'use strict'

const Module = require('node:module')
const path = require('node:path')

const originalResolveFilename = Module._resolveFilename

Module._resolveFilename = function resolveFilename(
  request,
  parent,
  isMain,
  options,
) {
  if (
    parent?.filename
    && isTypeScriptConsumer(parent.filename)
    && (request === 'typescript' || request.startsWith('typescript/'))
  ) {
    const target = request.replace(/^typescript/, '@typescript/native')
    return originalResolveFilename.call(
      this,
      target,
      parent,
      isMain,
      options,
    )
  }
  return originalResolveFilename.call(this, request, parent, isMain, options)
}

function isTypeScriptConsumer(filename) {
  const normalized = path.normalize(filename)
  return (
    normalized.includes(`${path.sep}@typescript-eslint${path.sep}`)
    || normalized.includes(`${path.sep}ts-api-utils${path.sep}`)
  )
}
