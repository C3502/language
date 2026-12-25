/*
 * JSON standard library: the tagged `JsonValue` enum metadata plus
 * `Json.parse` and `Json.stringify` promised implementations.
 *
 * `Json.parse` validates one complete RFC 8259 document through a recursive
 * descent parser over the UTF-8 text and resolves a `Promise` with the
 * corresponding `JsonValue` tree, or rejects with `Error` on malformed input.
 * `Json.stringify` walks a `JsonValue` tree, rejects cycles, non-finite
 * numbers, and malformed payloads, and formats the text with the requested
 * per-level indentation (clamped to `[0, 10]`, matching `JSON.stringify`).
 *
 * String payloads follow the runtime's canonical WTF-8 / UTF-16 string
 * contract, so surrogate pairs round-trip as one astral code point while lone
 * surrogates are escaped as `\uXXXX` on output.
 */

#include "tsp_runtime.h"

static const char *const tsp_json_value_variants[] = {
    "Null", "Boolean", "Number", "String", "Array", "Object"};

const TspEnumMeta tsp_std_json_value_meta = {
    .name = "JsonValue",
    .type_id = 0xFFFFFFE0u,
    .variant_names = tsp_json_value_variants,
    .variant_count = 6u,
};

enum {
  TSP_JSON_VARIANT_NULL = 0,
  TSP_JSON_VARIANT_BOOLEAN = 1,
  TSP_JSON_VARIANT_NUMBER = 2,
  TSP_JSON_VARIANT_STRING = 3,
  TSP_JSON_VARIANT_ARRAY = 4,
  TSP_JSON_VARIANT_OBJECT = 5
};

#define TSP_JSON_MAX_DEPTH 1024

// ---------------------------------------------------------------------
// Growable byte buffer used for stringify output and decoded strings
// ---------------------------------------------------------------------

typedef struct {
  char *data;
  size_t length;
  size_t capacity;
} TspJsonBuffer;

static void tsp_json_buf_reserve(TspJsonBuffer *buffer, size_t extra) {
  size_t needed = buffer->length + extra;
  if (needed <= buffer->capacity) {
    return;
  }
  size_t next = buffer->capacity == 0 ? 64u : buffer->capacity;
  while (next < needed) {
    if (next > SIZE_MAX / 2u) {
      tsp_trap("JSON output is too large");
    }
    next *= 2u;
  }
  char *grown = (char *)realloc(buffer->data, next);
  if (grown == NULL) {
    tsp_trap("out of memory");
  }
  buffer->data = grown;
  buffer->capacity = next;
}

static void tsp_json_buf_append(TspJsonBuffer *buffer, const char *data,
                                size_t length) {
  if (length == 0) {
    return;
  }
  tsp_json_buf_reserve(buffer, length);
  memcpy(buffer->data + buffer->length, data, length);
  buffer->length += length;
}

static void tsp_json_buf_char(TspJsonBuffer *buffer, char ch) {
  tsp_json_buf_reserve(buffer, 1u);
  buffer->data[buffer->length++] = ch;
}

static size_t tsp_json_encode_utf8(uint32_t codepoint, char *out) {
  if (codepoint < 0x80u) {
    out[0] = (char)codepoint;
    return 1u;
  }
  if (codepoint < 0x800u) {
    out[0] = (char)(0xC0u | (codepoint >> 6));
    out[1] = (char)(0x80u | (codepoint & 0x3Fu));
    return 2u;
  }
  if (codepoint < 0x10000u) {
    out[0] = (char)(0xE0u | (codepoint >> 12));
    out[1] = (char)(0x80u | ((codepoint >> 6) & 0x3Fu));
    out[2] = (char)(0x80u | (codepoint & 0x3Fu));
    return 3u;
  }
  out[0] = (char)(0xF0u | (codepoint >> 18));
  out[1] = (char)(0x80u | ((codepoint >> 12) & 0x3Fu));
  out[2] = (char)(0x80u | ((codepoint >> 6) & 0x3Fu));
  out[3] = (char)(0x80u | (codepoint & 0x3Fu));
  return 4u;
}

static void tsp_json_buf_codepoint(TspJsonBuffer *buffer, uint32_t codepoint) {
  char encoded[4];
  size_t length = tsp_json_encode_utf8(codepoint, encoded);
  tsp_json_buf_append(buffer, encoded, length);
}

// ---------------------------------------------------------------------
// String escaping (UTF-16 code unit semantics)
// ---------------------------------------------------------------------

