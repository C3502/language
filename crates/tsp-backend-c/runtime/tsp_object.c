/*
 * Heap objects, closures, boxes, bound methods, enums, equality/comparison
 * protocols, and runtime type information (instanceof / checked casts).
 *
 * Instance method extraction is cached on the receiver so that extracting the
 * same method from the same instance twice returns the identical
 * TspBoundMethod object, making `a.inc === a.inc` evaluate to true.
 */

#include "tsp_runtime.h"

/*
 * Class metadata registry: a dynamically growing open-addressing table keyed
 * by `type_id`.  Registration appends/replaces entries without any fixed
 * class-count limit and lookups stay O(1) instead of scanning every class.
 */
typedef struct {
  const TspClassMeta *meta;
  uint32_t type_id;
} TspClassSlot;

static TspClassSlot *tsp_class_slots = NULL;
static size_t tsp_class_capacity = 0;
static size_t tsp_class_count = 0;

static size_t tsp_class_hash(uint32_t type_id, size_t mask) {
  return ((size_t)type_id * (size_t)2654435761u) & mask;
}

static void tsp_class_registry_grow(void) {
  size_t next_capacity = tsp_class_capacity == 0 ? 16u : tsp_class_capacity;
  if (tsp_class_capacity != 0) {
    if (next_capacity > SIZE_MAX / 2u / sizeof(TspClassSlot)) {
      tsp_trap("too many classes registered");
    }
    next_capacity *= 2u;
  }
  TspClassSlot *next =
      (TspClassSlot *)tsp_buf_calloc_ptrs(next_capacity, sizeof(TspClassSlot));
  if (next == NULL) {
    tsp_trap("out of memory");
  }
  if (tsp_class_slots != NULL) {
    size_t next_mask = next_capacity - 1u;
    for (size_t i = 0; i < tsp_class_capacity; i++) {
      if (tsp_class_slots[i].meta == NULL) {
        continue;
      }
      size_t slot = tsp_class_hash(tsp_class_slots[i].type_id, next_mask);
      while (next[slot].meta != NULL) {
        slot = (slot + 1u) & next_mask;
      }
      next[slot] = tsp_class_slots[i];
    }
    tsp_buf_free_ptrs_accounted(
        tsp_class_slots, tsp_size_mul(tsp_class_capacity, sizeof(TspClassSlot)));
  }
  tsp_class_slots = next;
  tsp_class_capacity = next_capacity;
}

void tsp_register_class_meta(const TspClassMeta *meta) {
  if (tsp_class_capacity == 0 ||
      tsp_class_count + 1u > tsp_class_capacity / 2u) {
    tsp_class_registry_grow();
  }
  size_t mask = tsp_class_capacity - 1u;
  size_t slot = tsp_class_hash(meta->type_id, mask);
  while (tsp_class_slots[slot].meta != NULL &&
         tsp_class_slots[slot].type_id != meta->type_id) {
    slot = (slot + 1u) & mask;
  }
  if (tsp_class_slots[slot].meta == NULL) {
    tsp_class_slots[slot].type_id = meta->type_id;
    tsp_class_count++;
  }
  tsp_class_slots[slot].meta = meta;
}

const TspClassMeta *tsp_class_meta_by_id(uint32_t type_id) {
  if (tsp_class_capacity == 0) {
    return NULL;
  }
  size_t mask = tsp_class_capacity - 1u;
  size_t slot = tsp_class_hash(type_id, mask);
  while (tsp_class_slots[slot].meta != NULL) {
    if (tsp_class_slots[slot].type_id == type_id) {
      return tsp_class_slots[slot].meta;
    }
    slot = (slot + 1u) & mask;
  }
  return NULL;
}

const TspClassMeta *tsp_class_meta_for_value(TspValue value) {
  if (value.tag != TSP_VAL_OBJ || value.as.obj == NULL) {
    return NULL;
  }
  if (value.as.obj->kind == TSP_OBJ_OBJECT) {
    return ((TspObject *)value.as.obj)->meta;
  }
  if (value.as.obj->kind == TSP_OBJ_CLASS) {
    return ((TspClass *)value.as.obj)->meta;
  }
  return NULL;
}

TspValue tsp_obj_new(const TspClassMeta *meta) {
  TspObject *object = (TspObject *)tsp_alloc(sizeof(TspObject));
  object->header.kind = TSP_OBJ_OBJECT;
  object->header.type_id = meta->type_id;
  object->meta = meta;
  object->fields = NULL;
  object->field_count = 0;
  object->field_capacity = 0;
  object->bound_cache = NULL;
  object->bound_count = 0;
  object->bound_capacity = 0;
  return tsp_obj(&object->header);
}

TspValue tsp_class_new(const TspClassMeta *meta) {
  TspClass *class_value = (TspClass *)tsp_alloc(sizeof(TspClass));
  class_value->header.kind = TSP_OBJ_CLASS;
  class_value->header.type_id = meta->type_id;
  class_value->meta = meta;
  class_value->fields = NULL;
  class_value->field_count = 0;
  class_value->field_capacity = 0;
  return tsp_obj(&class_value->header);
}

TspValue tsp_box_new(TspValue initial) {
  TspBox *box = (TspBox *)tsp_alloc(sizeof(TspBox));
  box->header.kind = TSP_OBJ_BOX;
  box->header.type_id = 0;
  box->value = initial;
  return tsp_obj(&box->header);
}

TspValue tsp_box_get(TspValue box_value) {
  if (!tsp_is_obj_kind(box_value, TSP_OBJ_BOX)) {
    tsp_trap("expected a capture box");
  }
  return ((TspBox *)box_value.as.obj)->value;
}

void tsp_box_set(TspValue box_value, TspValue value) {
  if (!tsp_is_obj_kind(box_value, TSP_OBJ_BOX)) {
    tsp_trap("expected a capture box");
  }
  ((TspBox *)box_value.as.obj)->value = value;
}

TspValue tsp_closure_new(TspFn fn, uint32_t capture_count, TspValue *captures) {
  TspClosure *closure = (TspClosure *)tsp_alloc(sizeof(TspClosure));
  closure->header.kind = TSP_OBJ_CLOSURE;
  closure->header.type_id = 0;
  closure->fn = fn;
  closure->capture_count = capture_count;
  closure->captures = NULL;
  if (capture_count > 0) {
    closure->captures = (TspValue *)tsp_buf_alloc_ptrs(
        tsp_size_mul(sizeof(TspValue), (size_t)capture_count));
    if (closure->captures == NULL) {
      tsp_trap("out of memory");
    }
    memcpy(closure->captures, captures,
           tsp_size_mul(sizeof(TspValue), (size_t)capture_count));
  }
  return tsp_obj(&closure->header);
}

