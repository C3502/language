/* Array and tuple runtime module. */
/*
 * Collections runtime: dynamic arrays, tuples, iterators, Map, and Set.
 *
 * All owned storage uses malloc/free and is scanned by the collector through
 * the object kinds declared in tsp_runtime.h.  Methods follow JavaScript
 * value semantics, including SameValueZero for Map/Set keys and includes().
 */

#include "tsp_runtime.h"

static TspValue tsp_col_undefined(void) { return tsp_undefined(); }

bool tsp_col_same_value_zero(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_FLOAT && b.tag == TSP_VAL_FLOAT &&
      isnan(a.as.f) && isnan(b.as.f)) {
    return true;
  }
  return tsp_eq(a, b);
}

TspValue tsp_col_array_capacity(uint32_t count) {
  TspArray *array = (TspArray *)tsp_alloc(sizeof(TspArray));
  array->header.kind = TSP_OBJ_ARRAY;
  array->header.type_id = 0;
  array->length = count;
  array->capacity = count;
  array->items = NULL;
  if (count > 0) {
    array->items = (TspValue *)tsp_buf_alloc_ptrs(tsp_size_mul(sizeof(TspValue), (size_t)(count)));
    if (array->items == NULL) {
      tsp_trap("out of memory");
    }
    for (uint32_t i = 0; i < count; i++) {
      array->items[i] = tsp_col_undefined();
    }
  }
  return tsp_obj(&array->header);
}

TspValue tsp_array_new(uint32_t count, TspValue *items) {
  TspValue result = tsp_col_array_capacity(count);
  TspArray *array = (TspArray *)result.as.obj;
  if (count > 0) {
    memcpy(array->items, items, tsp_size_mul(sizeof(TspValue), (size_t)(count)));
  }
  return result;
}

TspValue tsp_tuple_new(uint32_t count, TspValue *items, bool is_readonly) {
  TspTuple *tuple = (TspTuple *)tsp_alloc(sizeof(TspTuple));
  tuple->header.kind = TSP_OBJ_TUPLE;
  tuple->header.type_id = 0;
  tuple->length = count;
  tuple->is_readonly = is_readonly;
  tuple->items = NULL;
  if (count > 0) {
    tuple->items = (TspValue *)tsp_buf_alloc_ptrs(tsp_size_mul(sizeof(TspValue), (size_t)(count)));
    if (tuple->items == NULL) {
      tsp_trap("out of memory");
    }
    memcpy(tuple->items, items, tsp_size_mul(sizeof(TspValue), (size_t)(count)));
  }
  return tsp_obj(&tuple->header);
}

TspValue *tsp_col_array_items(TspValue object, uint32_t **length_out) {
  if (tsp_is_obj_kind(object, TSP_OBJ_ARRAY)) {
    TspArray *array = (TspArray *)object.as.obj;
    *length_out = &array->length;
    return array->items;
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_TUPLE)) {
    TspTuple *tuple = (TspTuple *)object.as.obj;
    *length_out = &tuple->length;
    return tuple->items;
  }
  return NULL;
}

static void tsp_col_array_reserve(TspValue object, uint32_t needed) {
  TspArray *array = (TspArray *)object.as.obj;
  if (needed > array->capacity) {
    uint32_t next_capacity = array->capacity == 0 ? 4u : array->capacity;
    while (next_capacity < needed) {
      if (next_capacity > UINT32_MAX / 2u) {
        tsp_trap("array capacity overflow");
      }
      next_capacity = (uint32_t)tsp_size_mul(next_capacity, 2u);
    }
    TspValue *next =
        (TspValue *)tsp_buf_realloc_ptrs(array->items, tsp_size_mul(sizeof(TspValue), (size_t)next_capacity));
    if (next == NULL) {
      tsp_trap("out of memory");
    }
    tsp_gc_account_bytes(tsp_size_mul(
        sizeof(TspValue), (size_t)(next_capacity - array->capacity)));
    array->items = next;
    array->capacity = next_capacity;
  }
}

