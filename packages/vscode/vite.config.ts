import { defineConfig } from 'vite-plus'

const BROWSER_BUILD_COMMAND
  = 'vp pack src/extension.browser.ts --format esm --platform browser --out-dir dist --no-clean --sourcemap && vp pack src/browser-worker.ts --format esm --platform browser --target esnext --out-dir dist --no-clean --sourcemap --no-dts && node scripts/copy-browser-assets.mjs'

export default defineConfig({
  pack: {
    entry: {
      extension: 'src/extension.ts',
    },
    format: ['cjs'],
    platform: 'node',
    outDir: 'dist',
    clean: true,
    sourcemap: true,
    dts: false,
    deps: {
      alwaysBundle: [/^jsonc-parser(?:\/|$)/],
      neverBundle: ['vscode'],
      onlyBundle: false,
    },
  },
  run: {
    tasks: {
      'build': {
        command: 'vp pack',
        dependsOn: ['tsp-language-server#build'],
      },
      'build:browser': {
        command: BROWSER_BUILD_COMMAND,
        dependsOn: ['build', 'tsp-language-server#build:browser'],
      },
      'build:browser:bundle': {
        command: BROWSER_BUILD_COMMAND,
        dependsOn: ['build'],
      },
      'watch': 'vp pack --watch',
      'check': 'tsc --noEmit',
      'test': {
        command: [
          'node tests/grammar/run.mjs',
          'node tests/extension-bundle.mjs',
          'python3 tests/release_verifier_test.py',
          'vp test run tests/platform.test.mjs',
          'vp test run tests/config.test.ts',
          'node tests/server-smoke.mjs',
        ],
        dependsOn: ['build', 'build:browser', 'bundle'],
      },
      'test:server': {
        command: 'node tests/server-smoke.mjs',
        dependsOn: ['bundle'],
        cache: false,
      },
      'test:e2e': {
        command: 'node tests/e2e/run.mjs',
        dependsOn: ['build', 'test:server'],
        cache: false,
      },
      'test:e2e:packaged': {
        command: 'node tests/e2e/run.mjs --packaged',
        cache: false,
      },
      'test:platform': 'vp test run tests/platform.test.mjs',
      'bundle': {
        command: 'node scripts/bundle-server.mjs',
        dependsOn: [
          'tsp-language-server#rust:lsp:build',
          'tsp-native#build',
          'tsp-language-server#build',
        ],
      },
      'bundle:dev': {
        command: 'node scripts/bundle-server.mjs --no-wasi',
        dependsOn: [
          'tsp-language-server#rust:lsp:build',
          'tsp-native#build:native:dev',
          'tsp-language-server#build',
        ],
      },
      'package': {
        command: 'node scripts/package-vsix.mjs',
        dependsOn: [
          'tsp-native#build',
          'build',
          'tsp-language-server#rust:lsp:build',
          'tsp-language-server#build',
        ],
      },
      'package:platform': {
        command: 'node scripts/package-vsix.mjs',
        dependsOn: ['build:browser:bundle', 'tsp-language-server#build'],
      },
      'package:web': {
        command: 'node scripts/package-vsix.mjs --target web',
        dependsOn: ['build:browser'],
      },
    },
  },
})