TspValue tsp_call_value(TspValue callee, uint32_t argc, TspValue *args) {
  if (tsp_is_obj_kind(callee, TSP_OBJ_CLOSURE)) {
    TspClosure *closure = (TspClosure *)callee.as.obj;
    return closure->fn(tsp_undefined(), closure, argc, args);
  }
  if (tsp_is_obj_kind(callee, TSP_OBJ_BOUND_METHOD)) {
    TspBoundMethod *bound = (TspBoundMethod *)callee.as.obj;
    if (bound->overloads != NULL) {
      if (argc != 1 || args[0].tag != TSP_VAL_INT || args[0].as.i < 0) {
        tsp_trap("invalid overload projection");
      }
      for (int64_t index = 0; bound->overloads[index] != NULL; index++) {
        if (index == args[0].as.i) {
          const char *slot = bound->overloads[index];
          return bound->start_meta == NULL
                     ? tsp_member_get(bound->receiver, slot)
                     : tsp_member_get_super(bound->receiver, bound->start_meta, slot);
        }
      }
      tsp_trap("invalid overload projection");
    }
    if (bound->start_meta != NULL) {
      TspValue self = bound->receiver;
      const TspClassMeta *meta = bound->start_meta;
      while (meta != NULL) {
        const TspMethodEntry *entries =
            bound->is_static ? meta->static_methods : meta->methods;
        uint32_t count =
            bound->is_static ? meta->static_method_count : meta->method_count;
        for (uint32_t i = 0; i < count; i++) {
          const TspMethodEntry *entry = &entries[i];
          if (strcmp(entry->name, bound->name) == 0 &&
              argc >= entry->min_args && argc <= entry->max_args) {
            return entry->fn(self, NULL, argc, args);
          }
        }
        meta = meta->parent_type_id == 0
                   ? NULL
                   : tsp_class_meta_by_id(meta->parent_type_id);
      }
      tsp_trap("super method not found");
    }
    return tsp_call_method(bound->receiver, bound->name, argc, args);
  }
  if (tsp_is_obj_kind(callee, TSP_OBJ_BUILTIN)) {
    return tsp_call_builtin_value(callee, argc, args);
  }
  tsp_trap("value is not callable");
}

static bool tsp_same_slots(const char *const *left, const char *const *right) {
  if (left == right) return true;
  if (left == NULL || right == NULL) return false;
  while (*left != NULL && *right != NULL && strcmp(*left, *right) == 0) {
    left++;
    right++;
  }
  return *left == NULL && *right == NULL;
}

static TspValue tsp_bind_method(TspValue receiver, const char *name,
                                const TspClassMeta *base,
                                const char *const *overloads,
                                bool is_static) {
  TspObject *object = tsp_is_obj_kind(receiver, TSP_OBJ_OBJECT)
                          ? (TspObject *)receiver.as.obj : NULL;
  if (object != NULL) {
    for (uint32_t i = 0; i < object->bound_count; i++) {
      TspBoundMethod *bound = object->bound_cache[i];
      if (bound->start_meta == base &&
          (name == NULL ? bound->name == NULL && tsp_same_slots(bound->overloads, overloads)
                        : bound->name != NULL && strcmp(bound->name, name) == 0)) {
        return tsp_obj(&bound->header);
      }
    }
    if (object->bound_count == object->bound_capacity) {
      if (object->bound_capacity > UINT32_MAX / 2u) {
        tsp_trap("bound method capacity overflow");
      }
      uint32_t next_capacity =
          object->bound_capacity == 0 ? 4u : object->bound_capacity * 2u;
      TspBoundMethod **next = (TspBoundMethod **)tsp_buf_realloc_ptrs(
          object->bound_cache,
          tsp_size_mul(sizeof(TspBoundMethod *), (size_t)next_capacity));
      if (next == NULL) tsp_trap("out of memory");
      tsp_gc_account_bytes(
          tsp_size_mul(sizeof(TspBoundMethod *),
                       (size_t)(next_capacity - object->bound_capacity)));
      object->bound_cache = next;
      object->bound_capacity = next_capacity;
    }
  }
  TspBoundMethod *bound = (TspBoundMethod *)tsp_alloc(sizeof(TspBoundMethod));
  bound->header.kind = TSP_OBJ_BOUND_METHOD;
  bound->header.type_id = 0;
  bound->receiver = receiver;
  bound->name = name;
  bound->start_meta = base;
  bound->overloads = overloads;
  bound->is_static = is_static;
  if (object != NULL) object->bound_cache[object->bound_count++] = bound;
  return tsp_obj(&bound->header);
}

TspValue tsp_get_bound_method(TspValue receiver, const char *name) {
  return tsp_bind_method(receiver, name, NULL, NULL, false);
}

TspValue tsp_get_method_group(TspValue receiver, const TspClassMeta *base,
                              const char *const *slots) {
  if (tsp_is_nullish(receiver)) tsp_trap("cannot bind a method of null or undefined");
  return tsp_bind_method(receiver, NULL, base, slots, false);
}

TspValue tsp_get_static_method_group(TspValue receiver,
                                     const TspClassMeta *base,
                                     const char *const *slots) {
  if (tsp_is_nullish(receiver)) tsp_trap("cannot bind a method of null or undefined");
  return tsp_bind_method(receiver, NULL, base, slots, true);
}

static const TspMethodEntry *tsp_find_method_in(const TspClassMeta *meta,
                                                const char *name,
                                                uint32_t argc) {
  while (meta != NULL) {
    for (uint32_t i = 0; i < meta->method_count; i++) {
      const TspMethodEntry *entry = &meta->methods[i];
      if (strcmp(entry->name, name) == 0 && argc >= entry->min_args &&
          argc <= entry->max_args) {
        return entry;
      }
    }
    meta = meta->parent_type_id == 0
               ? NULL
               : tsp_class_meta_by_id(meta->parent_type_id);
  }
  return NULL;
}