static void tsp_json_append_hex_escape(TspJsonBuffer *buffer, uint16_t unit) {
  static const char hex[] = "0123456789abcdef";
  char escape[6] = {'\\', 'u', hex[(unit >> 12) & 0xFu],
                    hex[(unit >> 8) & 0xFu], hex[(unit >> 4) & 0xFu],
                    hex[unit & 0xFu]};
  tsp_json_buf_append(buffer, escape, sizeof escape);
}

static void tsp_json_append_string(TspJsonBuffer *buffer,
                                   TspValue string_value) {
  size_t length = 0;
  uint16_t *units = tsp_str_to_utf16_units(string_value, &length);
  tsp_json_buf_char(buffer, '"');
  for (size_t i = 0; i < length; i++) {
    uint16_t unit = units[i];
    switch (unit) {
      case '"':
        tsp_json_buf_append(buffer, "\\\"", 2u);
        continue;
      case '\\':
        tsp_json_buf_append(buffer, "\\\\", 2u);
        continue;
      case '\b':
        tsp_json_buf_append(buffer, "\\b", 2u);
        continue;
      case '\f':
        tsp_json_buf_append(buffer, "\\f", 2u);
        continue;
      case '\n':
        tsp_json_buf_append(buffer, "\\n", 2u);
        continue;
      case '\r':
        tsp_json_buf_append(buffer, "\\r", 2u);
        continue;
      case '\t':
        tsp_json_buf_append(buffer, "\\t", 2u);
        continue;
      default:
        break;
    }
    if (unit < 0x20u) {
      tsp_json_append_hex_escape(buffer, unit);
      continue;
    }
    if (unit >= 0xD800u && unit <= 0xDBFFu && i + 1u < length &&
        units[i + 1u] >= 0xDC00u && units[i + 1u] <= 0xDFFFu) {
      uint32_t codepoint = 0x10000u + (((uint32_t)unit - 0xD800u) << 10) +
                           ((uint32_t)units[i + 1u] - 0xDC00u);
      tsp_json_buf_codepoint(buffer, codepoint);
      i++;
      continue;
    }
    if (unit >= 0xD800u && unit <= 0xDFFFu) {
      tsp_json_append_hex_escape(buffer, unit);
      continue;
    }
    tsp_json_buf_codepoint(buffer, (uint32_t)unit);
  }
  free(units);
  tsp_json_buf_char(buffer, '"');
}

// ---------------------------------------------------------------------
// ECMAScript-compatible number formatting
// ---------------------------------------------------------------------

// Finds the shortest decimal representation that round-trips through
// `strtod`, returning the significand digits and base-10 exponent.
static bool tsp_json_shortest_digits(double value, char *digits,
                                     size_t digits_capacity,
                                     int *out_exponent) {
  char buffer[64];
  for (int precision = 1; precision <= 17; precision++) {
    snprintf(buffer, sizeof buffer, "%.*e", precision - 1, value);
    if (strtod(buffer, NULL) != value) {
      continue;
    }
    size_t count = 0;
    const char *cursor = buffer;
    while (*cursor != '\0' && *cursor != 'e' && *cursor != 'E') {
      if (*cursor >= '0' && *cursor <= '9' && count + 1u < digits_capacity) {
        digits[count++] = *cursor;
      }
      cursor++;
    }
    while (count > 1u && digits[count - 1u] == '0') {
      count--;
    }
    digits[count] = '\0';
    int exponent = 0;
    if (*cursor == 'e' || *cursor == 'E') {
      exponent = (int)strtol(cursor + 1, NULL, 10);
    }
    *out_exponent = exponent;
    return true;
  }
  return false;
}

static void tsp_json_append_exponent(TspJsonBuffer *buffer, int exponent) {
  tsp_json_buf_char(buffer, 'e');
  if (exponent < 0) {
    tsp_json_buf_char(buffer, '-');
    exponent = -exponent;
  } else {
    tsp_json_buf_char(buffer, '+');
  }
  char digits[16];
  snprintf(digits, sizeof digits, "%d", exponent);
  tsp_json_buf_append(buffer, digits, strlen(digits));
}

