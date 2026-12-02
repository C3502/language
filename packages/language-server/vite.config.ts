import { defineConfig } from 'vite-plus'

export default defineConfig({
  pack: {
    entry: {
      'index': 'src/index.ts',
      'bin': 'src/bin.ts',
      'diagnostics-worker': 'src/diagnostics-worker.ts',
    },
    format: ['cjs'],
    platform: 'node',
    outDir: 'dist',
    clean: true,
    sourcemap: true,
    dts: true,
    deps: {
      alwaysBundle: [
        /^vscode-languageserver(?:-|\/|$)/,
      ],
      onlyBundle: false,
    },
  },
  run: {
    tasks: {
      'build': 'vp pack',
      'check': 'tsc --noEmit',
      'test': {
        command: 'vp test run',
        dependsOn: ['tsp-native#build', 'build'],
      },
      'bench:editor': {
        command: 'node tests/editor-performance.mjs',
        dependsOn: ['tsp-native#build:native', 'build'],
        cache: false,
      },
    },
  },
})
