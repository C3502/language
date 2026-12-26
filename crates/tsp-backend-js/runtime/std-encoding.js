function __tsp_encoding_bytes(value) {
  return __tsp_to_array(value).map((item) => Number(item) & 0xff);
}

function __tsp_encoding_alphabet(value) {
  if (value === undefined || value === null) return 0;
  if (value && value.__tsp_enum === true) return Number(value.tag);
  if (typeof value === "bigint") return Number(value);
  if (typeof value === "number") return value;
  return 0;
}

function __tsp_base64_encode_bytes(bytes, alphabet) {
  const table =
    alphabet === 1
      ? "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
      : "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  let out = "";
  for (let index = 0; index < bytes.length; index += 3) {
    const b0 = bytes[index];
    const b1 = index + 1 < bytes.length ? bytes[index + 1] : 0;
    const b2 = index + 2 < bytes.length ? bytes[index + 2] : 0;
    out += table[b0 >> 2];
    out += table[((b0 & 3) << 4) | (b1 >> 4)];
    out += index + 1 < bytes.length ? table[((b1 & 15) << 2) | (b2 >> 6)] : "=";
    out += index + 2 < bytes.length ? table[b2 & 63] : "=";
  }
  return out;
}

function __tsp_base64_decode_bytes(text, alphabet) {
  if (typeof text !== "string") return null;
  if (text.length % 4 !== 0) return null;
  const standard = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  const urlsafe = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
  const table = alphabet === 1 ? urlsafe : standard;
  const bytes = [];
  for (let index = 0; index < text.length; index += 4) {
    const chunk = text.slice(index, index + 4);
    let padding = 0;
    for (let j = 0; j < 4; j += 1) {
      const ch = chunk[j];
      const isLastChunk = index + 4 === text.length;
      if (ch === "=") {
        if (!isLastChunk || j < 2) return null;
        if (j === 2 && chunk[3] !== "=") return null;
        padding += 1;
      } else {
        if (padding > 0) return null;
        if (table.indexOf(ch) < 0) return null;
      }
    }
    const values = [0, 0, 0, 0];
    for (let j = 0; j < 4; j += 1) {
      values[j] = chunk[j] === "=" ? 0 : table.indexOf(chunk[j]);
    }
    const n = (values[0] << 18) | (values[1] << 12) | (values[2] << 6) | values[3];
    bytes.push((n >> 16) & 0xff);
    if (padding < 2) bytes.push((n >> 8) & 0xff);
    if (padding < 1) bytes.push(n & 0xff);
  }
  return bytes;
}

const __tsp_base64 = Object.freeze({
  encode(value, alphabet) {
    const bytes = __tsp_encoding_bytes(value);
    return __tsp_base64_encode_bytes(bytes, __tsp_encoding_alphabet(alphabet));
  },
  decode(text, alphabet) {
    return new Promise((resolve, reject) => {
      const bytes = __tsp_base64_decode_bytes(String(text), __tsp_encoding_alphabet(alphabet));
      if (bytes === null) reject(new Error("Base64.decode: invalid base64 text"));
      else resolve(bytes.map((byte) => BigInt(byte)));
    });
  },
  encodeString(text) {
    return globalThis.Buffer.from(String(text), "utf8").toString("base64");
  },
  decodeString(text) {
    return globalThis.Buffer.from(String(text), "base64").toString("utf8");
  },
});

const __tsp_text_encoding = Object.freeze({
  encode(text) {
    return [...globalThis.Buffer.from(String(text), "utf8")].map((byte) => BigInt(byte));
  },
  decode(bytes) {
    return new Promise((resolve, reject) => {
      try {
        const decoded = new TextDecoder("utf-8", { fatal: true }).decode(
          Uint8Array.from(__tsp_encoding_bytes(bytes))
        );
        resolve(decoded);
      } catch (error) {
        reject(new Error("TextEncoding.decode: invalid UTF-8"));
      }
    });
  },
  encodeUtf8(text) {
    return this.encode(text);
  },
  decodeUtf8(bytes) {
    return this.decode(bytes);
  },
});


Object.assign(__tsp_std, {
  Base64: Object.freeze({
    ...__tsp_base64,
    Alphabet: Object.freeze({
      Standard: __tsp_enum(__TSP_BASE64_ALPHABET_ENUM, 0),
      UrlSafe: __tsp_enum(__TSP_BASE64_ALPHABET_ENUM, 1),
    }),
  }),
  TextEncoding: Object.freeze({
    ...__tsp_text_encoding,
    Utf8: __tsp_enum(__TSP_TEXT_ENCODING_ENUM, 0),
  }),
});
