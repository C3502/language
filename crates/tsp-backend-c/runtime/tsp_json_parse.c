/*
 * JSON parse bridge: rebuilds a `JsonValue` tree from the flat token stream
 * produced by `tsp-runtime`'s `core::json` parser.
 */

#include "tsp_runtime.h"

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

typedef struct {
  uint8_t kind;
  uint32_t remaining;
  TspValue container;
  TspValue key;
  bool have_key;
} TspJsonBuildFrame;

static TspValue tsp_json_build_value(TspJsonReader *reader) {
  enum { MAX_DEPTH = 1024 };
  size_t stack_bytes = tsp_size_mul(sizeof(TspJsonBuildFrame), MAX_DEPTH);
  TspJsonBuildFrame *stack = (TspJsonBuildFrame *)tsp_buf_alloc_atomic(
      stack_bytes);
  // A value at depth MAX_DEPTH can still be attached to its parent.  The
  // object branch uses both slots for that depth, so indices 0..=2049 are
  // reachable when MAX_DEPTH is 1024.
  size_t root_count = tsp_size_mul(MAX_DEPTH + 1u, 2u);
  size_t roots_bytes = tsp_size_mul(root_count, sizeof(TspValue));
  TspValue *roots = (TspValue *)tsp_buf_calloc_ptrs(root_count,
                                                   sizeof(TspValue));
  TspRootFrame root_frame;
  tsp_gc_push_roots(&root_frame, roots, root_count);
  size_t depth = 0;
  TspValue current = tsp_undefined();
  bool have_current = false;
  for (;;) {
    if (!have_current && depth > 0 && stack[depth - 1u].remaining == 0u &&
        !stack[depth - 1u].have_key) {
      uint8_t end_token = tsp_json_reader_byte(reader);
      uint8_t expected = stack[depth - 1u].kind == TSP_JSON_TOKEN_ARRAY_START
                             ? TSP_JSON_TOKEN_ARRAY_END
                             : TSP_JSON_TOKEN_OBJECT_END;
      if (end_token != expected) tsp_trap("corrupt JSON token stream");
      current = tsp_enum_new(
          &tsp_std_json_value_meta,
          stack[depth - 1u].kind == TSP_JSON_TOKEN_ARRAY_START
              ? TSP_JSON_VARIANT_ARRAY
              : TSP_JSON_VARIANT_OBJECT,
          1u, &stack[depth - 1u].container);
      depth--;
      have_current = true;
      continue;
    }
    if (!have_current && depth > 0 &&
        stack[depth - 1u].kind == TSP_JSON_TOKEN_OBJECT_START &&
        !stack[depth - 1u].have_key) {
      if (tsp_json_reader_byte(reader) != TSP_JSON_TOKEN_STRING) {
        tsp_trap("corrupt JSON token stream");
      }
      stack[depth - 1u].key = tsp_json_read_string(reader);
      roots[(depth - 1u) * 2u + 1u] = stack[depth - 1u].key;
      stack[depth - 1u].have_key = true;
      continue;
    }
    if (!have_current) {
      uint8_t token = tsp_json_reader_byte(reader);
      switch (token) {
        case TSP_JSON_TOKEN_NULL:
          current = tsp_enum_new(&tsp_std_json_value_meta, TSP_JSON_VARIANT_NULL,
                                 0u, NULL);
          have_current = true;
          break;
        case TSP_JSON_TOKEN_FALSE:
          current = tsp_json_wrap(TSP_JSON_VARIANT_BOOLEAN, tsp_bool(false));
          have_current = true;
          break;
        case TSP_JSON_TOKEN_TRUE:
          current = tsp_json_wrap(TSP_JSON_VARIANT_BOOLEAN, tsp_bool(true));
          have_current = true;
          break;
        case TSP_JSON_TOKEN_NUMBER:
          current = tsp_json_wrap(TSP_JSON_VARIANT_NUMBER,
                                  tsp_float(tsp_json_reader_f64(reader)));
          have_current = true;
          break;
        case TSP_JSON_TOKEN_STRING:
          current = tsp_json_wrap(TSP_JSON_VARIANT_STRING,
                                  tsp_json_read_string(reader));
          have_current = true;
          break;
        case TSP_JSON_TOKEN_ARRAY_START:
        case TSP_JSON_TOKEN_OBJECT_START: {
          if (depth >= MAX_DEPTH) tsp_trap("JSON nesting is too deep");
          uint32_t count = tsp_json_reader_u32(reader);
          TspValue container = token == TSP_JSON_TOKEN_ARRAY_START
                                   ? tsp_array_new(0u, NULL)
                                   : tsp_map_new(0u, NULL);
          stack[depth].kind = token;
          stack[depth].remaining = count;
          stack[depth].container = container;
          stack[depth].key = tsp_undefined();
          stack[depth].have_key = false;
          roots[depth * 2u] = container;
          depth++;
          break;
        }
        default:
          tsp_trap("corrupt JSON token stream");
      }
    }
    if (!have_current) continue;
    if (depth == 0) {
      TspValue result = current;
      tsp_gc_pop_roots(&root_frame);
      tsp_buf_free_atomic_accounted(stack, stack_bytes);
      tsp_buf_free_ptrs_accounted(roots, roots_bytes);
      return result;
    }
    TspJsonBuildFrame *parent = &stack[depth - 1u];
    roots[depth * 2u] = current;
    if (parent->kind == TSP_JSON_TOKEN_ARRAY_START) {
      tsp_array_push(parent->container, current);
      if (parent->remaining == 0) tsp_trap("corrupt JSON token stream");
      parent->remaining--;
      have_current = false;
    } else {
      if (!parent->have_key) {
        if (!tsp_is_obj_kind(current, TSP_OBJ_ENUM)) tsp_trap("corrupt JSON token stream");
        parent->key = current;
        parent->have_key = true;
        have_current = false;
      } else {
        TspValue entry[2] = {parent->key, current};
        roots[depth * 2u + 1u] = current;
        (void)tsp_call_collection_method(parent->container, "set", 2u, entry);
        if (parent->remaining == 0) tsp_trap("corrupt JSON token stream");
        parent->remaining--;
        parent->have_key = false;
        have_current = false;
      }
    }
    while (depth > 0 && stack[depth - 1u].remaining == 0u &&
           !stack[depth - 1u].have_key) {
      uint8_t end_token = tsp_json_reader_byte(reader);
      uint8_t expected = stack[depth - 1u].kind == TSP_JSON_TOKEN_ARRAY_START
                             ? TSP_JSON_TOKEN_ARRAY_END
                             : TSP_JSON_TOKEN_OBJECT_END;
      if (end_token != expected) tsp_trap("corrupt JSON token stream");
      TspValue wrapped = tsp_enum_new(
          &tsp_std_json_value_meta,
          stack[depth - 1u].kind == TSP_JSON_TOKEN_ARRAY_START
              ? TSP_JSON_VARIANT_ARRAY
              : TSP_JSON_VARIANT_OBJECT,
          1u, &stack[depth - 1u].container);
      depth--;
      current = wrapped;
      have_current = true;
      if (depth == 0) break;
      roots[depth * 2u] = current;
      TspJsonBuildFrame *next = &stack[depth - 1u];
      if (next->kind == TSP_JSON_TOKEN_ARRAY_START) {
        tsp_array_push(next->container, current);
        if (next->remaining == 0) tsp_trap("corrupt JSON token stream");
        next->remaining--;
        have_current = false;
      } else if (!next->have_key) {
        next->key = current;
        next->have_key = true;
        have_current = false;
      } else {
        TspValue entry[2] = {next->key, current};
        (void)tsp_call_collection_method(next->container, "set", 2u, entry);
        if (next->remaining == 0) tsp_trap("corrupt JSON token stream");
        next->remaining--;
        next->have_key = false;
        have_current = false;
      }
    }
  }
}

TspValue tsp_json_parse(uint32_t argc, TspValue *args) {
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

