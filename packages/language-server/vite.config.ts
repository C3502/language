import { defineConfig } from 'vite-plus'

export default defineConfig({
  pack: {
    entry: {
      index: 'src/index.ts',
      bin: 'src/bin.ts',
    },
    format: ['cjs'],
    platform: 'node',
    outDir: 'dist',
    clean: true,
    sourcemap: true,
    dts: true,
    deps: {
      alwaysBundle: [
        /^@tsp\/stdlib$/,
        /^vscode-languageserver(?:-|\/|$)/,
      ],
      onlyBundle: false,
    },
  },
  run: {
    tasks: {
      build: 'vp pack',
      check: 'tsc --noEmit',
      test: {
        command: 'vp test run',
        dependsOn: ['tsp-native#build', 'build'],
      },
    },
  },
})
