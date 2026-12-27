/*
 * Dual-mode memory manager for the TSP native runtime.
 *
 * When TSP_USE_BOEHM_GC is defined the allocator delegates to Boehm GC.
 * Otherwise it implements a small, auditable shadow-stack mark-and-sweep
 * collector: generated functions register their local/temporary value slots
 * as roots, every heap object is linked through TspHeader::gc_next, and
 * collection marks transitive object references with an explicit iterative
 * worklist before sweeping unreachable objects (including cycles).  Backing
 * buffers (arrays, maps, sets, objects, closures, generators, ...) report
 * their byte sizes so large allocations also drive the collection threshold.
 * The collector is compatible with ASan/UBSan.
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
  if (slots == NULL || count == 0) {
    return;
  }
  GC_add_roots((void *)slots, (void *)(slots + count));
}

void tsp_gc_account_bytes(size_t bytes) {
  (void)bytes;
}

void tsp_gc_release_bytes(size_t bytes) {
  (void)bytes;
}

void *tsp_buf_alloc_ptrs(size_t bytes) {
  size_t actual = bytes == 0 ? 1 : bytes;
  void *ptr = GC_MALLOC(actual);
  if (ptr == NULL) tsp_trap("out of memory");
  memset(ptr, 0, actual);
  return ptr;
}
void *tsp_buf_calloc_ptrs(size_t count, size_t elem_size) {
  return tsp_buf_alloc_ptrs(tsp_size_mul(count, elem_size));
}
void *tsp_buf_realloc_ptrs(void *ptr, size_t bytes) {
  void *next = GC_REALLOC(ptr, bytes == 0 ? 1 : bytes);
  if (next == NULL) tsp_trap("out of memory");
  return next;
}
void *tsp_buf_realloc_ptrs_accounted(void *ptr, size_t old_bytes,
                                     size_t new_bytes) {
  (void)old_bytes;
  return tsp_buf_realloc_ptrs(ptr, new_bytes);
}
void tsp_buf_free_ptrs(void *ptr) { (void)ptr; }
void tsp_buf_free_ptrs_accounted(void *ptr, size_t bytes) {
  (void)ptr;
  (void)bytes;
}
void *tsp_buf_alloc_atomic(size_t bytes) {
  size_t actual = bytes == 0 ? 1 : bytes;
  void *ptr = GC_MALLOC_ATOMIC(actual);
  if (ptr == NULL) tsp_trap("out of memory");
  memset(ptr, 0, actual);
  return ptr;
}
void *tsp_buf_realloc_atomic(void *ptr, size_t bytes) {
  void *next = GC_REALLOC(ptr, bytes == 0 ? 1 : bytes);
  if (next == NULL) tsp_trap("out of memory");
  return next;
}
void *tsp_buf_realloc_atomic_accounted(void *ptr, size_t old_bytes,
                                       size_t new_bytes) {
  (void)old_bytes;
  return tsp_buf_realloc_atomic(ptr, new_bytes);
}
void tsp_buf_free_atomic(void *ptr) { (void)ptr; }
void tsp_buf_free_atomic_accounted(void *ptr, size_t bytes) {
  (void)ptr;
  (void)bytes;
}

#else

extern bool tsp_pending_error_flag;
extern TspValue tsp_pending_error_value;

typedef struct {
  TspValue *slots;
  size_t count;
} TspRootRange;

typedef struct {
  TspHeader **items;
  size_t count;
  size_t capacity;
} TspGcWorklist;

static TspHeader *tsp_gc_objects = NULL;
static size_t tsp_gc_object_count = 0;
static size_t tsp_gc_threshold = 1024;
static size_t tsp_gc_allocations = 0;
static size_t tsp_gc_bytes_allocated = 0;
static size_t tsp_gc_byte_threshold = 256u * 1024u;
static bool tsp_gc_ready = false;
static TspRootFrame *tsp_gc_roots = NULL;
static TspRootRange *tsp_gc_global_roots = NULL;
static size_t tsp_gc_global_root_count = 0;
static size_t tsp_gc_global_root_capacity = 0;

void tsp_gc_account_bytes(size_t bytes) {
  if (bytes > SIZE_MAX - tsp_gc_bytes_allocated) {
    tsp_trap("garbage collector byte accounting overflow");
  }
  tsp_gc_bytes_allocated += bytes;
}

void tsp_gc_release_bytes(size_t bytes) {
  if (bytes >= tsp_gc_bytes_allocated) {
    tsp_gc_bytes_allocated = 0;
  } else {
    tsp_gc_bytes_allocated -= bytes;
  }
}

static void tsp_gc_worklist_push(TspGcWorklist *work, TspHeader *header) {
  if (header == NULL || header->gc_mark != 0) {
    return;
  }
  header->gc_mark = 1;
  if (work->count == work->capacity) {
    size_t next_capacity = work->capacity == 0 ? 256u : work->capacity;
    next_capacity = tsp_size_mul(next_capacity, 2u);
    TspHeader **next = (TspHeader **)realloc(
        work->items, tsp_size_mul(next_capacity, sizeof(TspHeader *)));
    if (next == NULL) {
      tsp_trap("out of memory");
    }
    work->items = next;
    work->capacity = next_capacity;
  }
  work->items[work->count++] = header;
}

static void tsp_gc_worklist_value(TspGcWorklist *work, TspValue value) {
  if (value.tag == TSP_VAL_OBJ && value.as.obj != NULL) {
    tsp_gc_worklist_push(work, value.as.obj);
  }
}

/* Enqueues every direct child of `header`; never recurses on the C stack. */
static void tsp_gc_mark_obj(TspGcWorklist *work, TspHeader *header) {
  switch (header->kind) {
    case TSP_OBJ_STRING:
      break;
    case TSP_OBJ_ARRAY: {
      TspArray *array = (TspArray *)header;
      for (uint32_t i = 0; i < array->length; i++) {
        tsp_gc_worklist_value(work, array->items[i]);
      }
      if (array->regexp_match) {
        tsp_gc_worklist_value(work, array->regexp_input);
        tsp_gc_worklist_value(work, array->regexp_groups);
        tsp_gc_worklist_value(work, array->regexp_indices);
      }
      break;
    }
    case TSP_OBJ_TUPLE: {
      TspTuple *tuple = (TspTuple *)header;
      for (uint32_t i = 0; i < tuple->length; i++) {
        tsp_gc_worklist_value(work, tuple->items[i]);
      }
      break;
    }
    case TSP_OBJ_OBJECT: {
      TspObject *object = (TspObject *)header;
      for (uint32_t i = 0; i < object->field_count; i++) {
        tsp_gc_worklist_value(work, object->fields[i].value);
      }
      for (uint32_t i = 0; i < object->bound_count; i++) {
        tsp_gc_worklist_push(work, (TspHeader *)object->bound_cache[i]);
      }
      break;
    }
    case TSP_OBJ_ENUM: {
      TspEnum *enumeration = (TspEnum *)header;
      for (uint32_t i = 0; i < enumeration->payload_count; i++) {
        tsp_gc_worklist_value(work, enumeration->payload[i]);
      }
      break;
    }
    case TSP_OBJ_CLOSURE: {
      TspClosure *closure = (TspClosure *)header;
      for (uint32_t i = 0; i < closure->capture_count; i++) {
        tsp_gc_worklist_value(work, closure->captures[i]);
      }
      break;
    }
    case TSP_OBJ_BOX: {
      TspBox *box = (TspBox *)header;
      tsp_gc_worklist_value(work, box->value);
      break;
    }
    case TSP_OBJ_BOUND_METHOD: {
      TspBoundMethod *bound = (TspBoundMethod *)header;
      tsp_gc_worklist_value(work, bound->receiver);
      break;
    }
    case TSP_OBJ_ERROR: {
      TspError *error = (TspError *)header;
      tsp_gc_worklist_value(work, error->name);
      tsp_gc_worklist_value(work, error->message);
      tsp_gc_worklist_value(work, error->cause);
      tsp_gc_worklist_value(work, error->stack);
      tsp_gc_worklist_value(work, error->errors);
      break;
    }
    case TSP_OBJ_ITERATOR: {
      TspIterator *iterator = (TspIterator *)header;
      tsp_gc_worklist_value(work, iterator->source);
      tsp_gc_worklist_value(work, iterator->aux);
      break;
    }
    case TSP_OBJ_GENERATOR: {
      TspGenerator *generator = (TspGenerator *)header;
      tsp_gc_worklist_value(work, generator->self);
      tsp_gc_worklist_value(work, generator->sub_iter);
      tsp_gc_worklist_value(work, generator->return_value);
      for (uint32_t i = 0; i < generator->slot_count; i++) {
        tsp_gc_worklist_value(work, generator->slots[i]);
      }
      break;
    }
    case TSP_OBJ_PROMISE: {
      TspPromise *promise = (TspPromise *)header;
      tsp_gc_worklist_value(work, promise->value);
      for (uint32_t i = 0; i < promise->all_count; i++) {
        tsp_gc_worklist_value(work, promise->all_values[i]);
      }
      TspPromiseReaction *reaction = promise->reactions_head;
      while (reaction != NULL) {
        tsp_gc_worklist_push(work, &reaction->header);
        reaction = reaction->next;
      }
      if (promise->pending_next != NULL) {
        tsp_gc_worklist_push(work, &promise->pending_next->header);
      }
      if (promise->unhandled_next != NULL) {
        tsp_gc_worklist_push(work, &promise->unhandled_next->header);
      }
      if (promise->unhandled_prev != NULL) {
        tsp_gc_worklist_push(work, &promise->unhandled_prev->header);
      }
      break;
    }
    case TSP_OBJ_MAP: {
      TspMap *map = (TspMap *)header;
      for (uint32_t i = 0; i < map->count; i++) {
        if (!map->entries[i].alive) {
          continue;
        }
        tsp_gc_worklist_value(work, map->entries[i].key);
        tsp_gc_worklist_value(work, map->entries[i].value);
      }
      break;
    }
    case TSP_OBJ_SET: {
      TspSet *set = (TspSet *)header;
      for (uint32_t i = 0; i < set->count; i++) {
        if (set->items[i].alive) {
          tsp_gc_worklist_value(work, set->items[i].value);
        }
      }
      break;
    }
    case TSP_OBJ_REACTION: {
      TspPromiseReaction *reaction = (TspPromiseReaction *)header;
      if (reaction->child != NULL) {
        tsp_gc_worklist_push(work, &reaction->child->header);
      }
      if (reaction->aggregate != NULL) {
        tsp_gc_worklist_push(work, &reaction->aggregate->header);
      }
      tsp_gc_worklist_value(work, reaction->on_fulfilled);
      tsp_gc_worklist_value(work, reaction->on_rejected);
      tsp_gc_worklist_value(work, reaction->callback);
      tsp_gc_worklist_value(work, reaction->source_value);
      tsp_gc_worklist_value(work, reaction->original_value);
      if (reaction->next != NULL) {
        tsp_gc_worklist_push(work, &reaction->next->header);
      }
      break;
    }
    case TSP_OBJ_CLASS: {
      TspClass *class_value = (TspClass *)header;
      for (uint32_t i = 0; i < class_value->field_count; i++) {
        tsp_gc_worklist_value(work, class_value->fields[i].value);
      }
      break;
    }
    case TSP_OBJ_BUILTIN:
    case TSP_OBJ_DATE:
      break;
    case TSP_OBJ_REGEXP: {
      TspRegExp *regexp = (TspRegExp *)header;
      tsp_gc_worklist_value(work, regexp->pattern);
      tsp_gc_worklist_value(work, regexp->source);
      tsp_gc_worklist_value(work, regexp->flags);
      break;
    }
    case TSP_OBJ_ABORT_CONTROLLER: {
      TspAbortController *controller = (TspAbortController *)header;
      if (controller->signal != NULL) {
        tsp_gc_worklist_push(work, &controller->signal->header);
      }
      break;
    }
    case TSP_OBJ_ABORT_SIGNAL: {
      TspAbortSignal *signal = (TspAbortSignal *)header;
      tsp_gc_worklist_value(work, signal->reason);
      for (TspAbortListener *node = signal->listeners_head; node != NULL;
           node = node->next) {
        tsp_gc_worklist_push(work, &node->header);
      }
      break;
    }
    case TSP_OBJ_TIMER: {
      TspTimer *timer = (TspTimer *)header;
      tsp_gc_worklist_value(work, timer->callback);
      tsp_gc_worklist_value(work, timer->promise);
      tsp_gc_worklist_value(work, timer->abort_reason);
      if (timer->signal != NULL) {
        tsp_gc_worklist_push(work, &timer->signal->header);
      }
      if (timer->listener != NULL) {
        tsp_gc_worklist_push(work, &timer->listener->header);
      }
      if (timer->next != NULL) {
        tsp_gc_worklist_push(work, &timer->next->header);
      }
      if (timer->kind == TSP_TIMER_INTERVAL) {
        TspTimerInterval *interval = (TspTimerInterval *)timer;
        if (interval->head != NULL) {
          tsp_gc_worklist_push(work, &interval->head->timer.header);
        }
      } else if (timer->kind == TSP_TIMER_INTERVAL_TICK) {
        TspIntervalTick *tick = (TspIntervalTick *)timer;
        tsp_gc_worklist_push(work, &tick->interval->timer.header);
        if (tick->pending_next != NULL) {
          tsp_gc_worklist_push(work, &tick->pending_next->timer.header);
        }
      }
      break;
    }
    case TSP_OBJ_ABORT_LISTENER: {
      TspAbortListener *listener = (TspAbortListener *)header;
      tsp_gc_worklist_value(work, listener->callback);
      tsp_gc_worklist_value(work, listener->promise);
      if (listener->timer != NULL) {
        tsp_gc_worklist_push(work, &listener->timer->header);
      }
      if (listener->signal != NULL) {
        tsp_gc_worklist_push(work, &listener->signal->header);
      }
      if (listener->target != NULL) {
        tsp_gc_worklist_push(work, &listener->target->header);
      }
      if (listener->next != NULL) {
        tsp_gc_worklist_push(work, &listener->next->header);
      }
      break;
    }
  }
}