static const TspMethodEntry *tsp_find_static_method_in(const TspClassMeta *meta,
                                                       const char *name,
                                                       uint32_t argc) {
  while (meta != NULL) {
    for (uint32_t i = 0; i < meta->static_method_count; i++) {
      const TspMethodEntry *entry = &meta->static_methods[i];
      if (strcmp(entry->name, name) == 0 && argc >= entry->min_args &&
          argc <= entry->max_args) {
        return entry;
      }
    }
    meta = meta->parent_type_id == 0
               ? NULL
               : tsp_class_meta_by_id(meta->parent_type_id);
  }
  return NULL;
}

static char *tsp_accessor_name(const char *prefix, const char *name) {
  size_t prefix_len = strlen(prefix);
  size_t name_len = strlen(name);
  size_t full_bytes = tsp_size_add(tsp_size_add(prefix_len, name_len), 1u);
  char *full = (char *)tsp_buf_alloc_atomic(full_bytes);
  if (full == NULL) {
    tsp_trap("out of memory");
  }
  memcpy(full, prefix, prefix_len);
  memcpy(full + prefix_len, name, name_len + 1u);
  return full;
}

static const TspMethodEntry *tsp_find_accessor_in(const TspClassMeta *meta,
                                                  const char *prefix,
                                                  const char *name,
                                                  uint32_t argc) {
  char *full = tsp_accessor_name(prefix, name);
  const TspMethodEntry *entry = tsp_find_method_in(meta, full, argc);
  tsp_buf_free_atomic_accounted(full, strlen(full) + 1u);
  return entry;
}

static const TspMethodEntry *tsp_find_static_accessor_in(
    const TspClassMeta *meta, const char *prefix, const char *name,
    uint32_t argc) {
  char *full = tsp_accessor_name(prefix, name);
  const TspMethodEntry *entry = tsp_find_static_method_in(meta, full, argc);
  tsp_buf_free_atomic_accounted(full, strlen(full) + 1u);
  return entry;
}

static bool tsp_has_method_named(const TspClassMeta *meta, const char *name) {
  while (meta != NULL) {
    for (uint32_t i = 0; i < meta->method_count; i++) {
      if (strcmp(meta->methods[i].name, name) == 0) {
        return true;
      }
    }
    meta = meta->parent_type_id == 0
               ? NULL
               : tsp_class_meta_by_id(meta->parent_type_id);
  }
  return false;
}

bool tsp_has_instance_method(TspValue value, const char *name) {
  if (!tsp_is_obj_kind(value, TSP_OBJ_OBJECT)) {
    return false;
  }
  TspObject *object = (TspObject *)value.as.obj;
  return tsp_has_method_named(object->meta, name);
}

static bool tsp_has_static_method_named(const TspClassMeta *meta,
                                        const char *name) {
  while (meta != NULL) {
    for (uint32_t i = 0; i < meta->static_method_count; i++) {
      if (strcmp(meta->static_methods[i].name, name) == 0) {
        return true;
      }
    }
    meta = meta->parent_type_id == 0
               ? NULL
               : tsp_class_meta_by_id(meta->parent_type_id);
  }
  return false;
}

static bool tsp_has_own_static_method_named(const TspClassMeta *meta,
                                            const char *name) {
  if (meta == NULL) return false;
  for (uint32_t i = 0; i < meta->static_method_count; i++) {
    if (strcmp(meta->static_methods[i].name, name) == 0) {
      return true;
    }
  }
  return false;
}

static bool tsp_find_field(const TspObject *object, const char *name,
                           uint32_t *index) {
  for (uint32_t i = 0; i < object->field_count; i++) {
    if (strcmp(object->fields[i].name, name) == 0) {
      if (index != NULL) {
        *index = i;
      }
      return true;
    }
  }
  return false;
}

static bool tsp_find_static_field(const TspClassMeta *meta, const char *name,
                                  const TspClassMeta **owner,
                                  uint32_t *index) {
  while (meta != NULL) {
    for (uint32_t i = 0; i < meta->static_field_count; i++) {
      if (strcmp(meta->static_fields[i].name, name) == 0) {
        if (owner != NULL) {
          *owner = meta;
        }
        if (index != NULL) {
          *index = meta->static_fields[i].index;
        }
        return true;
      }
    }
    meta = meta->parent_type_id == 0
               ? NULL
               : tsp_class_meta_by_id(meta->parent_type_id);
  }
  return false;
}

static bool tsp_find_own_static_field(const TspClassMeta *meta,
                                      const char *name, uint32_t *index) {
  if (meta == NULL) return false;
  for (uint32_t i = 0; i < meta->static_field_count; i++) {
    if (strcmp(meta->static_fields[i].name, name) == 0) {
      if (index != NULL) *index = meta->static_fields[i].index;
      return true;
    }
  }
  return false;
}

static bool tsp_find_class_field(const TspClass *class_value, const char *name,
                                 uint32_t *index) {
  for (uint32_t i = 0; i < class_value->field_count; i++) {
    if (strcmp(class_value->fields[i].name, name) == 0) {
      if (index != NULL) *index = i;
      return true;
    }
  }
  return false;
}

static void tsp_class_append_field(TspClass *class_value, const char *name,
                                   TspValue value) {
  if (class_value->field_count == class_value->field_capacity) {
    if (class_value->field_capacity > UINT32_MAX / 2u) {
      tsp_trap("static field capacity overflow");
    }
    uint32_t next_capacity =
        class_value->field_capacity == 0 ? 4u : class_value->field_capacity * 2u;
    TspField *next = (TspField *)tsp_buf_realloc_ptrs(
        class_value->fields,
        tsp_size_mul(sizeof(TspField), (size_t)next_capacity));
    if (next == NULL) tsp_trap("out of memory");
    tsp_gc_account_bytes(
        tsp_size_mul(sizeof(TspField),
                     (size_t)(next_capacity - class_value->field_capacity)));
    class_value->fields = next;
    class_value->field_capacity = next_capacity;
  }
  class_value->fields[class_value->field_count].name = name;
  class_value->fields[class_value->field_count].value = value;
  class_value->field_count++;
}

static void tsp_class_set_dynamic_field(TspClass *class_value, const char *name,
                                        TspValue value) {
  uint32_t index = 0;
  if (tsp_find_class_field(class_value, name, &index)) {
    class_value->fields[index].value = value;
    return;
  }
  tsp_class_append_field(class_value, name, value);
}

