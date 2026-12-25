/*
 * Dual-mode memory manager for the TSP native runtime.
 *
 * When TSP_USE_BOEHM_GC is defined the allocator delegates to Boehm GC.
 * Otherwise it implements a small, auditable shadow-stack mark-and-sweep
 * collector: generated functions register their local/temporary value slots
 * as roots, every heap object is linked through TspHeader::gc_next, and
 * collection marks transitive object references before sweeping unreachable
 * objects (including cycles).  The collector is compatible with ASan/UBSan.
 */

#include "tsp_runtime.h"

#ifdef TSP_USE_BOEHM_GC

void tsp_gc_init(void) {
  GC_INIT();
}

void *tsp_alloc(size_t size) {
  size_t actual = size == 0 ? 1 : size;
  void *ptr = GC_MALLOC(actual);
  if (ptr == NULL) {
    tsp_trap("out of memory");
  }
  memset(ptr, 0, actual);
  return ptr;
}

void tsp_gc_collect(void) {
  GC_gcollect();
}

void tsp_gc_push_roots(TspRootFrame *frame, TspValue *slots, size_t count) {
  (void)frame;
  (void)slots;
  (void)count;
}

void tsp_gc_pop_roots(TspRootFrame *frame) {
  (void)frame;
}

void tsp_gc_add_root(TspValue *slots, size_t count) {
  (void)slots;
  (void)count;
}

#else

extern bool tsp_pending_error_flag;
extern TspValue tsp_pending_error_value;

typedef struct {
  TspValue *slots;
  size_t count;
} TspRootRange;

static TspHeader *tsp_gc_objects = NULL;
static size_t tsp_gc_object_count = 0;
static size_t tsp_gc_threshold = 1024;
static size_t tsp_gc_allocations = 0;
static bool tsp_gc_ready = false;
static TspRootFrame *tsp_gc_roots = NULL;
static TspRootRange *tsp_gc_global_roots = NULL;
static size_t tsp_gc_global_root_count = 0;
static size_t tsp_gc_global_root_capacity = 0;

static void tsp_gc_mark_obj(TspHeader *header);

static void tsp_gc_mark_value(TspValue value) {
  if (value.tag == TSP_VAL_OBJ && value.as.obj != NULL) {
    tsp_gc_mark_obj(value.as.obj);
  }
}

