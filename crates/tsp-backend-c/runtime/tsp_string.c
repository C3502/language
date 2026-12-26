/*
 * Immutable UTF-16 strings stored as canonical WTF-8.
 *
 * A string's logical model is a sequence of UTF-16 code units, matching
 * ECMAScript.  The bytes are stored as WTF-8: valid scalar values use
 * standard UTF-8 (a supplementary code point is one 4-byte sequence standing
 * for a surrogate pair), while lone surrogates use their 3-byte encoding.
 * `length` caches the number of UTF-16 code units.
 *
 * String operations that observe indices (indexing, slicing, searching,
 * comparison, and iteration) therefore work on code units or code points
 * rather than on raw byte offsets.
 */

#include "tsp_runtime.h"

typedef struct {
  uint16_t *units;
  size_t length;
  size_t capacity;
} TspU16Buffer;

static void tsp_u16_reserve(TspU16Buffer *buffer, size_t extra) {
  size_t needed = tsp_size_add(buffer->length, extra);
  if (needed <= buffer->capacity) {
    return;
  }
  size_t next = buffer->capacity == 0 ? 16u : buffer->capacity;
  while (next < needed) {
    if (next > SIZE_MAX / 2u) {
      tsp_trap("string is too large");
    }
    next = tsp_size_mul(next, 2u);
  }
  uint16_t *grown = (uint16_t *)tsp_buf_realloc_atomic_accounted(
      buffer->units, tsp_size_mul(buffer->capacity, sizeof(uint16_t)),
      tsp_size_mul(next, sizeof(uint16_t)));
  if (grown == NULL) {
    tsp_trap("out of memory");
  }
  buffer->units = grown;
  buffer->capacity = next;
}

static void tsp_u16_free(TspU16Buffer *buffer) {
  tsp_buf_free_atomic_accounted(
      buffer->units, tsp_size_mul(buffer->capacity, sizeof(uint16_t)));
  buffer->units = NULL;
  buffer->length = 0;
  buffer->capacity = 0;
}

static void tsp_u16_push(TspU16Buffer *buffer, uint16_t unit) {
  tsp_u16_reserve(buffer, 1u);
  buffer->units[buffer->length++] = unit;
}

static void tsp_u16_push_codepoint(TspU16Buffer *buffer, uint32_t codepoint) {
  if (codepoint < 0x10000u) {
    tsp_u16_push(buffer, (uint16_t)codepoint);
    return;
  }
  uint32_t value = codepoint - 0x10000u;
  tsp_u16_reserve(buffer, 2u);
  buffer->units[buffer->length++] = (uint16_t)(0xD800u + (value >> 10));
  buffer->units[buffer->length++] = (uint16_t)(0xDC00u + (value & 0x3FFu));
}