static bool tsp_try_get_async_member(TspValue receiver, const char *name, TspValue *out) {
  if (receiver.tag != TSP_VAL_OBJ || receiver.as.obj == NULL) return false;
  TspHeader *header = receiver.as.obj;
  if (header->kind == TSP_OBJ_ABORT_CONTROLLER &&
      strcmp(name, "signal") == 0) {
    *out = tsp_obj(&((TspAbortController *)header)->signal->header);
    return true;
  }
  if (header->kind == TSP_OBJ_ABORT_SIGNAL) {
    TspAbortSignal *signal = (TspAbortSignal *)header;
    if (strcmp(name, "aborted") == 0) { *out = tsp_bool(signal->aborted); return true; }
    if (strcmp(name, "reason") == 0) { *out = signal->reason; return true; }
  }
  if (header->kind == TSP_OBJ_TIMER && strcmp(name, "active") == 0) {
    *out = tsp_bool(((TspTimer *)header)->active);
    return true;
  }
  return false;
}

TspValue tsp_member_get(TspValue object_value, const char *name) {
  if (tsp_is_nullish(object_value)) {
    tsp_trap("cannot read a member of null or undefined");
  }
  if (tsp_is_obj_kind(object_value, TSP_OBJ_OBJECT)) {
    TspObject *object = (TspObject *)object_value.as.obj;
    uint32_t index = 0;
    if (tsp_find_field(object, name, &index)) {
      return object->fields[index].value;
    }
    const TspMethodEntry *getter =
        tsp_find_accessor_in(object->meta, "get_", name, 0u);
    if (getter != NULL) {
      return getter->fn(object_value, NULL, 0u, NULL);
    }
    if (tsp_has_method_named(object->meta, name)) {
      return tsp_get_bound_method(object_value, name);
    }
    return tsp_undefined();
  }
  if (tsp_is_obj_kind(object_value, TSP_OBJ_CLASS)) {
    TspClass *class_value = (TspClass *)object_value.as.obj;
    uint32_t field_index = 0;
    if (tsp_find_class_field(class_value, name, &field_index)) {
      return class_value->fields[field_index].value;
    }
    uint32_t index = 0;
    if (tsp_find_own_static_field(class_value->meta, name, &index)) {
      return class_value->meta->static_values[index];
    }
    if (tsp_has_own_static_method_named(class_value->meta, name)) {
      return tsp_bind_method(object_value, name, class_value->meta, NULL, true);
    }
    const TspMethodEntry *getter =
        tsp_find_static_accessor_in(class_value->meta, "get_", name, 0u);
    if (getter != NULL) {
      return getter->fn(object_value, NULL, 0u, NULL);
    }
    const TspClassMeta *cursor = class_value->meta->parent_type_id == 0
                                     ? NULL
                                     : tsp_class_meta_by_id(
                                           class_value->meta->parent_type_id);
    while (cursor != NULL) {
      if (tsp_find_own_static_field(cursor, name, &index)) {
        return cursor->static_values[index];
      }
      if (tsp_has_own_static_method_named(cursor, name)) {
        return tsp_bind_method(object_value, name, cursor, NULL, true);
      }
      cursor = cursor->parent_type_id == 0
                   ? NULL
                   : tsp_class_meta_by_id(cursor->parent_type_id);
    }
    return tsp_undefined();
  }
  if (tsp_is_obj_kind(object_value, TSP_OBJ_BUILTIN)) {
    return tsp_builtin_member(object_value, name);
  }
  if (tsp_is_obj_kind(object_value, TSP_OBJ_STRING)) {
    if (strcmp(name, "length") == 0) {
      return tsp_int((int64_t)((TspString *)object_value.as.obj)->length);
    }
    return tsp_get_bound_method(object_value, name);
  }
  if (tsp_is_obj_kind(object_value, TSP_OBJ_ARRAY)) {
    TspArray *array = (TspArray *)object_value.as.obj;
    if (strcmp(name, "length") == 0) {
      return tsp_int((int64_t)array->length);
    }
    if (array->regexp_match) {
      if (array->regexp_index == INT64_MIN) {
        if (strcmp(name, "groups") == 0) return array->regexp_groups;
        if (strcmp(name, "index") == 0 || strcmp(name, "input") == 0 ||
            strcmp(name, "indices") == 0) {
          return tsp_undefined();
        }
      } else {
        if (strcmp(name, "index") == 0) return tsp_int(array->regexp_index);
        if (strcmp(name, "input") == 0) return array->regexp_input;
        if (strcmp(name, "groups") == 0) return array->regexp_groups;
        if (strcmp(name, "indices") == 0) return array->regexp_indices;
      }
    }
    return tsp_get_bound_method(object_value, name);
  }
  if (tsp_is_obj_kind(object_value, TSP_OBJ_TUPLE)) {
    if (strcmp(name, "length") == 0) {
      return tsp_int((int64_t)((TspTuple *)object_value.as.obj)->length);
    }
    return tsp_get_bound_method(object_value, name);
  }
  if (tsp_is_obj_kind(object_value, TSP_OBJ_MAP)) {
    if (strcmp(name, "size") == 0) {
      return tsp_int((int64_t)((TspMap *)object_value.as.obj)->size);
    }
    return tsp_get_bound_method(object_value, name);
  }
  if (tsp_is_obj_kind(object_value, TSP_OBJ_SET)) {
    if (strcmp(name, "size") == 0) {
      return tsp_int((int64_t)((TspSet *)object_value.as.obj)->size);
    }
    return tsp_get_bound_method(object_value, name);
  }
  if (tsp_is_obj_kind(object_value, TSP_OBJ_ITERATOR) ||
      tsp_is_obj_kind(object_value, TSP_OBJ_GENERATOR)) {
    return tsp_get_bound_method(object_value, name);
  }
  if (tsp_is_obj_kind(object_value, TSP_OBJ_PROMISE)) {
    return tsp_get_bound_method(object_value, name);
  }
  {
    TspValue member = tsp_undefined();
    if (tsp_try_get_async_member(object_value, name, &member)) {
      return member;
    }
  }
  if (tsp_is_obj_kind(object_value, TSP_OBJ_REGEXP)) {
    TspRegExp *regexp = (TspRegExp *)object_value.as.obj;
    if (strcmp(name, "source") == 0) return regexp->source;
    if (strcmp(name, "flags") == 0) return regexp->flags;
    if (strcmp(name, "lastIndex") == 0) return tsp_int(regexp->last_index);
    TspString *flags = (TspString *)regexp->flags.as.obj;
    const char *single = NULL;
    if (strcmp(name, "global") == 0) single = "g";
    if (strcmp(name, "ignoreCase") == 0) single = "i";
    if (strcmp(name, "multiline") == 0) single = "m";
    if (strcmp(name, "dotAll") == 0) single = "s";
    if (strcmp(name, "unicode") == 0) single = "u";
    if (strcmp(name, "sticky") == 0) single = "y";
    if (single != NULL) return tsp_bool(strchr(flags->bytes, single[0]) != NULL);
    if (strcmp(name, "hasIndices") == 0)
      return tsp_bool(strchr(flags->bytes, 'd') != NULL);
    if (strcmp(name, "unicodeSets") == 0)
      return tsp_bool(strchr(flags->bytes, 'v') != NULL);
    return tsp_get_bound_method(object_value, name);
  }
  if (tsp_is_obj_kind(object_value, TSP_OBJ_ERROR)) {
    TspError *error = (TspError *)object_value.as.obj;
    if (strcmp(name, "name") == 0) {
      return error->name;
    }
    if (strcmp(name, "message") == 0) {
      return error->message;
    }
    if (strcmp(name, "cause") == 0) {
      return error->cause;
    }
    if (strcmp(name, "stack") == 0) {
      return error->stack;
    }
    if (strcmp(name, "errors") == 0) {
      return error->errors;
    }
    return tsp_get_bound_method(object_value, name);
  }
  return tsp_get_bound_method(object_value, name);
}

