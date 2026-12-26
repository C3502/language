/*
 * JSON standard library: the tagged `JsonValue` enum metadata plus
 * `Json.parse` / `Json.stringify` promised implementations.
 *
 * Grammar validation, string escaping, and ECMAScript number formatting all
 * live in the Rust `tsp-runtime` crate (`core::json`).  This file only
 * converts between `JsonValue` trees and the flat token stream that crate
 * consumes and produces:
 *
 *   null/false/true: one tag byte
 *   number:          tag + little-endian IEEE-754 double (8 bytes)
 *   string:          tag + little-endian u32 byte length + WTF-8 bytes
 *   array:           start tag + u32 length ... end tag
 *   object:          start tag + u32 count, then (key string, value) ... end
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

// ---------------------------------------------------------------------
// Growable token buffer
// ---------------------------------------------------------------------

typedef struct {
  uint8_t *data;
  size_t length;
  size_t capacity;
} TspJsonTokens;

static void tsp_json_tokens_reserve(TspJsonTokens *tokens, size_t extra) {
  size_t needed = tsp_size_add(tokens->length, extra);
  if (needed <= tokens->capacity) {
    return;
  }
  size_t next = tokens->capacity == 0 ? 64u : tokens->capacity;
  while (next < needed) {
    if (next > SIZE_MAX / 2u) {
      tsp_trap("JSON output is too large");
    }
    next *= 2u;
  }
  uint8_t *grown = (uint8_t *)tsp_buf_realloc_atomic_accounted(
      tokens->data, tokens->capacity, next);
  if (grown == NULL) {
    tsp_trap("out of memory");
  }
  tokens->data = grown;
  tokens->capacity = next;
}

static void tsp_json_tokens_append(TspJsonTokens *tokens, const void *data,
                                   size_t length) {
  if (length == 0) {
    return;
  }
  tsp_json_tokens_reserve(tokens, length);
  memcpy(tokens->data + tokens->length, data, length);
  tokens->length += length;
}

static void tsp_json_tokens_byte(TspJsonTokens *tokens, uint8_t value) {
  tsp_json_tokens_append(tokens, &value, 1u);
}

static void tsp_json_tokens_u32(TspJsonTokens *tokens, uint32_t value) {
  uint8_t bytes[4] = {(uint8_t)value, (uint8_t)(value >> 8),
                      (uint8_t)(value >> 16), (uint8_t)(value >> 24)};
  tsp_json_tokens_append(tokens, bytes, sizeof bytes);
}

static void tsp_json_tokens_f64(TspJsonTokens *tokens, double value) {
  uint64_t bits = 0;
  memcpy(&bits, &value, sizeof bits);
  for (int shift = 0; shift < 64; shift += 8) {
    uint8_t byte = (uint8_t)(bits >> shift);
    tsp_json_tokens_append(tokens, &byte, 1u);
  }
}

static void tsp_json_tokens_string(TspJsonTokens *tokens, TspString *string) {
  if (string->byte_len > UINT32_MAX) {
    tsp_trap("JSON string is too large");
  }
  tsp_json_tokens_byte(tokens, TSP_JSON_TOKEN_STRING);
  tsp_json_tokens_u32(tokens, (uint32_t)string->byte_len);
  tsp_json_tokens_append(tokens, string->bytes, string->byte_len);
}

// ---------------------------------------------------------------------
// Stringify: flatten a JsonValue tree into the token stream
// ---------------------------------------------------------------------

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
    size_t next = stack->capacity == 0 ? 16u
                                       : tsp_size_mul(stack->capacity, 2u);
    TspHeader **grown = (TspHeader **)tsp_buf_realloc_atomic_accounted(
        stack->items,
        tsp_size_mul(stack->capacity, sizeof(TspHeader *)),
        tsp_size_mul(next, sizeof(TspHeader *)));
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
  TspJsonTokens tokens;
  TspJsonCycleStack cycles;
  const char *error;
} TspJsonFlattener;

static TspValue tsp_json_payload(TspEnum *enumeration) {
  return enumeration->payload_count < 1u ? tsp_undefined()
                                         : enumeration->payload[0];
}

typedef struct {
  TspValue value;
  uint8_t phase;
  uint32_t index;
  uint32_t live;
  TspHeader *cycle_header;
} TspJsonTask;

static void tsp_json_flatten_value(TspJsonFlattener *flattener,
                                   TspValue value) {
  size_t capacity = 64u;
  size_t length = 0;
  TspJsonTask *tasks = (TspJsonTask *)tsp_buf_alloc_atomic(
      tsp_size_mul(capacity, sizeof(TspJsonTask)));
  tasks[length++] = (TspJsonTask){value, 0u, 0u, 0u, NULL};
  while (length > 0 && flattener->error == NULL) {
    TspJsonTask *task = &tasks[length - 1u];
    if (task->phase == 0u) {
      if (!tsp_is_obj_kind(task->value, TSP_OBJ_ENUM)) {
        flattener->error = "Json.stringify: value is not a JsonValue";
        break;
      }
      TspEnum *enumeration = (TspEnum *)task->value.as.obj;
      if (enumeration->meta != &tsp_std_json_value_meta) {
        flattener->error = "Json.stringify: value is not a JsonValue";
        break;
      }
      switch (enumeration->variant) {
        case TSP_JSON_VARIANT_NULL:
          tsp_json_tokens_byte(&flattener->tokens, TSP_JSON_TOKEN_NULL);
          length--;
          continue;
        case TSP_JSON_VARIANT_BOOLEAN: {
          TspValue payload = tsp_json_payload(enumeration);
          if (payload.tag != TSP_VAL_BOOL) {
            flattener->error = "JsonValue.Boolean expects a Boolean payload";
            break;
          }
          tsp_json_tokens_byte(&flattener->tokens,
                               payload.as.b ? TSP_JSON_TOKEN_TRUE
                                            : TSP_JSON_TOKEN_FALSE);
          length--;
          continue;
        }
        case TSP_JSON_VARIANT_NUMBER: {
          TspValue payload = tsp_json_payload(enumeration);
          double number = payload.tag == TSP_VAL_FLOAT
                              ? payload.as.f
                              : payload.tag == TSP_VAL_INT ? (double)payload.as.i
                                                            : NAN;
          if (!isfinite(number)) {
            flattener->error = "Json.stringify: non-finite number";
            break;
          }
          tsp_json_tokens_byte(&flattener->tokens, TSP_JSON_TOKEN_NUMBER);
          tsp_json_tokens_f64(&flattener->tokens, number);
          length--;
          continue;
        }
        case TSP_JSON_VARIANT_STRING: {
          TspValue payload = tsp_json_payload(enumeration);
          if (!tsp_is_obj_kind(payload, TSP_OBJ_STRING)) {
            flattener->error = "JsonValue.String expects a String payload";
            break;
          }
          tsp_json_tokens_string(&flattener->tokens, (TspString *)payload.as.obj);
          length--;
          continue;
        }
        case TSP_JSON_VARIANT_ARRAY:
        case TSP_JSON_VARIANT_OBJECT: {
          TspValue payload = tsp_json_payload(enumeration);
          bool is_array = enumeration->variant == TSP_JSON_VARIANT_ARRAY;
          if (is_array && !tsp_is_obj_kind(payload, TSP_OBJ_ARRAY)) {
            flattener->error = "JsonValue.Array expects an Array payload";
            break;
          }
          if (!is_array && !tsp_is_obj_kind(payload, TSP_OBJ_MAP)) {
            flattener->error = "JsonValue.Object expects a Map payload";
            break;
          }
          if (!tsp_json_cycle_push(&flattener->cycles, task->value.as.obj)) {
            flattener->error = "Json.stringify: cyclic structure";
            break;
          }
          task->cycle_header = task->value.as.obj;
          task->phase = is_array ? 1u : 2u;
          if (is_array) {
            TspArray *array = (TspArray *)payload.as.obj;
            task->live = array->length;
            tsp_json_tokens_byte(&flattener->tokens, TSP_JSON_TOKEN_ARRAY_START);
            tsp_json_tokens_u32(&flattener->tokens, array->length);
          } else {
            TspMap *map = (TspMap *)payload.as.obj;
            task->live = 0;
            for (uint32_t i = 0; i < map->count; i++) {
              if (map->entries[i].alive) task->live++;
            }
            tsp_json_tokens_byte(&flattener->tokens, TSP_JSON_TOKEN_OBJECT_START);
            tsp_json_tokens_u32(&flattener->tokens, task->live);
          }
          continue;
        }
        default:
          flattener->error = "Json.stringify: value is not a JsonValue";
          break;
      }
      continue;
    }
    TspEnum *enumeration = (TspEnum *)task->value.as.obj;
    TspValue payload = tsp_json_payload(enumeration);
    if (task->phase == 1u) {
      TspArray *array = (TspArray *)payload.as.obj;
      if (task->index >= array->length) {
        tsp_json_tokens_byte(&flattener->tokens, TSP_JSON_TOKEN_ARRAY_END);
        flattener->cycles.length--;
        length--;
        continue;
      }
      TspValue child = array->items[task->index++];
      if (length == capacity) {
        size_t old_capacity = capacity;
        capacity = tsp_size_mul(capacity, 2u);
        tasks = (TspJsonTask *)tsp_buf_realloc_atomic_accounted(
            tasks, tsp_size_mul(old_capacity, sizeof(TspJsonTask)),
            tsp_size_mul(capacity, sizeof(TspJsonTask)));
      }
      tasks[length++] = (TspJsonTask){child, 0u, 0u, 0u, NULL};
      continue;
    }
    TspMap *map = (TspMap *)payload.as.obj;
    while (task->index < map->count && !map->entries[task->index].alive) task->index++;
    if (task->index >= map->count) {
      tsp_json_tokens_byte(&flattener->tokens, TSP_JSON_TOKEN_OBJECT_END);
      flattener->cycles.length--;
      length--;
      continue;
    }
    TspMapEntry *entry = &map->entries[task->index++];
    if (!tsp_is_obj_kind(entry->key, TSP_OBJ_STRING)) {
      flattener->error = "JsonValue.Object keys must be Strings";
      break;
    }
    tsp_json_tokens_string(&flattener->tokens, (TspString *)entry->key.as.obj);
    if (length == capacity) {
      size_t old_capacity = capacity;
      capacity = tsp_size_mul(capacity, 2u);
      tasks = (TspJsonTask *)tsp_buf_realloc_atomic_accounted(
          tasks, tsp_size_mul(old_capacity, sizeof(TspJsonTask)),
          tsp_size_mul(capacity, sizeof(TspJsonTask)));
    }
    tasks[length++] = (TspJsonTask){entry->value, 0u, 0u, 0u, NULL};
  }
  tsp_buf_free_atomic_accounted(
      tasks, tsp_size_mul(capacity, sizeof(TspJsonTask)));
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

  TspJsonFlattener flattener;
  memset(&flattener, 0, sizeof flattener);
  TspValue roots[2] = {value, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  tsp_json_flatten_value(&flattener, roots[0]);
  TspValue result;
  if (flattener.error != NULL) {
    result = tsp_promise_rejected(tsp_std_error_new("Error", flattener.error));
  } else {
    TspRtJsonOutcome outcome;
    memset(&outcome, 0, sizeof outcome);
    TspRtStatus status = tsp_rt_json_stringify(
        flattener.tokens.data, flattener.tokens.length, (uint32_t)indent_value,
        &outcome);
    if (status == TSP_RT_OK) {
      roots[1] = tsp_str_from_literal((const char *)outcome.bytes.data,
                                      outcome.bytes.len);
      result = tsp_promise_resolved(roots[1]);
    } else if (outcome.error != NULL) {
      char message[160];
      snprintf(message, sizeof message, "%.*s", (int)outcome.error_len,
               (const char *)outcome.error);
      result = tsp_promise_rejected(tsp_std_error_new("Error", message));
    } else {
      result = tsp_promise_rejected(
          tsp_std_error_new("Error", "Json.stringify failed"));
    }
    tsp_rt_free_bytes(outcome.bytes.data, outcome.bytes.len);
  }
  tsp_buf_free_atomic_accounted(flattener.tokens.data,
                                flattener.tokens.capacity);
  tsp_buf_free_atomic_accounted(
      flattener.cycles.items,
      tsp_size_mul(flattener.cycles.capacity, sizeof(TspHeader *)));
  tsp_gc_pop_roots(&frame);
  return result;
}


TspValue tsp_json_wrap(uint32_t variant, TspValue payload) {
  TspValue roots[2] = {payload, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  roots[1] = tsp_enum_new(&tsp_std_json_value_meta, variant, 1u, &roots[0]);
  tsp_gc_pop_roots(&frame);
  return roots[1];
}


// ---------------------------------------------------------------------
// JsonValue constructors used when a variant is invoked as a builtin
// ---------------------------------------------------------------------

static TspValue tsp_json_value_construct(const char *variant, uint32_t argc,
                                         TspValue *args) {
  TspValue arg = argc > 0 ? args[0] : tsp_undefined();
  if (strcmp(variant, "Null") == 0) {
    return tsp_enum_new(&tsp_std_json_value_meta, TSP_JSON_VARIANT_NULL, 0u,
                        NULL);
  }
  if (strcmp(variant, "Boolean") == 0) {
    return tsp_json_wrap(TSP_JSON_VARIANT_BOOLEAN, tsp_bool(tsp_truthy(arg)));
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
    return tsp_json_wrap(TSP_JSON_VARIANT_NUMBER, tsp_float(number));
  }
  if (strcmp(variant, "String") == 0) {
    TspValue roots[2] = {arg, tsp_undefined()};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 2);
    roots[1] = tsp_to_string(roots[0]);
    TspValue result = tsp_json_wrap(TSP_JSON_VARIANT_STRING, roots[1]);
    tsp_gc_pop_roots(&frame);
    return result;
  }
  if (strcmp(variant, "Array") == 0) {
    if (!tsp_is_obj_kind(arg, TSP_OBJ_ARRAY)) {
      tsp_trap("JsonValue.Array expects an Array payload");
    }
    return tsp_json_wrap(TSP_JSON_VARIANT_ARRAY, arg);
  }
  if (strcmp(variant, "Object") == 0) {
    if (!tsp_is_obj_kind(arg, TSP_OBJ_MAP)) {
      tsp_trap("JsonValue.Object expects a Map payload");
    }
    return tsp_json_wrap(TSP_JSON_VARIANT_OBJECT, arg);
  }
  tsp_trap("unknown JsonValue variant");
  return tsp_undefined();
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
  tsp_trapf("unknown standard library builtin: %s", name);
  return tsp_undefined();
}
