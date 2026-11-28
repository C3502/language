import { defineConfig } from 'vite-plus'

export default defineConfig({
  run: {
    tasks: {
      'build': ['vp run build:native', 'vp run build:wasm'],
      'check': 'tsc --noEmit',
      'build:native': {
        command: 'node scripts/build-native.mjs',
        dependsOn: ['packages'],
        cache: {
          untrackedEnv: ['ANDROID_NDK_LATEST_HOME'],
        },
      },
      'build:wasm': {
        command:
          'napi build --manifest-path ../../crates/tsp-napi/Cargo.toml --platform --release --target wasm32-wasip1-threads --output-dir npm/wasm32-wasi --js tsp-native.wasi.cjs --dts tsp-native.wasi.d.cts',
        dependsOn: ['packages'],
      },
      'packages': 'napi create-npm-dirs',
      'test': {
        command: 'node test.cjs',
        dependsOn: ['build'],
      },
      'test:wasi': {
        command: 'NAPI_RS_FORCE_WASI=error node test.cjs',
        dependsOn: ['build'],
      },
    },
  },
})