void tsp_member_set(TspValue object_value, const char *name, TspValue value) {
  if (tsp_is_nullish(object_value)) {
    tsp_trap("cannot set a member of null or undefined");
  }
  if (tsp_is_obj_kind(object_value, TSP_OBJ_OBJECT)) {
    TspObject *object = (TspObject *)object_value.as.obj;
    uint32_t index = 0;
    if (tsp_find_field(object, name, &index)) {
      object->fields[index].value = value;
      return;
    }
    const TspMethodEntry *setter =
        tsp_find_accessor_in(object->meta, "set_", name, 1u);
    if (setter != NULL) {
      TspValue args[1] = {value};
      setter->fn(object_value, NULL, 1u, args);
      return;
    }
    if (object->field_count == object->field_capacity) {
      if (object->field_capacity > UINT32_MAX / 2u) {
        tsp_trap("field capacity overflow");
      }
      uint32_t next_capacity =
          object->field_capacity == 0 ? 4u : object->field_capacity * 2u;
      TspField *next = (TspField *)tsp_buf_realloc_ptrs(
          object->fields,
          tsp_size_mul(sizeof(TspField), (size_t)next_capacity));
      if (next == NULL) {
        tsp_trap("out of memory");
      }
      tsp_gc_account_bytes(
          tsp_size_mul(sizeof(TspField),
                       (size_t)(next_capacity - object->field_capacity)));
      object->fields = next;
      object->field_capacity = next_capacity;
    }
    object->fields[object->field_count].name = name;
    object->fields[object->field_count].value = value;
    object->field_count++;
    return;
  }
  if (tsp_is_obj_kind(object_value, TSP_OBJ_CLASS)) {
    TspClass *class_value = (TspClass *)object_value.as.obj;
    uint32_t field_index = 0;
    if (tsp_find_class_field(class_value, name, &field_index)) {
      class_value->fields[field_index].value = value;
      return;
    }
    uint32_t index = 0;
    if (tsp_find_own_static_field(class_value->meta, name, &index)) {
      class_value->meta->static_values[index] = value;
      return;
    }
    if (tsp_has_own_static_method_named(class_value->meta, name)) {
      // A method is an own data property on a JavaScript class constructor;
      // assignment replaces it on the receiver instead of consulting setters.
      tsp_class_set_dynamic_field(class_value, name, value);
      return;
    }
    const TspMethodEntry *setter =
        tsp_find_static_accessor_in(class_value->meta, "set_", name, 1u);
    if (setter != NULL) {
      TspValue args[1] = {value};
      setter->fn(object_value, NULL, 1u, args);
      return;
    }
    if (tsp_find_static_field(class_value->meta, name, NULL, NULL) ||
        tsp_find_static_accessor_in(class_value->meta, "get_", name, 0u) != NULL ||
        tsp_has_static_method_named(class_value->meta, name)) {
      // JavaScript assignment creates an own property on the receiver when the
      // matching member lives on a base class, shadowing the inherited value.
      tsp_class_set_dynamic_field(class_value, name, value);
      return;
    }
    tsp_trap("unknown static field");
  }
  if (tsp_is_obj_kind(object_value, TSP_OBJ_ERROR)) {
    TspError *error = (TspError *)object_value.as.obj;
    if (strcmp(name, "name") == 0) {
      error->name = value;
      return;
    }
    if (strcmp(name, "message") == 0) {
      error->message = value;
      return;
    }
    if (strcmp(name, "cause") == 0) {
      error->cause = value;
      return;
    }
    if (strcmp(name, "stack") == 0) {
      error->stack = value;
      return;
    }
    if (strcmp(name, "errors") == 0) {
      error->errors = value;
      return;
    }
  }
  if (tsp_is_obj_kind(object_value, TSP_OBJ_REGEXP) &&
      strcmp(name, "lastIndex") == 0 && value.tag == TSP_VAL_INT) {
    ((TspRegExp *)object_value.as.obj)->last_index = value.as.i;
    return;
  }
  tsp_trap("member is not writable");
}

