/*
 * Immutable UTF-8 strings with a cached UTF-16 code-unit length.
 *
 * String values are heap objects whose bytes live inline after the object
 * header.  Indexing follows UTF-16 code-unit positions and traps when the
 * index is negative or beyond the end of the string.
 */

#include "tsp_runtime.h"

static size_t tsp_utf16_length(const char *bytes, size_t byte_len) {
  size_t count = 0;
  size_t i = 0;
  while (i < byte_len) {
    unsigned char lead = (unsigned char)bytes[i];
    uint32_t codepoint = 0xFFFD;
    size_t advance = 1;
    if (lead < 0x80) {
      codepoint = lead;
      advance = 1;
    } else if ((lead & 0xE0) == 0xC0 && i + 1 < byte_len) {
      codepoint = (uint32_t)(lead & 0x1F) << 6;
      codepoint |= (uint32_t)(bytes[i + 1] & 0x3F);
      advance = 2;
    } else if ((lead & 0xF0) == 0xE0 && i + 2 < byte_len) {
      codepoint = (uint32_t)(lead & 0x0F) << 12;
      codepoint |= (uint32_t)(bytes[i + 1] & 0x3F) << 6;
      codepoint |= (uint32_t)(bytes[i + 2] & 0x3F);
      advance = 3;
    } else if ((lead & 0xF8) == 0xF0 && i + 3 < byte_len) {
      codepoint = (uint32_t)(lead & 0x07) << 18;
      codepoint |= (uint32_t)(bytes[i + 1] & 0x3F) << 12;
      codepoint |= (uint32_t)(bytes[i + 2] & 0x3F) << 6;
      codepoint |= (uint32_t)(bytes[i + 3] & 0x3F);
      advance = 4;
    }
    count += codepoint >= 0x10000 ? 2 : 1;
    i += advance;
  }
  return count;
}

static TspValue tsp_str_alloc(const char *bytes, size_t byte_len,
                              size_t utf16_len) {
  TspString *string =
      (TspString *)tsp_alloc(sizeof(TspString) + byte_len + 1);
  string->header.kind = TSP_OBJ_STRING;
  string->header.type_id = 0;
  string->byte_len = byte_len;
  string->length = utf16_len;
  if (byte_len > 0) {
    memcpy(string->bytes, bytes, byte_len);
  }
  string->bytes[byte_len] = '\0';
  return tsp_obj(&string->header);
}

TspValue tsp_str_from_literal(const char *data, size_t byte_len) {
  size_t utf16_len = tsp_utf16_length(data, byte_len);
  return tsp_str_alloc(data, byte_len, utf16_len);
}

TspValue tsp_str_from_cstr(const char *data) {
  return tsp_str_from_literal(data, strlen(data));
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
  size_t total = left->byte_len + right->byte_len;
  TspString *result =
      (TspString *)tsp_alloc(sizeof(TspString) + total + 1);
  result->header.kind = TSP_OBJ_STRING;
  result->header.type_id = 0;
  result->byte_len = total;
  result->length = left->length + right->length;
  if (left->byte_len > 0) {
    memcpy(result->bytes, left->bytes, left->byte_len);
  }
  if (right->byte_len > 0) {
    memcpy(result->bytes + left->byte_len, right->bytes, right->byte_len);
  }
  result->bytes[total] = '\0';
  TspValue value = tsp_obj(&result->header);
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
  if (left->byte_len != right->byte_len) {
    return false;
  }
  return left->byte_len == 0 ||
         memcmp(left->bytes, right->bytes, left->byte_len) == 0;
}

int tsp_str_cmp(TspValue a, TspValue b) {
  TspString *left = expect_string(a);
  TspString *right = expect_string(b);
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

static size_t encode_utf8(uint32_t codepoint, char out[4]) {
  if (codepoint < 0x80) {
    out[0] = (char)codepoint;
    return 1;
  }
  if (codepoint < 0x800) {
    out[0] = (char)(0xC0 | (codepoint >> 6));
    out[1] = (char)(0x80 | (codepoint & 0x3F));
    return 2;
  }
  if (codepoint < 0x10000) {
    out[0] = (char)(0xE0 | (codepoint >> 12));
    out[1] = (char)(0x80 | ((codepoint >> 6) & 0x3F));
    out[2] = (char)(0x80 | (codepoint & 0x3F));
    return 3;
  }
  out[0] = (char)(0xF0 | (codepoint >> 18));
  out[1] = (char)(0x80 | ((codepoint >> 12) & 0x3F));
  out[2] = (char)(0x80 | ((codepoint >> 6) & 0x3F));
  out[3] = (char)(0x80 | (codepoint & 0x3F));
  return 4;
}

TspValue tsp_str_index(TspValue string_value, TspValue index_value) {
  TspString *string = expect_string(string_value);
  if (index_value.tag != TSP_VAL_INT) {
    tsp_trap("string index must be an Int");
  }
  int64_t index = index_value.as.i;
  if (index < 0 || (size_t)index >= string->length) {
    tsp_trap("string index out of bounds");
  }
  size_t target = (size_t)index;
  size_t unit = 0;
  size_t i = 0;
  while (i < string->byte_len) {
    unsigned char lead = (unsigned char)string->bytes[i];
    uint32_t codepoint = 0xFFFD;
    size_t advance = 1;
    if (lead < 0x80) {
      codepoint = lead;
      advance = 1;
    } else if ((lead & 0xE0) == 0xC0 && i + 1 < string->byte_len) {
      codepoint = (uint32_t)(lead & 0x1F) << 6;
      codepoint |= (uint32_t)(string->bytes[i + 1] & 0x3F);
      advance = 2;
    } else if ((lead & 0xF0) == 0xE0 && i + 2 < string->byte_len) {
      codepoint = (uint32_t)(lead & 0x0F) << 12;
      codepoint |= (uint32_t)(string->bytes[i + 1] & 0x3F) << 6;
      codepoint |= (uint32_t)(string->bytes[i + 2] & 0x3F);
      advance = 3;
    } else if ((lead & 0xF8) == 0xF0 && i + 3 < string->byte_len) {
      codepoint = (uint32_t)(lead & 0x07) << 18;
      codepoint |= (uint32_t)(string->bytes[i + 1] & 0x3F) << 12;
      codepoint |= (uint32_t)(string->bytes[i + 2] & 0x3F) << 6;
      codepoint |= (uint32_t)(string->bytes[i + 3] & 0x3F);
      advance = 4;
    }
    size_t units = codepoint >= 0x10000 ? 2 : 1;
    if (target == unit) {
      char encoded[4];
      size_t encoded_len = encode_utf8(codepoint, encoded);
      return tsp_str_from_literal(encoded, encoded_len);
    }
    if (units == 2 && target == unit + 1) {
      char encoded[4];
      size_t encoded_len = encode_utf8(0xFFFD, encoded);
      return tsp_str_from_literal(encoded, encoded_len);
    }
    unit += units;
    i += advance;
  }
  tsp_trap("string index out of bounds");
}