static void tsp_gc_drain_worklist(TspGcWorklist *work) {
  while (work->count > 0) {
    TspHeader *header = work->items[--work->count];
    tsp_gc_mark_obj(work, header);
  }
}

static void tsp_gc_free_object(TspHeader *header) {
  switch (header->kind) {
    case TSP_OBJ_STRING: {
      TspString *string = (TspString *)header;
      tsp_gc_release_bytes(string->byte_len);
      break;
    }
    case TSP_OBJ_ARRAY: {
      TspArray *array = (TspArray *)header;
      tsp_gc_release_bytes(tsp_size_mul(sizeof(TspValue), (size_t)(array->capacity)));
      tsp_buf_free_ptrs(array->items);
      break;
    }
    case TSP_OBJ_TUPLE: {
      TspTuple *tuple = (TspTuple *)header;
      tsp_gc_release_bytes(tsp_size_mul(sizeof(TspValue), (size_t)(tuple->length)));
      tsp_buf_free_ptrs(tuple->items);
      break;
    }
    case TSP_OBJ_OBJECT: {
      TspObject *object = (TspObject *)header;
      tsp_gc_release_bytes(tsp_size_mul(sizeof(TspField), (size_t)(object->field_capacity)));
      tsp_buf_free_ptrs(object->fields);
      tsp_gc_release_bytes(tsp_size_mul(
          sizeof(TspBoundMethod *), (size_t)object->bound_capacity));
      tsp_buf_free_ptrs(object->bound_cache);
      break;
    }
    case TSP_OBJ_CLASS: {
      TspClass *class_value = (TspClass *)header;
      tsp_gc_release_bytes(
          tsp_size_mul(sizeof(TspField), (size_t)(class_value->field_capacity)));
      tsp_buf_free_ptrs(class_value->fields);
      break;
    }
    case TSP_OBJ_ENUM: {
      TspEnum *enumeration = (TspEnum *)header;
      tsp_gc_release_bytes(tsp_size_mul(
          sizeof(TspValue), (size_t)enumeration->payload_count));
      tsp_buf_free_ptrs(enumeration->payload);
      break;
    }
    case TSP_OBJ_CLOSURE: {
      TspClosure *closure = (TspClosure *)header;
      tsp_gc_release_bytes(tsp_size_mul(sizeof(TspValue), (size_t)(closure->capture_count)));
      tsp_buf_free_ptrs(closure->captures);
      break;
    }
    case TSP_OBJ_MAP: {
      TspMap *map = (TspMap *)header;
      tsp_gc_release_bytes(tsp_size_mul(sizeof(TspMapEntry), (size_t)(map->capacity)));
      tsp_buf_free_ptrs(map->entries);
      tsp_gc_release_bytes(tsp_size_mul(sizeof(uint32_t), (size_t)(map->index_capacity)));
      tsp_buf_free_atomic(map->index);
      break;
    }
    case TSP_OBJ_SET: {
      TspSet *set = (TspSet *)header;
      tsp_gc_release_bytes(tsp_size_mul(sizeof(TspSetEntry), (size_t)(set->capacity)));
      tsp_buf_free_ptrs(set->items);
      tsp_gc_release_bytes(tsp_size_mul(sizeof(uint32_t), (size_t)(set->index_capacity)));
      tsp_buf_free_atomic(set->index);
      break;
    }
    case TSP_OBJ_PROMISE: {
      TspPromise *promise = (TspPromise *)header;
      tsp_gc_release_bytes(tsp_size_mul(sizeof(TspValue), (size_t)(promise->all_count)));
      tsp_buf_free_ptrs(promise->all_values);
      break;
    }
    case TSP_OBJ_GENERATOR: {
      TspGenerator *generator = (TspGenerator *)header;
      tsp_gc_release_bytes(tsp_size_mul(sizeof(TspValue), (size_t)(generator->slot_count)));
      tsp_buf_free_ptrs(generator->slots);
      break;
    }
    default:
      break;
  }
  free(header);
}