TspValue tsp_member_get_super(TspValue self, const TspClassMeta *base,
                              const char *name) {
  if (base == NULL) {
    return tsp_undefined();
  }
  if (tsp_is_obj_kind(self, TSP_OBJ_OBJECT)) {
    const TspMethodEntry *getter =
        tsp_find_accessor_in(base, "get_", name, 0u);
    if (getter != NULL) {
      return getter->fn(self, NULL, 0u, NULL);
    }
    if (tsp_has_method_named(base, name)) {
      return tsp_bind_method(self, name, base, NULL, false);
    }
    return tsp_member_get(self, name);
  }
  if (tsp_is_obj_kind(self, TSP_OBJ_CLASS)) {
    const TspMethodEntry *getter =
        tsp_find_static_accessor_in(base, "get_", name, 0u);
    if (getter != NULL) {
      return getter->fn(self, NULL, 0u, NULL);
    }
    const TspClassMeta *cursor = base;
    while (cursor != NULL) {
      if (tsp_find_own_static_field(cursor, name, NULL)) {
        // The JS runtime delegates static data fields to the receiver's own
        // lookup, so a derived static field (or a field created by an earlier
        // `super.x = v` assignment) shadows the base class storage.
        return tsp_member_get(self, name);
      }
      if (tsp_has_own_static_method_named(cursor, name)) {
        return tsp_bind_method(self, name, cursor, NULL, true);
      }
      cursor = cursor->parent_type_id == 0
                   ? NULL
                   : tsp_class_meta_by_id(cursor->parent_type_id);
    }
    return tsp_member_get(self, name);
  }
  return tsp_undefined();
}

void tsp_member_set_super(TspValue self, const TspClassMeta *base,
                          const char *name, TspValue value) {
  if (base == NULL) {
    tsp_trap("member is not writable");
  }
  if (tsp_is_obj_kind(self, TSP_OBJ_OBJECT)) {
    TspObject *object = (TspObject *)self.as.obj;
    const TspMethodEntry *setter =
        tsp_find_accessor_in(base, "set_", name, 1u);
    if (setter != NULL) {
      TspValue args[1] = {value};
      setter->fn(self, NULL, 1u, args);
      return;
    }
    uint32_t index = 0;
    if (tsp_find_field(object, name, &index)) {
      object->fields[index].value = value;
      return;
    }
    const TspMethodEntry *receiver_setter =
        tsp_find_accessor_in(object->meta, "set_", name, 1u);
    if (receiver_setter != NULL) {
      TspValue args[1] = {value};
      receiver_setter->fn(self, NULL, 1u, args);
      return;
    }
    if (object->field_count == object->field_capacity) {
      if (object->field_capacity > UINT32_MAX / 2u) {
        tsp_trap("field capacity overflow");
      }
      uint32_t next_capacity =
          object->field_capacity == 0 ? 4u : object->field_capacity * 2u;
      TspField *next = (TspField *)tsp_buf_realloc_ptrs(
          object->fields,
          tsp_size_mul(sizeof(TspField), (size_t)next_capacity));
      if (next == NULL) {
        tsp_trap("out of memory");
      }
      tsp_gc_account_bytes(
          tsp_size_mul(sizeof(TspField),
                       (size_t)(next_capacity - object->field_capacity)));
      object->fields = next;
      object->field_capacity = next_capacity;
    }
    object->fields[object->field_count].name = name;
    object->fields[object->field_count].value = value;
    object->field_count++;
    return;
  }
  if (tsp_is_obj_kind(self, TSP_OBJ_CLASS)) {
    TspClass *class_value = (TspClass *)self.as.obj;
    const TspMethodEntry *setter =
        tsp_find_static_accessor_in(base, "set_", name, 1u);
    if (setter != NULL) {
      TspValue args[1] = {value};
      setter->fn(self, NULL, 1u, args);
      return;
    }
    uint32_t own_index = 0;
    if (tsp_find_own_static_field(class_value->meta, name, &own_index)) {
      class_value->meta->static_values[own_index] = value;
      return;
    }
    uint32_t field_index = 0;
    if (tsp_find_class_field(class_value, name, &field_index)) {
      class_value->fields[field_index].value = value;
      return;
    }
    if (tsp_has_own_static_method_named(class_value->meta, name)) {
      tsp_class_set_dynamic_field(class_value, name, value);
      return;
    }
    const TspMethodEntry *receiver_setter =
        tsp_find_static_accessor_in(class_value->meta, "set_", name, 1u);
    if (receiver_setter != NULL) {
      TspValue args[1] = {value};
      receiver_setter->fn(self, NULL, 1u, args);
      return;
    }
    tsp_class_append_field(class_value, name, value);
    return;
  }
  tsp_trap("member is not writable");
}

TspValue tsp_call_method(TspValue object_value, const char *name, uint32_t argc,
                         TspValue *args) {
  if (tsp_is_nullish(object_value)) {
    tsp_trap("cannot call a method on null or undefined");
  }
  if (strcmp(name, "__tsp_for_in_keys") == 0) {
    return tsp_for_in_keys(object_value);
  }
  if (strcmp(name, "__tsp_dispose_if_present") == 0) {
    if (tsp_is_obj_kind(object_value, TSP_OBJ_GENERATOR)) {
      return tsp_generator_dispose(object_value);
    }
    if (tsp_is_obj_kind(object_value, TSP_OBJ_ABORT_CONTROLLER) ||
        tsp_is_obj_kind(object_value, TSP_OBJ_ABORT_SIGNAL) ||
        tsp_is_obj_kind(object_value, TSP_OBJ_TIMER) ||
        tsp_is_obj_kind(object_value, TSP_OBJ_ABORT_LISTENER)) {
      return tsp_call_primitive_method(object_value, name, 0u, NULL);
    }
    if (tsp_is_obj_kind(object_value, TSP_OBJ_OBJECT)) {
      TspObject *object = (TspObject *)object_value.as.obj;
      const TspMethodEntry *entry =
          tsp_find_method_in(object->meta, "dispose", 0u);
      if (entry != NULL) {
        return entry->fn(object_value, NULL, 0u, NULL);
      }
    }
    return tsp_undefined();
  }
  if (tsp_is_obj_kind(object_value, TSP_OBJ_OBJECT)) {
    TspObject *object = (TspObject *)object_value.as.obj;
    uint32_t index = 0;
    if (tsp_find_field(object, name, &index)) {
      return tsp_call_value(object->fields[index].value, argc, args);
    }
    const TspMethodEntry *entry =
        tsp_find_method_in(object->meta, name, argc);
    if (entry != NULL) {
      return entry->fn(object_value, NULL, argc, args);
    }
    tsp_trapf("method not found: %s", name);
  }
  if (tsp_is_obj_kind(object_value, TSP_OBJ_CLASS)) {
    TspClass *class_value = (TspClass *)object_value.as.obj;
    uint32_t field_index = 0;
    if (tsp_find_class_field(class_value, name, &field_index)) {
      return tsp_call_value(class_value->fields[field_index].value, argc, args);
    }
    const TspClassMeta *owner = NULL;
    uint32_t index = 0;
    if (tsp_find_static_field(class_value->meta, name, &owner, &index)) {
      return tsp_call_value(owner->static_values[index], argc, args);
    }
    const TspMethodEntry *entry =
        tsp_find_static_method_in(class_value->meta, name, argc);
    if (entry != NULL) {
      return entry->fn(object_value, NULL, argc, args);
    }
    tsp_trapf("static method not found: %s", name);
  }
  if (tsp_is_obj_kind(object_value, TSP_OBJ_BUILTIN)) {
    return tsp_call_builtin_method(object_value, name, argc, args);
  }
  return tsp_call_primitive_method(object_value, name, argc, args);
}