void tsp_array_push(TspValue object, TspValue value) {
  TspArray *array = (TspArray *)object.as.obj;
  if (array->length == UINT32_MAX) {
    tsp_trap("array capacity overflow");
  }
  tsp_col_array_reserve(object, array->length + 1u);
  array->items[array->length++] = value;
}

TspValue tsp_index_get(TspValue object, TspValue index) {
  if (tsp_is_obj_kind(object, TSP_OBJ_STRING)) {
    return tsp_str_index(object, index);
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_ARRAY)) {
    TspArray *array = (TspArray *)object.as.obj;
    if (index.tag != TSP_VAL_INT || index.as.i < 0 ||
        (uint64_t)index.as.i >= array->length) {
      tsp_trap("array index out of bounds");
    }
    return array->items[index.as.i];
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_TUPLE)) {
    TspTuple *tuple = (TspTuple *)object.as.obj;
    if (index.tag != TSP_VAL_INT || index.as.i < 0 ||
        (uint64_t)index.as.i >= tuple->length) {
      tsp_trap("tuple index out of bounds");
    }
    return tuple->items[index.as.i];
  }
  tsp_trap("value is not indexable");
}

void tsp_index_set(TspValue object, TspValue index, TspValue value) {
  if (tsp_is_obj_kind(object, TSP_OBJ_ARRAY)) {
    TspArray *array = (TspArray *)object.as.obj;
    if (index.tag != TSP_VAL_INT || index.as.i < 0 ||
        (uint64_t)index.as.i >= array->length) {
      tsp_trap("array index out of bounds");
    }
    array->items[index.as.i] = value;
    return;
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_TUPLE)) {
    TspTuple *tuple = (TspTuple *)object.as.obj;
    if (tuple->is_readonly) {
      tsp_trap("cannot assign to a readonly tuple");
    }
    if (index.tag != TSP_VAL_INT || index.as.i < 0 ||
        (uint64_t)index.as.i >= tuple->length) {
      tsp_trap("tuple index out of bounds");
    }
    tuple->items[index.as.i] = value;
    return;
  }
  tsp_trap("value is not index-writable");
}

static const char *const tsp_iterator_result_variants[] = {"Yield", "Done"};

const TspEnumMeta tsp_iterator_result_meta = {
    .name = "IteratorResult",
    .type_id = 0xFFFFFFF0u,
    .variant_names = tsp_iterator_result_variants,
    .variant_count = 2u,
};


TspValue tsp_col_array_at(TspValue object, uint32_t argc, TspValue *args) {
  uint32_t *length = NULL;
  TspValue *items = tsp_col_array_items(object, &length);
  int64_t index = 0;
  if (argc > 0 && args[0].tag == TSP_VAL_INT) {
    index = args[0].as.i;
  }
  if (index < 0) {
    index += (int64_t)*length;
  }
  if (index < 0 || (uint64_t)index >= *length) {
    return tsp_undefined();
  }
  return items[index];
}

TspValue tsp_col_array_push(TspValue object, uint32_t argc,
                                   TspValue *args) {
  if (!tsp_is_obj_kind(object, TSP_OBJ_ARRAY)) {
    tsp_trap("cannot push to a tuple");
  }
  TspArray *array = (TspArray *)object.as.obj;
  if (argc > UINT32_MAX - array->length) {
    tsp_trap("array capacity overflow");
  }
  tsp_col_array_reserve(object, array->length + argc);
  for (uint32_t i = 0; i < argc; i++) {
    array->items[array->length + i] = args[i];
  }
  array->length += argc;
  return tsp_int((int64_t)array->length);
}

TspValue tsp_col_array_pop(TspValue object) {
  if (!tsp_is_obj_kind(object, TSP_OBJ_ARRAY)) {
    tsp_trap("cannot pop a tuple");
  }
  TspArray *array = (TspArray *)object.as.obj;
  if (array->length == 0) {
    return tsp_undefined();
  }
  array->length--;
  return array->items[array->length];
}

