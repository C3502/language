import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import url from 'node:url'
import util from 'node:util'

const { it } = process.env.VITEST
  ? await import('vite-plus/test')
  : await import('node:test')

const packageRoot = path.resolve(
  path.dirname(url.fileURLToPath(import.meta.url)),
  '..',
)
const repositoryRoot = path.resolve(packageRoot, '..', '..')
const schemaPath = path.join(packageRoot, 'schemas', 'tsp.schema.json')
const schema = readJson(schemaPath)
const vscodePackageJson = readJson(path.join(packageRoot, 'package.json'))

it('defines a Draft-07 JSON Schema for tsp.json manifests', () => {
  assert.equal(schema.$schema, 'http://json-schema.org/draft-07/schema#')
  assert.equal(schema.type, 'object')
  assert.equal(schema.additionalProperties, false)

  const documentedProperties = [
    '$schema',
    'name',
    'version',
    'private',
    'description',
    'license',
    'tsp',
    'exports',
    'imports',
    'bin',
    'build',
    'dependencies',
    'devDependencies',
    'workspace',
  ]
  for (const property of documentedProperties) {
    const propertySchema = schema.properties[property]
    assert.ok(propertySchema, `schema.properties.${property} must be defined`)
    const description = propertySchema.description
      ?? (propertySchema.$ref === undefined
        ? undefined
        : resolveRef(propertySchema.$ref).description)
    assert.equal(typeof description, 'string', `schema.properties.${property} needs a description`)
    assert.ok(description.length > 0, `schema.properties.${property} needs a non-empty description`)
  }
  for (const [name, definition] of Object.entries(schema.definitions)) {
    assert.equal(typeof definition.description, 'string', `definitions.${name} needs a description`)
    assert.ok(definition.description.length > 0)
  }

  assert.equal(schema.properties.private.default, false)

  const buildConfig = schema.definitions.buildConfig
  assert.equal(buildConfig.additionalProperties, false)
  assert.deepEqual(buildConfig.required, ['entry'])
  assert.equal(buildConfig.properties.dtsp.default, false)
  assert.equal(buildConfig.properties.outDir.default, 'dist')
  assert.deepEqual(buildConfig.properties.target.oneOf[0].enum, ['js', 'native'])
  assert.equal(buildConfig.properties.target.oneOf[1].minItems, 1)
  assert.equal(buildConfig.properties.target.oneOf[1].uniqueItems, true)
  assert.deepEqual(buildConfig.properties.target.oneOf[1].items.enum, ['js', 'native'])

  assert.equal(schema.definitions.workspace.additionalProperties, false)
  assert.equal(schema.definitions.workspace.properties.members.minItems, 1)
  assert.ok(schema.properties.targets.description.includes('build.target'))
  assert.deepEqual(schema.properties.targets.not, {})
})

it('registers jsonValidation for tsp.json without a new activation event', () => {
  assert.deepEqual(vscodePackageJson.contributes.jsonValidation, [
    {
      fileMatch: 'tsp.json',
      url: './schemas/tsp.schema.json',
    },
  ])

  const [validation] = vscodePackageJson.contributes.jsonValidation
  const target = path.resolve(packageRoot, validation.url)
  assert.equal(target, schemaPath)
  assert.ok(fs.existsSync(target))
  assert.deepEqual(vscodePackageJson.activationEvents, [
    'onLanguage:tsp',
    'onCommand:tsp.restartServer',
    'onCommand:tsp.showServerOutput',
  ])
})

it('does not exclude the schema from the packaged VSIX', () => {
  const patterns = fs.readFileSync(path.join(packageRoot, '.vscodeignore'), 'utf8')
    .split(/\r?\n/u)
    .map(line => line.trim())
    .filter(line => line.length > 0 && !line.startsWith('#'))

  for (const pattern of patterns) {
    assert.equal(
      isIgnoredByPattern('schemas/tsp.schema.json', pattern),
      false,
      `.vscodeignore pattern \`${pattern}\` must not exclude schemas/tsp.schema.json`,
    )
  }
})