static void tsp_json_append_number(TspJsonBuffer *buffer, double value) {
  if (value == 0.0) {
    tsp_json_buf_char(buffer, '0');
    return;
  }
  if (value < 0.0) {
    tsp_json_buf_char(buffer, '-');
    value = -value;
  }
  char digits[32];
  int exponent = 0;
  if (!tsp_json_shortest_digits(value, digits, sizeof digits, &exponent)) {
    tsp_json_buf_append(buffer, "null", 4u);
    return;
  }
  int count = (int)strlen(digits);
  int n = exponent + 1;
  if (count <= n && n <= 21) {
    tsp_json_buf_append(buffer, digits, (size_t)count);
    for (int i = count; i < n; i++) {
      tsp_json_buf_char(buffer, '0');
    }
    return;
  }
  if (0 < n && n <= 21) {
    tsp_json_buf_append(buffer, digits, (size_t)n);
    tsp_json_buf_char(buffer, '.');
    tsp_json_buf_append(buffer, digits + n, (size_t)(count - n));
    return;
  }
  if (-6 < n && n <= 0) {
    tsp_json_buf_append(buffer, "0.", 2u);
    for (int i = 0; i < -n; i++) {
      tsp_json_buf_char(buffer, '0');
    }
    tsp_json_buf_append(buffer, digits, (size_t)count);
    return;
  }
  if (count == 1) {
    tsp_json_buf_append(buffer, digits, 1u);
  } else {
    tsp_json_buf_char(buffer, digits[0]);
    tsp_json_buf_char(buffer, '.');
    tsp_json_buf_append(buffer, digits + 1, (size_t)(count - 1));
  }
  tsp_json_append_exponent(buffer, n - 1);
}

// ---------------------------------------------------------------------
// Stringify: walk a JsonValue tree into a growable buffer
// ---------------------------------------------------------------------

// Dynamically sized stack of active containers used to reject cycles.
typedef struct {
  TspHeader **items;
  size_t length;
  size_t capacity;
} TspJsonCycleStack;

static bool tsp_json_cycle_push(TspJsonCycleStack *stack, TspHeader *header) {
  for (size_t i = 0; i < stack->length; i++) {
    if (stack->items[i] == header) {
      return false;
    }
  }
  if (stack->length == stack->capacity) {
    size_t next = stack->capacity == 0 ? 16u : stack->capacity * 2u;
    TspHeader **grown =
        (TspHeader **)realloc(stack->items, next * sizeof(TspHeader *));
    if (grown == NULL) {
      tsp_trap("out of memory");
    }
    stack->items = grown;
    stack->capacity = next;
  }
  stack->items[stack->length++] = header;
  return true;
}

typedef struct {
  TspJsonBuffer *out;
  int indent;
  int depth;
  TspJsonCycleStack cycles;
  const char *error;
} TspJsonWriter;

static TspValue tsp_json_writer_payload(TspEnum *enumeration) {
  if (enumeration->payload_count < 1u) {
    return tsp_undefined();
  }
  return enumeration->payload[0];
}

static void tsp_json_write_newline_indent(TspJsonWriter *writer) {
  tsp_json_buf_char(writer->out, '\n');
  int spaces = writer->indent * writer->depth;
  for (int i = 0; i < spaces; i++) {
    tsp_json_buf_char(writer->out, ' ');
  }
}

static void tsp_json_write_value(TspJsonWriter *writer, TspValue value);

static void tsp_json_write_array(TspJsonWriter *writer, TspArray *array) {
  if (array->length == 0u) {
    tsp_json_buf_append(writer->out, "[]", 2u);
    return;
  }
  tsp_json_buf_char(writer->out, '[');
  writer->depth++;
  for (uint32_t i = 0; i < array->length; i++) {
    if (i > 0u) {
      tsp_json_buf_char(writer->out, ',');
    }
    if (writer->indent > 0) {
      tsp_json_write_newline_indent(writer);
    }
    tsp_json_write_value(writer, array->items[i]);
    if (writer->error != NULL) {
      return;
    }
  }
  writer->depth--;
  if (writer->indent > 0) {
    tsp_json_write_newline_indent(writer);
  }
  tsp_json_buf_char(writer->out, ']');
}

