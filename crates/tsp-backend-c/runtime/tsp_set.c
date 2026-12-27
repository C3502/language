/* Set hash-table runtime module. */
#include "tsp_runtime.h"

extern TspValue tsp_col_normalize_key(TspValue key);
extern bool tsp_col_key_hash(TspValue value, uint64_t *out_hash);
extern bool tsp_col_keys_equal(TspValue left, TspValue right, bool *out_equal);
extern uint32_t tsp_col_next_pow2(uint32_t minimum, const char *message);
static void tsp_col_set_index_rebuild(TspSet *set, uint32_t capacity) {
  if (capacity < 8u) {
    capacity = 8u;
  }
  if (capacity != set->index_capacity) {
    uint32_t *grown =
        (uint32_t *)tsp_buf_realloc_atomic(set->index, tsp_size_mul(sizeof(uint32_t), (size_t)(capacity)));
    if (grown == NULL) {
      tsp_trap("out of memory");
    }
    if (capacity > set->index_capacity) {
      tsp_gc_account_bytes(tsp_size_mul(
          sizeof(uint32_t), (size_t)(capacity - set->index_capacity)));
    } else {
      tsp_gc_release_bytes(tsp_size_mul(
          sizeof(uint32_t), (size_t)(set->index_capacity - capacity)));
    }
    set->index = grown;
    set->index_capacity = capacity;
  }
  memset(set->index, 0, tsp_size_mul(sizeof(uint32_t), (size_t)(capacity)));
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
    next = (uint32_t)tsp_size_mul(next, 2u);
  }
  TspSetEntry *grown =
      (TspSetEntry *)tsp_buf_realloc_ptrs(set->items, tsp_size_mul(sizeof(TspSetEntry), (size_t)(next)));
  if (grown == NULL) {
    tsp_trap("out of memory");
  }
  tsp_gc_account_bytes(tsp_size_mul(
      sizeof(TspSetEntry), (size_t)(next - set->capacity)));
  set->items = grown;
  set->capacity = next;
}