it('accepts the language-design.md 1.19.1 manifest example and virtual workspace', () => {
  const example = readLanguageDesignManifestExample()
  assert.equal(example.name, '@acme/http')
  assert.equal(example.version, '1.2.0')
  expectValid(example, 'the 1.19.1 tsp.json example must satisfy the schema')

  // 1.19.6 virtual workspace manifest (no name/version).
  expectValid({ workspace: { members: ['packages/*'] } })
  // Private applications may omit `version` and `exports`.
  expectValid({ name: '@acme/app', private: true })
  // `$schema` is allowed at the top level for editors that support it.
  expectValid({ $schema: './schemas/tsp.schema.json', ...example })
  expectValid({
    name: '@acme/root',
    version: '0.1.0',
    private: true,
    workspace: { members: ['packages/*'] },
  })
  expectValid({
    name: '@acme/app',
    version: '1.0.0',
    build: [
      { entry: './src/index.tsp' },
      {
        entry: ['./src/a.tsp', './src/b.tsp'],
        dtsp: true,
        outDir: 'out',
        target: ['js', 'native'],
      },
      { entry: { index: './src/index.tsp', cli: './src/cli.tsp' } },
    ],
  })
})

it('rejects invalid package names, imports, and deprecated top-level targets', () => {
  const base = { name: '@acme/app', version: '1.0.0' }

  for (const name of [
    'http',
    '@acme',
    '@acme/',
    '@/app',
    '@Acme/app',
    '@acme/App',
    '@acme/app/client',
    '@acme/-app',
    '@acme/app!',
    '@std/app',
    '@acme/std',
  ]) {
    expectInvalid({ ...base, name }, `package name \`${name}\` must be rejected`)
  }

  expectInvalid({
    ...base,
    dependencies: { core: '^1.0.0' },
  }, 'dependency keys must use the @scope/name format')
  expectInvalid({
    ...base,
    dependencies: { '@std/core': '^1.0.0' },
  }, 'the reserved std namespace must be rejected')
  expectInvalid({
    ...base,
    dependencies: { '@acme/core': 'not a range' },
  }, 'dependency version ranges must be valid SemVer ranges')
  expectInvalid({
    ...base,
    imports: { 'internal/*': './src/internal/*.tsp' },
  }, 'private import keys must start with #')
  expectInvalid({
    ...base,
    imports: { '#': './src/internal.tsp' },
  }, 'private import keys must not be empty after #')
  expectInvalid({
    ...base,
    imports: { '#internal/*/*': './src/internal/*.tsp' },
  }, 'private import keys may contain at most one *')
  expectInvalid({
    ...base,
    imports: { '#internal/*': './src/internal/file.tsp' },
  }, 'wildcard import keys require a wildcard target')
  expectInvalid({
    ...base,
    imports: { '#internal': './src/internal/*.tsp' },
  }, 'non-wildcard import keys require a target without *')
  expectInvalid({
    ...base,
    targets: ['js'],
  }, 'deprecated top-level targets must be rejected')
  expectInvalid({
    ...base,
    exports: { bad: './src/index.tsp' },
  }, 'export keys must be . or start with ./')
  expectInvalid({
    ...base,
    exports: { '.': {} },
  }, 'layered exports must declare types and/or source')
})

it('enforces version, build, export, bin, dependency, and workspace constraints', () => {
  const base = { name: '@acme/app', version: '1.0.0' }

  for (const version of ['1.0', 'v1.2.3', '01.2.3', '1.2.3-01', '1.2.3+'])
    expectInvalid({ ...base, version }, `invalid SemVer \`${version}\` must be rejected`)
  for (const range of ['', '=>1', 'not a range', '^1.0.0 || ^2.0.0', '>= *'])
    expectInvalid({ ...base, tsp: range }, `invalid SemVer range \`${range}\` must be rejected`)

  expectValid({ ...base, build: { entry: './src/index.tsp' } })
  expectValid({
    ...base,
    build: { entry: { index: './src/index.tsp' }, target: 'native' },
  })
  expectInvalid({ ...base, build: { entry: './src/index.tsp', target: 'wasm' } })
  expectInvalid({ ...base, build: { entry: './src/index.tsp', target: ['js', 'js'] } })
  expectInvalid({ ...base, build: { entry: [] } })
  expectInvalid({ ...base, build: { entry: './src/index.tsp', unknown: true } })
  expectInvalid({ ...base, build: { target: 'js' } })

  expectValid({
    ...base,
    exports: {
      '.': './src/index.tsp',
      './utils/*': {
        types: './dist/utils/*.d.tsp',
        source: './src/utils/*.tsp',
      },
    },
  })
  expectInvalid({ ...base, exports: { './utils/*': './src/utils.tsp' } })
  expectInvalid({ ...base, exports: { './format': './src/*.tsp' } })
  expectInvalid({
    ...base,
    exports: { '.': { types: './dist/index.d.tsp', extra: './x.tsp' } },
  })
  expectInvalid({ ...base, exports: { './a/*/*': './src/a/*.tsp' } })
  expectInvalid({ ...base, exports: { './a': '/abs/path.tsp' } })

  expectValid({ ...base, bin: { cli: './src/cli.tsp' } })
  expectInvalid({ ...base, bin: { 'my cli': './src/cli.tsp' } })
  expectInvalid({ ...base, bin: { cli: './src/cli.d.tsp' } })
  expectInvalid({ ...base, bin: { cli: './src/cli.ts' } })

  expectValid({
    ...base,
    dependencies: {
      '@acme/core': '^1.0.0',
      '@acme/local': { path: '../local' },
      '@acme/shared': { workspace: true },
      '@acme/codec': {
        git: 'https://git.example.com/acme/codec.git',
        rev: '3f2c9a1',
        tag: 'v1.0.0',
        branch: 'main',
      },
    },
  })
  expectInvalid({
    ...base,
    dependencies: { '@acme/core': { path: '../core', workspace: true } },
  })
  expectInvalid({
    ...base,
    dependencies: { '@acme/core': { workspace: false } },
  })
  expectInvalid({
    ...base,
    dependencies: { '@acme/core': { git: '' } },
  })
  expectInvalid({
    ...base,
    dependencies: { '@acme/core': { path: '../core', extra: true } },
  })

  expectValid({ workspace: { members: ['packages/*'] } })
  expectInvalid({ workspace: { members: [] } })
  expectInvalid({ workspace: { members: [''] } })
  expectInvalid({ workspace: { members: ['packages/*'], extra: true } })
  expectInvalid({ name: '@acme/root' })
  expectInvalid({ version: '1.0.0' })
  expectInvalid({ private: false })
})