static void tsp_json_write_object(TspJsonWriter *writer, TspMap *map) {
  if (map->size == 0u) {
    tsp_json_buf_append(writer->out, "{}", 2u);
    return;
  }
  tsp_json_buf_char(writer->out, '{');
  writer->depth++;
  for (uint32_t i = 0; i < map->size; i++) {
    if (i > 0u) {
      tsp_json_buf_char(writer->out, ',');
    }
    if (writer->indent > 0) {
      tsp_json_write_newline_indent(writer);
    }
    TspValue key = map->entries[i].key;
    if (!tsp_is_obj_kind(key, TSP_OBJ_STRING)) {
      writer->error = "JsonValue.Object keys must be Strings";
      return;
    }
    tsp_json_append_string(writer->out, key);
    tsp_json_buf_char(writer->out, ':');
    if (writer->indent > 0) {
      tsp_json_buf_char(writer->out, ' ');
    }
    tsp_json_write_value(writer, map->entries[i].value);
    if (writer->error != NULL) {
      return;
    }
  }
  writer->depth--;
  if (writer->indent > 0) {
    tsp_json_write_newline_indent(writer);
  }
  tsp_json_buf_char(writer->out, '}');
}

static void tsp_json_write_value(TspJsonWriter *writer, TspValue value) {
  if (writer->error != NULL) {
    return;
  }
  if (!tsp_is_obj_kind(value, TSP_OBJ_ENUM)) {
    writer->error = "Json.stringify: value is not a JsonValue";
    return;
  }
  TspEnum *enumeration = (TspEnum *)value.as.obj;
  if (enumeration->meta != &tsp_std_json_value_meta) {
    writer->error = "Json.stringify: value is not a JsonValue";
    return;
  }
  switch (enumeration->variant) {
    case TSP_JSON_VARIANT_NULL:
      tsp_json_buf_append(writer->out, "null", 4u);
      return;
    case TSP_JSON_VARIANT_BOOLEAN: {
      TspValue payload = tsp_json_writer_payload(enumeration);
      if (payload.tag != TSP_VAL_BOOL) {
        writer->error = "JsonValue.Boolean expects a Boolean payload";
        return;
      }
      if (payload.as.b) {
        tsp_json_buf_append(writer->out, "true", 4u);
      } else {
        tsp_json_buf_append(writer->out, "false", 5u);
      }
      return;
    }
    case TSP_JSON_VARIANT_NUMBER: {
      TspValue payload = tsp_json_writer_payload(enumeration);
      double number = 0.0;
      if (payload.tag == TSP_VAL_FLOAT) {
        number = payload.as.f;
      } else if (payload.tag == TSP_VAL_INT) {
        number = (double)payload.as.i;
      } else {
        writer->error = "JsonValue.Number expects a Float payload";
        return;
      }
      if (!isfinite(number)) {
        writer->error = "Json.stringify: non-finite number";
        return;
      }
      tsp_json_append_number(writer->out, number);
      return;
    }
    case TSP_JSON_VARIANT_STRING: {
      TspValue payload = tsp_json_writer_payload(enumeration);
      if (!tsp_is_obj_kind(payload, TSP_OBJ_STRING)) {
        writer->error = "JsonValue.String expects a String payload";
        return;
      }
      tsp_json_append_string(writer->out, payload);
      return;
    }
    case TSP_JSON_VARIANT_ARRAY: {
      TspValue payload = tsp_json_writer_payload(enumeration);
      if (!tsp_is_obj_kind(payload, TSP_OBJ_ARRAY)) {
        writer->error = "JsonValue.Array expects an Array payload";
        return;
      }
      if (!tsp_json_cycle_push(&writer->cycles, value.as.obj)) {
        writer->error = "Json.stringify: cyclic structure";
        return;
      }
      tsp_json_write_array(writer, (TspArray *)payload.as.obj);
      writer->cycles.length--;
      return;
    }
    case TSP_JSON_VARIANT_OBJECT: {
      TspValue payload = tsp_json_writer_payload(enumeration);
      if (!tsp_is_obj_kind(payload, TSP_OBJ_MAP)) {
        writer->error = "JsonValue.Object expects a Map payload";
        return;
      }
      if (!tsp_json_cycle_push(&writer->cycles, value.as.obj)) {
        writer->error = "Json.stringify: cyclic structure";
        return;
      }
      tsp_json_write_object(writer, (TspMap *)payload.as.obj);
      writer->cycles.length--;
      return;
    }
    default:
      writer->error = "Json.stringify: value is not a JsonValue";
      return;
  }
}

