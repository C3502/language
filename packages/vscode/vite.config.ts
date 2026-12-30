import { defineConfig } from 'vite-plus'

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
      'watch': 'vp pack --watch',
      'check': 'tsc --noEmit',
      'test': {
        command: [
          'node tests/grammar/run.mjs',
          'node tests/extension-bundle.mjs',
          'python3 tests/release_verifier_test.py',
          'vp test run tests/platform.test.mjs',
          'vp test run tests/manifest-schema.test.mjs',
          'vp test run tests/config.test.ts',
          'vp test run tests/extension.test.ts',
          'node tests/server-smoke.mjs',
        ],
        dependsOn: ['build', 'bundle'],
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
          'tsp-language-server#build',
        ],
      },
      'bundle:dev': {
        command: 'node scripts/bundle-server.mjs',
        dependsOn: [
          'tsp-language-server#rust:lsp:build',
          'tsp-language-server#build',
        ],
      },
      'package': {
        command: 'node scripts/package-vsix.mjs',
        dependsOn: [
          'build',
          'tsp-language-server#rust:lsp:build',
          'tsp-language-server#build',
        ],
      },
      'package:platform': {
        // `--target <vscode-target>` selects the platform and derives the Rust
        // target. Cross-target packaging consumes the pre-staged binary from
        // `target/<rust-target>/release/tsp-lsp` (or `--rust-binary` /
        // `TSP_LSP_PATH`). Do not add `tsp-language-server#rust:lsp:build`
        // here: cross-compile CI has no Rust toolchain and the host build
        // would fail or produce the wrong target binary.
        command: 'node scripts/package-vsix.mjs',
        dependsOn: ['build', 'tsp-language-server#build'],
      },
    },
  },
})