function readJson(file) {
  return JSON.parse(fs.readFileSync(file, 'utf8'))
}

function readLanguageDesignManifestExample() {
  const design = fs.readFileSync(path.join(repositoryRoot, 'language-design.md'), 'utf8')
  const sectionStart = design.indexOf('### 1.19.1')
  assert.notEqual(sectionStart, -1, 'language-design.md must contain section 1.19.1')
  const nextSection = design.indexOf('\n### ', sectionStart + 1)
  const section = design.slice(sectionStart, nextSection === -1 ? undefined : nextSection)
  const match = section.match(/```json\r?\n([\s\S]*?)\r?\n```/u)
  assert.ok(match, 'section 1.19.1 must contain a fenced JSON example')
  return JSON.parse(match[1])
}

function expectValid(document, message) {
  assert.deepEqual(validate(document), [], message)
}

function expectInvalid(document, message) {
  const errors = validate(document)
  assert.ok(
    errors.length > 0,
    message ?? `expected manifest to be rejected: ${JSON.stringify(document)}`,
  )
}

function isValid(node, value) {
  return validate(value, node).length === 0
}

function validate(document, node = schema, pointer = '$') {
  const errors = []
  collectValidationErrors(node, document, pointer, errors)
  return errors
}

function collectValidationErrors(node, value, pointer, errors) {
  if (node === true) return
  if (node === false) {
    errors.push(`${pointer}: value is not allowed`)
    return
  }
  if (node.$ref !== undefined) {
    collectValidationErrors(resolveRef(node.$ref), value, pointer, errors)
    return
  }
  if (node.type !== undefined) {
    const types = Array.isArray(node.type) ? node.type : [node.type]
    if (!types.some(type => matchesType(value, type))) {
      errors.push(`${pointer}: expected ${types.join(' or ')}`)
      return
    }
  }
  if ('const' in node && !util.isDeepStrictEqual(value, node.const)) {
    errors.push(`${pointer}: expected ${JSON.stringify(node.const)}`)
  }
  if (node.enum !== undefined && !node.enum.some(candidate => util.isDeepStrictEqual(candidate, value))) {
    errors.push(`${pointer}: expected one of ${JSON.stringify(node.enum)}`)
  }
  for (const subschema of node.allOf ?? []) {
    collectValidationErrors(subschema, value, pointer, errors)
  }
  if (node.anyOf !== undefined && !node.anyOf.some(subschema => isValid(subschema, value))) {
    errors.push(`${pointer}: must match at least one allowed schema`)
  }
  if (node.oneOf !== undefined) {
    const matches = node.oneOf.filter(subschema => isValid(subschema, value)).length
    if (matches !== 1) {
      errors.push(`${pointer}: must match exactly one allowed schema (matched ${matches})`)
    }
  }
  if (node.not !== undefined && isValid(node.not, value)) {
    errors.push(`${pointer}: value matches a forbidden schema`)
  }
  if (node.if !== undefined) {
    if (isValid(node.if, value)) {
      if (node.then !== undefined) {
        collectValidationErrors(node.then, value, pointer, errors)
      }
    }
    else if (node.else !== undefined) {
      collectValidationErrors(node.else, value, pointer, errors)
    }
  }
  if (typeof value === 'string') {
    if (node.minLength !== undefined && value.length < node.minLength) {
      errors.push(`${pointer}: must be at least ${node.minLength} characters`)
    }
    if (node.pattern !== undefined && !new RegExp(node.pattern, 'u').test(value)) {
      errors.push(`${pointer}: must match ${node.pattern}`)
    }
  }
  if (Array.isArray(value)) {
    if (node.minItems !== undefined && value.length < node.minItems) {
      errors.push(`${pointer}: must contain at least ${node.minItems} items`)
    }
    if (node.uniqueItems === true) {
      const serialized = value.map(item => JSON.stringify(item))
      if (new Set(serialized).size !== serialized.length) {
        errors.push(`${pointer}: items must be unique`)
      }
    }
    if (node.items !== undefined) {
      value.forEach((item, index) => {
        collectValidationErrors(node.items, item, `${pointer}[${index}]`, errors)
      })
    }
  }
  if (isObject(value)) {
    if (node.minProperties !== undefined && Object.keys(value).length < node.minProperties) {
      errors.push(`${pointer}: must contain at least ${node.minProperties} properties`)
    }
    for (const key of node.required ?? []) {
      if (!Object.hasOwn(value, key)) {
        errors.push(`${pointer}: missing required property \`${key}\``)
      }
    }
    const matched = new Set()
    for (const [key, propertySchema] of Object.entries(node.properties ?? {})) {
      if (!Object.hasOwn(value, key)) continue
      matched.add(key)
      collectValidationErrors(propertySchema, value[key], `${pointer}.${key}`, errors)
    }
    for (const [pattern, propertySchema] of Object.entries(node.patternProperties ?? {})) {
      const regexp = new RegExp(pattern, 'u')
      for (const [key, propertyValue] of Object.entries(value)) {
        if (!regexp.test(key)) continue
        matched.add(key)
        collectValidationErrors(propertySchema, propertyValue, `${pointer}.${key}`, errors)
      }
    }
    if (node.additionalProperties !== undefined) {
      for (const [key, propertyValue] of Object.entries(value)) {
        if (matched.has(key)) continue
        if (node.additionalProperties === false) {
          errors.push(`${pointer}: property \`${key}\` is not allowed`)
        }
        else if (node.additionalProperties !== true) {
          collectValidationErrors(node.additionalProperties, propertyValue, `${pointer}.${key}`, errors)
        }
      }
    }
  }
}

