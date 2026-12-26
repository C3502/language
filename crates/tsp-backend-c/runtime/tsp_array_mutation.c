/* In-place and copying Array mutation methods. */
#include "tsp_runtime.h"

static TspArray *tsp_arr_mut_array(TspValue value) {
  if (!tsp_is_obj_kind(value, TSP_OBJ_ARRAY)) {
    tsp_trap("cannot mutate a readonly tuple");
  }
  return (TspArray *)value.as.obj;
}

static uint32_t tsp_arr_mut_length(TspValue value) {
  if (tsp_is_obj_kind(value, TSP_OBJ_ARRAY)) {
    return ((TspArray *)value.as.obj)->length;
  }
  return ((TspTuple *)value.as.obj)->length;
}

static int64_t tsp_arr_mut_clamp(int64_t index, uint32_t length) {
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

static TspValue tsp_arr_mut_to_reversed(TspValue receiver) {
  uint32_t count = tsp_arr_mut_length(receiver);
  TspValue result = tsp_array_new(0u, NULL);
  TspValue roots[2] = {receiver, result};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  for (uint32_t i = 0; i < count; i++) {
    TspValue *items = NULL;
    uint32_t current = 0;
    if (tsp_is_obj_kind(receiver, TSP_OBJ_ARRAY)) {
      TspArray *array = (TspArray *)receiver.as.obj;
      items = array->items;
      current = array->length;
    } else {
      TspTuple *tuple = (TspTuple *)receiver.as.obj;
      items = tuple->items;
      current = tuple->length;
    }
    tsp_array_push(roots[1], i < current ? items[count - 1u - i] : tsp_undefined());
  }
  tsp_gc_pop_roots(&frame);
  return result;
}

static int tsp_arr_mut_call_compare(TspValue comparator, TspValue left,
                                    TspValue right) {
  if (comparator.tag == TSP_VAL_UNDEFINED || comparator.tag == TSP_VAL_NULL) {
    bool unordered = false;
    int result = tsp_cmp(left, right, &unordered);
    return unordered ? 0 : result;
  }
  TspValue args[2] = {left, right};
  TspValue result = tsp_call_value(comparator, 2u, args);
  if (tsp_error_pending()) return 0;
  bool unordered = false;
  int order = tsp_ordering_comparison(result, &unordered);
  return unordered ? 0 : order;
}

static TspValue tsp_arr_mut_sort(TspValue receiver, uint32_t argc,
                                 TspValue *args, bool copy) {
  if (!copy && !tsp_is_obj_kind(receiver, TSP_OBJ_ARRAY)) {
    tsp_trap("cannot sort a readonly tuple");
  }
  uint32_t count = tsp_arr_mut_length(receiver);
  TspValue snapshot = tsp_array_new(0u, NULL);
  TspValue roots[4] = {receiver,
                       argc > 0 ? args[0] : tsp_undefined(), snapshot,
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  for (uint32_t i = 0; i < count; i++) {
    TspValue value = tsp_undefined();
    if (tsp_is_obj_kind(roots[0], TSP_OBJ_ARRAY)) {
      TspArray *array = (TspArray *)roots[0].as.obj;
      if (i < array->length) value = array->items[i];
    } else {
      TspTuple *tuple = (TspTuple *)roots[0].as.obj;
      if (i < tuple->length) value = tuple->items[i];
    }
    tsp_array_push(roots[2], value);
  }
  TspArray *values = (TspArray *)roots[2].as.obj;
  for (uint32_t i = 1; i < values->length; i++) {
    uint32_t j = i;
    while (j > 0) {
      int order = tsp_arr_mut_call_compare(roots[1], values->items[j - 1u],
                                           values->items[j]);
      if (tsp_error_pending()) {
        tsp_gc_pop_roots(&frame);
        return tsp_undefined();
      }
      if (order <= 0) break;
      TspValue swap = values->items[j - 1u];
      values->items[j - 1u] = values->items[j];
      values->items[j] = swap;
      j--;
    }
  }
  TspValue result = roots[2];
  if (!copy) {
    TspArray *target = (TspArray *)roots[0].as.obj;
    for (uint32_t i = 0; i < values->length && i < target->length; i++) {
      target->items[i] = values->items[i];
    }
    result = roots[0];
  } else {
    roots[3] = tsp_array_new(values->length, values->items);
    result = roots[3];
  }
  tsp_gc_pop_roots(&frame);
  return result;
}

static TspValue tsp_arr_mut_splice(TspValue receiver, uint32_t argc,
                                   TspValue *args, bool copy) {
  if (!copy) {
    (void)tsp_arr_mut_array(receiver);
  }
  uint32_t old_count = tsp_arr_mut_length(receiver);
  int64_t start = 0;
  if (argc > 0 && args[0].tag == TSP_VAL_INT) {
    start = tsp_arr_mut_clamp(args[0].as.i, old_count);
  } else if (argc > 0 && args[0].tag != TSP_VAL_UNDEFINED &&
             args[0].tag != TSP_VAL_NULL) {
    tsp_trap("splice start must be an Int");
  }
  int64_t remove = 0;
  if (argc == 1) {
    remove = (int64_t)old_count - start;
  } else if (argc > 1) {
    if (args[1].tag == TSP_VAL_INT) {
      remove = args[1].as.i;
    } else if (args[1].tag != TSP_VAL_UNDEFINED &&
               args[1].tag != TSP_VAL_NULL) {
      tsp_trap("splice count must be an Int");
    }
  }
  if (remove < 0) remove = 0;
  if (remove > (int64_t)old_count - start) remove = (int64_t)old_count - start;
  uint32_t insert = argc > 2 ? argc - 2u : 0u;
  uint64_t new_count64 = (uint64_t)(old_count - (uint32_t)remove) + insert;
  if (new_count64 > UINT32_MAX) tsp_trap("array capacity overflow");
  uint32_t new_count = (uint32_t)new_count64;
  TspValue removed = tsp_array_new(0u, NULL);
  TspValue roots[2] = {receiver, removed};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  for (uint32_t i = 0; i < (uint32_t)remove; i++) {
    TspValue value = tsp_undefined();
    if (tsp_is_obj_kind(roots[0], TSP_OBJ_ARRAY)) {
      TspArray *array = (TspArray *)roots[0].as.obj;
      if ((uint32_t)start + i < array->length) value = array->items[(uint32_t)start + i];
    } else {
      TspTuple *tuple = (TspTuple *)roots[0].as.obj;
      if ((uint32_t)start + i < tuple->length) value = tuple->items[(uint32_t)start + i];
    }
    tsp_array_push(roots[1], value);
  }
  if (copy) {
    TspValue created = tsp_array_new(0u, NULL);
    TspValue result_roots[2] = {receiver, created};
    TspRootFrame result_frame;
    tsp_gc_push_roots(&result_frame, result_roots, 2);
    for (uint32_t i = 0; i < (uint32_t)start; i++) {
      TspValue *items = NULL;
      uint32_t length = 0;
      if (tsp_is_obj_kind(receiver, TSP_OBJ_ARRAY)) {
        TspArray *a = (TspArray *)receiver.as.obj; items = a->items; length = a->length;
      } else {
        TspTuple *t = (TspTuple *)receiver.as.obj; items = t->items; length = t->length;
      }
      tsp_array_push(created, i < length ? items[i] : tsp_undefined());
    }
    for (uint32_t i = 0; i < insert; i++) tsp_array_push(created, args[2u + i]);
    for (uint32_t i = (uint32_t)start + (uint32_t)remove; i < old_count; i++) {
      TspValue *items = NULL;
      uint32_t length = 0;
      if (tsp_is_obj_kind(receiver, TSP_OBJ_ARRAY)) {
        TspArray *a = (TspArray *)receiver.as.obj; items = a->items; length = a->length;
      } else {
        TspTuple *t = (TspTuple *)receiver.as.obj; items = t->items; length = t->length;
      }
      tsp_array_push(created, i < length ? items[i] : tsp_undefined());
    }
    TspValue result = result_roots[1];
    tsp_gc_pop_roots(&result_frame);
    tsp_gc_pop_roots(&frame);
    return result;
  }
  TspArray *array = (TspArray *)receiver.as.obj;
  while (array->length < new_count) tsp_array_push(receiver, tsp_undefined());
  size_t tail = (size_t)old_count - ((size_t)start + (size_t)remove);
  if (tail > 0) {
    memmove(array->items + (size_t)start + insert,
            array->items + (size_t)start + (size_t)remove,
            tsp_size_mul(tail, sizeof(TspValue)));
  }
  for (uint32_t i = 0; i < insert; i++) array->items[(size_t)start + i] = args[2u + i];
  array->length = new_count;
  TspValue result = roots[1];
  tsp_gc_pop_roots(&frame);
  return result;
}

TspValue tsp_array_extra_mutation(TspValue receiver, const char *method,
                                  uint32_t argc, TspValue *args) {
  uint32_t count = tsp_arr_mut_length(receiver);
  if (strcmp(method, "reverse") == 0) {
    TspArray *array = tsp_arr_mut_array(receiver);
    for (uint32_t i = 0; i < array->length / 2u; i++) {
      TspValue swap = array->items[i];
      array->items[i] = array->items[array->length - 1u - i];
      array->items[array->length - 1u - i] = swap;
    }
    return receiver;
  }
  if (strcmp(method, "toReversed") == 0) return tsp_arr_mut_to_reversed(receiver);
  if (strcmp(method, "sort") == 0) return tsp_arr_mut_sort(receiver, argc, args, false);
  if (strcmp(method, "toSorted") == 0) return tsp_arr_mut_sort(receiver, argc, args, true);
  if (strcmp(method, "splice") == 0) return tsp_arr_mut_splice(receiver, argc, args, false);
  if (strcmp(method, "toSpliced") == 0) return tsp_arr_mut_splice(receiver, argc, args, true);
  if (strcmp(method, "shift") == 0) {
    TspArray *array = tsp_arr_mut_array(receiver);
    if (array->length == 0) return tsp_undefined();
    TspValue first = array->items[0];
    if (array->length > 1u) {
      memmove(array->items, array->items + 1u,
              tsp_size_mul(array->length - 1u, sizeof(TspValue)));
    }
    array->length--;
    return first;
  }
  if (strcmp(method, "unshift") == 0) {
    TspArray *array = tsp_arr_mut_array(receiver);
    if (argc == 0) return tsp_int((int64_t)array->length);
    if ((uint64_t)array->length + argc > UINT32_MAX) tsp_trap("array capacity overflow");
    uint32_t old = array->length;
    while (array->length < old + argc) tsp_array_push(receiver, tsp_undefined());
    if (old > 0) {
      memmove(array->items + argc, array->items,
              tsp_size_mul(old, sizeof(TspValue)));
    }
    for (uint32_t i = 0; i < argc; i++) array->items[i] = args[i];
    array->length = old + argc;
    return tsp_int((int64_t)array->length);
  }
  if (strcmp(method, "with") == 0) {
    if (argc < 2 || args[0].tag != TSP_VAL_INT) tsp_trap("with expects an Int index");
    int64_t index = args[0].as.i;
    if (index < 0) index += (int64_t)count;
    if (index < 0 || index >= (int64_t)count) tsp_trap("array index out of bounds");
    TspValue result = tsp_array_new(0u, NULL);
    TspValue roots[3] = {receiver, result, args[1]};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 3);
    for (uint32_t i = 0; i < count; i++) {
      TspValue item = tsp_undefined();
      if (tsp_is_obj_kind(roots[0], TSP_OBJ_ARRAY)) {
        TspArray *a = (TspArray *)roots[0].as.obj; if (i < a->length) item = a->items[i];
      } else {
        TspTuple *t = (TspTuple *)roots[0].as.obj; if (i < t->length) item = t->items[i];
      }
      tsp_array_push(roots[1], (int64_t)i == index ? roots[2] : item);
    }
    TspValue made = roots[1];
    tsp_gc_pop_roots(&frame);
    return made;
  }
  if (strcmp(method, "fill") == 0) {
    TspArray *array = tsp_arr_mut_array(receiver);
    TspValue value = argc > 0 ? args[0] : tsp_undefined();
    int64_t start = argc > 1 && args[1].tag == TSP_VAL_INT ? tsp_arr_mut_clamp(args[1].as.i, array->length) : 0;
    int64_t end = argc > 2 && args[2].tag == TSP_VAL_INT ? tsp_arr_mut_clamp(args[2].as.i, array->length) : (int64_t)array->length;
    for (int64_t i = start; i < end; i++) array->items[i] = value;
    return receiver;
  }
  if (strcmp(method, "copyWithin") == 0) {
    TspArray *array = tsp_arr_mut_array(receiver);
    int64_t target = argc > 0 && args[0].tag == TSP_VAL_INT ? tsp_arr_mut_clamp(args[0].as.i, array->length) : 0;
    int64_t start = argc > 1 && args[1].tag == TSP_VAL_INT ? tsp_arr_mut_clamp(args[1].as.i, array->length) : 0;
    int64_t end = argc > 2 && args[2].tag == TSP_VAL_INT ? tsp_arr_mut_clamp(args[2].as.i, array->length) : (int64_t)array->length;
    if (end > start && target < (int64_t)array->length) {
      size_t amount = (size_t)(end - start);
      if (amount > array->length - (size_t)target) amount = array->length - (size_t)target;
      memmove(array->items + target, array->items + start,
              tsp_size_mul(amount, sizeof(TspValue)));
    }
    return receiver;
  }
  if (strcmp(method, "concat") == 0) {
    TspValue result = tsp_array_new(0u, NULL);
    TspValue roots[3] = {receiver, result, tsp_undefined()};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 3);
    uint32_t initial = tsp_arr_mut_length(receiver);
    for (uint32_t i = 0; i < initial; i++) {
      TspValue value = tsp_undefined();
      if (tsp_is_obj_kind(receiver, TSP_OBJ_ARRAY)) {
        TspArray *a = (TspArray *)receiver.as.obj; if (i < a->length) value = a->items[i];
      } else {
        TspTuple *t = (TspTuple *)receiver.as.obj; if (i < t->length) value = t->items[i];
      }
      tsp_array_push(roots[1], value);
    }
    for (uint32_t a = 0; a < argc; a++) {
      TspValue item = args[a];
      if (tsp_is_obj_kind(item, TSP_OBJ_ARRAY) || tsp_is_obj_kind(item, TSP_OBJ_TUPLE)) {
        uint32_t n = tsp_arr_mut_length(item);
        for (uint32_t i = 0; i < n; i++) {
          TspValue value = tsp_undefined();
          if (tsp_is_obj_kind(item, TSP_OBJ_ARRAY)) {
            TspArray *arr = (TspArray *)item.as.obj; if (i < arr->length) value = arr->items[i];
          } else {
            TspTuple *t = (TspTuple *)item.as.obj; if (i < t->length) value = t->items[i];
          }
          tsp_array_push(roots[1], value);
        }
      } else {
        tsp_array_push(roots[1], item);
      }
    }
    TspValue made = roots[1];
    tsp_gc_pop_roots(&frame);
    return made;
  }
  tsp_trap("array mutation method not found");
}
