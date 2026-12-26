/*
 * JSON parse bridge: rebuilds a `JsonValue` tree from the flat token stream
 * produced by `tsp-runtime`'s `core::json` parser.  Concatenated after
 * `tsp_json.c` in the runtime translation unit and shares its token tags and
 * `tsp_std_json_value_meta`.
 */

// ---------------------------------------------------------------------
// Parse: rebuild a JsonValue tree from the Rust-produced token stream
// ---------------------------------------------------------------------

typedef struct {
  const uint8_t *data;
  size_t length;
  size_t position;
} TspJsonReader;

static uint8_t tsp_json_reader_byte(TspJsonReader *reader) {
  if (reader->position >= reader->length) {
    tsp_trap("corrupt JSON token stream");
  }
  return reader->data[reader->position++];
}

static uint32_t tsp_json_reader_u32(TspJsonReader *reader) {
  if (reader->length - reader->position < 4u) {
    tsp_trap("corrupt JSON token stream");
  }
  const uint8_t *bytes = reader->data + reader->position;
  reader->position += 4u;
  return (uint32_t)bytes[0] | ((uint32_t)bytes[1] << 8) |
         ((uint32_t)bytes[2] << 16) | ((uint32_t)bytes[3] << 24);
}

static double tsp_json_reader_f64(TspJsonReader *reader) {
  if (reader->length - reader->position < 8u) {
    tsp_trap("corrupt JSON token stream");
  }
  uint64_t bits = 0;
  for (int shift = 0; shift < 64; shift += 8) {
    bits |= (uint64_t)reader->data[reader->position++] << shift;
  }
  double value = 0.0;
  memcpy(&value, &bits, sizeof value);
  return value;
}

static TspValue tsp_json_read_string(TspJsonReader *reader) {
  uint32_t length = tsp_json_reader_u32(reader);
  if (reader->length - reader->position < length) {
    tsp_trap("corrupt JSON token stream");
  }
  const char *bytes = (const char *)reader->data + reader->position;
  reader->position += length;
  return tsp_str_from_literal(bytes, length);
}

static TspValue tsp_json_build_value(TspJsonReader *reader) {
  switch (tsp_json_reader_byte(reader)) {
    case TSP_JSON_TOKEN_NULL:
      return tsp_enum_new(&tsp_std_json_value_meta, TSP_JSON_VARIANT_NULL, 0u,
                          NULL);
    case TSP_JSON_TOKEN_FALSE:
      return tsp_json_wrap(TSP_JSON_VARIANT_BOOLEAN, tsp_bool(false));
    case TSP_JSON_TOKEN_TRUE:
      return tsp_json_wrap(TSP_JSON_VARIANT_BOOLEAN, tsp_bool(true));
    case TSP_JSON_TOKEN_NUMBER:
      return tsp_json_wrap(TSP_JSON_VARIANT_NUMBER,
                           tsp_float(tsp_json_reader_f64(reader)));
    case TSP_JSON_TOKEN_STRING:
      return tsp_json_wrap(TSP_JSON_VARIANT_STRING,
                           tsp_json_read_string(reader));
    case TSP_JSON_TOKEN_ARRAY_START: {
      uint32_t count = tsp_json_reader_u32(reader);
      TspValue roots[3] = {tsp_undefined(), tsp_undefined(), tsp_undefined()};
      TspRootFrame frame;
      tsp_gc_push_roots(&frame, roots, 3);
      roots[0] = tsp_array_new(0u, NULL);
      for (uint32_t i = 0; i < count; i++) {
        roots[1] = tsp_json_build_value(reader);
        tsp_array_push(roots[0], roots[1]);
      }
      if (tsp_json_reader_byte(reader) != TSP_JSON_TOKEN_ARRAY_END) {
        tsp_trap("corrupt JSON token stream");
      }
      roots[2] = tsp_enum_new(&tsp_std_json_value_meta,
                              TSP_JSON_VARIANT_ARRAY, 1u, &roots[0]);
      TspValue result = roots[2];
      tsp_gc_pop_roots(&frame);
      return result;
    }
    case TSP_JSON_TOKEN_OBJECT_START: {
      uint32_t count = tsp_json_reader_u32(reader);
      TspValue roots[4] = {tsp_undefined(), tsp_undefined(), tsp_undefined(),
                           tsp_undefined()};
      TspRootFrame frame;
      tsp_gc_push_roots(&frame, roots, 4);
      roots[0] = tsp_map_new(0u, NULL);
      for (uint32_t i = 0; i < count; i++) {
        if (tsp_json_reader_byte(reader) != TSP_JSON_TOKEN_STRING) {
          tsp_trap("corrupt JSON token stream");
        }
        roots[1] = tsp_json_read_string(reader);
        roots[2] = tsp_json_build_value(reader);
        TspValue entry[2] = {roots[1], roots[2]};
        roots[3] = tsp_call_collection_method(roots[0], "set", 2u, entry);
      }
      if (tsp_json_reader_byte(reader) != TSP_JSON_TOKEN_OBJECT_END) {
        tsp_trap("corrupt JSON token stream");
      }
      roots[3] = tsp_enum_new(&tsp_std_json_value_meta,
                              TSP_JSON_VARIANT_OBJECT, 1u, &roots[0]);
      TspValue result = roots[3];
      tsp_gc_pop_roots(&frame);
      return result;
    }
    default:
      tsp_trap("corrupt JSON token stream");
      return tsp_undefined();
  }
}

static TspValue tsp_json_parse(uint32_t argc, TspValue *args) {
  TspValue text = argc > 0 ? args[0] : tsp_undefined();
  if (!tsp_is_obj_kind(text, TSP_OBJ_STRING)) {
    return tsp_promise_rejected(
        tsp_std_error_new("Error", "Json.parse expects a String"));
  }
  TspString *string = (TspString *)text.as.obj;
  TspRtJsonOutcome outcome;
  memset(&outcome, 0, sizeof outcome);
  TspRtStatus status = tsp_rt_json_parse(
      (const uint8_t *)string->bytes, string->byte_len, &outcome);
  TspValue roots[2] = {text, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  TspValue result;
  if (status != TSP_RT_OK) {
    char message[160];
    if (outcome.error != NULL) {
      snprintf(message, sizeof message,
               "Json.parse failed: %.*s at position %zu", (int)outcome.error_len,
               (const char *)outcome.error, outcome.error_position);
    } else {
      snprintf(message, sizeof message, "Json.parse failed: invalid JSON");
    }
    result = tsp_promise_rejected(tsp_std_error_new("Error", message));
  } else {
    TspJsonReader reader = {outcome.bytes.data, outcome.bytes.len, 0};
    roots[1] = tsp_json_build_value(&reader);
    if (reader.position != reader.length) {
      tsp_trap("corrupt JSON token stream");
    }
    result = tsp_promise_resolved(roots[1]);
  }
  tsp_rt_free_bytes(outcome.bytes.data, outcome.bytes.len);
  tsp_gc_pop_roots(&frame);
  return result;
}

