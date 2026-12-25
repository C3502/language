/*
 * `std/encoding` Base64 and UTF-8 TextEncoding runtime support.
 *
 * `decode` returns a Promise, resolving with byte arrays or text and
 * rejecting with `Error` for malformed input; `encode` is synchronous and
 * never fails.
 */

#include "tsp_runtime.h"

static const char *const tsp_base64_alphabet_variants[] = {"Standard",
                                                           "UrlSafe"};

const TspEnumMeta tsp_std_base64_alphabet_meta = {
    .name = "Alphabet",
    .type_id = 0xFFFFFFA0u,
    .variant_names = tsp_base64_alphabet_variants,
    .variant_count = 2u,
};

static const char *const tsp_text_encoding_variants[] = {"Utf8"};

const TspEnumMeta tsp_std_text_encoding_meta = {
    .name = "TextEncoding",
    .type_id = 0xFFFFFF90u,
    .variant_names = tsp_text_encoding_variants,
    .variant_count = 1u,
};

static uint32_t tsp_encoding_alphabet(TspValue value) {
  if (tsp_is_obj_kind(value, TSP_OBJ_ENUM)) {
    TspEnum *enumeration = (TspEnum *)value.as.obj;
    if (enumeration->meta == &tsp_std_base64_alphabet_meta) {
      return enumeration->variant;
    }
  }
  if (value.tag == TSP_VAL_INT) {
    return (uint32_t)value.as.i;
  }
  return 0u;
}

static bool tsp_encoding_bytes(TspValue value, uint8_t **out,
                               size_t *out_length) {
  TspValue items = tsp_iterable_to_array(value);
  TspArray *array = (TspArray *)items.as.obj;
  uint8_t *bytes = (uint8_t *)malloc(array->length == 0 ? 1u : array->length);
  if (bytes == NULL) {
    tsp_trap("out of memory");
  }
  for (uint32_t i = 0; i < array->length; i++) {
    if (array->items[i].tag != TSP_VAL_INT) {
      free(bytes);
      tsp_trap("byte array elements must be Int");
    }
    bytes[i] = (uint8_t)((uint64_t)array->items[i].as.i & 0xFFu);
  }
  *out = bytes;
  *out_length = array->length;
  return true;
}

static TspValue tsp_encoding_byte_array(const uint8_t *bytes, size_t count) {
  TspArray *array = (TspArray *)tsp_alloc(sizeof(TspArray));
  array->header.kind = TSP_OBJ_ARRAY;
  array->header.type_id = 0;
  array->length = (uint32_t)count;
  array->capacity = array->length;
  array->items = NULL;
  if (count > 0) {
    array->items = (TspValue *)malloc(sizeof(TspValue) * count);
    if (array->items == NULL) {
      tsp_trap("out of memory");
    }
    tsp_gc_account_bytes(sizeof(TspValue) * count);
    for (size_t i = 0; i < count; i++) {
      array->items[i] = tsp_int((int64_t)bytes[i]);
    }
  }
  return tsp_obj(&array->header);
}

static TspValue tsp_base64_encode(uint32_t argc, TspValue *args) {
  if (argc == 0) {
    tsp_trap("Base64.encode expects a byte array");
  }
  uint8_t *bytes = NULL;
  size_t length = 0;
  tsp_encoding_bytes(args[0], &bytes, &length);
  uint32_t alphabet = argc > 1 ? tsp_encoding_alphabet(args[1]) : 0u;
  const char *table =
      alphabet == 1u
          ? "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
          : "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  size_t encoded_length = ((length + 2u) / 3u) * 4u;
  char *output = (char *)malloc(encoded_length == 0 ? 1u : encoded_length);
  if (output == NULL) {
    free(bytes);
    tsp_trap("out of memory");
  }
  size_t out = 0;
  for (size_t i = 0; i < length; i += 3u) {
    uint32_t b0 = bytes[i];
    uint32_t b1 = i + 1u < length ? bytes[i + 1u] : 0u;
    uint32_t b2 = i + 2u < length ? bytes[i + 2u] : 0u;
    output[out++] = table[b0 >> 2];
    output[out++] = table[((b0 & 3u) << 4) | (b1 >> 4)];
    output[out++] = i + 1u < length ? table[((b1 & 15u) << 2) | (b2 >> 6)]
                                    : '=';
    output[out++] = i + 2u < length ? table[b2 & 63u] : '=';
  }
  TspValue result = tsp_str_from_literal(output, encoded_length);
  free(output);
  free(bytes);
  return result;
}

