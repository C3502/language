function __tsp_json_value(tag, ...payload) {
  return __tsp_enum(__TSP_JSON_VALUE_ENUM, tag, ...payload);
}

function __tsp_json_expect_payload(value, tag, label) {
  if (!value || value.__tsp_enum !== true || value.enumId !== __TSP_JSON_VALUE_ENUM || value.tag !== tag) {
    throw new Error(`Json.stringify: expected ${label}`);
  }
  return value.payload[0];
}

const __TSP_JSON_MAX_DEPTH = 1024;

// Recursive-descent RFC 8259 parser that builds `JsonValue` trees directly.
// Going through host `JSON.parse` would reorder integer-like object keys, so
// the source order of every object member is preserved in a `__TspMap`.
function __tsp_json_parse_text(text) {
  let position = 0;
  let depth = 0;
  const length = text.length;

  function fail(message) {
    throw new Error(`Json.parse failed: ${message} at position ${position}`);
  }

  function isDigit(code) {
    return code >= 0x30 && code <= 0x39;
  }

  function skipWhitespace() {
    while (position < length) {
      const code = text.charCodeAt(position);
      if (code === 0x20 || code === 0x09 || code === 0x0a || code === 0x0d) position += 1;
      else break;
    }
  }

  function consumeLiteral(word) {
    if (text.slice(position, position + word.length) !== word) fail("invalid literal");
    position += word.length;
  }

  function parseString() {
    position += 1;
    let result = "";
    for (;;) {
      if (position >= length) fail("unterminated string");
      const code = text.charCodeAt(position);
      if (code === 0x22) {
        position += 1;
        return result;
      }
      if (code === 0x5c) {
        position += 1;
        if (position >= length) fail("unterminated escape sequence");
        const escape = text[position];
        position += 1;
        switch (escape) {
          case '"':
            result += '"';
            break;
          case "\\":
            result += "\\";
            break;
          case "/":
            result += "/";
            break;
          case "b":
            result += "\b";
            break;
          case "f":
            result += "\f";
            break;
          case "n":
            result += "\n";
            break;
          case "r":
            result += "\r";
            break;
          case "t":
            result += "\t";
            break;
          case "u": {
            if (position + 4 > length) fail("incomplete unicode escape");
            const hex = text.slice(position, position + 4);
            if (!/^[0-9a-fA-F]{4}$/.test(hex)) fail("invalid unicode escape");
            position += 4;
            result += String.fromCharCode(parseInt(hex, 16));
            break;
          }
          default:
            fail("invalid escape sequence");
        }
        continue;
      }
      if (code < 0x20) fail("unescaped control character in string");
      result += text[position];
      position += 1;
    }
  }

  function parseNumber() {
    const start = position;
    if (position < length && text[position] === "-") position += 1;
    if (position >= length) fail("invalid number");
    if (text[position] === "0") {
      position += 1;
    } else if (text.charCodeAt(position) >= 0x31 && text.charCodeAt(position) <= 0x39) {
      position += 1;
      while (position < length && isDigit(text.charCodeAt(position))) position += 1;
    } else {
      fail("invalid number");
    }
    if (position < length && text[position] === ".") {
      position += 1;
      if (position >= length || !isDigit(text.charCodeAt(position))) fail("invalid number fraction");
      while (position < length && isDigit(text.charCodeAt(position))) position += 1;
    }
    if (position < length && (text[position] === "e" || text[position] === "E")) {
      position += 1;
      if (position < length && (text[position] === "+" || text[position] === "-")) position += 1;
      if (position >= length || !isDigit(text.charCodeAt(position))) fail("invalid number exponent");
      while (position < length && isDigit(text.charCodeAt(position))) position += 1;
    }
    return Number(text.slice(start, position));
  }

  function parseArray() {
    position += 1;
    depth += 1;
    if (depth > __TSP_JSON_MAX_DEPTH) fail("maximum nesting depth exceeded");
    skipWhitespace();
    const items = [];
    if (position < length && text[position] === "]") {
      position += 1;
      depth -= 1;
      return __tsp_json_value(4, items);
    }
    for (;;) {
      items.push(parseValue());
      skipWhitespace();
      if (position >= length) fail("unterminated array");
      const ch = text[position];
      if (ch === ",") {
        position += 1;
        continue;
      }
      if (ch === "]") {
        position += 1;
        depth -= 1;
        return __tsp_json_value(4, items);
      }
      fail("expected ',' or ']' in array");
    }
  }

  function parseObject() {
    position += 1;
    depth += 1;
    if (depth > __TSP_JSON_MAX_DEPTH) fail("maximum nesting depth exceeded");
    skipWhitespace();
    const entries = new __TspMap();
    if (position < length && text[position] === "}") {
      position += 1;
      depth -= 1;
      return __tsp_json_value(5, entries);
    }
    for (;;) {
      skipWhitespace();
      if (position >= length || text[position] !== '"') fail("expected string property name");
      const key = parseString();
      skipWhitespace();
      if (position >= length || text[position] !== ":") fail("expected ':' after property name");
      position += 1;
      const item = parseValue();
      entries.set(key, item);
      skipWhitespace();
      if (position >= length) fail("unterminated object");
      const ch = text[position];
      if (ch === ",") {
        position += 1;
        continue;
      }
      if (ch === "}") {
        position += 1;
        depth -= 1;
        return __tsp_json_value(5, entries);
      }
      fail("expected ',' or '}' in object");
    }
  }

  function parseValue() {
    skipWhitespace();
    if (position >= length) fail("unexpected end of input");
    const ch = text[position];
    switch (ch) {
      case "n":
        consumeLiteral("null");
        return __tsp_json_value(0);
      case "t":
        consumeLiteral("true");
        return __tsp_json_value(1, true);
      case "f":
        consumeLiteral("false");
        return __tsp_json_value(1, false);
      case '"':
        return __tsp_json_value(3, parseString());
      case "[":
        return parseArray();
      case "{":
        return parseObject();
      default:
        return __tsp_json_value(2, parseNumber());
    }
  }

  const value = parseValue();
  skipWhitespace();
  if (position !== length) fail("unexpected trailing characters");
  return value;
}

