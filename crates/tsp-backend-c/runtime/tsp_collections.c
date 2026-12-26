/*
 * Collections runtime: dynamic arrays, tuples, iterators, Map, and Set.
 *
 * All owned storage uses malloc/free and is scanned by the collector through
 * the object kinds declared in tsp_runtime.h.  Methods follow JavaScript
 * value semantics, including SameValueZero for Map/Set keys and includes().
 */

#include "tsp_runtime.h"

static TspValue tsp_col_undefined(void) { return tsp_undefined(); }

static bool tsp_col_same_value_zero(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_FLOAT && b.tag == TSP_VAL_FLOAT &&
      isnan(a.as.f) && isnan(b.as.f)) {
    return true;
  }
  return tsp_eq(a, b);
}

static TspValue tsp_col_array_capacity(uint32_t count) {
  TspArray *array = (TspArray *)tsp_alloc(sizeof(TspArray));
  array->header.kind = TSP_OBJ_ARRAY;
  array->header.type_id = 0;
  array->length = count;
  array->capacity = count;
  array->items = NULL;
  if (count > 0) {
    array->items = (TspValue *)malloc(sizeof(TspValue) * count);
    if (array->items == NULL) {
      tsp_trap("out of memory");
    }
    tsp_gc_account_bytes(sizeof(TspValue) * (size_t)count);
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
    memcpy(array->items, items, sizeof(TspValue) * count);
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
    tuple->items = (TspValue *)malloc(sizeof(TspValue) * count);
    if (tuple->items == NULL) {
      tsp_trap("out of memory");
    }
    tsp_gc_account_bytes(sizeof(TspValue) * (size_t)count);
    memcpy(tuple->items, items, sizeof(TspValue) * count);
  }
  return tsp_obj(&tuple->header);
}

static TspValue *tsp_col_array_items(TspValue object, uint32_t **length_out) {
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
      next_capacity *= 2u;
    }
    TspValue *next =
        (TspValue *)realloc(array->items, sizeof(TspValue) * next_capacity);
    if (next == NULL) {
      tsp_trap("out of memory");
    }
    tsp_gc_account_bytes(sizeof(TspValue) *
                         (size_t)(next_capacity - array->capacity));
    array->items = next;
    array->capacity = next_capacity;
  }
}

void tsp_array_push(TspValue object, TspValue value) {
  TspArray *array = (TspArray *)object.as.obj;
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

static TspValue tsp_col_iterator_new_mode(TspValue source, uint8_t mode) {
  TspValue roots[1] = {source};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 1);
  TspIterator *iterator = (TspIterator *)tsp_alloc(sizeof(TspIterator));
  iterator->header.kind = TSP_OBJ_ITERATOR;
  iterator->header.type_id = 0;
  iterator->source = roots[0];
  iterator->index = 0;
  iterator->mode = mode;
  TspValue result = tsp_obj(&iterator->header);
  tsp_gc_pop_roots(&frame);
  return result;
}

static TspValue tsp_col_iterator_new(TspValue source) {
  return tsp_col_iterator_new_mode(source, TSP_ITERATOR_MODE_DEFAULT);
}

TspValue tsp_iterator_new(TspValue source) {
  return tsp_col_iterator_new(source);
}

static bool tsp_col_iterator_item(TspValue source, uint32_t *cursor,
                                  uint8_t mode, TspValue *out) {
  uint32_t index = *cursor;
  if (tsp_is_obj_kind(source, TSP_OBJ_ARRAY)) {
    TspArray *array = (TspArray *)source.as.obj;
    if (index < array->length) {
      TspValue value = array->items[index];
      if (mode == TSP_ITERATOR_MODE_KEYS) {
        *out = tsp_int((int64_t)index);
      } else if (mode == TSP_ITERATOR_MODE_ENTRIES) {
        TspValue pair[2] = {tsp_int((int64_t)index), value};
        *out = tsp_array_new(2u, pair);
      } else {
        *out = value;
      }
      *cursor = index + 1u;
      return true;
    }
    *cursor = index;
    return false;
  }
  if (tsp_is_obj_kind(source, TSP_OBJ_TUPLE)) {
    TspTuple *tuple = (TspTuple *)source.as.obj;
    if (index < tuple->length) {
      TspValue value = tuple->items[index];
      if (mode == TSP_ITERATOR_MODE_KEYS) {
        *out = tsp_int((int64_t)index);
      } else if (mode == TSP_ITERATOR_MODE_ENTRIES) {
        TspValue pair[2] = {tsp_int((int64_t)index), value};
        *out = tsp_array_new(2u, pair);
      } else {
        *out = value;
      }
      *cursor = index + 1u;
      return true;
    }
    *cursor = index;
    return false;
  }
  if (tsp_is_obj_kind(source, TSP_OBJ_STRING)) {
    // `index` is a WTF-8 byte cursor. Advancing it directly makes iteration
    // linear rather than rescanning the string for every yielded code point.
    size_t offset = (size_t)index;
    if (!tsp_str_next_code_point(source, &offset, out)) {
      *cursor = index;
      return false;
    }
    if (offset > UINT32_MAX) {
      tsp_trap("string iterator offset overflow");
    }
    *cursor = (uint32_t)offset;
    return true;
  }
  if (tsp_is_obj_kind(source, TSP_OBJ_MAP)) {
    TspMap *map = (TspMap *)source.as.obj;
    while (index < map->count && !map->entries[index].alive) {
      index++;
    }
    if (index >= map->count) {
      *cursor = index;
      return false;
    }
    if (mode == TSP_ITERATOR_MODE_KEYS) {
      *out = map->entries[index].key;
    } else if (mode == TSP_ITERATOR_MODE_VALUES) {
      *out = map->entries[index].value;
    } else {
      TspValue pair[2] = {map->entries[index].key,
                          map->entries[index].value};
      *out = tsp_array_new(2u, pair);
    }
    *cursor = index + 1u;
    return true;
  }
  if (tsp_is_obj_kind(source, TSP_OBJ_SET)) {
    TspSet *set = (TspSet *)source.as.obj;
    while (index < set->count && !set->items[index].alive) {
      index++;
    }
    if (index >= set->count) {
      *cursor = index;
      return false;
    }
    if (mode == TSP_ITERATOR_MODE_ENTRIES) {
      TspValue pair[2] = {set->items[index].value, set->items[index].value};
      *out = tsp_array_new(2u, pair);
    } else {
      *out = set->items[index].value;
    }
    *cursor = index + 1u;
    return true;
  }
  *cursor = index;
  return false;
}