// Decodes one WTF-8 sequence starting at `index`, returning the number of
// bytes consumed. Malformed input yields U+FFFD and consumes one byte.
static size_t tsp_wtf8_decode_one(const char *bytes, size_t byte_len,
                                  size_t index, uint32_t *out) {
  unsigned char lead = (unsigned char)bytes[index];
  if (lead < 0x80u) {
    *out = lead;
    return 1u;
  }
  if ((lead & 0xE0u) == 0xC0u && index + 1u < byte_len &&
      ((unsigned char)bytes[index + 1u] & 0xC0u) == 0x80u) {
    uint32_t codepoint = ((uint32_t)(lead & 0x1Fu) << 6) |
                         (uint32_t)((unsigned char)bytes[index + 1u] & 0x3Fu);
    if (codepoint >= 0x80u) {
      *out = codepoint;
      return 2u;
    }
  } else if ((lead & 0xF0u) == 0xE0u && index + 2u < byte_len &&
             ((unsigned char)bytes[index + 1u] & 0xC0u) == 0x80u &&
             ((unsigned char)bytes[index + 2u] & 0xC0u) == 0x80u) {
    uint32_t codepoint = ((uint32_t)(lead & 0x0Fu) << 12) |
                         ((uint32_t)((unsigned char)bytes[index + 1u] & 0x3Fu)
                          << 6) |
                         (uint32_t)((unsigned char)bytes[index + 2u] & 0x3Fu);
    if (codepoint >= 0x800u) {
      *out = codepoint;
      return 3u;
    }
  } else if ((lead & 0xF8u) == 0xF0u && index + 3u < byte_len &&
             ((unsigned char)bytes[index + 1u] & 0xC0u) == 0x80u &&
             ((unsigned char)bytes[index + 2u] & 0xC0u) == 0x80u &&
             ((unsigned char)bytes[index + 3u] & 0xC0u) == 0x80u) {
    uint32_t codepoint = ((uint32_t)(lead & 0x07u) << 18) |
                         ((uint32_t)((unsigned char)bytes[index + 1u] & 0x3Fu)
                          << 12) |
                         ((uint32_t)((unsigned char)bytes[index + 2u] & 0x3Fu)
                          << 6) |
                         (uint32_t)((unsigned char)bytes[index + 3u] & 0x3Fu);
    if (codepoint >= 0x10000u && codepoint <= 0x10FFFFu) {
      *out = codepoint;
      return 4u;
    }
  }
  *out = 0xFFFDu;
  return 1u;
}

// Appends the UTF-16 code units of `bytes` to `out`.
static void tsp_u16_decode(const char *bytes, size_t byte_len,
                           TspU16Buffer *out) {
  size_t index = 0;
  while (index < byte_len) {
    uint32_t codepoint = 0;
    size_t advance = tsp_wtf8_decode_one(bytes, byte_len, index, &codepoint);
    tsp_u16_push_codepoint(out, codepoint);
    index += advance;
  }
}