static TspValue tsp_json_stringify(uint32_t argc, TspValue *args) {
  TspValue value = argc > 0 ? args[0] : tsp_undefined();
  int64_t indent_value = 0;
  if (argc > 1 && args[1].tag == TSP_VAL_INT) {
    indent_value = args[1].as.i;
  }
  if (indent_value < 0) {
    indent_value = 0;
  }
  if (indent_value > 10) {
    indent_value = 10;
  }
  TspJsonBuffer buffer = {0};
  TspJsonWriter writer;
  memset(&writer, 0, sizeof writer);
  writer.out = &buffer;
  writer.indent = (int)indent_value;
  tsp_json_write_value(&writer, value);
  TspValue result;
  if (writer.error != NULL) {
    result = tsp_promise_rejected(tsp_std_error_new("Error", writer.error));
  } else {
    TspValue roots[1] = {tsp_undefined()};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 1);
    roots[0] = tsp_str_from_literal(buffer.data, buffer.length);
    result = tsp_promise_resolved(roots[0]);
    tsp_gc_pop_roots(&frame);
  }
  free(buffer.data);
  free(writer.cycles.items);
  return result;
}

// ---------------------------------------------------------------------
// Parse: recursive descent validator over RFC 8259 text
// ---------------------------------------------------------------------

typedef struct {
  const char *data;
  size_t length;
  size_t position;
  int depth;
  char error_message[128];
} TspJsonParser;

static bool tsp_json_fail(TspJsonParser *parser, const char *message) {
  snprintf(parser->error_message, sizeof parser->error_message,
           "Json.parse failed: %s at position %zu", message, parser->position);
  return false;
}

static void tsp_json_skip_ws(TspJsonParser *parser) {
  while (parser->position < parser->length) {
    char ch = parser->data[parser->position];
    if (ch == ' ' || ch == '\t' || ch == '\n' || ch == '\r') {
      parser->position++;
    } else {
      break;
    }
  }
}

static bool tsp_json_consume_literal(TspJsonParser *parser, const char *text,
                                     size_t length) {
  if (parser->length - parser->position < length ||
      memcmp(parser->data + parser->position, text, length) != 0) {
    return false;
  }
  parser->position += length;
  return true;
}

static int tsp_json_hex_digit(char ch) {
  if (ch >= '0' && ch <= '9') {
    return ch - '0';
  }
  if (ch >= 'a' && ch <= 'f') {
    return ch - 'a' + 10;
  }
  if (ch >= 'A' && ch <= 'F') {
    return ch - 'A' + 10;
  }
  return -1;
}

static bool tsp_json_parse_hex_unit(TspJsonParser *parser, uint16_t *out) {
  if (parser->length - parser->position < 4u) {
    return tsp_json_fail(parser, "incomplete unicode escape");
  }
  uint32_t value = 0;
  for (size_t i = 0; i < 4u; i++) {
    int digit = tsp_json_hex_digit(parser->data[parser->position + i]);
    if (digit < 0) {
      return tsp_json_fail(parser, "invalid unicode escape");
    }
    value = (value << 4) | (uint32_t)digit;
  }
  parser->position += 4u;
  *out = (uint16_t)value;
  return true;
}

static bool tsp_json_parse_string(TspJsonParser *parser, TspValue *out) {
  // Caller guarantees the current byte is the opening quote.
  parser->position++;
  TspJsonBuffer decoded = {0};
  for (;;) {
    if (parser->position >= parser->length) {
      free(decoded.data);
      return tsp_json_fail(parser, "unterminated string");
    }
    char ch = parser->data[parser->position];
    if (ch == '"') {
      parser->position++;
      break;
    }
    if (ch == '\\') {
      parser->position++;
      if (parser->position >= parser->length) {
        free(decoded.data);
        return tsp_json_fail(parser, "unterminated escape sequence");
      }
      char escape = parser->data[parser->position++];
      switch (escape) {
        case '"':
          tsp_json_buf_char(&decoded, '"');
          break;
        case '\\':
          tsp_json_buf_char(&decoded, '\\');
          break;
        case '/':
          tsp_json_buf_char(&decoded, '/');
          break;
        case 'b':
          tsp_json_buf_char(&decoded, '\b');
          break;
        case 'f':
          tsp_json_buf_char(&decoded, '\f');
          break;
        case 'n':
          tsp_json_buf_char(&decoded, '\n');
          break;
        case 'r':
          tsp_json_buf_char(&decoded, '\r');
          break;
        case 't':
          tsp_json_buf_char(&decoded, '\t');
          break;
        case 'u': {
          uint16_t unit = 0;
          if (!tsp_json_parse_hex_unit(parser, &unit)) {
            free(decoded.data);
            return false;
          }
          // Encode the code unit as WTF-8; `tsp_str_from_literal` recombines
          // adjacent surrogate units into one astral code point.
          tsp_json_buf_codepoint(&decoded, (uint32_t)unit);
          break;
        }
        default:
          free(decoded.data);
          return tsp_json_fail(parser, "invalid escape sequence");
      }
      continue;
    }
    if ((unsigned char)ch < 0x20u) {
      free(decoded.data);
      return tsp_json_fail(parser, "unescaped control character in string");
    }
    tsp_json_buf_char(&decoded, ch);
    parser->position++;
  }
  *out = tsp_str_from_literal(decoded.data, decoded.length);
  free(decoded.data);
  return true;
}