TspValue tsp_iterator_next(TspValue iterator_value) {
  if (!tsp_is_obj_kind(iterator_value, TSP_OBJ_ITERATOR)) {
    tsp_trap("expected an iterator");
  }
  TspIterator *iterator = (TspIterator *)iterator_value.as.obj;
  TspValue roots[3] = {iterator_value, tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 3);
  TspValue yielded = tsp_undefined();
  if (tsp_col_iterator_item(iterator->source, &iterator->index, iterator->mode,
                            &yielded)) {
    roots[1] = yielded;
    TspValue payload[1] = {roots[1]};
    TspValue result = tsp_enum_new(&tsp_iterator_result_meta, 0, 1, payload);
    tsp_gc_pop_roots(&frame);
    return result;
  }
  TspValue payload[1] = {tsp_undefined()};
  TspValue result = tsp_enum_new(&tsp_iterator_result_meta, 1, 1, payload);
  tsp_gc_pop_roots(&frame);
  return result;
}

TspValue tsp_iterable_to_array(TspValue value) {
  if (tsp_is_obj_kind(value, TSP_OBJ_ARRAY)) {
    TspArray *array = (TspArray *)value.as.obj;
    return tsp_array_new(array->length, array->items);
  }
  if (tsp_is_obj_kind(value, TSP_OBJ_TUPLE)) {
    TspTuple *tuple = (TspTuple *)value.as.obj;
    return tsp_array_new(tuple->length, tuple->items);
  }
  if (tsp_is_obj_kind(value, TSP_OBJ_STRING)) {
    TspValue roots[3] = {value, tsp_col_array_capacity(0u), tsp_undefined()};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 3);
    size_t cursor = 0;
    while (tsp_str_next_code_point(roots[0], &cursor, &roots[2])) {
      tsp_array_push(roots[1], roots[2]);
    }
    tsp_gc_pop_roots(&frame);
    return roots[1];
  }
  if (tsp_is_obj_kind(value, TSP_OBJ_MAP)) {
    TspMap *map = (TspMap *)value.as.obj;
    uint32_t count = map->size;
    TspValue roots[5] = {value, tsp_col_array_capacity(count), tsp_undefined(),
                         tsp_undefined(), tsp_undefined()};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 5);
    TspArray *result = (TspArray *)roots[1].as.obj;
    uint32_t written = 0;
    for (uint32_t i = 0; i < map->count && written < result->length; i++) {
      if (!map->entries[i].alive) {
        continue;
      }
      TspValue pair[2] = {map->entries[i].key, map->entries[i].value};
      roots[2] = tsp_array_new(2u, pair);
      result->items[written++] = roots[2];
    }
    tsp_gc_pop_roots(&frame);
    return roots[1];
  }
  if (tsp_is_obj_kind(value, TSP_OBJ_SET)) {
    TspSet *set = (TspSet *)value.as.obj;
    uint32_t count = set->size;
    TspValue roots[2] = {value, tsp_col_array_capacity(count)};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 2);
    TspArray *result = (TspArray *)roots[1].as.obj;
    uint32_t written = 0;
    for (uint32_t i = 0; i < set->count && written < result->length; i++) {
      if (set->items[i].alive) {
        result->items[written++] = set->items[i].value;
      }
    }
    tsp_gc_pop_roots(&frame);
    return roots[1];
  }
  if (tsp_is_obj_kind(value, TSP_OBJ_ITERATOR)) {
    TspValue roots[2] = {value, tsp_undefined()};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 2);
    roots[1] = tsp_col_array_capacity(0u);
    for (;;) {
      TspValue next = tsp_iterator_next(value);
      TspEnum *item = (TspEnum *)next.as.obj;
      if (item->variant == 1u) {
        break;
      }
      tsp_array_push(roots[1], item->payload[0]);
    }
    tsp_gc_pop_roots(&frame);
    return roots[1];
  }
  if (tsp_is_obj_kind(value, TSP_OBJ_GENERATOR)) {
    TspValue roots[2] = {value, tsp_undefined()};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 2);
    roots[1] = tsp_col_array_capacity(0u);
    for (;;) {
      TspValue next = tsp_generator_next(value);
      if (tsp_error_pending()) {
        tsp_gc_pop_roots(&frame);
        return tsp_undefined();
      }
      TspEnum *item = (TspEnum *)next.as.obj;
      if (item->variant == 1u) {
        break;
      }
      tsp_array_push(roots[1], item->payload[0]);
    }
    tsp_gc_pop_roots(&frame);
    return roots[1];
  }
  tsp_trap("value is not iterable");
}

