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

static TspValue tsp_col_iterator_new(TspValue source) {
  TspIterator *iterator = (TspIterator *)tsp_alloc(sizeof(TspIterator));
  iterator->header.kind = TSP_OBJ_ITERATOR;
  iterator->header.type_id = 0;
  iterator->source = source;
  iterator->index = 0;
  return tsp_obj(&iterator->header);
}

TspValue tsp_iterator_new(TspValue source) {
  return tsp_col_iterator_new(source);
}

static bool tsp_col_iterator_item(TspValue source, uint32_t index,
                                  TspValue *out) {
  if (tsp_is_obj_kind(source, TSP_OBJ_ARRAY)) {
    TspArray *array = (TspArray *)source.as.obj;
    if (index < array->length) {
      *out = array->items[index];
      return true;
    }
    return false;
  }
  if (tsp_is_obj_kind(source, TSP_OBJ_TUPLE)) {
    TspTuple *tuple = (TspTuple *)source.as.obj;
    if (index < tuple->length) {
      *out = tuple->items[index];
      return true;
    }
    return false;
  }
  if (tsp_is_obj_kind(source, TSP_OBJ_STRING)) {
    // String iteration yields one item per Unicode code point, matching
    // `String.prototype[Symbol.iterator]`.
    if ((size_t)index < tsp_str_code_point_count(source)) {
      *out = tsp_str_code_point_at_ordinal(source, (size_t)index);
      return true;
    }
    return false;
  }
  if (tsp_is_obj_kind(source, TSP_OBJ_MAP)) {
    TspMap *map = (TspMap *)source.as.obj;
    if (index < map->size) {
      TspValue pair[2] = {map->entries[index].key, map->entries[index].value};
      *out = tsp_array_new(2u, pair);
      return true;
    }
    return false;
  }
  if (tsp_is_obj_kind(source, TSP_OBJ_SET)) {
    TspSet *set = (TspSet *)source.as.obj;
    if (index < set->size) {
      *out = set->items[index];
      return true;
    }
    return false;
  }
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
  if (tsp_col_iterator_item(iterator->source, iterator->index, &yielded)) {
    iterator->index++;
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
    size_t count = tsp_str_code_point_count(value);
    TspValue roots[3] = {value, tsp_col_array_capacity((uint32_t)count),
                         tsp_undefined()};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 3);
    TspArray *result = (TspArray *)roots[1].as.obj;
    for (uint32_t i = 0; i < result->length; i++) {
      roots[2] = tsp_str_code_point_at_ordinal(value, (size_t)i);
      result->items[i] = roots[2];
    }
    tsp_gc_pop_roots(&frame);
    return roots[1];
  }
  if (tsp_is_obj_kind(value, TSP_OBJ_MAP)) {
    TspMap *map = (TspMap *)value.as.obj;
    TspValue roots[4] = {value, tsp_col_array_capacity(map->size),
                         tsp_undefined(), tsp_undefined()};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 4);
    TspArray *result = (TspArray *)roots[1].as.obj;
    for (uint32_t i = 0; i < map->size; i++) {
      TspValue pair[2] = {map->entries[i].key, map->entries[i].value};
      roots[2] = tsp_array_new(2u, pair);
      result->items[i] = roots[2];
    }
    tsp_gc_pop_roots(&frame);
    return roots[1];
  }
  if (tsp_is_obj_kind(value, TSP_OBJ_SET)) {
    TspSet *set = (TspSet *)value.as.obj;
    return tsp_array_new(set->size, set->items);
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
  free(buffer);
  tsp_gc_pop_roots(&frame);
  return result;
}

static TspValue tsp_col_map_find(TspMap *map, TspValue key) {
  for (uint32_t i = 0; i < map->size; i++) {
    if (tsp_col_same_value_zero(map->entries[i].key, key)) {
      return tsp_int((int64_t)i);
    }
  }
  return tsp_int(-1);
}

static void tsp_col_map_reserve(TspMap *map, uint32_t needed) {
  if (needed <= map->capacity) {
    return;
  }
  uint32_t next_capacity = map->capacity == 0 ? 4u : map->capacity;
  while (next_capacity < needed) {
    if (next_capacity > UINT32_MAX / 2u) {
      tsp_trap("map capacity overflow");
    }
    next_capacity *= 2u;
  }
  TspMapEntry *next = (TspMapEntry *)realloc(
      map->entries, sizeof(TspMapEntry) * next_capacity);
  if (next == NULL) {
    tsp_trap("out of memory");
  }
  map->entries = next;
  map->capacity = next_capacity;
}

TspValue tsp_map_new(uint32_t argc, TspValue *args) {
  TspMap *map = (TspMap *)tsp_alloc(sizeof(TspMap));
  map->header.kind = TSP_OBJ_MAP;
  map->header.type_id = 0;
  map->entries = NULL;
  map->size = 0;
  map->capacity = 0;
  TspValue map_value = tsp_obj(&map->header);
  if (argc == 0 || tsp_is_nullish(args[0])) {
    return map_value;
  }
  TspValue roots[5] = {map_value, args[0], tsp_undefined(), tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 5);
  roots[2] = tsp_iterable_to_array(roots[1]);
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
    TspValue found = tsp_col_map_find(map, roots[3]);
    if (found.as.i >= 0) {
      map->entries[found.as.i].value = roots[4];
    } else {
      tsp_col_map_reserve(map, map->size + 1u);
      map->entries[map->size].key = roots[3];
      map->entries[map->size].value = roots[4];
      map->size++;
    }
  }
  tsp_gc_pop_roots(&frame);
  return map_value;
}