static bool tsp_json_parse_number(TspJsonParser *parser, TspValue *out) {
  size_t start = parser->position;
  size_t position = start;
  const char *data = parser->data;
  size_t length = parser->length;
  if (position < length && data[position] == '-') {
    position++;
  }
  if (position >= length) {
    return tsp_json_fail(parser, "invalid number");
  }
  if (data[position] == '0') {
    position++;
  } else if (data[position] >= '1' && data[position] <= '9') {
    position++;
    while (position < length && data[position] >= '0' &&
           data[position] <= '9') {
      position++;
    }
  } else {
    return tsp_json_fail(parser, "invalid number");
  }
  if (position < length && data[position] == '.') {
    position++;
    if (position >= length || data[position] < '0' || data[position] > '9') {
      return tsp_json_fail(parser, "invalid number fraction");
    }
    while (position < length && data[position] >= '0' &&
           data[position] <= '9') {
      position++;
    }
  }
  if (position < length && (data[position] == 'e' || data[position] == 'E')) {
    position++;
    if (position < length && (data[position] == '+' || data[position] == '-')) {
      position++;
    }
    if (position >= length || data[position] < '0' || data[position] > '9') {
      return tsp_json_fail(parser, "invalid number exponent");
    }
    while (position < length && data[position] >= '0' &&
           data[position] <= '9') {
      position++;
    }
  }
  size_t token_length = position - start;
  char *token = (char *)malloc(token_length + 1u);
  if (token == NULL) {
    tsp_trap("out of memory");
  }
  memcpy(token, data + start, token_length);
  token[token_length] = '\0';
  double number = strtod(token, NULL);
  free(token);
  parser->position = position;
  TspValue payload = tsp_float(number);
  *out = tsp_enum_new(&tsp_std_json_value_meta, TSP_JSON_VARIANT_NUMBER, 1u,
                      &payload);
  return true;
}

static bool tsp_json_parse_value(TspJsonParser *parser, TspValue *out);

static bool tsp_json_parse_array(TspJsonParser *parser, TspValue *out) {
  parser->position++;
  parser->depth++;
  if (parser->depth > TSP_JSON_MAX_DEPTH) {
    return tsp_json_fail(parser, "maximum nesting depth exceeded");
  }
  TspValue roots[3] = {tsp_undefined(), tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 3);
  roots[0] = tsp_array_new(0u, NULL);
  tsp_json_skip_ws(parser);
  if (parser->position < parser->length &&
      parser->data[parser->position] == ']') {
    parser->position++;
    parser->depth--;
    roots[2] = tsp_enum_new(&tsp_std_json_value_meta, TSP_JSON_VARIANT_ARRAY,
                            1u, &roots[0]);
    *out = roots[2];
    tsp_gc_pop_roots(&frame);
    return true;
  }
  for (;;) {
    if (!tsp_json_parse_value(parser, &roots[1])) {
      tsp_gc_pop_roots(&frame);
      return false;
    }
    tsp_array_push(roots[0], roots[1]);
    tsp_json_skip_ws(parser);
    if (parser->position >= parser->length) {
      tsp_json_fail(parser, "unterminated array");
      tsp_gc_pop_roots(&frame);
      return false;
    }
    char ch = parser->data[parser->position];
    if (ch == ',') {
      parser->position++;
      continue;
    }
    if (ch == ']') {
      parser->position++;
      parser->depth--;
      roots[2] = tsp_enum_new(&tsp_std_json_value_meta, TSP_JSON_VARIANT_ARRAY,
                              1u, &roots[0]);
      *out = roots[2];
      tsp_gc_pop_roots(&frame);
      return true;
    }
    tsp_json_fail(parser, "expected ',' or ']' in array");
    tsp_gc_pop_roots(&frame);
    return false;
  }
}