function __tsp_json_indent_newline(indent, depth) {
  return indent > 0 ? "\n" + " ".repeat(indent * depth) : "";
}

// Serializes a `JsonValue` tree without routing objects through host
// JavaScript objects, which would reorder integer-like keys.
function __tsp_json_stringify_value(value, indent, depth, active) {
  if (!value || value.__tsp_enum !== true || value.enumId !== __TSP_JSON_VALUE_ENUM) {
    throw new Error("Json.stringify: value is not a JsonValue");
  }
  switch (value.tag) {
    case 0:
      return "null";
    case 1: {
      const payload = __tsp_json_expect_payload(value, 1, "JsonValue.Boolean");
      if (typeof payload !== "boolean") throw new Error("JsonValue.Boolean expects a Boolean payload");
      return payload ? "true" : "false";
    }
    case 2: {
      const payload = __tsp_json_expect_payload(value, 2, "JsonValue.Number");
      let number;
      if (typeof payload === "bigint") number = Number(payload);
      else if (typeof payload === "number") number = payload;
      else throw new Error("JsonValue.Number expects a Float payload");
      if (!Number.isFinite(number)) throw new Error("Json.stringify: non-finite number");
      return JSON.stringify(number);
    }
    case 3: {
      const payload = __tsp_json_expect_payload(value, 3, "JsonValue.String");
      if (typeof payload !== "string") throw new Error("JsonValue.String expects a String payload");
      return JSON.stringify(payload);
    }
    case 4: {
      const payload = __tsp_json_expect_payload(value, 4, "JsonValue.Array");
      if (!Array.isArray(payload)) throw new Error("JsonValue.Array expects an Array payload");
      if (active.has(value)) throw new Error("Json.stringify: cyclic structure");
      active.add(value);
      try {
        if (payload.length === 0) return "[]";
        const open = indent > 0 ? __tsp_json_indent_newline(indent, depth + 1) : "";
        const parts = [];
        for (const item of payload) {
          parts.push(open + __tsp_json_stringify_value(item, indent, depth + 1, active));
        }
        return "[" + parts.join(",") + __tsp_json_indent_newline(indent, depth) + "]";
      } finally {
        active.delete(value);
      }
    }
    case 5: {
      const payload = __tsp_json_expect_payload(value, 5, "JsonValue.Object");
      if (!(payload instanceof __TspMap || payload instanceof Map)) {
        throw new Error("JsonValue.Object expects a Map payload");
      }
      if (active.has(value)) throw new Error("Json.stringify: cyclic structure");
      active.add(value);
      try {
        const entries = [];
        for (const [key, item] of payload.entries()) {
          if (typeof key !== "string") throw new Error("JsonValue.Object keys must be Strings");
          entries.push([key, item]);
        }
        if (entries.length === 0) return "{}";
        const open = indent > 0 ? __tsp_json_indent_newline(indent, depth + 1) : "";
        const colon = indent > 0 ? ": " : ":";
        const parts = entries.map(
          ([key, item]) =>
            open + JSON.stringify(key) + colon + __tsp_json_stringify_value(item, indent, depth + 1, active),
        );
        return "{" + parts.join(",") + __tsp_json_indent_newline(indent, depth) + "}";
      } finally {
        active.delete(value);
      }
    }
    default:
      throw new Error("Json.stringify: value is not a JsonValue");
  }
}

const __tsp_json = {
  parse(text) {
    return new Promise((resolve, reject) => {
      if (typeof text !== "string") {
        reject(new Error("Json.parse expects a String"));
        return;
      }
      try {
        resolve(__tsp_json_parse_text(text));
      } catch (error) {
        reject(error instanceof Error ? error : new Error(String(error)));
      }
    });
  },
  stringify(value, indent) {
    return new Promise((resolve, reject) => {
      try {
        const space = __tsp_optional_int(indent, "indent");
        let clamped = space === undefined ? 0 : space;
        if (clamped < 0) clamped = 0;
        if (clamped > 10) clamped = 10;
        resolve(__tsp_json_stringify_value(value, clamped, 0, new Set()));
      } catch (error) {
        reject(error instanceof Error ? error : new Error(String(error)));
      }
    });
  },
};

const __tsp_json_value_namespace = {
  Null() {
    return __tsp_json_value(0);
  },
  Boolean(value) {
    return __tsp_json_value(1, Boolean(value));
  },
  Number(value) {
    return __tsp_json_value(2, Number(value));
  },
  String(value) {
    return __tsp_json_value(3, String(value));
  },
  Array(items) {
    return __tsp_json_value(4, __tsp_to_array(items));
  },
  Object(entries) {
    const map = new __TspMap();
    if (entries !== undefined && entries !== null) {
      for (const [key, item] of entries.entries()) {
        map.set(String(key), item);
      }
    }
    return __tsp_json_value(5, map);
  },
};

__tsp_std.Json = __tsp_json;
__tsp_std.JsonValue = __tsp_json_value_namespace;
