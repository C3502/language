//! Binary standard library module (`std/binary`).
//!
//! This file is an ambient declaration surface. Exact buffer and Atomics
//! behavior is implementation-defined where v0.1.57 leaves it pending; this
//! module only fixes module membership and canonical declaration identities.

/** Fixed-length binary buffer. */
export declare class ArrayBuffer {
  /** Creates a buffer whose size is determined by the compiler/runtime contract. */
  constructor()
}

/** Shared binary buffer for concurrency scenarios that are reserved but not fully specified. */
export declare class SharedArrayBuffer {
  /** Creates a shared buffer whose size is determined by the compiler/runtime contract. */
  constructor()
}

/** Byte-oriented view over a buffer. */
export declare class DataView {
  /** Creates a view whose backing buffer is determined by the compiler/runtime contract. */
  constructor()
}

/** Common abstract interface for typed array views. */
export interface TypedArray {}

/** Signed 8-bit integer array view. */
export declare class Int8Array implements TypedArray {}

/** Unsigned 8-bit integer array view. */
export declare class Uint8Array implements TypedArray {}

/** Clamped unsigned 8-bit integer array view. */
export declare class Uint8ClampedArray implements TypedArray {}

/** Signed 16-bit integer array view. */
export declare class Int16Array implements TypedArray {}

/** Unsigned 16-bit integer array view. */
export declare class Uint16Array implements TypedArray {}

/** Signed 32-bit integer array view. */
export declare class Int32Array implements TypedArray {}

/** Unsigned 32-bit integer array view. */
export declare class Uint32Array implements TypedArray {}

/** 16-bit floating-point array view. */
export declare class Float16Array implements TypedArray {}

/** 32-bit floating-point array view. */
export declare class Float32Array implements TypedArray {}

/** 64-bit floating-point array view. */
export declare class Float64Array implements TypedArray {}

/** Signed 64-bit big integer array view. */
export declare class BigInt64Array implements TypedArray {}

/** Unsigned 64-bit big integer array view. */
export declare class BigUint64Array implements TypedArray {}

/** Atomic operations on shared memory. Detailed contracts are pending. */
export declare const Atomics: Object

/** UTF-8 text encoder. Streaming APIs remain pending. */
export declare class TextEncoder {
  /** Creates an encoder using the default UTF-8 direction. */
  constructor()
}

/** UTF-8 text decoder. Streaming APIs remain pending. */
export declare class TextDecoder {
  /** Creates a decoder using the default UTF-8 direction. */
  constructor()
}

/** Base64 encoding and decoding utilities. Detailed contracts are pending. */
export declare const Base64: Object