static TspValue tsp_col_array_at(TspValue object, uint32_t argc, TspValue *args) {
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

static TspValue tsp_col_array_push(TspValue object, uint32_t argc,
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

static TspValue tsp_col_array_pop(TspValue object) {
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

static TspValue tsp_col_array_map(TspValue object, uint32_t argc,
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
    result->items[i] = roots[3];
  }
  tsp_gc_pop_roots(&frame);
  return roots[2];
}

static TspValue tsp_col_array_filter(TspValue object, uint32_t argc,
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

static TspValue tsp_col_array_slice(TspValue object, uint32_t argc,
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

static bool tsp_col_array_includes(TspValue object, uint32_t argc,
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

static TspValue tsp_col_array_index_of(TspValue object, uint32_t argc,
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
      return tsp_int(i);
    }
  }
  return tsp_int(-1);
}

static void tsp_col_buf_append(char **buffer, size_t *used, size_t *capacity,
                               const char *bytes, size_t byte_len) {
  if (*used + byte_len + 1u > *capacity) {
    size_t next = *capacity == 0 ? 64u : *capacity;
    while (next < *used + byte_len + 1u) {
      next *= 2u;
    }
    char *grown = (char *)realloc(*buffer, next);
    if (grown == NULL) {
      tsp_trap("out of memory");
    }
    tsp_gc_account_bytes(next - *capacity);
    *buffer = grown;
    *capacity = next;
  }
  memcpy(*buffer + *used, bytes, byte_len);
  *used += byte_len;
}

static TspValue tsp_col_array_join(TspValue object, uint32_t argc,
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
  tsp_gc_release_bytes(capacity);
  free(buffer);
  tsp_gc_pop_roots(&frame);
  return result;
}

static TspValue tsp_col_normalize_key(TspValue key) {
  if (key.tag == TSP_VAL_FLOAT && key.as.f == 0.0) {
    return tsp_float(0.0);
  }
  return key;
}

static uint64_t tsp_col_mix64(uint64_t value) {
  value += UINT64_C(0x9e3779b97f4a7c15);
  value = (value ^ (value >> 30)) * UINT64_C(0xbf58476d1ce4e5b9);
  value = (value ^ (value >> 27)) * UINT64_C(0x94d049bb133111eb);
  return value ^ (value >> 31);
}

static bool tsp_col_is_hashable(TspValue value) {
  return tsp_is_obj_kind(value, TSP_OBJ_OBJECT) &&
         tsp_has_instance_method(value, "hashCode") &&
         tsp_has_instance_method(value, "equals");
}

static uint64_t tsp_col_key_hash(TspValue value) {
  if (value.tag == TSP_VAL_OBJ && value.as.obj != NULL) {
    if (value.as.obj->kind == TSP_OBJ_STRING) {
      TspString *string = (TspString *)value.as.obj;
      return tsp_col_mix64(
          tsp_string_hash_bytes(string->bytes, string->byte_len));
    }
    if (tsp_col_is_hashable(value)) {
      TspValue code = tsp_call_method(value, "hashCode", 0u, NULL);
      if (code.tag != TSP_VAL_INT) {
        tsp_trap("hashCode must return an Int");
      }
      return tsp_col_mix64((uint64_t)code.as.i);
    }
    return tsp_col_mix64((uint64_t)(uintptr_t)value.as.obj);
  }
  switch (value.tag) {
    case TSP_VAL_UNDEFINED:
      return UINT64_C(0x1111111111111111);
    case TSP_VAL_NULL:
      return UINT64_C(0x2222222222222222);
    case TSP_VAL_BOOL:
      return tsp_col_mix64(UINT64_C(0x300) + (uint64_t)(value.as.b ? 1u : 0u));
    case TSP_VAL_INT:
      return tsp_col_mix64((uint64_t)value.as.i);
    case TSP_VAL_FLOAT: {
      uint64_t bits = tsp_float_hash_bits(value.as.f);
      return tsp_col_mix64(bits ^ (bits >> 32));
    }
    case TSP_VAL_OBJ:
      break;
  }
  return tsp_col_mix64((uint64_t)(uintptr_t)value.as.obj);
}

static bool tsp_col_keys_equal(TspValue left, TspValue right) {
  if (left.tag != right.tag) {
    return false;
  }
  switch (left.tag) {
    case TSP_VAL_UNDEFINED:
    case TSP_VAL_NULL:
      return true;
    case TSP_VAL_BOOL:
      return left.as.b == right.as.b;
    case TSP_VAL_INT:
      return left.as.i == right.as.i;
    case TSP_VAL_FLOAT:
      if (isnan(left.as.f) && isnan(right.as.f)) {
        return true;
      }
      return left.as.f == right.as.f;
    case TSP_VAL_OBJ:
      break;
  }
  if (left.as.obj == right.as.obj) {
    return true;
  }
  if (left.as.obj == NULL || right.as.obj == NULL) {
    return false;
  }
  if (left.as.obj->kind == TSP_OBJ_STRING &&
      right.as.obj->kind == TSP_OBJ_STRING) {
    return tsp_str_eq(left, right);
  }
  if (tsp_col_is_hashable(left) && tsp_col_is_hashable(right)) {
    TspValue result = tsp_call_method(left, "equals", 1u, &right);
    return tsp_truthy(result);
  }
  return false;
}

static uint32_t tsp_col_next_pow2(uint32_t minimum, const char *message) {
  uint32_t capacity = 8u;
  while (capacity < minimum) {
    if (capacity > UINT32_MAX / 2u) {
      tsp_trapf("%s", message);
    }
    capacity *= 2u;
  }
  return capacity;
}

static void tsp_col_map_index_rebuild(TspMap *map, uint32_t capacity) {
  if (capacity < 8u) {
    capacity = 8u;
  }
  if (capacity != map->index_capacity) {
    uint32_t *grown =
        (uint32_t *)realloc(map->index, sizeof(uint32_t) * capacity);
    if (grown == NULL) {
      tsp_trap("out of memory");
    }
    if (capacity > map->index_capacity) {
      tsp_gc_account_bytes(sizeof(uint32_t) *
                           (size_t)(capacity - map->index_capacity));
    } else {
      tsp_gc_release_bytes(sizeof(uint32_t) *
                           (size_t)(map->index_capacity - capacity));
    }
    map->index = grown;
    map->index_capacity = capacity;
  }
  memset(map->index, 0, sizeof(uint32_t) * capacity);
  map->index_used = 0;
  uint32_t mask = capacity - 1u;
  for (uint32_t i = 0; i < map->count; i++) {
    if (!map->entries[i].alive) {
      continue;
    }
    uint32_t slot =
        (uint32_t)(map->entries[i].hash & (uint64_t)mask);
    while (map->index[slot] != 0u) {
      slot = (slot + 1u) & mask;
    }
    map->index[slot] = i + 1u;
    map->index_used++;
  }
}

static void tsp_col_map_index_prepare(TspMap *map) {
  if (map->size >= UINT32_MAX / 2u - 1u) {
    tsp_trap("map size overflow");
  }
  uint32_t minimum = (map->size + 1u) * 2u;
  uint32_t needed = tsp_col_next_pow2(minimum, "map capacity overflow");
  if (needed > map->index_capacity) {
    tsp_col_map_index_rebuild(map, needed);
  } else if (map->index_used + 1u > map->index_capacity / 2u) {
    tsp_col_map_index_rebuild(map, map->index_capacity);
  }
}

static void tsp_col_map_reserve(TspMap *map, uint32_t needed) {
  if (needed <= map->capacity) {
    return;
  }
  uint32_t next = map->capacity == 0 ? 8u : map->capacity;
  while (next < needed) {
    if (next > UINT32_MAX / 2u) {
      tsp_trap("map capacity overflow");
    }
    next *= 2u;
  }
  TspMapEntry *grown =
      (TspMapEntry *)realloc(map->entries, sizeof(TspMapEntry) * next);
  if (grown == NULL) {
    tsp_trap("out of memory");
  }
  tsp_gc_account_bytes(sizeof(TspMapEntry) *
                       (size_t)(next - map->capacity));
  map->entries = grown;
  map->capacity = next;
}

static void tsp_col_map_compact(TspMap *map) {
  if (map->size == 0) {
    map->count = 0;
    map->index_used = 0;
    if (map->index_capacity > 0) {
      memset(map->index, 0, sizeof(uint32_t) * map->index_capacity);
    }
    return;
  }
  uint32_t write = 0;
  for (uint32_t i = 0; i < map->count; i++) {
    if (!map->entries[i].alive) {
      continue;
    }
    if (write != i) {
      map->entries[write] = map->entries[i];
    }
    write++;
  }
  map->count = write;
  if (map->index_capacity > 0) {
    tsp_col_map_index_rebuild(map, map->index_capacity);
  }
}

static void tsp_col_map_maybe_compact(TspMap *map) {
  uint32_t dead = map->count - map->size;
  if (dead >= 64u && dead >= map->size / 2u) {
    tsp_col_map_compact(map);
  }
}

static void tsp_col_map_index_insert(TspMap *map, uint32_t entry_index,
                                     uint64_t hash) {
  uint32_t mask = map->index_capacity - 1u;
  uint32_t slot = (uint32_t)(hash & (uint64_t)mask);
  uint32_t first_tombstone = UINT32_MAX;
  for (;;) {
    uint32_t value = map->index[slot];
    if (value == 0u) {
      uint32_t target =
          first_tombstone != UINT32_MAX ? first_tombstone : slot;
      map->index[target] = entry_index + 1u;
      if (first_tombstone == UINT32_MAX) {
        map->index_used++;
      }
      return;
    }
    if (value == UINT32_MAX && first_tombstone == UINT32_MAX) {
      first_tombstone = slot;
    }
    slot = (slot + 1u) & mask;
  }
}

static void tsp_col_map_index_remove(TspMap *map, uint32_t entry_index,
                                     uint64_t hash) {
  if (map->index_capacity == 0) {
    return;
  }
  uint32_t mask = map->index_capacity - 1u;
  uint32_t slot = (uint32_t)(hash & (uint64_t)mask);
  for (;;) {
    uint32_t value = map->index[slot];
    if (value == 0u) {
      return;
    }
    if (value == entry_index + 1u) {
      map->index[slot] = UINT32_MAX;
      return;
    }
    slot = (slot + 1u) & mask;
  }
}

static bool tsp_col_map_lookup(TspMap *map, TspValue key, uint64_t hash,
                               uint32_t *out_index) {
  if (map->index_capacity == 0) {
    return false;
  }
  uint32_t mask = map->index_capacity - 1u;
  uint32_t slot = (uint32_t)(hash & (uint64_t)mask);
  for (;;) {
    uint32_t value = map->index[slot];
    if (value == 0u) {
      return false;
    }
    if (value != UINT32_MAX && value - 1u < map->count) {
      uint32_t index = value - 1u;
      if (map->entries[index].alive &&
          map->entries[index].hash == hash &&
          tsp_col_keys_equal(map->entries[index].key, key)) {
        *out_index = index;
        return true;
      }
    }
    slot = (slot + 1u) & mask;
  }
}

static uint32_t tsp_col_map_append_raw(TspMap *map, TspValue key,
                                       TspValue value, uint64_t hash) {
  tsp_col_map_reserve(map, map->count + 1u);
  uint32_t index = map->count;
  map->count++;
  map->entries[index].key = key;
  map->entries[index].value = value;
  map->entries[index].hash = hash;
  map->entries[index].alive = true;
  map->size++;
  tsp_col_map_index_insert(map, index, hash);
  return index;
}

static void tsp_col_map_set_entry(TspMap *map, TspValue key, TspValue value) {
  TspValue normalized = tsp_col_normalize_key(key);
  uint64_t hash = tsp_col_key_hash(normalized);
  uint32_t found = 0;
  if (tsp_col_map_lookup(map, normalized, hash, &found) &&
      found < map->count && map->entries[found].alive) {
    map->entries[found].value = value;
    return;
  }
  tsp_col_map_maybe_compact(map);
  tsp_col_map_index_prepare(map);
  (void)tsp_col_map_append_raw(map, normalized, value, hash);
}

static TspValue tsp_col_map_empty(void) {
  TspMap *map = (TspMap *)tsp_alloc(sizeof(TspMap));
  map->header.kind = TSP_OBJ_MAP;
  map->header.type_id = 0;
  return tsp_obj(&map->header);
}

static void tsp_col_map_clear(TspMap *map) {
  map->count = 0;
  map->size = 0;
  map->index_used = 0;
  if (map->index_capacity > 0) {
    memset(map->index, 0, sizeof(uint32_t) * map->index_capacity);
  }
}

TspValue tsp_map_new(uint32_t argc, TspValue *args) {
  TspValue map_value = tsp_col_map_empty();
  if (argc == 0 || tsp_is_nullish(args[0])) {
    return map_value;
  }
  TspValue roots[5] = {map_value, args[0], tsp_undefined(), tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 5);
  roots[2] = tsp_iterable_to_array(roots[1]);
  if (tsp_error_pending()) {
    tsp_gc_pop_roots(&frame);
    return roots[0];
  }
  TspArray *items = (TspArray *)roots[2].as.obj;
  for (uint32_t i = 0; i < items->length; i++) {
    TspValue entry = items->items[i];
    uint32_t pair_length = 0;
    TspValue *pair = NULL;
    if (tsp_is_obj_kind(entry, TSP_OBJ_ARRAY)) {
      TspArray *array = (TspArray *)entry.as.obj;
      pair = array->items;
      pair_length = array->length;
    } else if (tsp_is_obj_kind(entry, TSP_OBJ_TUPLE)) {
      TspTuple *tuple = (TspTuple *)entry.as.obj;
      pair = tuple->items;
      pair_length = tuple->length;
    } else {
      tsp_trap("Map entry must be a pair");
    }
    if (pair_length < 2u) {
      tsp_trap("Map entry must contain key and value");
    }
    roots[3] = pair[0];
    roots[4] = pair[1];
    tsp_col_map_set_entry((TspMap *)roots[0].as.obj, roots[3], roots[4]);
  }
  tsp_gc_pop_roots(&frame);
  return map_value;
}

static TspValue tsp_col_map_clone_value(TspValue receiver) {
  TspValue roots[2] = {receiver, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  roots[1] = tsp_col_map_empty();
  TspMap *source = (TspMap *)roots[0].as.obj;
  TspMap *target = (TspMap *)roots[1].as.obj;
  for (uint32_t i = 0; i < source->count; i++) {
    if (!source->entries[i].alive) {
      continue;
    }
    tsp_col_map_index_prepare(target);
    (void)tsp_col_map_append_raw(target, source->entries[i].key,
                                 source->entries[i].value,
                                 source->entries[i].hash);
  }
  tsp_gc_pop_roots(&frame);
  return roots[1];
}

static TspValue tsp_col_map_method(TspValue receiver, const char *method,
                                   uint32_t argc, TspValue *args) {
  TspMap *map = (TspMap *)receiver.as.obj;
  TspValue roots[5] = {receiver, argc > 0 ? args[0] : tsp_undefined(),
                       argc > 1 ? args[1] : tsp_undefined(),
                       argc > 2 ? args[2] : tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 5);
  TspValue result = tsp_undefined();
  if (strcmp(method, "set") == 0) {
    tsp_col_map_set_entry(map, roots[1], roots[2]);
    result = roots[0];
  } else if (strcmp(method, "get") == 0) {
    TspValue key = tsp_col_normalize_key(roots[1]);
    uint64_t hash = tsp_col_key_hash(key);
    uint32_t index = 0;
    if (tsp_col_map_lookup(map, key, hash, &index) && index < map->count &&
        map->entries[index].alive) {
      result = map->entries[index].value;
    }
  } else if (strcmp(method, "has") == 0) {
    TspValue key = tsp_col_normalize_key(roots[1]);
    uint64_t hash = tsp_col_key_hash(key);
    uint32_t index = 0;
    bool present = tsp_col_map_lookup(map, key, hash, &index) &&
                   index < map->count && map->entries[index].alive;
    result = tsp_bool(present);
  } else if (strcmp(method, "delete") == 0) {
    TspValue key = tsp_col_normalize_key(roots[1]);
    uint64_t hash = tsp_col_key_hash(key);
    uint32_t index = 0;
    if (tsp_col_map_lookup(map, key, hash, &index) && index < map->count &&
        map->entries[index].alive) {
      uint64_t stored_hash = map->entries[index].hash;
      map->entries[index].alive = false;
      map->entries[index].key = tsp_undefined();
      map->entries[index].value = tsp_undefined();
      map->entries[index].hash = 0;
      map->size--;
      tsp_col_map_index_remove(map, index, stored_hash);
      tsp_col_map_maybe_compact(map);
      result = tsp_bool(true);
    } else {
      result = tsp_bool(false);
    }
  } else if (strcmp(method, "clear") == 0) {
    tsp_col_map_clear(map);
    result = tsp_undefined();
  } else if (strcmp(method, "forEach") == 0) {
    if (argc == 0) {
      tsp_trap("Map.forEach expects a callback");
    }
    uint32_t i = 0;
    while (i < map->count) {
      if (!map->entries[i].alive) {
        i++;
        continue;
      }
      roots[2] = map->entries[i].key;
      roots[3] = map->entries[i].value;
      TspValue call_args[3] = {roots[3], roots[2], roots[0]};
      result = tsp_call_value(roots[1], 3u, call_args);
      i++;
    }
    result = tsp_undefined();
  } else if (strcmp(method, "keys") == 0) {
    result = tsp_col_iterator_new_mode(roots[0], TSP_ITERATOR_MODE_KEYS);
  } else if (strcmp(method, "values") == 0) {
    result = tsp_col_iterator_new_mode(roots[0], TSP_ITERATOR_MODE_VALUES);
  } else if (strcmp(method, "entries") == 0 ||
             strcmp(method, "iterator") == 0) {
    result = tsp_col_iterator_new_mode(roots[0], TSP_ITERATOR_MODE_ENTRIES);
  } else if (strcmp(method, "clone") == 0) {
    result = tsp_col_map_clone_value(roots[0]);
  } else if (strcmp(method, "getOrInsert") == 0) {
    TspValue key = tsp_col_normalize_key(roots[1]);
    uint64_t hash = tsp_col_key_hash(key);
    uint32_t index = 0;
    if (tsp_col_map_lookup(map, key, hash, &index) &&
        index < map->count && map->entries[index].alive) {
      result = map->entries[index].value;
    } else {
      tsp_col_map_set_entry(map, roots[1], roots[2]);
      result = roots[2];
    }
  } else if (strcmp(method, "getOrInsertComputed") == 0) {
    TspValue key = tsp_col_normalize_key(roots[1]);
    roots[1] = key;
    uint64_t hash = tsp_col_key_hash(key);
    uint32_t index = 0;
    if (tsp_col_map_lookup(map, key, hash, &index) &&
        index < map->count && map->entries[index].alive) {
      result = map->entries[index].value;
    } else {
      TspValue call_args[1] = {roots[1]};
      roots[4] = tsp_call_value(roots[2], 1u, call_args);
      if (!tsp_error_pending()) {
        tsp_col_map_set_entry(map, roots[1], roots[4]);
        result = roots[4];
      }
    }
  } else {
    tsp_trapf("Map method not found: %s", method);
  }
  tsp_gc_pop_roots(&frame);
  return result;
}

static void tsp_col_set_index_rebuild(TspSet *set, uint32_t capacity) {
  if (capacity < 8u) {
    capacity = 8u;
  }
  if (capacity != set->index_capacity) {
    uint32_t *grown =
        (uint32_t *)realloc(set->index, sizeof(uint32_t) * capacity);
    if (grown == NULL) {
      tsp_trap("out of memory");
    }
    if (capacity > set->index_capacity) {
      tsp_gc_account_bytes(sizeof(uint32_t) *
                           (size_t)(capacity - set->index_capacity));
    } else {
      tsp_gc_release_bytes(sizeof(uint32_t) *
                           (size_t)(set->index_capacity - capacity));
    }
    set->index = grown;
    set->index_capacity = capacity;
  }
  memset(set->index, 0, sizeof(uint32_t) * capacity);
  set->index_used = 0;
  uint32_t mask = capacity - 1u;
  for (uint32_t i = 0; i < set->count; i++) {
    if (!set->items[i].alive) {
      continue;
    }
    uint32_t slot = (uint32_t)(set->items[i].hash & (uint64_t)mask);
    while (set->index[slot] != 0u) {
      slot = (slot + 1u) & mask;
    }
    set->index[slot] = i + 1u;
    set->index_used++;
  }
}

static void tsp_col_set_index_prepare(TspSet *set) {
  if (set->size >= UINT32_MAX / 2u - 1u) {
    tsp_trap("set size overflow");
  }
  uint32_t minimum = (set->size + 1u) * 2u;
  uint32_t needed = tsp_col_next_pow2(minimum, "set capacity overflow");
  if (needed > set->index_capacity) {
    tsp_col_set_index_rebuild(set, needed);
  } else if (set->index_used + 1u > set->index_capacity / 2u) {
    tsp_col_set_index_rebuild(set, set->index_capacity);
  }
}

static void tsp_col_set_reserve(TspSet *set, uint32_t needed) {
  if (needed <= set->capacity) {
    return;
  }
  uint32_t next = set->capacity == 0 ? 8u : set->capacity;
  while (next < needed) {
    if (next > UINT32_MAX / 2u) {
      tsp_trap("set capacity overflow");
    }
    next *= 2u;
  }
  TspSetEntry *grown =
      (TspSetEntry *)realloc(set->items, sizeof(TspSetEntry) * next);
  if (grown == NULL) {
    tsp_trap("out of memory");
  }
  tsp_gc_account_bytes(sizeof(TspSetEntry) *
                       (size_t)(next - set->capacity));
  set->items = grown;
  set->capacity = next;
}

static void tsp_col_set_compact(TspSet *set) {
  if (set->size == 0) {
    set->count = 0;
    set->index_used = 0;
    if (set->index_capacity > 0) {
      memset(set->index, 0, sizeof(uint32_t) * set->index_capacity);
    }
    return;
  }
  uint32_t write = 0;
  for (uint32_t i = 0; i < set->count; i++) {
    if (!set->items[i].alive) {
      continue;
    }
    if (write != i) {
      set->items[write] = set->items[i];
    }
    write++;
  }
  set->count = write;
  if (set->index_capacity > 0) {
    tsp_col_set_index_rebuild(set, set->index_capacity);
  }
}

static void tsp_col_set_maybe_compact(TspSet *set) {
  uint32_t dead = set->count - set->size;
  if (dead >= 64u && dead >= set->size / 2u) {
    tsp_col_set_compact(set);
  }
}

static void tsp_col_set_index_insert(TspSet *set, uint32_t entry_index,
                                     uint64_t hash) {
  uint32_t mask = set->index_capacity - 1u;
  uint32_t slot = (uint32_t)(hash & (uint64_t)mask);
  uint32_t first_tombstone = UINT32_MAX;
  for (;;) {
    uint32_t value = set->index[slot];
    if (value == 0u) {
      uint32_t target =
          first_tombstone != UINT32_MAX ? first_tombstone : slot;
      set->index[target] = entry_index + 1u;
      if (first_tombstone == UINT32_MAX) {
        set->index_used++;
      }
      return;
    }
    if (value == UINT32_MAX && first_tombstone == UINT32_MAX) {
      first_tombstone = slot;
    }
    slot = (slot + 1u) & mask;
  }
}

static void tsp_col_set_index_remove(TspSet *set, uint32_t entry_index,
                                     uint64_t hash) {
  if (set->index_capacity == 0) {
    return;
  }
  uint32_t mask = set->index_capacity - 1u;
  uint32_t slot = (uint32_t)(hash & (uint64_t)mask);
  for (;;) {
    uint32_t value = set->index[slot];
    if (value == 0u) {
      return;
    }
    if (value == entry_index + 1u) {
      set->index[slot] = UINT32_MAX;
      return;
    }
    slot = (slot + 1u) & mask;
  }
}

static bool tsp_col_set_lookup(TspSet *set, TspValue value, uint64_t hash,
                               uint32_t *out_index) {
  if (set->index_capacity == 0) {
    return false;
  }
  uint32_t mask = set->index_capacity - 1u;
  uint32_t slot = (uint32_t)(hash & (uint64_t)mask);
  for (;;) {
    uint32_t entry = set->index[slot];
    if (entry == 0u) {
      return false;
    }
    if (entry != UINT32_MAX && entry - 1u < set->count) {
      uint32_t index = entry - 1u;
      if (set->items[index].alive && set->items[index].hash == hash &&
          tsp_col_keys_equal(set->items[index].value, value)) {
        *out_index = index;
        return true;
      }
    }
    slot = (slot + 1u) & mask;
  }
}

static void tsp_col_set_append_raw(TspSet *set, TspValue value,
                                   uint64_t hash) {
  tsp_col_set_reserve(set, set->count + 1u);
  uint32_t index = set->count;
  set->count++;
  set->items[index].value = value;
  set->items[index].hash = hash;
  set->items[index].alive = true;
  set->size++;
  tsp_col_set_index_insert(set, index, hash);
}

static void tsp_col_set_add_entry(TspSet *set, TspValue value) {
  TspValue normalized = tsp_col_normalize_key(value);
  uint64_t hash = tsp_col_key_hash(normalized);
  uint32_t index = 0;
  if (tsp_col_set_lookup(set, normalized, hash, &index) &&
      index < set->count && set->items[index].alive) {
    return;
  }
  tsp_col_set_maybe_compact(set);
  tsp_col_set_index_prepare(set);
  tsp_col_set_append_raw(set, normalized, hash);
}

static bool tsp_col_set_has_entry(TspSet *set, TspValue value) {
  TspValue normalized = tsp_col_normalize_key(value);
  uint64_t hash = tsp_col_key_hash(normalized);
  uint32_t index = 0;
  return tsp_col_set_lookup(set, normalized, hash, &index) &&
         index < set->count && set->items[index].alive;
}

static bool tsp_col_set_delete_entry(TspSet *set, TspValue value) {
  TspValue normalized = tsp_col_normalize_key(value);
  uint64_t hash = tsp_col_key_hash(normalized);
  uint32_t index = 0;
  if (!tsp_col_set_lookup(set, normalized, hash, &index) ||
      index >= set->count || !set->items[index].alive) {
    return false;
  }
  uint64_t stored_hash = set->items[index].hash;
  set->items[index].alive = false;
  set->items[index].value = tsp_undefined();
  set->items[index].hash = 0;
  set->size--;
  tsp_col_set_index_remove(set, index, stored_hash);
  tsp_col_set_maybe_compact(set);
  return true;
}

static void tsp_col_set_clear(TspSet *set) {
  set->count = 0;
  set->size = 0;
  set->index_used = 0;
  if (set->index_capacity > 0) {
    memset(set->index, 0, sizeof(uint32_t) * set->index_capacity);
  }
}

static TspValue tsp_col_set_empty(void) {
  TspSet *set = (TspSet *)tsp_alloc(sizeof(TspSet));
  set->header.kind = TSP_OBJ_SET;
  set->header.type_id = 0;
  return tsp_obj(&set->header);
}

static TspValue tsp_col_set_clone_value(TspValue receiver) {
  TspValue roots[2] = {receiver, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  roots[1] = tsp_col_set_empty();
  TspSet *source = (TspSet *)roots[0].as.obj;
  TspSet *target = (TspSet *)roots[1].as.obj;
  for (uint32_t i = 0; i < source->count; i++) {
    if (!source->items[i].alive) {
      continue;
    }
    tsp_col_set_index_prepare(target);
    tsp_col_set_append_raw(target, source->items[i].value,
                           source->items[i].hash);
  }
  tsp_gc_pop_roots(&frame);
  return roots[1];
}

TspValue tsp_set_new(uint32_t argc, TspValue *args) {
  TspValue set_value = tsp_col_set_empty();
  if (argc == 0 || tsp_is_nullish(args[0])) {
    return set_value;
  }
  TspValue roots[4] = {set_value, args[0], tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  roots[2] = tsp_iterable_to_array(roots[1]);
  if (tsp_error_pending()) {
    tsp_gc_pop_roots(&frame);
    return roots[0];
  }
  TspArray *items = (TspArray *)roots[2].as.obj;
  for (uint32_t i = 0; i < items->length; i++) {
    roots[3] = items->items[i];
    tsp_col_set_add_entry((TspSet *)roots[0].as.obj, roots[3]);
  }
  tsp_gc_pop_roots(&frame);
  return set_value;
}

static int64_t tsp_col_setlike_size(TspValue other) {
  TspValue size = tsp_member_get(other, "size");
  if (size.tag != TSP_VAL_INT || size.as.i < 0) {
    tsp_trap("set-like size must be a non-negative Int");
  }
  return size.as.i;
}

static bool tsp_col_setlike_has(TspValue other, TspValue value) {
  TspValue call_args[1] = {value};
  TspValue result = tsp_call_method(other, "has", 1u, call_args);
  return tsp_truthy(result);
}

static TspValue tsp_col_setlike_keys_array(TspValue other) {
  TspValue roots[2] = {other, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  roots[1] = tsp_call_method(roots[0], "keys", 0u, NULL);
  TspValue array = tsp_iterable_to_array(roots[1]);
  tsp_gc_pop_roots(&frame);
  return array;
}

static TspValue tsp_col_set_difference(TspValue receiver, TspValue other) {
  TspValue roots[4] = {receiver, other, tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  roots[2] = tsp_col_set_empty();
  TspSet *set = (TspSet *)roots[0].as.obj;
  uint32_t i = 0;
  while (i < set->count) {
    if (!set->items[i].alive) {
      i++;
      continue;
    }
    roots[3] = set->items[i].value;
    if (!tsp_col_setlike_has(roots[1], roots[3])) {
      tsp_col_set_add_entry((TspSet *)roots[2].as.obj, roots[3]);
    }
    i++;
  }
  tsp_gc_pop_roots(&frame);
  return roots[2];
}

static TspValue tsp_col_set_intersection(TspValue receiver, TspValue other) {
  TspValue roots[5] = {receiver, other, tsp_undefined(), tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 5);
  roots[2] = tsp_col_set_empty();
  TspSet *set = (TspSet *)roots[0].as.obj;
  int64_t other_size = tsp_col_setlike_size(roots[1]);
  if ((int64_t)set->size <= other_size) {
    uint32_t i = 0;
    while (i < set->count) {
      if (!set->items[i].alive) {
        i++;
        continue;
      }
      roots[3] = set->items[i].value;
      if (tsp_col_setlike_has(roots[1], roots[3])) {
        tsp_col_set_add_entry((TspSet *)roots[2].as.obj, roots[3]);
      }
      i++;
    }
  } else {
    roots[4] = tsp_col_setlike_keys_array(roots[1]);
    TspArray *keys = (TspArray *)roots[4].as.obj;
    for (uint32_t i = 0; i < keys->length; i++) {
      roots[3] = keys->items[i];
      if (tsp_col_set_has_entry((TspSet *)roots[0].as.obj, roots[3])) {
        tsp_col_set_add_entry((TspSet *)roots[2].as.obj, roots[3]);
      }
    }
  }
  tsp_gc_pop_roots(&frame);
  return roots[2];
}

static TspValue tsp_col_set_is_disjoint(TspValue receiver, TspValue other) {
  TspValue roots[5] = {receiver, other, tsp_undefined(), tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 5);
  bool answer = true;
  TspSet *set = (TspSet *)roots[0].as.obj;
  int64_t other_size = tsp_col_setlike_size(roots[1]);
  if ((int64_t)set->size <= other_size) {
    uint32_t i = 0;
    while (i < set->count && answer) {
      if (!set->items[i].alive) {
        i++;
        continue;
      }
      roots[2] = set->items[i].value;
      if (tsp_col_setlike_has(roots[1], roots[2])) {
        answer = false;
      }
      i++;
    }
  } else {
    roots[3] = tsp_col_setlike_keys_array(roots[1]);
    TspArray *keys = (TspArray *)roots[3].as.obj;
    for (uint32_t i = 0; i < keys->length && answer; i++) {
      roots[2] = keys->items[i];
      if (tsp_col_set_has_entry((TspSet *)roots[0].as.obj, roots[2])) {
        answer = false;
      }
    }
  }
  tsp_gc_pop_roots(&frame);
  return tsp_bool(answer);
}

static TspValue tsp_col_set_is_subset(TspValue receiver, TspValue other) {
  TspValue roots[4] = {receiver, other, tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  TspSet *set = (TspSet *)roots[0].as.obj;
  int64_t other_size = tsp_col_setlike_size(roots[1]);
  bool answer = true;
  if ((int64_t)set->size > other_size) {
    answer = false;
  } else {
    uint32_t i = 0;
    while (i < set->count && answer) {
      if (!set->items[i].alive) {
        i++;
        continue;
      }
      roots[2] = set->items[i].value;
      if (!tsp_col_setlike_has(roots[1], roots[2])) {
        answer = false;
      }
      i++;
    }
  }
  tsp_gc_pop_roots(&frame);
  return tsp_bool(answer);
}

static TspValue tsp_col_set_is_superset(TspValue receiver, TspValue other) {
  TspValue roots[4] = {receiver, other, tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  TspSet *set = (TspSet *)roots[0].as.obj;
  int64_t other_size = tsp_col_setlike_size(roots[1]);
  bool answer = true;
  if ((int64_t)set->size < other_size) {
    answer = false;
  } else {
    roots[3] = tsp_col_setlike_keys_array(roots[1]);
    TspArray *keys = (TspArray *)roots[3].as.obj;
    for (uint32_t i = 0; i < keys->length && answer; i++) {
      roots[2] = keys->items[i];
      if (!tsp_col_set_has_entry((TspSet *)roots[0].as.obj, roots[2])) {
        answer = false;
      }
    }
  }
  tsp_gc_pop_roots(&frame);
  return tsp_bool(answer);
}

static TspValue tsp_col_set_symmetric_difference(TspValue receiver,
                                                  TspValue other) {
  TspValue roots[5] = {receiver, other, tsp_undefined(), tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 5);
  roots[2] = tsp_col_set_empty();
  TspSet *set = (TspSet *)roots[0].as.obj;
  uint32_t i = 0;
  while (i < set->count) {
    if (!set->items[i].alive) {
      i++;
      continue;
    }
    roots[3] = set->items[i].value;
    if (!tsp_col_setlike_has(roots[1], roots[3])) {
      tsp_col_set_add_entry((TspSet *)roots[2].as.obj, roots[3]);
    }
    i++;
  }
  roots[4] = tsp_col_setlike_keys_array(roots[1]);
  TspArray *keys = (TspArray *)roots[4].as.obj;
  for (uint32_t j = 0; j < keys->length; j++) {
    roots[3] = keys->items[j];
    if (!tsp_col_set_has_entry((TspSet *)roots[0].as.obj, roots[3])) {
      tsp_col_set_add_entry((TspSet *)roots[2].as.obj, roots[3]);
    }
  }
  tsp_gc_pop_roots(&frame);
  return roots[2];
}

static TspValue tsp_col_set_union(TspValue receiver, TspValue other) {
  TspValue roots[5] = {receiver, other, tsp_undefined(), tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 5);
  roots[2] = tsp_col_set_clone_value(roots[0]);
  roots[3] = tsp_col_setlike_keys_array(roots[1]);
  TspArray *keys = (TspArray *)roots[3].as.obj;
  for (uint32_t i = 0; i < keys->length; i++) {
    roots[4] = keys->items[i];
    tsp_col_set_add_entry((TspSet *)roots[2].as.obj, roots[4]);
  }
  tsp_gc_pop_roots(&frame);
  return roots[2];
}

static TspValue tsp_col_set_method(TspValue receiver, const char *method,
                                   uint32_t argc, TspValue *args) {
  TspSet *set = (TspSet *)receiver.as.obj;
  TspValue roots[4] = {receiver, argc > 0 ? args[0] : tsp_undefined(),
                       argc > 1 ? args[1] : tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  TspValue result = tsp_undefined();
  if (strcmp(method, "add") == 0) {
    tsp_col_set_add_entry(set, roots[1]);
    result = roots[0];
  } else if (strcmp(method, "has") == 0) {
    result = tsp_bool(tsp_col_set_has_entry(set, roots[1]));
  } else if (strcmp(method, "delete") == 0) {
    result = tsp_bool(tsp_col_set_delete_entry(set, roots[1]));
  } else if (strcmp(method, "clear") == 0) {
    tsp_col_set_clear(set);
    result = tsp_undefined();
  } else if (strcmp(method, "forEach") == 0) {
    if (argc == 0) {
      tsp_trap("Set.forEach expects a callback");
    }
    uint32_t i = 0;
    while (i < set->count) {
      if (!set->items[i].alive) {
        i++;
        continue;
      }
      roots[2] = set->items[i].value;
      TspValue call_args[3] = {roots[2], roots[2], roots[0]};
      result = tsp_call_value(roots[1], 3u, call_args);
      i++;
    }
    result = tsp_undefined();
  } else if (strcmp(method, "keys") == 0 || strcmp(method, "values") == 0 ||
             strcmp(method, "iterator") == 0) {
    result = tsp_col_iterator_new_mode(roots[0], TSP_ITERATOR_MODE_VALUES);
  } else if (strcmp(method, "entries") == 0) {
    result = tsp_col_iterator_new_mode(roots[0], TSP_ITERATOR_MODE_ENTRIES);
  } else if (strcmp(method, "clone") == 0) {
    result = tsp_col_set_clone_value(roots[0]);
  } else if (strcmp(method, "difference") == 0) {
    result = tsp_col_set_difference(roots[0], roots[1]);
  } else if (strcmp(method, "intersection") == 0) {
    result = tsp_col_set_intersection(roots[0], roots[1]);
  } else if (strcmp(method, "isDisjointFrom") == 0) {
    result = tsp_col_set_is_disjoint(roots[0], roots[1]);
  } else if (strcmp(method, "isSubsetOf") == 0) {
    result = tsp_col_set_is_subset(roots[0], roots[1]);
  } else if (strcmp(method, "isSupersetOf") == 0) {
    result = tsp_col_set_is_superset(roots[0], roots[1]);
  } else if (strcmp(method, "symmetricDifference") == 0) {
    result = tsp_col_set_symmetric_difference(roots[0], roots[1]);
  } else if (strcmp(method, "union") == 0) {
    result = tsp_col_set_union(roots[0], roots[1]);
  } else {
    tsp_trapf("Set method not found: %s", method);
  }
  tsp_gc_pop_roots(&frame);
  return result;
}

TspValue tsp_collections_builtin(const char *name, uint32_t argc,
                                 TspValue *args) {
  if (strcmp(name, "Map") == 0 || strcmp(name, "Map.constructor") == 0) {
    return tsp_map_new(argc, args);
  }
  if (strcmp(name, "Set") == 0 || strcmp(name, "Set.constructor") == 0) {
    return tsp_set_new(argc, args);
  }
  tsp_trap("unknown collection constructor");
}

static TspValue tsp_col_integer_keys(uint32_t count) {
  TspValue keys = tsp_col_array_capacity(count);
  TspRootFrame frame;
  TspValue roots[1] = {keys};
  tsp_gc_push_roots(&frame, roots, 1);
  TspArray *array = (TspArray *)roots[0].as.obj;
  for (uint32_t i = 0; i < count; i++) {
    char buffer[32];
    snprintf(buffer, sizeof buffer, "%" PRIu32, i);
    array->items[i] = tsp_str_from_cstr(buffer);
  }
  tsp_gc_pop_roots(&frame);
  return roots[0];
}

TspValue tsp_for_in_keys(TspValue value) {
  if (tsp_is_obj_kind(value, TSP_OBJ_ARRAY) ||
      tsp_is_obj_kind(value, TSP_OBJ_TUPLE)) {
    uint32_t *length = NULL;
    (void)tsp_col_array_items(value, &length);
    return tsp_col_integer_keys(*length);
  }
  if (tsp_is_obj_kind(value, TSP_OBJ_STRING)) {
    TspString *string = (TspString *)value.as.obj;
    return tsp_col_integer_keys((uint32_t)string->length);
  }
  if (tsp_is_obj_kind(value, TSP_OBJ_OBJECT)) {
    TspObject *object = (TspObject *)value.as.obj;
    uint32_t count = object->field_count;
    TspValue keys = tsp_col_array_capacity(count);
    TspRootFrame frame;
    TspValue roots[1] = {keys};
    tsp_gc_push_roots(&frame, roots, 1);
    TspArray *array = (TspArray *)roots[0].as.obj;
    for (uint32_t i = 0; i < count; i++) {
      array->items[i] = tsp_str_from_cstr(object->fields[i].name);
    }
    tsp_gc_pop_roots(&frame);
    return roots[0];
  }
  return tsp_col_array_capacity(0);
}

TspValue tsp_call_collection_method(TspValue receiver, const char *method,
                                    uint32_t argc, TspValue *args) {
  if (tsp_is_obj_kind(receiver, TSP_OBJ_ARRAY) ||
      tsp_is_obj_kind(receiver, TSP_OBJ_TUPLE)) {
    if (strcmp(method, "at") == 0) {
      return tsp_col_array_at(receiver, argc, args);
    }
    if (strcmp(method, "push") == 0) {
      return tsp_col_array_push(receiver, argc, args);
    }
    if (strcmp(method, "pop") == 0) {
      return tsp_col_array_pop(receiver);
    }
    if (strcmp(method, "map") == 0) {
      return tsp_col_array_map(receiver, argc, args);
    }
    if (strcmp(method, "filter") == 0) {
      return tsp_col_array_filter(receiver, argc, args);
    }
    if (strcmp(method, "includes") == 0) {
      return tsp_bool(tsp_col_array_includes(receiver, argc, args));
    }
    if (strcmp(method, "firstIndexOf") == 0 ||
        strcmp(method, "indexOf") == 0) {
      return tsp_col_array_index_of(receiver, argc, args);
    }
    if (strcmp(method, "join") == 0) {
      return tsp_col_array_join(receiver, argc, args);
    }
    if (strcmp(method, "slice") == 0) {
      return tsp_col_array_slice(receiver, argc, args);
    }
    TspValue extra = tsp_undefined();
    if (tsp_array_extra_method(receiver, method, argc, args, &extra)) {
      return extra;
    }
    if (strcmp(method, "keys") == 0) {
      return tsp_col_iterator_new_mode(receiver, TSP_ITERATOR_MODE_KEYS);
    }
    if (strcmp(method, "values") == 0 ||
        strcmp(method, "iterator") == 0) {
      return tsp_col_iterator_new_mode(receiver, TSP_ITERATOR_MODE_VALUES);
    }
    if (strcmp(method, "entries") == 0) {
      return tsp_col_iterator_new_mode(receiver, TSP_ITERATOR_MODE_ENTRIES);
    }
  }
  if (tsp_is_obj_kind(receiver, TSP_OBJ_MAP)) {
    return tsp_col_map_method(receiver, method, argc, args);
  }
  if (tsp_is_obj_kind(receiver, TSP_OBJ_SET)) {
    return tsp_col_set_method(receiver, method, argc, args);
  }
  if (tsp_is_obj_kind(receiver, TSP_OBJ_ITERATOR)) {
    if (strcmp(method, "next") == 0) {
      return tsp_iterator_next(receiver);
    }
    if (strcmp(method, "iterator") == 0) {
      return receiver;
    }
  }
  tsp_trap("collection method not found");
}