TspValue tsp_col_array_map(TspValue object, uint32_t argc,
                                  TspValue *args) {
  if (argc == 0) {
    tsp_trap("Array.map expects a callback");
  }
  uint32_t *length = NULL;
  (void)tsp_col_array_items(object, &length);
  uint32_t count = *length;
  TspValue roots[5] = {object, args[0], tsp_col_array_capacity(count),
                       tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 5);
  TspArray *result = (TspArray *)roots[2].as.obj;
  for (uint32_t i = 0; i < count; i++) {
    uint32_t *current_length = NULL;
    TspValue *items = tsp_col_array_items(object, &current_length);
    roots[4] = i < *current_length ? items[i] : tsp_undefined();
    TspValue call_args[3] = {roots[4], tsp_int((int64_t)i), object};
    roots[3] = tsp_call_value(roots[1], 3u, call_args);
    if (tsp_error_pending()) {
      tsp_gc_pop_roots(&frame);
      return tsp_undefined();
    }
    result->items[i] = roots[3];
  }
  tsp_gc_pop_roots(&frame);
  return roots[2];
}

TspValue tsp_col_array_filter(TspValue object, uint32_t argc,
                                     TspValue *args) {
  if (argc == 0) {
    tsp_trap("Array.filter expects a callback");
  }
  uint32_t *length = NULL;
  (void)tsp_col_array_items(object, &length);
  uint32_t count = *length;
  TspValue roots[5] = {object, args[0], tsp_col_array_capacity(0u),
                       tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 5);
  for (uint32_t i = 0; i < count; i++) {
    uint32_t *current_length = NULL;
    TspValue *items = tsp_col_array_items(object, &current_length);
    roots[4] = i < *current_length ? items[i] : tsp_undefined();
    TspValue call_args[3] = {roots[4], tsp_int((int64_t)i), object};
    roots[3] = tsp_call_value(roots[1], 3u, call_args);
    if (tsp_error_pending()) {
      tsp_gc_pop_roots(&frame);
      return tsp_undefined();
    }
    if (tsp_truthy(roots[3])) {
      tsp_array_push(roots[2], roots[4]);
    }
  }
  tsp_gc_pop_roots(&frame);
  return roots[2];
}

static int64_t tsp_col_normalize_index(int64_t index, uint32_t length) {
  if (index < 0) {
    index += (int64_t)length;
  }
  if (index < 0) {
    return 0;
  }
  if (index > (int64_t)length) {
    return (int64_t)length;
  }
  return index;
}

TspValue tsp_col_array_slice(TspValue object, uint32_t argc,
                                    TspValue *args) {
  uint32_t *length = NULL;
  TspValue *items = tsp_col_array_items(object, &length);
  int64_t start = 0;
  int64_t end = (int64_t)*length;
  if (argc > 0 && args[0].tag == TSP_VAL_INT) {
    start = tsp_col_normalize_index(args[0].as.i, *length);
  }
  if (argc > 1 && args[1].tag == TSP_VAL_INT) {
    end = tsp_col_normalize_index(args[1].as.i, *length);
  }
  if (end < start) {
    end = start;
  }
  uint32_t count = (uint32_t)(end - start);
  return tsp_array_new(count, count > 0 ? items + start : NULL);
}

bool tsp_col_array_includes(TspValue object, uint32_t argc,
                                   TspValue *args) {
  uint32_t *length = NULL;
  TspValue *items = tsp_col_array_items(object, &length);
  TspValue needle = argc > 0 ? args[0] : tsp_undefined();
  int64_t start = 0;
  if (argc > 1 && args[1].tag == TSP_VAL_INT) {
    start = args[1].as.i;
  }
  if (start < 0) {
    start += (int64_t)*length;
  }
  if (start < 0) {
    start = 0;
  }
  for (int64_t i = start; i < (int64_t)*length; i++) {
    if (tsp_col_same_value_zero(items[i], needle)) {
      return true;
    }
  }
  return false;
}

