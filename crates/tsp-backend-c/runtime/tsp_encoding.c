/*
 * `std/encoding` Base64 and UTF-8 TextEncoding runtime support.
 *
 * The codecs live in the Rust `tsp-runtime` static library.  This module
 * adapts TSP arrays/strings and Promise-based error handling to that ABI.
 */

#include "tsp_runtime.h"

static const char *const tsp_base64_alphabet_variants[] = {"Standard",
                                                           "UrlSafe"};
static const char *const tsp_text_encoding_variants[] = {"Utf8"};

const TspEnumMeta tsp_std_base64_alphabet_meta = {
    .name = "Alphabet",
    .type_id = 0xFFFFFFA0u,
    .variant_names = tsp_base64_alphabet_variants,
    .variant_count = 2u,
};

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

static uint8_t *tsp_encoding_bytes(TspValue value, size_t *out_length) {
  TspValue items = tsp_iterable_to_array(value);
  TspArray *array = (TspArray *)items.as.obj;
  uint8_t *bytes = (uint8_t *)tsp_buf_alloc_atomic(array->length == 0 ? 1u : array->length);
  if (bytes == NULL) {
    tsp_trap("out of memory");
  }
  for (uint32_t i = 0; i < array->length; i++) {
    if (array->items[i].tag != TSP_VAL_INT) {
      tsp_buf_free_atomic_accounted(bytes,
                                    array->length == 0 ? 1u : array->length);
      tsp_trap("byte array elements must be Int");
    }
    bytes[i] = (uint8_t)((uint64_t)array->items[i].as.i & 0xFFu);
  }
  *out_length = array->length;
  return bytes;
}

static TspValue tsp_encoding_byte_array(const uint8_t *bytes, size_t count) {
  TspArray *array = (TspArray *)tsp_alloc(sizeof(TspArray));
  array->header.kind = TSP_OBJ_ARRAY;
  array->header.type_id = 0;
  if (count > UINT32_MAX) tsp_trap("byte array is too large");
  array->length = (uint32_t)count;
  array->capacity = array->length;
  array->items = NULL;
  if (count > 0) {
    array->items = (TspValue *)tsp_buf_alloc_ptrs(
        tsp_size_mul(sizeof(TspValue), count));
    if (array->items == NULL) {
      tsp_trap("out of memory");
    }
    for (size_t i = 0; i < count; i++) {
      array->items[i] = tsp_int((int64_t)bytes[i]);
    }
  }
  return tsp_obj(&array->header);
}

static TspValue tsp_encoding_resolved_bytes(TspRtBytes bytes) {
  TspValue roots[3] = {tsp_undefined(), tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 3);
  roots[0] = tsp_encoding_byte_array(bytes.data, bytes.len);
  tsp_rt_free_bytes(bytes.data, bytes.len);
  roots[1] = tsp_promise_resolved(roots[0]);
  tsp_gc_pop_roots(&frame);
  return roots[1];
}

static TspValue tsp_base64_encode(uint32_t argc, TspValue *args) {
  if (argc == 0) {
    tsp_trap("Base64.encode expects a byte array");
  }
  size_t length = 0;
  uint8_t *bytes = tsp_encoding_bytes(args[0], &length);
  uint32_t alphabet = argc > 1 ? tsp_encoding_alphabet(args[1]) : 0u;
  TspRtBytes encoded = {0};
  TspRtStatus status = tsp_rt_encoding_base64_encode(bytes, length, alphabet,
                                                     &encoded);
  tsp_buf_free_atomic_accounted(bytes, length == 0 ? 1u : length);
  return tsp_rt_string_result(status, encoded, "Base64.encode");
}

static TspValue tsp_base64_decode_call(uint32_t argc, TspValue *args) {
  if (argc == 0 || !tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
    tsp_trap("Base64.decode expects a String");
  }
  TspString *string = (TspString *)args[0].as.obj;
  uint32_t alphabet = argc > 1 ? tsp_encoding_alphabet(args[1]) : 0u;
  TspRtBytes decoded = {0};
  TspRtStatus status = tsp_rt_encoding_base64_decode(
      (const uint8_t *)string->bytes, string->byte_len, alphabet, &decoded);
  if (status == TSP_RT_INVALID_BASE64) {
    return tsp_promise_rejected(
        tsp_std_error_new("Error", "Base64.decode: invalid base64 text"));
  }
  if (status != TSP_RT_OK) {
    tsp_trapf("Base64.decode failed with status %d", (int)status);
  }
  return tsp_encoding_resolved_bytes(decoded);
}

static TspValue tsp_text_encoding_encode(uint32_t argc, TspValue *args) {
  if (argc == 0 || !tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
    tsp_trap("TextEncoding.encode expects a String");
  }
  TspString *string = (TspString *)args[0].as.obj;
  TspRtBytes encoded = {0};
  TspRtStatus status = tsp_rt_encoding_utf8_encode(
      (const uint8_t *)string->bytes, string->byte_len, &encoded);
  if (status != TSP_RT_OK) {
    tsp_trapf("TextEncoding.encode failed with status %d", (int)status);
  }
  TspValue roots[2] = {tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  roots[0] = tsp_encoding_byte_array(encoded.data, encoded.len);
  tsp_rt_free_bytes(encoded.data, encoded.len);
  tsp_gc_pop_roots(&frame);
  return roots[0];
}

static TspValue tsp_text_encoding_decode(uint32_t argc, TspValue *args) {
  if (argc == 0) {
    tsp_trap("TextEncoding.decode expects a byte array");
  }
  size_t length = 0;
  uint8_t *bytes = tsp_encoding_bytes(args[0], &length);
  TspRtBytes decoded = {0};
  TspRtStatus status =
      tsp_rt_encoding_utf8_decode(bytes, length, &decoded);
  tsp_buf_free_atomic_accounted(bytes, length == 0 ? 1u : length);
  if (status == TSP_RT_INVALID_UTF8) {
    return tsp_promise_rejected(
        tsp_std_error_new("Error", "TextEncoding.decode: invalid UTF-8"));
  }
  if (status != TSP_RT_OK) {
    tsp_trapf("TextEncoding.decode failed with status %d", (int)status);
  }
  TspValue roots[2] = {tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  roots[0] = tsp_rt_string_result(TSP_RT_OK, decoded, "TextEncoding.decode");
  roots[1] = tsp_promise_resolved(roots[0]);
  tsp_gc_pop_roots(&frame);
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
