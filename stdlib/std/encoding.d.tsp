/**
 * Encoding and decoding standard library module (`std/encoding`).
 *
 * Provides a tagged value model for JSON data, Base64 conversion over byte
 * arrays, and UTF-8 text encoding. Recoverable malformed input is reported
 * through `Promise` rejection rather than a thrown exception.
 */

import type { Error } from "std"
import type { Promise } from "std/async"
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
  Object(entries: Map<String, JsonValue>),
}

/**
 * JSON parsing and serialization over `JsonValue`.
 */
export namespace Json {
  /**
   * Parses one complete JSON document.
   * @param text JSON text to decode.
   * @returns A promise fulfilled with the tagged `JsonValue`, or rejected with
   * `Error` when the text is not valid JSON.
   * @example `await Json.parse("{\"count\": 2}")`
   */
  export function parse(text: String): Promise<JsonValue, Error>

  /**
   * Serializes a `JsonValue` as JSON text.
   * @param value The tagged value to encode.
   * @param indent The number of spaces per nesting level. Omission produces
   * compact output; negative values are treated as zero.
   * @returns A promise fulfilled with the JSON text, or rejected with `Error`
   * for cyclic references or non-finite numbers.
   * @example `await Json.stringify(JsonValue.Null())` returns `"null"`.
   */
  export function stringify(value: JsonValue, indent?: Int): Promise<String, Error>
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
    UrlSafe,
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
    alphabet?: Base64.Alphabet,
  ): String

  /**
   * Decodes Base64 text into raw bytes.
   * @param text The Base64 text to decode.
   * @param alphabet The alphabet to use. Defaults to `Base64.Alphabet.Standard`.
   * @returns A promise fulfilled with the decoded bytes, or rejected with
   * `Error` when the text is not valid Base64 for the selected alphabet.
   */
  export function decode(
    text: String,
    alphabet?: Base64.Alphabet,
  ): Promise<Array<Int.UInt8>, Error>
}

/**
 * Character encodings supported by `TextEncoding.encode` and
 * `TextEncoding.decode`.
 */
export enum TextEncoding {
  /**
   * UTF-8 text encoding.
   */
  Utf8,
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
   * @returns A promise fulfilled with the decoded text, or rejected with
   * `Error` when the bytes are not valid in the selected encoding.
   */
  export function decode(
    bytes: ReadonlyArray<Int.UInt8>,
    encoding?: TextEncoding,
  ): Promise<String, Error>
}