static int tsp_base64_value(char ch, uint32_t alphabet) {
  if (ch >= 'A' && ch <= 'Z') {
    return ch - 'A';
  }
  if (ch >= 'a' && ch <= 'z') {
    return ch - 'a' + 26;
  }
  if (ch >= '0' && ch <= '9') {
    return ch - '0' + 52;
  }
  if (alphabet == 1u) {
    if (ch == '-') {
      return 62;
    }
    if (ch == '_') {
      return 63;
    }
    return -1;
  }
  if (ch == '+') {
    return 62;
  }
  if (ch == '/') {
    return 63;
  }
  return -1;
}

static bool tsp_base64_decode(const char *text, size_t length, uint32_t alphabet,
                              uint8_t **out_bytes, size_t *out_length) {
  if (length % 4u != 0) {
    return false;
  }
  size_t capacity = (length / 4u) * 3u;
  uint8_t *bytes = (uint8_t *)malloc(capacity == 0 ? 1u : capacity);
  if (bytes == NULL) {
    tsp_trap("out of memory");
  }
  size_t out = 0;
  for (size_t index = 0; index < length; index += 4u) {
    const char *chunk = text + index;
    bool last_chunk = index + 4u == length;
    int padding = 0;
    int values[4] = {0, 0, 0, 0};
    for (int j = 0; j < 4; j++) {
      char ch = chunk[j];
      if (ch == '=') {
        if (!last_chunk || j < 2) {
          free(bytes);
          return false;
        }
        if (j == 2 && chunk[3] != '=') {
          free(bytes);
          return false;
        }
        padding++;
      } else {
        if (padding > 0) {
          free(bytes);
          return false;
        }
        int value = tsp_base64_value(ch, alphabet);
        if (value < 0) {
          free(bytes);
          return false;
        }
        values[j] = value;
      }
    }
    uint32_t combined = ((uint32_t)values[0] << 18) |
                        ((uint32_t)values[1] << 12) |
                        ((uint32_t)values[2] << 6) | (uint32_t)values[3];
    bytes[out++] = (uint8_t)((combined >> 16) & 0xFFu);
    if (padding < 2) {
      bytes[out++] = (uint8_t)((combined >> 8) & 0xFFu);
    }
    if (padding < 1) {
      bytes[out++] = (uint8_t)(combined & 0xFFu);
    }
  }
  *out_bytes = bytes;
  *out_length = out;
  return true;
}

static TspValue tsp_base64_decode_call(uint32_t argc, TspValue *args) {
  if (argc == 0 || !tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
    tsp_trap("Base64.decode expects a String");
  }
  TspString *string = (TspString *)args[0].as.obj;
  uint32_t alphabet = argc > 1 ? tsp_encoding_alphabet(args[1]) : 0u;
  uint8_t *bytes = NULL;
  size_t length = 0;
  if (!tsp_base64_decode(string->bytes, string->byte_len, alphabet, &bytes,
                         &length)) {
    return tsp_promise_rejected(
        tsp_std_error_new("Error", "Base64.decode: invalid base64 text"));
  }
  TspValue roots[3] = {tsp_undefined(), tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 3);
  roots[0] = tsp_encoding_byte_array(bytes, length);
  roots[1] = tsp_promise_resolved(roots[0]);
  tsp_gc_pop_roots(&frame);
  free(bytes);
  return roots[1];
}

static TspValue tsp_text_encoding_encode(uint32_t argc, TspValue *args) {
  if (argc == 0 || !tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
    tsp_trap("TextEncoding.encode expects a String");
  }
  TspString *string = (TspString *)args[0].as.obj;
  uint8_t *bytes = (uint8_t *)malloc(string->byte_len == 0 ? 1u
                                                           : string->byte_len);
  if (bytes == NULL) {
    tsp_trap("out of memory");
  }
  size_t out = 0;
  size_t index = 0;
  while (index < string->byte_len) {
    unsigned char lead = (unsigned char)string->bytes[index];
    // Canonical WTF-8 stores lone surrogates as 3-byte sequences; UTF-8
    // encoding replaces them with U+FFFD just like Buffer.from(..., "utf8").
    if (lead == 0xEDu && index + 2u < string->byte_len) {
      unsigned char second = (unsigned char)string->bytes[index + 1u];
      unsigned char third = (unsigned char)string->bytes[index + 2u];
      if (second >= 0xA0u && second <= 0xBFu && third >= 0x80u &&
          third <= 0xBFu) {
        bytes[out++] = 0xEFu;
        bytes[out++] = 0xBFu;
        bytes[out++] = 0xBDu;
        index += 3u;
        continue;
      }
    }
    bytes[out++] = lead;
    index++;
  }
  TspValue roots[3] = {tsp_undefined(), tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 3);
  roots[0] = tsp_encoding_byte_array(bytes, out);
  tsp_gc_pop_roots(&frame);
  free(bytes);
  return roots[0];
}

