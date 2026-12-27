/* Map hash-table runtime module. */
#include "tsp_runtime.h"

extern bool tsp_col_same_value_zero(TspValue a, TspValue b);
TspValue tsp_col_normalize_key(TspValue key) {
  if (key.tag == TSP_VAL_FLOAT && key.as.f == 0.0) {
    return tsp_float(0.0);
  }
  return key;
}

uint64_t tsp_col_mix64(uint64_t value) {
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

bool tsp_col_key_hash(TspValue value, uint64_t *out_hash) {
  if (out_hash == NULL) return false;
  if (value.tag == TSP_VAL_OBJ && value.as.obj != NULL) {
    if (value.as.obj->kind == TSP_OBJ_STRING) {
      TspString *string = (TspString *)value.as.obj;
      *out_hash = tsp_col_mix64(
          tsp_string_hash_bytes(string->bytes, string->byte_len));
      return true;
    }
    if (tsp_col_is_hashable(value)) {
      TspValue code = tsp_call_method(value, "hashCode", 0u, NULL);
      if (tsp_error_pending()) return false;
      if (code.tag != TSP_VAL_INT) {
        tsp_trap("hashCode must return an Int");
      }
      *out_hash = tsp_col_mix64((uint64_t)code.as.i);
      return true;
    }
    *out_hash = tsp_col_mix64((uint64_t)(uintptr_t)value.as.obj);
    return true;
  }
  switch (value.tag) {
    case TSP_VAL_UNDEFINED:
      *out_hash = UINT64_C(0x1111111111111111); return true;
    case TSP_VAL_NULL:
      *out_hash = UINT64_C(0x2222222222222222); return true;
    case TSP_VAL_BOOL:
      *out_hash = tsp_col_mix64(UINT64_C(0x300) + (uint64_t)(value.as.b ? 1u : 0u)); return true;
    case TSP_VAL_INT:
      *out_hash = tsp_col_mix64((uint64_t)value.as.i); return true;
    case TSP_VAL_FLOAT: {
      uint64_t bits = tsp_float_hash_bits(value.as.f);
      *out_hash = tsp_col_mix64(bits ^ (bits >> 32)); return true;
    }
    case TSP_VAL_OBJ:
      break;
  }
  *out_hash = tsp_col_mix64((uint64_t)(uintptr_t)value.as.obj);
  return true;
}

bool tsp_col_keys_equal(TspValue left, TspValue right, bool *out_equal) {
  if (out_equal == NULL) return false;
  *out_equal = false;
  if (left.tag != right.tag) {
    return true;
  }
  switch (left.tag) {
    case TSP_VAL_UNDEFINED:
    case TSP_VAL_NULL:
      *out_equal = true; return true;
    case TSP_VAL_BOOL:
      *out_equal = left.as.b == right.as.b; return true;
    case TSP_VAL_INT:
      *out_equal = left.as.i == right.as.i; return true;
    case TSP_VAL_FLOAT:
      if (isnan(left.as.f) && isnan(right.as.f)) {
        *out_equal = true; return true;
      }
      *out_equal = left.as.f == right.as.f; return true;
    case TSP_VAL_OBJ:
      break;
  }
  if (left.as.obj == right.as.obj) {
    *out_equal = true; return true;
  }
  if (left.as.obj == NULL || right.as.obj == NULL) {
    return true;
  }
  if (left.as.obj->kind == TSP_OBJ_STRING &&
      right.as.obj->kind == TSP_OBJ_STRING) {
    *out_equal = tsp_str_eq(left, right); return true;
  }
  if (tsp_col_is_hashable(left) && tsp_col_is_hashable(right)) {
    TspValue result = tsp_call_method(left, "equals", 1u, &right);
    if (tsp_error_pending()) return false;
    *out_equal = tsp_truthy(result);
    return true;
  }
  return true;
}

uint32_t tsp_col_next_pow2(uint32_t minimum, const char *message) {
  uint32_t capacity = 8u;
  while (capacity < minimum) {
    if (capacity > UINT32_MAX / 2u) {
      tsp_trapf("%s", message);
    }
    capacity = (uint32_t)tsp_size_mul(capacity, 2u);
  }
  return capacity;
}

static void tsp_col_map_index_rebuild(TspMap *map, uint32_t capacity) {
  if (capacity < 8u) {
    capacity = 8u;
  }
  if (capacity != map->index_capacity) {
    uint32_t *grown =
        (uint32_t *)tsp_buf_realloc_atomic(map->index, tsp_size_mul(sizeof(uint32_t), (size_t)(capacity)));
    if (grown == NULL) {
      tsp_trap("out of memory");
    }
    if (capacity > map->index_capacity) {
      tsp_gc_account_bytes(tsp_size_mul(
          sizeof(uint32_t), (size_t)(capacity - map->index_capacity)));
    } else {
      tsp_gc_release_bytes(tsp_size_mul(
          sizeof(uint32_t), (size_t)(map->index_capacity - capacity)));
    }
    map->index = grown;
    map->index_capacity = capacity;
  }
  memset(map->index, 0, tsp_size_mul(sizeof(uint32_t), (size_t)(capacity)));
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
    next = (uint32_t)tsp_size_mul(next, 2u);
  }
  TspMapEntry *grown =
      (TspMapEntry *)tsp_buf_realloc_ptrs(map->entries, tsp_size_mul(sizeof(TspMapEntry), (size_t)(next)));
  if (grown == NULL) {
    tsp_trap("out of memory");
  }
  tsp_gc_account_bytes(tsp_size_mul(
      sizeof(TspMapEntry), (size_t)(next - map->capacity)));
  map->entries = grown;
  map->capacity = next;
}

