import naily from 'naily-eslint-config'
import './typescript6.cjs'

export default naily({
  ignores: [
    '**/node_modules/**',
    '**/dist/**',
    '**/server/**',
    '**/target/**',
    '**/*.d.ts',
    '**/*.d.cts',
    '**/*.node',
    '**/*.wasm',
    '**/tsp-native.*',
    '**/wasi-worker*',
    '**/browser.js',
    '**/.napi-rs-filesystem-transaction*',
    '**/.napi-native/**',
    'packages/native/npm/*/package.json',
  ],
})
