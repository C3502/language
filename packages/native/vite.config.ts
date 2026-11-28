import { defineConfig } from 'vite-plus'

export default defineConfig({
  run: {
    tasks: {
      'build': [
        'vp run build:native',
        'vp run build:wasm',
        'vp run build:wasm:threadless',
      ],
      'check': 'tsc --noEmit',
      'build:native': {
        command: 'node scripts/build-native.mjs',
        dependsOn: ['packages'],
        cache: {
          untrackedEnv: [
            'ANDROID_NDK_LATEST_HOME',
            'LIBNODE_PATH',
            'LIBPATH',
            'OHOS_SDK_PATH',
            'OHOS_SDK_NATIVE',
            'RUSTFLAGS',
          ],
        },
      },
      'build:wasm': {
        command:
          'napi build --manifest-path ../../crates/tsp-napi/Cargo.toml --platform --release --target wasm32-wasip1-threads --output-dir npm/wasm32-wasi --js tsp-native.wasi.cjs --dts tsp-native.wasi.d.cts',
        dependsOn: ['packages', 'build:native'],
      },
      'build:wasm:threadless': {
        command:
          'napi build --manifest-path ../../crates/tsp-napi/Cargo.toml --platform --release --target wasm32-wasip1 --output-dir npm/wasm32-wasip1 --js tsp-native.wasip1.cjs --dts tsp-native.wasip1.d.cts',
        dependsOn: ['packages', 'build:native'],
      },
      'build:universal': {
        command: 'node scripts/build-universal.mjs',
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
      'test:wasi:threadless': {
        command:
          'NAPI_RS_FORCE_WASI=error NAPI_RS_WASI_FLAVOR=wasm32-wasip1 node test.cjs',
        dependsOn: ['build'],
      },
    },
  },
})
