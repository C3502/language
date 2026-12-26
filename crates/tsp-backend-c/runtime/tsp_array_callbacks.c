/* Array/Tuple callback methods shared by both array-backed object kinds. */
#include "tsp_runtime.h"

static bool tsp_arr_cb_info(TspValue value, TspValue **items,
                            uint32_t *length) {
  if (tsp_is_obj_kind(value, TSP_OBJ_ARRAY)) {
    TspArray *array = (TspArray *)value.as.obj;
    *items = array->items;
    *length = array->length;
    return true;
  }
  if (tsp_is_obj_kind(value, TSP_OBJ_TUPLE)) {
    TspTuple *tuple = (TspTuple *)value.as.obj;
    *items = tuple->items;
    *length = tuple->length;
    return true;
  }
  return false;
}

static TspValue tsp_arr_cb_at(TspValue receiver, uint32_t index) {
  TspValue *items = NULL;
  uint32_t length = 0;
  if (!tsp_arr_cb_info(receiver, &items, &length) || index >= length) {
    return tsp_undefined();
  }
  return items[index];
}

TspValue tsp_array_extra_callback(TspValue receiver, const char *method,
                                  uint32_t argc, TspValue *args) {
  if (strcmp(method, "forEach") == 0 || strcmp(method, "every") == 0 ||
      strcmp(method, "some") == 0 || strcmp(method, "find") == 0 ||
      strcmp(method, "findFirst") == 0 || strcmp(method, "findIndex") == 0 ||
      strcmp(method, "findFirstIndex") == 0 || strcmp(method, "findLast") == 0 ||
      strcmp(method, "findLastIndex") == 0) {
    if (argc == 0) {
      tsp_trap("array callback method expects a callback");
    }
    bool reverse = strcmp(method, "findLast") == 0 ||
                   strcmp(method, "findLastIndex") == 0;
    bool wants_index = strcmp(method, "findIndex") == 0 ||
                       strcmp(method, "findFirstIndex") == 0 ||
                       strcmp(method, "findLastIndex") == 0;
    bool wants_value = !wants_index && strcmp(method, "forEach") != 0 &&
                       strcmp(method, "every") != 0 && strcmp(method, "some") != 0;
    TspValue roots[5] = {receiver, args[0], tsp_undefined(), tsp_undefined(),
                         tsp_undefined()};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 5);
    TspValue *items = NULL;
    uint32_t count = 0;
    (void)tsp_arr_cb_info(receiver, &items, &count);
    bool every = true;
    bool some = false;
    TspValue found = tsp_undefined();
    TspValue found_at = tsp_int(-1);
    for (uint32_t step = 0; step < count; step++) {
      uint32_t index = reverse ? count - 1u - step : step;
      roots[2] = tsp_arr_cb_at(roots[0], index);
      TspValue call_args[3] = {roots[2], tsp_int((int64_t)index), roots[0]};
      roots[3] = tsp_call_value(roots[1], 3u, call_args);
      if (tsp_error_pending()) {
        tsp_gc_pop_roots(&frame);
        return tsp_undefined();
      }
      bool truthy = tsp_truthy(roots[3]);
      if (strcmp(method, "every") == 0 && !truthy) {
        every = false;
        break;
      }
      if (strcmp(method, "some") == 0 && truthy) {
        some = true;
        break;
      }
      if ((strcmp(method, "find") == 0 || strcmp(method, "findFirst") == 0 ||
           strcmp(method, "findLast") == 0) && truthy) {
        found = roots[2];
        break;
      }
      if (wants_index && truthy) {
        found_at = tsp_int((int64_t)index);
        break;
      }
    }
    TspValue result = tsp_undefined();
    if (strcmp(method, "forEach") == 0) {
      result = tsp_undefined();
    } else if (strcmp(method, "every") == 0) {
      result = tsp_bool(every);
    } else if (strcmp(method, "some") == 0) {
      result = tsp_bool(some);
    } else if (wants_value) {
      result = found;
    } else {
      result = found_at;
    }
    tsp_gc_pop_roots(&frame);
    return result;
  }
  if (strcmp(method, "reduce") == 0 || strcmp(method, "reduceRight") == 0) {
    if (argc == 0) {
      tsp_trap("reduce expects a callback");
    }
    TspValue roots[5] = {receiver, args[0],
                         argc >= 2 ? args[1] : tsp_undefined(),
                         tsp_undefined(), tsp_undefined()};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 5);
    TspValue *items = NULL;
    uint32_t count = 0;
    (void)tsp_arr_cb_info(receiver, &items, &count);
    bool reverse = strcmp(method, "reduceRight") == 0;
    uint32_t first = 0;
    if (argc < 2) {
      if (count == 0) {
      tsp_gc_pop_roots(&frame);
      tsp_trap("reduce of empty array with no initial value");
    } else {
      roots[2] = tsp_arr_cb_at(roots[0], reverse ? count - 1u : 0u);
        first = 1;
      }
    }
    for (uint32_t step = first; step < count; step++) {
      uint32_t index = reverse ? count - 1u - step : step;
      roots[3] = tsp_arr_cb_at(roots[0], index);
      TspValue call_args[4] = {roots[2], roots[3], tsp_int((int64_t)index),
                               roots[0]};
      roots[4] = tsp_call_value(roots[1], 4u, call_args);
      if (tsp_error_pending()) {
        tsp_gc_pop_roots(&frame);
        return tsp_undefined();
      }
      roots[2] = roots[4];
    }
    TspValue result = roots[2];
    tsp_gc_pop_roots(&frame);
    return result;
  }
  tsp_trap("array callback method not found");
}