static size_t tsp_encode_scalar(uint32_t codepoint, char *out) {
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

static bool tsp_units_form_pair(uint16_t high, uint16_t low) {
  return high >= 0xD800u && high <= 0xDBFFu && low >= 0xDC00u &&
         low <= 0xDFFFu;
}

static size_t tsp_utf16_encoded_size(const uint16_t *units, size_t count) {
  char scratch[4];
  size_t total = 0;
  size_t index = 0;
  while (index < count) {
    uint16_t unit = units[index];
    if (index + 1u < count && tsp_units_form_pair(unit, units[index + 1u])) {
      total = tsp_size_add(total, 4u);
      index += 2u;
      continue;
    }
    total = tsp_size_add(total,
                         tsp_encode_scalar((uint32_t)unit, scratch));
    index += 1u;
  }
  return total;
}

static size_t tsp_utf16_encode(const uint16_t *units, size_t count,
                               char *out) {
  size_t used = 0;
  size_t index = 0;
  while (index < count) {
    uint16_t unit = units[index];
    if (index + 1u < count && tsp_units_form_pair(unit, units[index + 1u])) {
      uint32_t codepoint = 0x10000u +
                           (((uint32_t)unit - 0xD800u) << 10) +
                           ((uint32_t)units[index + 1u] - 0xDC00u);
      used = tsp_size_add(used, tsp_encode_scalar(codepoint, out + used));
      index += 2u;
      continue;
    }
    used = tsp_size_add(
        used, tsp_encode_scalar((uint32_t)unit, out + used));
    index += 1u;
  }
  return used;
}

static TspValue tsp_str_alloc_units(const uint16_t *units, size_t count) {
  size_t byte_len = tsp_utf16_encoded_size(units, count);
  TspString *string =
      (TspString *)tsp_alloc(
          tsp_size_add(tsp_size_add(sizeof(TspString), byte_len), 1u));
  tsp_gc_account_bytes(byte_len);
  string->header.kind = TSP_OBJ_STRING;
  string->header.type_id = 0;
  string->byte_len = byte_len;
  string->length = count;
  tsp_utf16_encode(units, count, string->bytes);
  string->bytes[byte_len] = '\0';
  return tsp_obj(&string->header);
}

uint64_t tsp_string_hash_bytes(const char *bytes, size_t byte_len) {
  uint64_t hash = UINT64_C(0xcbf29ce484222325);
  for (size_t i = 0; i < byte_len; i++) {
    hash ^= (uint64_t)(unsigned char)bytes[i];
    hash *= UINT64_C(0x100000001b3);
  }
  return hash;
}

TspValue tsp_str_from_literal(const char *data, size_t byte_len) {
  TspU16Buffer units = {0};
  tsp_u16_decode(data, byte_len, &units);
  TspValue result = tsp_str_alloc_units(units.units, units.length);
  tsp_u16_free(&units);
  return result;
}

TspValue tsp_str_from_cstr(const char *data) {
  return tsp_str_from_literal(data, strlen(data));
}

TspValue tsp_str_from_utf16_units(const uint16_t *units, size_t length) {
  return tsp_str_alloc_units(units, length);
}

static TspString *expect_string(TspValue value) {
  if (!tsp_is_obj_kind(value, TSP_OBJ_STRING)) {
    tsp_trap("expected a String value");
  }
  return (TspString *)value.as.obj;
}

TspValue tsp_str_concat(TspValue a, TspValue b) {
  TspRootFrame frame;
  TspValue roots[2] = {a, b};
  tsp_gc_push_roots(&frame, roots, 2);
  roots[0] = tsp_to_string(roots[0]);
  roots[1] = tsp_to_string(roots[1]);
  TspString *left = (TspString *)roots[0].as.obj;
  TspString *right = (TspString *)roots[1].as.obj;
  TspU16Buffer combined = {0};
  tsp_u16_decode(left->bytes, left->byte_len, &combined);
  tsp_u16_decode(right->bytes, right->byte_len, &combined);
  TspValue value = tsp_str_alloc_units(combined.units, combined.length);
  tsp_u16_free(&combined);
  tsp_gc_pop_roots(&frame);
  return value;
}

bool tsp_str_eq(TspValue a, TspValue b) {
  if (!tsp_is_obj_kind(a, TSP_OBJ_STRING) ||
      !tsp_is_obj_kind(b, TSP_OBJ_STRING)) {
    return false;
  }
  TspString *left = (TspString *)a.as.obj;
  TspString *right = (TspString *)b.as.obj;
  // Canonical WTF-8 is injective: equal code-unit sequences have equal bytes.
  if (left->length != right->length || left->byte_len != right->byte_len) {
    return false;
  }
  return left->byte_len == 0 ||
         memcmp(left->bytes, right->bytes, left->byte_len) == 0;
}

static bool tsp_str_is_ascii(const TspString *string) {
  for (size_t i = 0; i < string->byte_len; i++) {
    if ((unsigned char)string->bytes[i] >= 0x80u) {
      return false;
    }
  }
  return true;
}

int tsp_str_cmp(TspValue a, TspValue b) {
  TspString *left = expect_string(a);
  TspString *right = expect_string(b);
  // ASCII byte order coincides with UTF-16 code-unit order.
  if (tsp_str_is_ascii(left) && tsp_str_is_ascii(right)) {
    size_t common = left->byte_len < right->byte_len ? left->byte_len
                                                     : right->byte_len;
    if (common > 0) {
      int order = memcmp(left->bytes, right->bytes, common);
      if (order != 0) {
        return order < 0 ? -1 : 1;
      }
    }
    if (left->byte_len < right->byte_len) {
      return -1;
    }
    if (left->byte_len > right->byte_len) {
      return 1;
    }
    return 0;
  }
  TspU16Buffer left_units = {0};
  TspU16Buffer right_units = {0};
  tsp_u16_decode(left->bytes, left->byte_len, &left_units);
  tsp_u16_decode(right->bytes, right->byte_len, &right_units);
  size_t common = left_units.length < right_units.length ? left_units.length
                                                         : right_units.length;
  int result = 0;
  for (size_t i = 0; i < common; i++) {
    if (left_units.units[i] != right_units.units[i]) {
      result = left_units.units[i] < right_units.units[i] ? -1 : 1;
      break;
    }
  }
  if (result == 0) {
    if (left_units.length < right_units.length) {
      result = -1;
    } else if (left_units.length > right_units.length) {
      result = 1;
    }
  }
  tsp_u16_free(&left_units);
  tsp_u16_free(&right_units);
  return result;
}

static bool tsp_str_unit_at(const TspString *string, size_t target,
                            uint16_t *out_unit) {
  size_t unit = 0;
  size_t index = 0;
  while (index < string->byte_len) {
    uint32_t codepoint = 0;
    size_t advance =
        tsp_wtf8_decode_one(string->bytes, string->byte_len, index, &codepoint);
    if (codepoint >= 0x10000u) {
      uint32_t value = codepoint - 0x10000u;
      if (target == unit) {
        *out_unit = (uint16_t)(0xD800u + (value >> 10));
        return true;
      }
      if (target == unit + 1u) {
        *out_unit = (uint16_t)(0xDC00u + (value & 0x3FFu));
        return true;
      }
      unit += 2u;
    } else {
      if (target == unit) {
        *out_unit = (uint16_t)codepoint;
        return true;
      }
      unit += 1u;
    }
    index += advance;
  }
  return false;
}

bool tsp_str_char_code_at(TspValue string_value, int64_t index,
                          uint32_t *out_unit) {
  TspString *string = expect_string(string_value);
  if (index < 0 || (uint64_t)index >= string->length) {
    return false;
  }
  uint16_t unit = 0;
  if (!tsp_str_unit_at(string, (size_t)index, &unit)) {
    return false;
  }
  *out_unit = unit;
  return true;
}

bool tsp_str_code_point_at(TspValue string_value, int64_t index,
                           uint32_t *out_code_point) {
  TspString *string = expect_string(string_value);
  if (index < 0 || (uint64_t)index >= string->length) {
    return false;
  }
  size_t target = (size_t)index;
  size_t unit = 0;
  size_t offset = 0;
  while (offset < string->byte_len) {
    uint32_t codepoint = 0;
    size_t advance = tsp_wtf8_decode_one(string->bytes, string->byte_len,
                                         offset, &codepoint);
    if (codepoint >= 0x10000u) {
      uint32_t value = codepoint - 0x10000u;
      if (target == unit) {
        *out_code_point = codepoint;
        return true;
      }
      if (target == unit + 1u) {
        *out_code_point = 0xDC00u + (value & 0x3FFu);
        return true;
      }
      unit += 2u;
    } else {
      if (target == unit) {
        *out_code_point = codepoint;
        return true;
      }
      unit += 1u;
    }
    offset += advance;
  }
  return false;
}

TspValue tsp_str_index(TspValue string_value, TspValue index_value) {
  TspString *string = expect_string(string_value);
  if (index_value.tag != TSP_VAL_INT) {
    tsp_trap("string index must be an Int");
  }
  int64_t index = index_value.as.i;
  if (index < 0 || (uint64_t)index >= string->length) {
    tsp_trap("string index out of bounds");
  }
  uint16_t unit = 0;
  if (!tsp_str_unit_at(string, (size_t)index, &unit)) {
    tsp_trap("string index out of bounds");
  }
  return tsp_str_alloc_units(&unit, 1u);
}

TspValue tsp_str_slice_units(TspValue string_value, int64_t start,
                             int64_t end) {
  TspString *string = expect_string(string_value);
  int64_t length = (int64_t)string->length;
  if (start < 0) {
    start += length;
  }
  if (end < 0) {
    end += length;
  }
  if (start < 0) {
    start = 0;
  }
  if (start > length) {
    start = length;
  }
  if (end < 0) {
    end = 0;
  }
  if (end > length) {
    end = length;
  }
  if (end < start) {
    end = start;
  }
  if (start == end) {
    return tsp_str_alloc_units(NULL, 0u);
  }
  TspU16Buffer units = {0};
  tsp_u16_decode(string->bytes, string->byte_len, &units);
  TspValue result = tsp_str_alloc_units(units.units + (size_t)start,
                                        (size_t)(end - start));
  tsp_u16_free(&units);
  return result;
}

uint16_t *tsp_str_to_utf16_units(TspValue string_value, size_t *out_length,
                                 size_t *out_capacity) {
  TspString *string = expect_string(string_value);
  TspU16Buffer units = {0};
  tsp_u16_decode(string->bytes, string->byte_len, &units);
  *out_length = units.length;
  if (out_capacity != NULL) {
    *out_capacity = units.capacity;
  }
  return units.units;
}

size_t tsp_str_code_point_count(TspValue string_value) {
  TspString *string = expect_string(string_value);
  size_t count = 0;
  size_t index = 0;
  while (index < string->byte_len) {
    uint32_t codepoint = 0;
    index +=
        tsp_wtf8_decode_one(string->bytes, string->byte_len, index, &codepoint);
    count += 1u;
  }
  return count;
}

TspValue tsp_str_code_point_at_ordinal(TspValue string_value, size_t ordinal) {
  TspString *string = expect_string(string_value);
  size_t count = 0;
  size_t index = 0;
  while (index < string->byte_len) {
    uint32_t codepoint = 0;
    index +=
        tsp_wtf8_decode_one(string->bytes, string->byte_len, index, &codepoint);
    if (count == ordinal) {
      if (codepoint >= 0x10000u) {
        uint32_t value = codepoint - 0x10000u;
        uint16_t pair[2] = {(uint16_t)(0xD800u + (value >> 10)),
                            (uint16_t)(0xDC00u + (value & 0x3FFu))};
        return tsp_str_alloc_units(pair, 2u);
      }
      uint16_t unit = (uint16_t)codepoint;
      return tsp_str_alloc_units(&unit, 1u);
    }
    count += 1u;
  }
  tsp_trap("string code point index out of bounds");
}

void tsp_str_write_utf8(TspValue string_value, FILE *stream) {
  TspString *string = expect_string(string_value);
  size_t index = 0;
  while (index < string->byte_len) {
    uint32_t codepoint = 0;
    size_t advance =
        tsp_wtf8_decode_one(string->bytes, string->byte_len, index, &codepoint);
    if (codepoint >= 0xD800u && codepoint <= 0xDFFFu) {
      codepoint = 0xFFFDu;
    }
    char encoded[4];
    size_t length = tsp_encode_scalar(codepoint, encoded);
    fwrite(encoded, 1u, length, stream);
    index += advance;
  }
}

bool tsp_str_next_code_point(TspValue string_value, size_t *cursor,
                             TspValue *out) {
  TspString *string = expect_string(string_value);
  if (*cursor >= string->byte_len) {
    return false;
  }
  uint32_t codepoint = 0;
  size_t advance = tsp_wtf8_decode_one(string->bytes, string->byte_len,
                                       *cursor, &codepoint);
  *cursor += advance;
  if (codepoint >= 0x10000u) {
    uint32_t value = codepoint - 0x10000u;
    uint16_t pair[2] = {(uint16_t)(0xD800u + (value >> 10)),
                        (uint16_t)(0xDC00u + (value & 0x3FFu))};
    *out = tsp_str_alloc_units(pair, 2u);
  } else {
    uint16_t unit = (uint16_t)codepoint;
    *out = tsp_str_alloc_units(&unit, 1u);
  }
  return true;
}
