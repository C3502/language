/* Iterator and collection dispatch runtime module. */
#include "tsp_runtime.h"

extern TspValue tsp_col_array_capacity(uint32_t count);
extern TspValue *tsp_col_array_items(TspValue object, uint32_t **length_out);
extern TspValue tsp_col_array_at(TspValue, uint32_t, TspValue *);
extern TspValue tsp_col_array_push(TspValue, uint32_t, TspValue *);
extern TspValue tsp_col_array_pop(TspValue);
extern TspValue tsp_col_array_map(TspValue, uint32_t, TspValue *);
extern TspValue tsp_col_array_filter(TspValue, uint32_t, TspValue *);
extern TspValue tsp_col_array_slice(TspValue, uint32_t, TspValue *);
extern bool tsp_col_array_includes(TspValue, uint32_t, TspValue *);
extern TspValue tsp_col_array_index_of(TspValue, uint32_t, TspValue *);
extern TspValue tsp_col_array_strict_index_of(TspValue, uint32_t, TspValue *, bool);
extern TspValue tsp_col_array_join(TspValue, uint32_t, TspValue *);
extern TspValue tsp_col_map_method(TspValue, const char *, uint32_t, TspValue *);
extern TspValue tsp_col_set_method(TspValue, const char *, uint32_t, TspValue *);

TspValue tsp_col_iterator_new_mode(TspValue source, uint8_t mode) {
  TspValue roots[1] = {source};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 1);
  TspIterator *iterator = (TspIterator *)tsp_alloc(sizeof(TspIterator));
  iterator->header.kind = TSP_OBJ_ITERATOR;
  iterator->header.type_id = 0;
  iterator->source = roots[0];
  iterator->index = 0;
  iterator->mode = mode;
  iterator->aux = tsp_undefined();
  iterator->done = false;
  iterator->custom_next = NULL;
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
  if (iterator->custom_next != NULL) {
    TspValue roots[2] = {iterator_value, tsp_undefined()};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 2);
    roots[1] = iterator->custom_next(iterator);
    if (roots[1].tag != TSP_VAL_UNDEFINED) {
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
  if (tsp_is_obj_kind(value, TSP_OBJ_ITERATOR) ||
      tsp_is_obj_kind(value, TSP_OBJ_OBJECT)) {
    TspValue roots[3] = {value, tsp_undefined(), tsp_undefined()};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 3);
    roots[1] = tsp_member_get(roots[0], "iterator");
    if (roots[1].tag == TSP_VAL_UNDEFINED) {
      tsp_gc_pop_roots(&frame);
      tsp_trap("value is not iterable");
    }
    roots[1] = tsp_call_value(roots[1], 0u, NULL);
    if (tsp_error_pending()) {
      tsp_gc_pop_roots(&frame);
      return tsp_undefined();
    }
    roots[2] = tsp_col_array_capacity(0u);
    for (;;) {
      TspValue step = tsp_call_method(roots[1], "next", 0u, NULL);
      if (tsp_error_pending()) {
        tsp_gc_pop_roots(&frame);
        return tsp_undefined();
      }
      bool done = false;
      TspValue item = tsp_undefined();
      if (tsp_is_obj_kind(step, TSP_OBJ_ENUM)) {
        TspEnum *outcome = (TspEnum *)step.as.obj;
        done = outcome->variant == 1u;
        if (outcome->payload_count > 0u) {
          item = outcome->payload[0];
        }
      } else {
        TspValue done_value = tsp_member_get(step, "done");
        done = done_value.tag == TSP_VAL_BOOL
                   ? done_value.as.b
                   : done_value.tag == TSP_VAL_INT
                         ? done_value.as.i != 0
                         : done_value.tag != TSP_VAL_UNDEFINED &&
                               done_value.tag != TSP_VAL_NULL;
        item = tsp_member_get(step, "value");
      }
      if (done) {
        break;
      }
      tsp_array_push(roots[2], item);
    }
    TspValue result = roots[2];
    tsp_gc_pop_roots(&frame);
    return result;
  }
  tsp_trap("value is not iterable");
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
    if (string->length > UINT32_MAX) {
      tsp_trap("string index range overflow");
    }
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
    if (strcmp(method, "firstIndexOf") == 0) {
      return tsp_col_array_index_of(receiver, argc, args);
    }
    if (strcmp(method, "indexOf") == 0 || strcmp(method, "lastIndexOf") == 0) {
      return tsp_col_array_strict_index_of(receiver, argc, args, method[0] == 'l');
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