TspValue tsp_set_new(uint32_t argc, TspValue *args) {
  TspSet *set = (TspSet *)tsp_alloc(sizeof(TspSet));
  set->header.kind = TSP_OBJ_SET;
  set->header.type_id = 0;
  set->items = NULL;
  set->size = 0;
  set->capacity = 0;
  TspValue set_value = tsp_obj(&set->header);
  if (argc == 0 || tsp_is_nullish(args[0])) {
    return set_value;
  }
  TspValue roots[4] = {set_value, args[0], tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  roots[2] = tsp_iterable_to_array(roots[1]);
  TspArray *items = (TspArray *)roots[2].as.obj;
  for (uint32_t i = 0; i < items->length; i++) {
    roots[3] = items->items[i];
    bool exists = false;
    for (uint32_t j = 0; j < set->size; j++) {
      if (tsp_col_same_value_zero(set->items[j], roots[3])) {
        exists = true;
        break;
      }
    }
    if (!exists) {
      if (set->size == set->capacity) {
        uint32_t next_capacity = set->capacity == 0 ? 4u : set->capacity * 2u;
        if (next_capacity < set->capacity) {
          tsp_trap("set capacity overflow");
        }
        TspValue *next = (TspValue *)realloc(
            set->items, sizeof(TspValue) * next_capacity);
        if (next == NULL) {
          tsp_trap("out of memory");
        }
        set->items = next;
        set->capacity = next_capacity;
      }
      set->items[set->size++] = roots[3];
    }
  }
  tsp_gc_pop_roots(&frame);
  return set_value;
}

static TspValue tsp_col_map_method(TspValue receiver, const char *method,
                                   uint32_t argc, TspValue *args) {
  TspMap *map = (TspMap *)receiver.as.obj;
  if (strcmp(method, "set") == 0) {
    TspValue key = argc > 0 ? args[0] : tsp_undefined();
    TspValue value = argc > 1 ? args[1] : tsp_undefined();
    TspValue found = tsp_col_map_find(map, key);
    if (found.as.i >= 0) {
      map->entries[found.as.i].value = value;
    } else {
      tsp_col_map_reserve(map, map->size + 1u);
      map->entries[map->size].key = key;
      map->entries[map->size].value = value;
      map->size++;
    }
    return receiver;
  }
  if (strcmp(method, "get") == 0) {
    TspValue key = argc > 0 ? args[0] : tsp_undefined();
    TspValue found = tsp_col_map_find(map, key);
    if (found.as.i < 0) {
      return tsp_undefined();
    }
    return map->entries[found.as.i].value;
  }
  if (strcmp(method, "has") == 0) {
    TspValue key = argc > 0 ? args[0] : tsp_undefined();
    return tsp_bool(tsp_col_map_find(map, key).as.i >= 0);
  }
  if (strcmp(method, "delete") == 0) {
    TspValue key = argc > 0 ? args[0] : tsp_undefined();
    TspValue found = tsp_col_map_find(map, key);
    if (found.as.i < 0) {
      return tsp_bool(false);
    }
    for (uint32_t i = (uint32_t)found.as.i + 1u; i < map->size; i++) {
      map->entries[i - 1u] = map->entries[i];
    }
    map->size--;
    return tsp_bool(true);
  }
  if (strcmp(method, "clear") == 0) {
    map->size = 0;
    return tsp_undefined();
  }
  if (strcmp(method, "iterator") == 0) {
    return tsp_col_iterator_new(receiver);
  }
  char message[256];
  snprintf(message, sizeof message, "Map method not found: %s", method);
  tsp_trap(message);
}

static TspValue tsp_col_set_method(TspValue receiver, const char *method,
                                   uint32_t argc, TspValue *args) {
  TspSet *set = (TspSet *)receiver.as.obj;
  if (strcmp(method, "add") == 0) {
    TspValue value = argc > 0 ? args[0] : tsp_undefined();
    for (uint32_t i = 0; i < set->size; i++) {
      if (tsp_col_same_value_zero(set->items[i], value)) {
        return receiver;
      }
    }
    if (set->size == set->capacity) {
      uint32_t next_capacity = set->capacity == 0 ? 4u : set->capacity * 2u;
      if (next_capacity < set->capacity) {
        tsp_trap("set capacity overflow");
      }
      TspValue *next =
          (TspValue *)realloc(set->items, sizeof(TspValue) * next_capacity);
      if (next == NULL) {
        tsp_trap("out of memory");
      }
      set->items = next;
      set->capacity = next_capacity;
    }
    set->items[set->size++] = value;
    return receiver;
  }
  if (strcmp(method, "has") == 0) {
    TspValue value = argc > 0 ? args[0] : tsp_undefined();
    for (uint32_t i = 0; i < set->size; i++) {
      if (tsp_col_same_value_zero(set->items[i], value)) {
        return tsp_bool(true);
      }
    }
    return tsp_bool(false);
  }
  if (strcmp(method, "delete") == 0) {
    TspValue value = argc > 0 ? args[0] : tsp_undefined();
    for (uint32_t i = 0; i < set->size; i++) {
      if (tsp_col_same_value_zero(set->items[i], value)) {
        for (uint32_t j = i + 1u; j < set->size; j++) {
          set->items[j - 1u] = set->items[j];
        }
        set->size--;
        return tsp_bool(true);
      }
    }
    return tsp_bool(false);
  }
  if (strcmp(method, "clear") == 0) {
    set->size = 0;
    return tsp_undefined();
  }
  if (strcmp(method, "iterator") == 0) {
    return tsp_col_iterator_new(receiver);
  }
  char message[256];
  snprintf(message, sizeof message, "Set method not found: %s", method);
  tsp_trap(message);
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
    if (strcmp(method, "iterator") == 0) {
      return tsp_col_iterator_new(receiver);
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