static bool tsp_json_parse_object(TspJsonParser *parser, TspValue *out) {
  parser->position++;
  parser->depth++;
  if (parser->depth > TSP_JSON_MAX_DEPTH) {
    return tsp_json_fail(parser, "maximum nesting depth exceeded");
  }
  TspValue roots[4] = {tsp_undefined(), tsp_undefined(), tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  roots[0] = tsp_map_new(0u, NULL);
  tsp_json_skip_ws(parser);
  if (parser->position < parser->length &&
      parser->data[parser->position] == '}') {
    parser->position++;
    parser->depth--;
    roots[3] = tsp_enum_new(&tsp_std_json_value_meta, TSP_JSON_VARIANT_OBJECT,
                            1u, &roots[0]);
    *out = roots[3];
    tsp_gc_pop_roots(&frame);
    return true;
  }
  for (;;) {
    tsp_json_skip_ws(parser);
    if (parser->position >= parser->length ||
        parser->data[parser->position] != '"') {
      tsp_json_fail(parser, "expected string property name");
      tsp_gc_pop_roots(&frame);
      return false;
    }
    if (!tsp_json_parse_string(parser, &roots[1])) {
      tsp_gc_pop_roots(&frame);
      return false;
    }
    tsp_json_skip_ws(parser);
    if (parser->position >= parser->length ||
        parser->data[parser->position] != ':') {
      tsp_json_fail(parser, "expected ':' after property name");
      tsp_gc_pop_roots(&frame);
      return false;
    }
    parser->position++;
    if (!tsp_json_parse_value(parser, &roots[2])) {
      tsp_gc_pop_roots(&frame);
      return false;
    }
    TspValue entry[2] = {roots[1], roots[2]};
    roots[3] = tsp_call_collection_method(roots[0], "set", 2u, entry);
    tsp_json_skip_ws(parser);
    if (parser->position >= parser->length) {
      tsp_json_fail(parser, "unterminated object");
      tsp_gc_pop_roots(&frame);
      return false;
    }
    char ch = parser->data[parser->position];
    if (ch == ',') {
      parser->position++;
      continue;
    }
    if (ch == '}') {
      parser->position++;
      parser->depth--;
      roots[3] = tsp_enum_new(&tsp_std_json_value_meta, TSP_JSON_VARIANT_OBJECT,
                              1u, &roots[0]);
      *out = roots[3];
      tsp_gc_pop_roots(&frame);
      return true;
    }
    tsp_json_fail(parser, "expected ',' or '}' in object");
    tsp_gc_pop_roots(&frame);
    return false;
  }
}

static bool tsp_json_parse_value(TspJsonParser *parser, TspValue *out) {
  tsp_json_skip_ws(parser);
  if (parser->position >= parser->length) {
    return tsp_json_fail(parser, "unexpected end of input");
  }
  char ch = parser->data[parser->position];
  switch (ch) {
    case 'n':
      if (!tsp_json_consume_literal(parser, "null", 4u)) {
        return tsp_json_fail(parser, "invalid literal");
      }
      *out = tsp_enum_new(&tsp_std_json_value_meta, TSP_JSON_VARIANT_NULL, 0u,
                          NULL);
      return true;
    case 't': {
      if (!tsp_json_consume_literal(parser, "true", 4u)) {
        return tsp_json_fail(parser, "invalid literal");
      }
      TspValue payload = tsp_bool(true);
      *out = tsp_enum_new(&tsp_std_json_value_meta, TSP_JSON_VARIANT_BOOLEAN,
                          1u, &payload);
      return true;
    }
    case 'f': {
      if (!tsp_json_consume_literal(parser, "false", 5u)) {
        return tsp_json_fail(parser, "invalid literal");
      }
      TspValue payload = tsp_bool(false);
      *out = tsp_enum_new(&tsp_std_json_value_meta, TSP_JSON_VARIANT_BOOLEAN,
                          1u, &payload);
      return true;
    }
    case '"': {
      TspValue roots[2] = {tsp_undefined(), tsp_undefined()};
      TspRootFrame frame;
      tsp_gc_push_roots(&frame, roots, 2);
      if (!tsp_json_parse_string(parser, &roots[0])) {
        tsp_gc_pop_roots(&frame);
        return false;
      }
      roots[1] = tsp_enum_new(&tsp_std_json_value_meta, TSP_JSON_VARIANT_STRING,
                              1u, &roots[0]);
      *out = roots[1];
      tsp_gc_pop_roots(&frame);
      return true;
    }
    case '[':
      return tsp_json_parse_array(parser, out);
    case '{':
      return tsp_json_parse_object(parser, out);
    default:
      return tsp_json_parse_number(parser, out);
  }
}

static TspValue tsp_json_parse(uint32_t argc, TspValue *args) {
  TspValue text = argc > 0 ? args[0] : tsp_undefined();
  if (!tsp_is_obj_kind(text, TSP_OBJ_STRING)) {
    return tsp_promise_rejected(
        tsp_std_error_new("Error", "Json.parse expects a String"));
  }
  TspString *string = (TspString *)text.as.obj;
  TspJsonParser parser;
  memset(&parser, 0, sizeof parser);
  parser.data = string->bytes;
  parser.length = string->byte_len;
  TspValue roots[2] = {text, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  bool ok = tsp_json_parse_value(&parser, &roots[1]);
  if (ok) {
    tsp_json_skip_ws(&parser);
    if (parser.position != parser.length) {
      tsp_json_fail(&parser, "unexpected trailing characters");
      ok = false;
    }
  }
  TspValue result;
  if (ok) {
    result = tsp_promise_resolved(roots[1]);
  } else {
    const char *message = parser.error_message[0] != '\0'
                              ? parser.error_message
                              : "Json.parse failed: invalid JSON";
    result = tsp_promise_rejected(tsp_std_error_new("Error", message));
  }
  tsp_gc_pop_roots(&frame);
  return result;
}

// ---------------------------------------------------------------------
// JsonValue constructors used when a variant is invoked as a builtin
// ---------------------------------------------------------------------

static TspValue tsp_json_value_wrap(uint32_t variant, TspValue payload) {
  TspValue roots[2] = {payload, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  roots[1] = tsp_enum_new(&tsp_std_json_value_meta, variant, 1u, &roots[0]);
  tsp_gc_pop_roots(&frame);
  return roots[1];
}

static TspValue tsp_json_value_construct(const char *variant, uint32_t argc,
                                         TspValue *args) {
  TspValue arg = argc > 0 ? args[0] : tsp_undefined();
  if (strcmp(variant, "Null") == 0) {
    return tsp_enum_new(&tsp_std_json_value_meta, TSP_JSON_VARIANT_NULL, 0u,
                        NULL);
  }
  if (strcmp(variant, "Boolean") == 0) {
    return tsp_json_value_wrap(TSP_JSON_VARIANT_BOOLEAN,
                               tsp_bool(tsp_truthy(arg)));
  }
  if (strcmp(variant, "Number") == 0) {
    double number = 0.0;
    if (arg.tag == TSP_VAL_FLOAT) {
      number = arg.as.f;
    } else if (arg.tag == TSP_VAL_INT) {
      number = (double)arg.as.i;
    } else {
      tsp_trap("JsonValue.Number expects a Float payload");
    }
    return tsp_json_value_wrap(TSP_JSON_VARIANT_NUMBER, tsp_float(number));
  }
  if (strcmp(variant, "String") == 0) {
    TspValue roots[2] = {arg, tsp_undefined()};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 2);
    roots[1] = tsp_to_string(roots[0]);
    TspValue result = tsp_json_value_wrap(TSP_JSON_VARIANT_STRING, roots[1]);
    tsp_gc_pop_roots(&frame);
    return result;
  }
  if (strcmp(variant, "Array") == 0) {
    if (!tsp_is_obj_kind(arg, TSP_OBJ_ARRAY)) {
      tsp_trap("JsonValue.Array expects an Array payload");
    }
    return tsp_json_value_wrap(TSP_JSON_VARIANT_ARRAY, arg);
  }
  if (strcmp(variant, "Object") == 0) {
    if (!tsp_is_obj_kind(arg, TSP_OBJ_MAP)) {
      tsp_trap("JsonValue.Object expects a Map payload");
    }
    return tsp_json_value_wrap(TSP_JSON_VARIANT_OBJECT, arg);
  }
  tsp_trap("unknown JsonValue variant");
}

TspValue tsp_call_json_builtin(const char *name, uint32_t argc,
                               TspValue *args) {
  if (strcmp(name, "Json.parse") == 0) {
    return tsp_json_parse(argc, args);
  }
  if (strcmp(name, "Json.stringify") == 0) {
    return tsp_json_stringify(argc, args);
  }
  if (strncmp(name, "JsonValue.", 10u) == 0) {
    return tsp_json_value_construct(name + 10u, argc, args);
  }
  char message[256];
  snprintf(message, sizeof message, "unknown standard library builtin: %s",
           name);
  tsp_trap(message);
}