function resolveRef(ref) {
  assert.ok(ref.startsWith('#/definitions/'), `unsupported $ref: ${ref}`)
  const definition = schema.definitions[ref.slice('#/definitions/'.length)]
  assert.ok(definition, `unknown $ref: ${ref}`)
  return definition
}

function isObject(value) {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function matchesType(value, type) {
  switch (type) {
    case 'array':
      return Array.isArray(value)
    case 'boolean':
      return typeof value === 'boolean'
    case 'integer':
      return Number.isInteger(value)
    case 'null':
      return value === null
    case 'number':
      return typeof value === 'number' && Number.isFinite(value)
    case 'object':
      return isObject(value)
    case 'string':
      return typeof value === 'string'
    default:
      throw new Error(`unsupported JSON Schema type: ${type}`)
  }
}

function globToRegExp(pattern) {
  let source = '^'
  for (let index = 0; index < pattern.length; index += 1) {
    const character = pattern[index]
    if (character === '*') {
      if (pattern[index + 1] === '*') {
        source += '.*'
        index += 1
        if (pattern[index + 1] === '/') index += 1
      }
      else {
        source += '[^/]*'
      }
      continue
    }
    if (character === '?') {
      source += '[^/]'
      continue
    }
    source += character.replace(/[.+^${}()|[\]\\]/gu, '\\$&')
  }
  return new RegExp(`${source}$`, 'u')
}

function isIgnoredByPattern(relativePath, pattern) {
  const normalized = pattern.replace(/^\.\//u, '').replace(/\/$/u, '')
  const regexp = globToRegExp(normalized)
  if (regexp.test(relativePath)) return true
  if (normalized.includes('/')) return false
  const segments = relativePath.split('/')
  if (segments.slice(0, -1).some(segment => regexp.test(segment))) return true
  return regexp.test(segments.at(-1))
}