static void tsp_col_set_compact(TspSet *set) {
  if (set->size == 0) {
    set->count = 0;
    set->index_used = 0;
    if (set->index_capacity > 0) {
      memset(set->index, 0, tsp_size_mul(sizeof(uint32_t), (size_t)(set->index_capacity)));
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
                               uint32_t *out_index, bool *out_found) {
  *out_found = false;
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
      if (set->items[index].alive && set->items[index].hash == hash) {
        bool equal = false;
        if (!tsp_col_keys_equal(set->items[index].value, value, &equal)) {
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

static void tsp_col_set_append_raw(TspSet *set, TspValue value,
                                   uint64_t hash) {
  if (set->count == UINT32_MAX || set->size == UINT32_MAX) {
    tsp_trap("set capacity overflow");
  }
  tsp_col_set_reserve(set, set->count + 1u);
  uint32_t index = set->count;
  set->count++;
  set->items[index].value = value;
  set->items[index].hash = hash;
  set->items[index].alive = true;
  set->size++;
  tsp_col_set_index_insert(set, index, hash);
}

static bool tsp_col_set_add_entry(TspSet *set, TspValue value) {
  TspValue normalized = tsp_col_normalize_key(value);
  uint64_t hash = 0;
  if (!tsp_col_key_hash(normalized, &hash)) return false;
  uint32_t index = 0;
  bool found = false;
  if (tsp_col_set_lookup(set, normalized, hash, &index, &found)) return false;
  if (found && index < set->count && set->items[index].alive) {
    return true;
  }
  tsp_col_set_maybe_compact(set);
  tsp_col_set_index_prepare(set);
  tsp_col_set_append_raw(set, normalized, hash);
  return true;
}

static bool tsp_col_set_has_entry(TspSet *set, TspValue value) {
  TspValue normalized = tsp_col_normalize_key(value);
  uint64_t hash = 0;
  if (!tsp_col_key_hash(normalized, &hash)) return false;
  uint32_t index = 0;
  bool found = false;
  if (tsp_col_set_lookup(set, normalized, hash, &index, &found)) return false;
  return found && index < set->count && set->items[index].alive;
}

static bool tsp_col_set_delete_entry(TspSet *set, TspValue value) {
  TspValue normalized = tsp_col_normalize_key(value);
  uint64_t hash = 0;
  if (!tsp_col_key_hash(normalized, &hash)) return false;
  uint32_t index = 0;
  bool found = false;
  if (tsp_col_set_lookup(set, normalized, hash, &index, &found)) return false;
  if (!found || index >= set->count || !set->items[index].alive) {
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
    memset(set->index, 0, tsp_size_mul(sizeof(uint32_t), (size_t)(set->index_capacity)));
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
    if (!tsp_col_set_add_entry((TspSet *)roots[0].as.obj, roots[3]) ||
        tsp_error_pending()) {
      tsp_gc_pop_roots(&frame);
      return set_value;
    }
  }
  tsp_gc_pop_roots(&frame);
  return set_value;
}

static int64_t tsp_col_setlike_size(TspValue other) {
  TspValue size = tsp_member_get(other, "size");
  if (tsp_error_pending()) return 0;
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
  if (tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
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
    if (tsp_col_setlike_has(roots[1], roots[3])) {
      if (tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
    } else if (tsp_error_pending()) {
      tsp_gc_pop_roots(&frame); return tsp_undefined();
    } else if (!tsp_col_set_add_entry((TspSet *)roots[2].as.obj, roots[3]) ||
               tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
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
  if (tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
  if ((int64_t)set->size <= other_size) {
    uint32_t i = 0;
    while (i < set->count) {
      if (!set->items[i].alive) {
        i++;
        continue;
      }
      roots[3] = set->items[i].value;
      if (tsp_col_setlike_has(roots[1], roots[3])) {
        if (tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
        if (!tsp_col_set_add_entry((TspSet *)roots[2].as.obj, roots[3]) ||
            tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
      } else if (tsp_error_pending()) {
        tsp_gc_pop_roots(&frame); return tsp_undefined();
      }
      i++;
    }
  } else {
    roots[4] = tsp_col_setlike_keys_array(roots[1]);
    if (tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
    TspArray *keys = (TspArray *)roots[4].as.obj;
    for (uint32_t i = 0; i < keys->length; i++) {
      roots[3] = keys->items[i];
      if (tsp_col_set_has_entry((TspSet *)roots[0].as.obj, roots[3])) {
        if (tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
        if (!tsp_col_set_add_entry((TspSet *)roots[2].as.obj, roots[3]) ||
            tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
      } else if (tsp_error_pending()) {
        tsp_gc_pop_roots(&frame); return tsp_undefined();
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
  if (tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
  if ((int64_t)set->size <= other_size) {
    uint32_t i = 0;
    while (i < set->count && answer) {
      if (!set->items[i].alive) {
        i++;
        continue;
      }
      roots[2] = set->items[i].value;
      if (tsp_col_setlike_has(roots[1], roots[2])) {
        if (tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
        answer = false;
      } else if (tsp_error_pending()) {
        tsp_gc_pop_roots(&frame); return tsp_undefined();
      }
      i++;
    }
  } else {
    roots[3] = tsp_col_setlike_keys_array(roots[1]);
    if (tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
    TspArray *keys = (TspArray *)roots[3].as.obj;
    for (uint32_t i = 0; i < keys->length && answer; i++) {
      roots[2] = keys->items[i];
      if (tsp_col_set_has_entry((TspSet *)roots[0].as.obj, roots[2])) {
        if (tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
        answer = false;
      } else if (tsp_error_pending()) {
        tsp_gc_pop_roots(&frame); return tsp_undefined();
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
  if (tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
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
        if (tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
        answer = false;
      } else if (tsp_error_pending()) {
        tsp_gc_pop_roots(&frame); return tsp_undefined();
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
  if (tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
  bool answer = true;
  if ((int64_t)set->size < other_size) {
    answer = false;
  } else {
    roots[3] = tsp_col_setlike_keys_array(roots[1]);
    if (tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
    TspArray *keys = (TspArray *)roots[3].as.obj;
    for (uint32_t i = 0; i < keys->length && answer; i++) {
      roots[2] = keys->items[i];
      if (!tsp_col_set_has_entry((TspSet *)roots[0].as.obj, roots[2])) {
        if (tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
        answer = false;
      } else if (tsp_error_pending()) {
        tsp_gc_pop_roots(&frame); return tsp_undefined();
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
    if (tsp_col_setlike_has(roots[1], roots[3])) {
      if (tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
    } else if (tsp_error_pending()) {
      tsp_gc_pop_roots(&frame); return tsp_undefined();
    } else if (!tsp_col_set_add_entry((TspSet *)roots[2].as.obj, roots[3]) ||
               tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
    i++;
  }
  roots[4] = tsp_col_setlike_keys_array(roots[1]);
  if (tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
  TspArray *keys = (TspArray *)roots[4].as.obj;
  for (uint32_t j = 0; j < keys->length; j++) {
    roots[3] = keys->items[j];
    if (tsp_col_set_has_entry((TspSet *)roots[0].as.obj, roots[3])) {
      if (tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
    } else if (tsp_error_pending()) {
      tsp_gc_pop_roots(&frame); return tsp_undefined();
    } else if (!tsp_col_set_add_entry((TspSet *)roots[2].as.obj, roots[3]) ||
               tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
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
  if (tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
  TspArray *keys = (TspArray *)roots[3].as.obj;
  for (uint32_t i = 0; i < keys->length; i++) {
    roots[4] = keys->items[i];
    if (!tsp_col_set_add_entry((TspSet *)roots[2].as.obj, roots[4]) ||
        tsp_error_pending()) { tsp_gc_pop_roots(&frame); return tsp_undefined(); }
  }
  tsp_gc_pop_roots(&frame);
  return roots[2];
}

TspValue tsp_col_set_method(TspValue receiver, const char *method,
                                   uint32_t argc, TspValue *args) {
  TspSet *set = (TspSet *)receiver.as.obj;
  TspValue roots[4] = {receiver, argc > 0 ? args[0] : tsp_undefined(),
                       argc > 1 ? args[1] : tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  TspValue result = tsp_undefined();
  if (strcmp(method, "add") == 0) {
    if (tsp_col_set_add_entry(set, roots[1]) && !tsp_error_pending())
      result = roots[0];
  } else if (strcmp(method, "has") == 0) {
    bool has = tsp_col_set_has_entry(set, roots[1]);
    if (!tsp_error_pending()) result = tsp_bool(has);
  } else if (strcmp(method, "delete") == 0) {
    bool deleted = tsp_col_set_delete_entry(set, roots[1]);
    if (!tsp_error_pending()) result = tsp_bool(deleted);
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
      (void)tsp_call_value(roots[1], 3u, call_args);
      if (tsp_error_pending()) {
        tsp_gc_pop_roots(&frame);
        return tsp_undefined();
      }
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