TspValue tsp_call_super_method(TspValue self, const TspClassMeta *base,
                               const char *name, uint32_t argc, TspValue *args) {
  const TspMethodEntry *entry =
      tsp_is_obj_kind(self, TSP_OBJ_CLASS)
          ? tsp_find_static_method_in(base, name, argc)
          : tsp_find_method_in(base, name, argc);
  if (entry == NULL) {
    tsp_trapf("super method not found: %s", name);
  }
  return entry->fn(self, NULL, argc, args);
}

TspValue tsp_enum_new(const TspEnumMeta *meta, uint32_t variant,
                      uint32_t payload_count, TspValue *payload) {
  if (variant >= meta->variant_count) {
    tsp_trap("invalid enum variant");
  }
  TspEnum *enumeration = (TspEnum *)tsp_alloc(sizeof(TspEnum));
  enumeration->header.kind = TSP_OBJ_ENUM;
  enumeration->header.type_id = meta->type_id;
  enumeration->meta = meta;
  enumeration->variant = variant;
  enumeration->payload_count = payload_count;
  enumeration->payload = NULL;
  if (payload_count > 0) {
    enumeration->payload = (TspValue *)tsp_buf_alloc_ptrs(
        tsp_size_mul(sizeof(TspValue), (size_t)payload_count));
    if (enumeration->payload == NULL) {
      tsp_trap("out of memory");
    }
    memcpy(enumeration->payload, payload,
           tsp_size_mul(sizeof(TspValue), (size_t)payload_count));
  }
  return tsp_obj(&enumeration->header);
}

TspValue tsp_enum_tag(TspValue value) {
  if (!tsp_is_obj_kind(value, TSP_OBJ_ENUM)) {
    tsp_trap("expected an enum value");
  }
  return tsp_int((int64_t)((TspEnum *)value.as.obj)->variant);
}

TspValue tsp_enum_field(TspValue value, uint32_t index) {
  if (!tsp_is_obj_kind(value, TSP_OBJ_ENUM)) {
    tsp_trap("expected an enum value");
  }
  TspEnum *enumeration = (TspEnum *)value.as.obj;
  if (index >= enumeration->payload_count) {
    return tsp_undefined();
  }
  return enumeration->payload[index];
}

bool tsp_eq(TspValue a, TspValue b) {
  if (a.tag != b.tag) {
    return false;
  }
  switch (a.tag) {
    case TSP_VAL_UNDEFINED:
    case TSP_VAL_NULL:
      return true;
    case TSP_VAL_BOOL:
      return a.as.b == b.as.b;
    case TSP_VAL_INT:
      return a.as.i == b.as.i;
    case TSP_VAL_FLOAT:
      if (isnan(a.as.f) || isnan(b.as.f)) {
        return false;
      }
      return a.as.f == b.as.f;
    case TSP_VAL_OBJ:
      break;
  }
  if (a.as.obj == b.as.obj) {
    return true;
  }
  if (a.as.obj == NULL || b.as.obj == NULL) {
    return false;
  }
  if (a.as.obj->kind == TSP_OBJ_STRING && b.as.obj->kind == TSP_OBJ_STRING) {
    return tsp_str_eq(a, b);
  }
  if (a.as.obj->kind == TSP_OBJ_DATE && b.as.obj->kind == TSP_OBJ_DATE) {
    return ((TspDate *)a.as.obj)->milliseconds ==
           ((TspDate *)b.as.obj)->milliseconds;
  }
  if (a.as.obj->kind == TSP_OBJ_ENUM && b.as.obj->kind == TSP_OBJ_ENUM) {
    TspEnum *left = (TspEnum *)a.as.obj;
    TspEnum *right = (TspEnum *)b.as.obj;
    if (left->meta->type_id != right->meta->type_id ||
        left->variant != right->variant ||
        left->payload_count != right->payload_count) {
      return false;
    }
    for (uint32_t i = 0; i < left->payload_count; i++) {
      if (!tsp_eq(left->payload[i], right->payload[i])) {
        return false;
      }
    }
    return true;
  }
  if (a.as.obj->kind == TSP_OBJ_OBJECT) {
    TspObject *object = (TspObject *)a.as.obj;
    if (tsp_has_method_named(object->meta, "equals")) {
      TspValue result = tsp_call_method(a, "equals", 1, &b);
      return tsp_truthy(result);
    }
  }
  return false;
}

int tsp_ordering_comparison(TspValue value, bool *unordered) {
  if (!tsp_is_obj_kind(value, TSP_OBJ_ENUM)) {
    tsp_trap("compareTo must return an Ordering value");
  }
  TspEnum *enumeration = (TspEnum *)value.as.obj;
  if (enumeration->variant < enumeration->meta->variant_count) {
    const char *name = enumeration->meta->variant_names[enumeration->variant];
    if (strcmp(name, "Less") == 0) {
      return -1;
    }
    if (strcmp(name, "Equal") == 0) {
      return 0;
    }
    if (strcmp(name, "Greater") == 0) {
      return 1;
    }
    if (strcmp(name, "Unordered") == 0) {
      *unordered = true;
      return 0;
    }
  }
  if (enumeration->variant == 0) {
    return -1;
  }
  if (enumeration->variant == 1) {
    return 0;
  }
  if (enumeration->variant == 2) {
    return 1;
  }
  *unordered = true;
  return 0;
}