static void tsp_col_map_compact(TspMap *map) {
  if (map->size == 0) {
    map->count = 0;
    map->index_used = 0;
    if (map->index_capacity > 0) {
      memset(map->index, 0, tsp_size_mul(sizeof(uint32_t), (size_t)(map->index_capacity)));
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
                               uint32_t *out_index, bool *out_found) {
  if (map->index_capacity == 0) {
    *out_found = false;
    return false;
  }
  uint32_t mask = map->index_capacity - 1u;
  uint32_t slot = (uint32_t)(hash & (uint64_t)mask);
  for (;;) {
    uint32_t value = map->index[slot];
    if (value == 0u) {
      *out_found = false;
      return false;
    }
    if (value != UINT32_MAX && value - 1u < map->count) {
      uint32_t index = value - 1u;
      if (map->entries[index].alive && map->entries[index].hash == hash) {
        bool equal = false;
        if (!tsp_col_keys_equal(map->entries[index].key, key, &equal)) {
          return true;
        }
        if (equal) {
          *out_index = index;
          *out_found = true;
          return false;
        }
      }
    }
    slot = (slot + 1u) & mask;
  }
}

static uint32_t tsp_col_map_append_raw(TspMap *map, TspValue key,
                                       TspValue value, uint64_t hash) {
  if (map->count == UINT32_MAX || map->size == UINT32_MAX) {
    tsp_trap("map capacity overflow");
  }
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

static bool tsp_col_map_set_entry(TspMap *map, TspValue key, TspValue value) {
  TspValue normalized = tsp_col_normalize_key(key);
  uint64_t hash = 0;
  if (!tsp_col_key_hash(normalized, &hash)) return false;
  uint32_t found = 0;
  bool found_match = false;
  if (tsp_col_map_lookup(map, normalized, hash, &found, &found_match)) return false;
  if (found_match && found < map->count && map->entries[found].alive) {
    map->entries[found].value = value;
    return true;
  }
  tsp_col_map_maybe_compact(map);
  tsp_col_map_index_prepare(map);
  (void)tsp_col_map_append_raw(map, normalized, value, hash);
  return true;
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
    memset(map->index, 0, tsp_size_mul(sizeof(uint32_t), (size_t)(map->index_capacity)));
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
    if (!tsp_col_map_set_entry((TspMap *)roots[0].as.obj, roots[3], roots[4]) ||
        tsp_error_pending()) { tsp_gc_pop_roots(&frame); return roots[0]; }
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

TspValue tsp_col_map_method(TspValue receiver, const char *method,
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
    if (tsp_col_map_set_entry(map, roots[1], roots[2]) && !tsp_error_pending())
      result = roots[0];
  } else if (strcmp(method, "get") == 0) {
    TspValue key = tsp_col_normalize_key(roots[1]);
    uint64_t hash = 0;
    if (!tsp_col_key_hash(key, &hash)) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
    uint32_t index = 0;
    bool found = false;
    if (tsp_col_map_lookup(map, key, hash, &index, &found)) {
      tsp_gc_pop_roots(&frame); return tsp_undefined();
    }
    if (found && index < map->count &&
        map->entries[index].alive) {
      result = map->entries[index].value;
    }
  } else if (strcmp(method, "has") == 0) {
    TspValue key = tsp_col_normalize_key(roots[1]);
    uint64_t hash = 0;
    if (!tsp_col_key_hash(key, &hash)) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
    uint32_t index = 0;
    bool found = false;
    if (tsp_col_map_lookup(map, key, hash, &index, &found)) {
      tsp_gc_pop_roots(&frame); return tsp_undefined();
    }
    bool present = found && index < map->count && map->entries[index].alive;
    result = tsp_bool(present);
  } else if (strcmp(method, "delete") == 0) {
    TspValue key = tsp_col_normalize_key(roots[1]);
    uint64_t hash = 0;
    if (!tsp_col_key_hash(key, &hash)) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
    uint32_t index = 0;
    bool found = false;
    if (tsp_col_map_lookup(map, key, hash, &index, &found)) {
      tsp_gc_pop_roots(&frame); return tsp_undefined();
    }
    if (found && index < map->count &&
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
      (void)tsp_call_value(roots[1], 3u, call_args);
      if (tsp_error_pending()) {
        tsp_gc_pop_roots(&frame);
        return tsp_undefined();
      }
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
    uint64_t hash = 0;
    if (!tsp_col_key_hash(key, &hash)) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
    uint32_t index = 0;
    bool found = false;
    if (tsp_col_map_lookup(map, key, hash, &index, &found)) {
      tsp_gc_pop_roots(&frame); return tsp_undefined();
    }
    if (found && index < map->count && map->entries[index].alive) {
      result = map->entries[index].value;
    } else {
      if (!tsp_col_map_set_entry(map, roots[1], roots[2]) ||
          tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
      result = roots[2];
    }
  } else if (strcmp(method, "getOrInsertComputed") == 0) {
    TspValue key = tsp_col_normalize_key(roots[1]);
    roots[1] = key;
    uint64_t hash = 0;
    if (!tsp_col_key_hash(key, &hash)) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
    uint32_t index = 0;
    bool found = false;
    if (tsp_col_map_lookup(map, key, hash, &index, &found)) {
      tsp_gc_pop_roots(&frame); return tsp_undefined();
    }
    if (found && index < map->count && map->entries[index].alive) {
      result = map->entries[index].value;
    } else {
      TspValue call_args[1] = {roots[1]};
      roots[4] = tsp_call_value(roots[2], 1u, call_args);
      if (!tsp_error_pending()) {
        if (!tsp_col_map_set_entry(map, roots[1], roots[4]) ||
            tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
        result = roots[4];
      }
    }
  } else {
    tsp_trapf("Map method not found: %s", method);
  }
  tsp_gc_pop_roots(&frame);
  return result;
}