static bool tsp_utf8_valid(const uint8_t *bytes, size_t length) {
  size_t i = 0;
  while (i < length) {
    uint8_t b0 = bytes[i];
    if (b0 < 0x80u) {
      i++;
    } else if (b0 >= 0xC2u && b0 <= 0xDFu) {
      if (i + 1u >= length || (bytes[i + 1u] & 0xC0u) != 0x80u) {
        return false;
      }
      i += 2u;
    } else if (b0 == 0xE0u) {
      if (i + 2u >= length || bytes[i + 1u] < 0xA0u ||
          bytes[i + 1u] > 0xBFu || (bytes[i + 2u] & 0xC0u) != 0x80u) {
        return false;
      }
      i += 3u;
    } else if ((b0 >= 0xE1u && b0 <= 0xECu) || b0 == 0xEEu || b0 == 0xEFu) {
      if (i + 2u >= length || (bytes[i + 1u] & 0xC0u) != 0x80u ||
          (bytes[i + 2u] & 0xC0u) != 0x80u) {
        return false;
      }
      i += 3u;
    } else if (b0 == 0xEDu) {
      if (i + 2u >= length || bytes[i + 1u] < 0x80u ||
          bytes[i + 1u] > 0x9Fu || (bytes[i + 2u] & 0xC0u) != 0x80u) {
        return false;
      }
      i += 3u;
    } else if (b0 == 0xF0u) {
      if (i + 3u >= length || bytes[i + 1u] < 0x90u ||
          bytes[i + 1u] > 0xBFu || (bytes[i + 2u] & 0xC0u) != 0x80u ||
          (bytes[i + 3u] & 0xC0u) != 0x80u) {
        return false;
      }
      i += 4u;
    } else if (b0 >= 0xF1u && b0 <= 0xF3u) {
      if (i + 3u >= length || (bytes[i + 1u] & 0xC0u) != 0x80u ||
          (bytes[i + 2u] & 0xC0u) != 0x80u ||
          (bytes[i + 3u] & 0xC0u) != 0x80u) {
        return false;
      }
      i += 4u;
    } else if (b0 == 0xF4u) {
      if (i + 3u >= length || bytes[i + 1u] < 0x80u ||
          bytes[i + 1u] > 0x8Fu || (bytes[i + 2u] & 0xC0u) != 0x80u ||
          (bytes[i + 3u] & 0xC0u) != 0x80u) {
        return false;
      }
      i += 4u;
    } else {
      return false;
    }
  }
  return true;
}

static TspValue tsp_text_encoding_decode(uint32_t argc, TspValue *args) {
  if (argc == 0) {
    tsp_trap("TextEncoding.decode expects a byte array");
  }
  uint8_t *bytes = NULL;
  size_t length = 0;
  tsp_encoding_bytes(args[0], &bytes, &length);
  if (!tsp_utf8_valid(bytes, length)) {
    free(bytes);
    return tsp_promise_rejected(
        tsp_std_error_new("Error", "TextEncoding.decode: invalid UTF-8"));
  }
  TspValue roots[3] = {tsp_undefined(), tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 3);
  roots[0] = tsp_str_from_literal((const char *)bytes, length);
  roots[1] = tsp_promise_resolved(roots[0]);
  tsp_gc_pop_roots(&frame);
  free(bytes);
  return roots[1];
}

TspValue tsp_encoding_builtin(const char *name, uint32_t argc, TspValue *args) {
  if (strcmp(name, "Base64.encode") == 0) {
    return tsp_base64_encode(argc, args);
  }
  if (strcmp(name, "Base64.decode") == 0) {
    return tsp_base64_decode_call(argc, args);
  }
  if (strcmp(name, "TextEncoding.encode") == 0) {
    return tsp_text_encoding_encode(argc, args);
  }
  if (strcmp(name, "TextEncoding.decode") == 0) {
    return tsp_text_encoding_decode(argc, args);
  }
  tsp_trapf("unknown encoding builtin: %s", name);
}
