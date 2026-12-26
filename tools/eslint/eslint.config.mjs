// TypeScript 6 must be installed before naily-eslint-config loads.
import './typescript6.cjs'
// eslint-disable-next-line perfectionist/sort-imports
import naily from 'naily-eslint-config'

export default naily({
  ignores: [
    '**/node_modules/**',
    '**/dist/**',
    '**/server/**',
    '**/target/**',
    // Embedded JS runtime fragments (included via `include_str!`), not modules.
    'crates/tsp-backend-js/runtime/**',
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
    'language-design.md',
  ],
})