// Array.prototype index searches compare reference values by identity.
static bool tsp_col_strict_equal(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_OBJ && b.tag == TSP_VAL_OBJ && a.as.obj != b.as.obj &&
      !(tsp_is_obj_kind(a, TSP_OBJ_STRING) && tsp_is_obj_kind(b, TSP_OBJ_STRING))) {
    return false;
  }
  return tsp_eq(a, b);
}

static TspValue tsp_col_array_search(TspValue object, uint32_t argc,
                                    TspValue *args, bool reverse, bool same_value_zero) {
  uint32_t *length = NULL;
  TspValue *items = tsp_col_array_items(object, &length);
  int64_t size = (int64_t)*length;
  TspValue needle = argc > 0 ? args[0] : tsp_undefined();
  int64_t start = reverse ? size - 1 : 0;
  if (argc > 1 && args[1].tag == TSP_VAL_INT) {
    start = args[1].as.i;
    if (start < 0) start += size;
  }
  if (reverse && start >= size) start = size - 1;
  if (!reverse && start < 0) start = 0;
  for (int64_t i = start; i >= 0 && i < size; i += reverse ? -1 : 1) {
    if (same_value_zero ? tsp_col_same_value_zero(items[i], needle)
                        : tsp_col_strict_equal(items[i], needle)) {
      return tsp_int(i);
    }
  }
  return tsp_int(-1);
}

TspValue tsp_col_array_index_of(TspValue object, uint32_t argc, TspValue *args) {
  return tsp_col_array_search(object, argc, args, false, true);
}

TspValue tsp_col_array_strict_index_of(TspValue object, uint32_t argc,
                                      TspValue *args, bool reverse) {
  return tsp_col_array_search(object, argc, args, reverse, false);
}

static void tsp_col_buf_append(char **buffer, size_t *used, size_t *capacity,
                               const char *bytes, size_t byte_len) {
  size_t needed = tsp_size_add(tsp_size_add(*used, byte_len), 1u);
  if (needed > *capacity) {
    size_t next = *capacity == 0 ? 64u : *capacity;
    while (next < needed) {
      next = tsp_size_mul(next, 2u);
    }
    char *grown = (char *)tsp_buf_realloc_atomic_accounted(
        *buffer, *capacity, next);
    if (grown == NULL) {
      tsp_trap("out of memory");
    }
    *buffer = grown;
    *capacity = next;
  }
  memcpy(*buffer + *used, bytes, byte_len);
  *used += byte_len;
}

TspValue tsp_col_array_join(TspValue object, uint32_t argc,
                                   TspValue *args) {
  TspValue roots[4] = {object, argc > 0 ? args[0] : tsp_undefined(),
                       tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  if (tsp_is_nullish(roots[1])) {
    roots[1] = tsp_str_from_cstr(",");
  }
  roots[1] = tsp_to_string(roots[1]);
  TspString *separator_string = (TspString *)roots[1].as.obj;
  uint32_t *length = NULL;
  (void)tsp_col_array_items(object, &length);
  uint32_t count = *length;
  char *buffer = NULL;
  size_t used = 0;
  size_t capacity = 0;
  for (uint32_t i = 0; i < count; i++) {
    if (i > 0) {
      tsp_col_buf_append(&buffer, &used, &capacity, separator_string->bytes,
                         separator_string->byte_len);
    }
    uint32_t *current_length = NULL;
    TspValue *items = tsp_col_array_items(object, &current_length);
    roots[2] = i < *current_length ? items[i] : tsp_undefined();
    if (tsp_is_nullish(roots[2])) {
      continue;
    }
    roots[3] = tsp_to_string(roots[2]);
    TspString *part = (TspString *)roots[3].as.obj;
    tsp_col_buf_append(&buffer, &used, &capacity, part->bytes, part->byte_len);
  }
  TspValue result = tsp_str_from_literal(buffer == NULL ? "" : buffer, used);
  tsp_buf_free_atomic_accounted(buffer, capacity);
  tsp_gc_pop_roots(&frame);
  return result;
}