static void tsp_gc_mark_obj(TspHeader *header) {
  if (header == NULL || header->gc_mark != 0) {
    return;
  }
  header->gc_mark = 1;
  switch (header->kind) {
    case TSP_OBJ_STRING:
      break;
    case TSP_OBJ_ARRAY: {
      TspArray *array = (TspArray *)header;
      for (uint32_t i = 0; i < array->length; i++) {
        tsp_gc_mark_value(array->items[i]);
      }
      break;
    }
    case TSP_OBJ_TUPLE: {
      TspTuple *tuple = (TspTuple *)header;
      for (uint32_t i = 0; i < tuple->length; i++) {
        tsp_gc_mark_value(tuple->items[i]);
      }
      break;
    }
    case TSP_OBJ_OBJECT: {
      TspObject *object = (TspObject *)header;
      for (uint32_t i = 0; i < object->field_count; i++) {
        tsp_gc_mark_value(object->fields[i].value);
      }
      for (uint32_t i = 0; i < object->bound_count; i++) {
        tsp_gc_mark_obj((TspHeader *)object->bound_cache[i]);
      }
      break;
    }
    case TSP_OBJ_ENUM: {
      TspEnum *enumeration = (TspEnum *)header;
      for (uint32_t i = 0; i < enumeration->payload_count; i++) {
        tsp_gc_mark_value(enumeration->payload[i]);
      }
      break;
    }
    case TSP_OBJ_CLOSURE: {
      TspClosure *closure = (TspClosure *)header;
      for (uint32_t i = 0; i < closure->capture_count; i++) {
        tsp_gc_mark_value(closure->captures[i]);
      }
      break;
    }
    case TSP_OBJ_BOX: {
      TspBox *box = (TspBox *)header;
      tsp_gc_mark_value(box->value);
      break;
    }
    case TSP_OBJ_BOUND_METHOD: {
      TspBoundMethod *bound = (TspBoundMethod *)header;
      tsp_gc_mark_value(bound->receiver);
      break;
    }
    case TSP_OBJ_ERROR: {
      TspError *error = (TspError *)header;
      tsp_gc_mark_value(error->name);
      tsp_gc_mark_value(error->message);
      tsp_gc_mark_value(error->cause);
      tsp_gc_mark_value(error->stack);
      break;
    }
    case TSP_OBJ_ITERATOR: {
      TspIterator *iterator = (TspIterator *)header;
      tsp_gc_mark_value(iterator->source);
      break;
    }
    case TSP_OBJ_GENERATOR: {
      TspGenerator *generator = (TspGenerator *)header;
      tsp_gc_mark_value(generator->self);
      tsp_gc_mark_value(generator->sub_iter);
      tsp_gc_mark_value(generator->return_value);
      for (uint32_t i = 0; i < generator->slot_count; i++) {
        tsp_gc_mark_value(generator->slots[i]);
      }
      break;
    }
    case TSP_OBJ_PROMISE: {
      TspPromise *promise = (TspPromise *)header;
      tsp_gc_mark_value(promise->value);
      for (uint32_t i = 0; i < promise->all_count; i++) {
        tsp_gc_mark_value(promise->all_values[i]);
      }
      TspPromiseReaction *reaction = promise->reactions_head;
      while (reaction != NULL) {
        tsp_gc_mark_obj(&reaction->header);
        reaction = reaction->next;
      }
      if (promise->pending_next != NULL) {
        tsp_gc_mark_obj(&promise->pending_next->header);
      }
      if (promise->unhandled_next != NULL) {
        tsp_gc_mark_obj(&promise->unhandled_next->header);
      }
      break;
    }
    case TSP_OBJ_MAP: {
      TspMap *map = (TspMap *)header;
      for (uint32_t i = 0; i < map->size; i++) {
        tsp_gc_mark_value(map->entries[i].key);
        tsp_gc_mark_value(map->entries[i].value);
      }
      break;
    }
    case TSP_OBJ_SET: {
      TspSet *set = (TspSet *)header;
      for (uint32_t i = 0; i < set->size; i++) {
        tsp_gc_mark_value(set->items[i]);
      }
      break;
    }
    case TSP_OBJ_REACTION: {
      TspPromiseReaction *reaction = (TspPromiseReaction *)header;
      if (reaction->child != NULL) {
        tsp_gc_mark_obj(&reaction->child->header);
      }
      if (reaction->aggregate != NULL) {
        tsp_gc_mark_obj(&reaction->aggregate->header);
      }
      tsp_gc_mark_value(reaction->on_fulfilled);
      tsp_gc_mark_value(reaction->on_rejected);
      tsp_gc_mark_value(reaction->callback);
      tsp_gc_mark_value(reaction->source_value);
      tsp_gc_mark_value(reaction->original_value);
      if (reaction->next != NULL) {
        tsp_gc_mark_obj(&reaction->next->header);
      }
      break;
    }
    case TSP_OBJ_CLASS:
    case TSP_OBJ_BUILTIN:
      break;
  }
}

static void tsp_gc_free_object(TspHeader *header) {
  switch (header->kind) {
    case TSP_OBJ_ARRAY:
      free(((TspArray *)header)->items);
      break;
    case TSP_OBJ_TUPLE:
      free(((TspTuple *)header)->items);
      break;
    case TSP_OBJ_OBJECT:
      free(((TspObject *)header)->fields);
      free(((TspObject *)header)->bound_cache);
      break;
    case TSP_OBJ_ENUM:
      free(((TspEnum *)header)->payload);
      break;
    case TSP_OBJ_CLOSURE:
      free(((TspClosure *)header)->captures);
      break;
    case TSP_OBJ_MAP:
      free(((TspMap *)header)->entries);
      break;
    case TSP_OBJ_SET:
      free(((TspSet *)header)->items);
      break;
    case TSP_OBJ_PROMISE:
      free(((TspPromise *)header)->all_values);
      break;
    case TSP_OBJ_GENERATOR:
      free(((TspGenerator *)header)->slots);
      break;
    default:
      break;
  }
  free(header);
}