void tsp_gc_collect(void) {
  if (!tsp_gc_ready) {
    return;
  }

  TspGcWorklist work = {NULL, 0, 0};
  for (TspRootFrame *frame = tsp_gc_roots; frame != NULL; frame = frame->prev) {
    for (size_t i = 0; i < frame->count; i++) {
      tsp_gc_worklist_value(&work, frame->slots[i]);
    }
  }
  for (size_t r = 0; r < tsp_gc_global_root_count; r++) {
    TspRootRange *range = &tsp_gc_global_roots[r];
    for (size_t i = 0; i < range->count; i++) {
      tsp_gc_worklist_value(&work, range->slots[i]);
    }
  }
  if (tsp_pending_error_flag) {
    tsp_gc_worklist_value(&work, tsp_pending_error_value);
  }
  tsp_gc_drain_worklist(&work);
  free(work.items);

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
  if (live > SIZE_MAX / 2u) {
    tsp_gc_threshold = SIZE_MAX;
  } else {
    tsp_gc_threshold = live * 2u;
    if (tsp_gc_threshold < 1024u) {
      tsp_gc_threshold = 1024u;
    }
  }
  {
    size_t bytes = tsp_gc_bytes_allocated;
    const size_t minimum = 256u * 1024u;
    if (bytes > (SIZE_MAX - minimum) / 2u) {
      tsp_gc_byte_threshold = SIZE_MAX;
    } else {
      tsp_gc_byte_threshold = bytes * 2u + minimum;
    }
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
  tsp_gc_bytes_allocated = 0;
  tsp_gc_byte_threshold = 256u * 1024u;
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
  tsp_gc_bytes_allocated = 0;
  tsp_gc_byte_threshold = 256u * 1024u;
  tsp_gc_roots = NULL;
  tsp_gc_ready = true;
  atexit(tsp_gc_shutdown);
}

void *tsp_alloc(size_t size) {
  if (!tsp_gc_ready) {
    tsp_gc_init();
  }
  if (tsp_gc_allocations >= tsp_gc_threshold ||
      tsp_gc_bytes_allocated >= tsp_gc_byte_threshold) {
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
  if (frame == NULL) {
    return;
  }
  if (tsp_gc_roots == frame) {
    tsp_gc_roots = frame->prev;
    return;
  }
  for (TspRootFrame *current = tsp_gc_roots; current != NULL;
       current = current->prev) {
    if (current->prev == frame) {
      current->prev = frame->prev;
      return;
    }
  }
}

void tsp_gc_add_root(TspValue *slots, size_t count) {
  if (tsp_gc_global_root_count == tsp_gc_global_root_capacity) {
    size_t next_capacity =
        tsp_gc_global_root_capacity == 0 ? 16u : tsp_gc_global_root_capacity;
    if (tsp_gc_global_root_capacity != 0) {
      next_capacity = tsp_size_mul(next_capacity, 2u);
    }
    TspRootRange *next = (TspRootRange *)realloc(
        tsp_gc_global_roots, tsp_size_mul(next_capacity, sizeof(TspRootRange)));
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

static void *tsp_buf_checked_alloc(size_t bytes, bool zero) {
  size_t actual = bytes == 0 ? 1 : bytes;
  void *ptr = zero ? calloc(1, actual) : malloc(actual);
  if (ptr == NULL) tsp_trap("out of memory");
  tsp_gc_account_bytes(bytes);
  return ptr;
}
void *tsp_buf_alloc_ptrs(size_t bytes) { return tsp_buf_checked_alloc(bytes, false); }
void *tsp_buf_calloc_ptrs(size_t count, size_t elem_size) {
  if (elem_size != 0 && count > SIZE_MAX / elem_size) tsp_trap("allocation size overflow");
  return tsp_buf_checked_alloc(count * elem_size, true);
}
void *tsp_buf_realloc_ptrs(void *ptr, size_t bytes) {
  void *next = realloc(ptr, bytes == 0 ? 1 : bytes);
  if (next == NULL) tsp_trap("out of memory");
  return next;
}
void *tsp_buf_realloc_ptrs_accounted(void *ptr, size_t old_bytes,
                                     size_t new_bytes) {
  void *next = tsp_buf_realloc_ptrs(ptr, new_bytes);
  if (new_bytes >= old_bytes) {
    tsp_gc_account_bytes(new_bytes - old_bytes);
  } else {
    tsp_gc_release_bytes(old_bytes - new_bytes);
  }
  return next;
}
void tsp_buf_free_ptrs(void *ptr) { free(ptr); }
void tsp_buf_free_ptrs_accounted(void *ptr, size_t bytes) {
  tsp_gc_release_bytes(bytes);
  free(ptr);
}
void *tsp_buf_alloc_atomic(size_t bytes) { return tsp_buf_checked_alloc(bytes, false); }
void *tsp_buf_realloc_atomic(void *ptr, size_t bytes) {
  void *next = realloc(ptr, bytes == 0 ? 1 : bytes);
  if (next == NULL) tsp_trap("out of memory");
  return next;
}
void *tsp_buf_realloc_atomic_accounted(void *ptr, size_t old_bytes,
                                       size_t new_bytes) {
  void *next = tsp_buf_realloc_atomic(ptr, new_bytes);
  if (new_bytes >= old_bytes) {
    tsp_gc_account_bytes(new_bytes - old_bytes);
  } else {
    tsp_gc_release_bytes(old_bytes - new_bytes);
  }
  return next;
}
void tsp_buf_free_atomic(void *ptr) { free(ptr); }
void tsp_buf_free_atomic_accounted(void *ptr, size_t bytes) {
  tsp_gc_release_bytes(bytes);
  free(ptr);
}

#endif