int tsp_cmp(TspValue a, TspValue b, bool *unordered) {
  *unordered = false;
  if (a.tag == TSP_VAL_INT && b.tag == TSP_VAL_INT) {
    if (a.as.i < b.as.i) {
      return -1;
    }
    if (a.as.i > b.as.i) {
      return 1;
    }
    return 0;
  }
  if (a.tag == TSP_VAL_FLOAT && b.tag == TSP_VAL_FLOAT) {
    if (isnan(a.as.f) || isnan(b.as.f)) {
      *unordered = true;
      return 0;
    }
    if (a.as.f < b.as.f) {
      return -1;
    }
    if (a.as.f > b.as.f) {
      return 1;
    }
    return 0;
  }
  if (a.tag == TSP_VAL_OBJ && b.tag == TSP_VAL_OBJ &&
      a.as.obj->kind == TSP_OBJ_STRING && b.as.obj->kind == TSP_OBJ_STRING) {
    return tsp_str_cmp(a, b);
  }
  if (a.tag == TSP_VAL_OBJ && b.tag == TSP_VAL_OBJ &&
      a.as.obj->kind == TSP_OBJ_DATE && b.as.obj->kind == TSP_OBJ_DATE) {
    double left = ((TspDate *)a.as.obj)->milliseconds;
    double right = ((TspDate *)b.as.obj)->milliseconds;
    if (isnan(left) || isnan(right)) {
      *unordered = true;
      return 0;
    }
    if (left < right) {
      return -1;
    }
    if (left > right) {
      return 1;
    }
    return 0;
  }
  if (a.tag == TSP_VAL_OBJ && a.as.obj->kind == TSP_OBJ_OBJECT) {
    TspObject *object = (TspObject *)a.as.obj;
    if (tsp_has_method_named(object->meta, "compareTo")) {
      TspValue result = tsp_call_method(a, "compareTo", 1, &b);
      if (result.tag == TSP_VAL_INT) {
        if (result.as.i < 0) {
          return -1;
        }
        if (result.as.i > 0) {
          return 1;
        }
        return 0;
      }
      return tsp_ordering_comparison(result, unordered);
    }
  }
  tsp_trap("values are not comparable");
}

TspValue tsp_lt(TspValue a, TspValue b) {
  bool unordered = false;
  int order = tsp_cmp(a, b, &unordered);
  return tsp_bool(!unordered && order < 0);
}

TspValue tsp_le(TspValue a, TspValue b) {
  bool unordered = false;
  int order = tsp_cmp(a, b, &unordered);
  return tsp_bool(!unordered && order <= 0);
}

TspValue tsp_gt(TspValue a, TspValue b) {
  bool unordered = false;
  int order = tsp_cmp(a, b, &unordered);
  return tsp_bool(!unordered && order > 0);
}

TspValue tsp_ge(TspValue a, TspValue b) {
  bool unordered = false;
  int order = tsp_cmp(a, b, &unordered);
  return tsp_bool(!unordered && order >= 0);
}

static bool tsp_class_implements(const TspClassMeta *meta, uint32_t interface_id) {
  while (meta != NULL) {
    for (uint32_t i = 0; i < meta->interface_count; i++) {
      if (meta->interfaces[i] == interface_id) {
        return true;
      }
    }
    meta = meta->parent_type_id == 0
               ? NULL
               : tsp_class_meta_by_id(meta->parent_type_id);
  }
  return false;
}

static bool tsp_desc_is_error_class(const TspTypeDesc *desc) {
  const TspClassMeta *meta =
      desc->type_id != 0 ? tsp_class_meta_by_id(desc->type_id) : NULL;
  while (meta != NULL) {
    if (meta->name != NULL && strcmp(meta->name, "Error") == 0) {
      return true;
    }
    meta = meta->parent_type_id == 0
               ? NULL
               : tsp_class_meta_by_id(meta->parent_type_id);
  }
  return desc->name != NULL && strcmp(desc->name, "Error") == 0;
}

bool tsp_instanceof(TspValue value, const TspTypeDesc *desc) {
  switch (desc->kind) {
    case TSP_TYPE_UNKNOWN:
      return true;
    case TSP_TYPE_INT:
      return value.tag == TSP_VAL_INT;
    case TSP_TYPE_FLOAT:
      return value.tag == TSP_VAL_FLOAT;
    case TSP_TYPE_STRING:
      return tsp_is_obj_kind(value, TSP_OBJ_STRING);
    case TSP_TYPE_BOOL:
      return value.tag == TSP_VAL_BOOL;
    case TSP_TYPE_NULL:
      return value.tag == TSP_VAL_NULL;
    case TSP_TYPE_UNDEFINED:
      return value.tag == TSP_VAL_UNDEFINED;
    case TSP_TYPE_CLASS: {
      if (tsp_is_obj_kind(value, TSP_OBJ_ERROR)) {
        return tsp_desc_is_error_class(desc);
      }
      if (!tsp_is_obj_kind(value, TSP_OBJ_OBJECT)) {
        return false;
      }
      const TspClassMeta *meta = ((TspObject *)value.as.obj)->meta;
      while (meta != NULL) {
        if (meta->type_id == desc->type_id) {
          return true;
        }
        meta = meta->parent_type_id == 0
                   ? NULL
                   : tsp_class_meta_by_id(meta->parent_type_id);
      }
      return false;
    }
    case TSP_TYPE_INTERFACE: {
      if (!tsp_is_obj_kind(value, TSP_OBJ_OBJECT)) {
        return false;
      }
      return tsp_class_implements(((TspObject *)value.as.obj)->meta,
                                  desc->type_id);
    }
    case TSP_TYPE_ENUM:
      return tsp_is_obj_kind(value, TSP_OBJ_ENUM) &&
             value.as.obj->type_id == desc->type_id;
    case TSP_TYPE_UNION:
      for (uint32_t i = 0; i < desc->member_count; i++) {
        if (tsp_instanceof(value, desc->members[i])) {
          return true;
        }
      }
      return false;
    case TSP_TYPE_INTERSECTION:
      for (uint32_t i = 0; i < desc->member_count; i++) {
        if (!tsp_instanceof(value, desc->members[i])) {
          return false;
        }
      }
      return true;
  }
  return false;
}

TspValue tsp_checked_cast(TspValue value, const TspTypeDesc *desc) {
  if (tsp_instanceof(value, desc)) {
    return value;
  }
  tsp_trapf("checked cast failed for %s",
            desc->name != NULL ? desc->name : "target type");
}