void tsp_gc_collect(void) {
  if (!tsp_gc_ready) {
    return;
  }

  for (TspRootFrame *frame = tsp_gc_roots; frame != NULL; frame = frame->prev) {
    for (size_t i = 0; i < frame->count; i++) {
      tsp_gc_mark_value(frame->slots[i]);
    }
  }
  for (size_t r = 0; r < tsp_gc_global_root_count; r++) {
    TspRootRange *range = &tsp_gc_global_roots[r];
    for (size_t i = 0; i < range->count; i++) {
      tsp_gc_mark_value(range->slots[i]);
    }
  }
  if (tsp_pending_error_flag) {
    tsp_gc_mark_value(tsp_pending_error_value);
  }

  TspHeader **link = &tsp_gc_objects;
  size_t live = 0;
  while (*link != NULL) {
    TspHeader *header = *link;
    if (header->gc_mark == 0) {
      *link = header->gc_next;
      tsp_gc_free_object(header);
    } else {
      header->gc_mark = 0;
      link = &header->gc_next;
      live++;
    }
  }
  tsp_gc_object_count = live;
  tsp_gc_threshold = live * 2;
  if (tsp_gc_threshold < 1024) {
    tsp_gc_threshold = 1024;
  }
  tsp_gc_allocations = 0;
}

static void tsp_gc_shutdown(void) {
  TspHeader *header = tsp_gc_objects;
  while (header != NULL) {
    TspHeader *next = header->gc_next;
    tsp_gc_free_object(header);
    header = next;
  }
  tsp_gc_objects = NULL;
  tsp_gc_object_count = 0;
  tsp_gc_allocations = 0;
  free(tsp_gc_global_roots);
  tsp_gc_global_roots = NULL;
  tsp_gc_global_root_count = 0;
  tsp_gc_global_root_capacity = 0;
  tsp_gc_ready = false;
}

void tsp_gc_init(void) {
  if (tsp_gc_ready) {
    return;
  }
  tsp_gc_objects = NULL;
  tsp_gc_object_count = 0;
  tsp_gc_threshold = 1024;
  tsp_gc_allocations = 0;
  tsp_gc_roots = NULL;
  tsp_gc_ready = true;
  atexit(tsp_gc_shutdown);
}

void *tsp_alloc(size_t size) {
  if (!tsp_gc_ready) {
    tsp_gc_init();
  }
  if (tsp_gc_allocations >= tsp_gc_threshold) {
    tsp_gc_collect();
  }
  size_t actual = size == 0 ? 1 : size;
  void *ptr = malloc(actual);
  if (ptr == NULL) {
    tsp_trap("out of memory");
  }
  memset(ptr, 0, actual);
  TspHeader *header = (TspHeader *)ptr;
  header->gc_next = tsp_gc_objects;
  tsp_gc_objects = header;
  tsp_gc_object_count++;
  tsp_gc_allocations++;
  return ptr;
}

void tsp_gc_push_roots(TspRootFrame *frame, TspValue *slots, size_t count) {
  frame->slots = slots;
  frame->count = count;
  frame->prev = tsp_gc_roots;
  tsp_gc_roots = frame;
}

void tsp_gc_pop_roots(TspRootFrame *frame) {
  if (tsp_gc_roots == frame) {
    tsp_gc_roots = frame->prev;
  }
}

void tsp_gc_add_root(TspValue *slots, size_t count) {
  if (tsp_gc_global_root_count == tsp_gc_global_root_capacity) {
    size_t next_capacity = tsp_gc_global_root_capacity == 0
                               ? 16
                               : tsp_gc_global_root_capacity * 2;
    TspRootRange *next = (TspRootRange *)realloc(
        tsp_gc_global_roots, next_capacity * sizeof(TspRootRange));
    if (next == NULL) {
      tsp_trap("out of memory");
    }
    tsp_gc_global_roots = next;
    tsp_gc_global_root_capacity = next_capacity;
  }
  tsp_gc_global_roots[tsp_gc_global_root_count].slots = slots;
  tsp_gc_global_roots[tsp_gc_global_root_count].count = count;
  tsp_gc_global_root_count++;
}

#endif
