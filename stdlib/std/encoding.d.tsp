/**
 * Encoding and decoding standard library module (`std/encoding`).
 *
 * Provides a tagged value model for JSON data, Base64 conversion over byte
 * arrays, and UTF-8 text encoding. Recoverable malformed input throws
 * `Error`.
 */

import { Throws } from "std"
import type { Error } from "std"
import type { Array, Map, ReadonlyArray } from "std/collections"

/**
 * Tagged representation of a JSON value. Each variant carries its payload as
 * a constructor parameter, so `match` destructures the payload directly.
 * @example
 * ```tsp
 * const value = JsonValue.Number(1.5)
 * const text = match (value) {
 *   JsonValue.Number(number) => number.toString(),
 *   _ => "",
 * }
 * ```
 */
export enum JsonValue {
  /**
   * The JSON `null` value.
   */
  Null(),
  /**
   * A JSON boolean.
   * @param value The boolean payload.
   */
  Boolean(value: Boolean),
  /**
   * A JSON number represented as a `Float`.
   * @param value The numeric payload. Non-finite values cannot be serialized.
   */
  Number(value: Float),
  /**
   * A JSON string.
   * @param value The string payload.
   */
  String(value: String),
  /**
   * A JSON array.
   * @param items The ordered element values.
   */
  Array(items: Array<JsonValue>),
  /**
   * A JSON object.
   * @param entries The member entries keyed by property name.
   */
  Object(entries: Map<String, JsonValue>)
}

/**
 * JSON parsing and serialization over `JsonValue`.
 */
export namespace Json {
  /**
   * Parses one complete JSON document.
   * @param text JSON text to decode.
   * @returns The tagged `JsonValue`.
   * @throws `Error` When the text is not valid JSON.
   * @example `Json.parse("{\"count\": 2}")`
   */
  @Throws(Error)
  export function parse(text: String): JsonValue

  /**
   * Serializes a `JsonValue` as JSON text.
   * @param value The tagged value to encode.
   * @param indent The number of spaces per nesting level. Omission produces
   * compact output; negative values are treated as zero.
   * @returns The JSON text.
   * @throws `Error` For cyclic references or non-finite numbers.
   * @example `Json.stringify(JsonValue.Null())` returns `"null"`.
   */
  @Throws(Error)
  export function stringify(value: JsonValue, indent?: Int): String
}

/**
 * Base64 encoding and decoding over raw byte arrays. No global `atob` or
 * `btoa` functions are provided.
 */
export namespace Base64 {
  /**
   * Selects the Base64 alphabet and padding rules.
   */
  export enum Alphabet {
    /**
     * The standard alphabet using `+` and `/` with `=` padding.
     */
    Standard,
    /**
     * The URL- and filename-safe alphabet using `-` and `_` with `=` padding.
     */
    UrlSafe
  }

  /**
   * Encodes bytes as Base64 text.
   * @param bytes The raw bytes to encode.
   * @param alphabet The alphabet to use. Defaults to `Base64.Alphabet.Standard`.
   * @returns The Base64 text. Encoding never fails.
   * @example `Base64.encode([104, 105])` returns `"aGk="`.
   */
  export function encode(
    bytes: ReadonlyArray<Int.UInt8>,
    alphabet?: Base64.Alphabet
  ): String

  /**
   * Decodes Base64 text into raw bytes.
   * @param text The Base64 text to decode.
   * @param alphabet The alphabet to use. Defaults to `Base64.Alphabet.Standard`.
   * @returns The decoded bytes.
   * @throws `Error` When the text is not valid Base64 for the selected alphabet.
   */
  @Throws(Error)
  export function decode(
    text: String,
    alphabet?: Base64.Alphabet
  ): Array<Int.UInt8>
}

/**
 * Character encodings supported by `TextEncoding.encode` and
 * `TextEncoding.decode`.
 */
export enum TextEncoding {
  /**
   * UTF-8 text encoding.
   */
  Utf8
}

/**
 * Text encoding and decoding helpers.
 */
export namespace TextEncoding {
  /**
   * Encodes text as bytes.
   * @param text The text to encode.
   * @param encoding The character encoding. Defaults to `TextEncoding.Utf8`.
   * @returns The encoded bytes. Encoding never fails.
   * @example `TextEncoding.encode("hi")` returns `[104, 105]`.
   */
  export function encode(text: String, encoding?: TextEncoding): Array<Int.UInt8>

  /**
   * Decodes bytes as text.
   * @param bytes The bytes to decode.
   * @param encoding The character encoding. Defaults to `TextEncoding.Utf8`.
   * @returns The decoded text.
   * @throws `Error` When the bytes are not valid in the selected encoding.
   */
  @Throws(Error)
  export function decode(
    bytes: ReadonlyArray<Int.UInt8>,
    encoding?: TextEncoding
  ): String
}
