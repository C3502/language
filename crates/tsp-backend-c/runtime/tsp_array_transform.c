/* Array flattening and flat-map transformations. */
#include "tsp_runtime.h"

static void tsp_arr_flat_append(TspValue value, int64_t depth, bool unlimited,
                                TspValue result) {
  if (depth == 0 && !unlimited) {
    tsp_array_push(result, value);
    return;
  }
  if (tsp_is_obj_kind(value, TSP_OBJ_ARRAY)) {
    TspArray *array = (TspArray *)value.as.obj;
    uint32_t count = array->length;
    for (uint32_t i = 0; i < count; i++) {
      TspValue item = i < array->length ? array->items[i] : tsp_undefined();
      tsp_arr_flat_append(item, depth - 1, unlimited, result);
    }
    return;
  }
  if (tsp_is_obj_kind(value, TSP_OBJ_TUPLE)) {
    TspTuple *tuple = (TspTuple *)value.as.obj;
    uint32_t count = tuple->length;
    for (uint32_t i = 0; i < count; i++) {
      TspValue item = i < tuple->length ? tuple->items[i] : tsp_undefined();
      tsp_arr_flat_append(item, depth - 1, unlimited, result);
    }
    return;
  }
  tsp_array_push(result, value);
}

static uint32_t tsp_arr_transform_length(TspValue value) {
  if (tsp_is_obj_kind(value, TSP_OBJ_ARRAY)) return ((TspArray *)value.as.obj)->length;
  return ((TspTuple *)value.as.obj)->length;
}

static TspValue tsp_arr_transform_item(TspValue value, uint32_t index) {
  if (tsp_is_obj_kind(value, TSP_OBJ_ARRAY)) {
    TspArray *array = (TspArray *)value.as.obj;
    return index < array->length ? array->items[index] : tsp_undefined();
  }
  TspTuple *tuple = (TspTuple *)value.as.obj;
  return index < tuple->length ? tuple->items[index] : tsp_undefined();
}

TspValue tsp_array_extra_transform(TspValue receiver, const char *method,
                                   uint32_t argc, TspValue *args) {
  if (strcmp(method, "flat") == 0) {
    int64_t depth = -1;
    if (argc > 0 && args[0].tag != TSP_VAL_UNDEFINED &&
        args[0].tag != TSP_VAL_NULL) {
      if (args[0].tag != TSP_VAL_INT) tsp_trap("flat depth must be an Int");
      depth = args[0].as.i;
    }
    if (depth < -1) tsp_trap("flat depth must be non-negative");
    TspValue result = tsp_array_new(0u, NULL);
    TspValue roots[2] = {receiver, result};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 2);
    uint32_t count = tsp_arr_transform_length(receiver);
    for (uint32_t i = 0; i < count; i++) {
      TspValue item = tsp_arr_transform_item(receiver, i);
      tsp_arr_flat_append(item, depth, depth < 0, roots[1]);
    }
    TspValue made = roots[1];
    tsp_gc_pop_roots(&frame);
    return made;
  }
  if (strcmp(method, "flatMap") == 0) {
    if (argc == 0) tsp_trap("flatMap expects a callback");
    TspValue roots[4] = {receiver, args[0], tsp_array_new(0u, NULL),
                         tsp_undefined()};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 4);
    uint32_t count = tsp_arr_transform_length(receiver);
    for (uint32_t i = 0; i < count; i++) {
      roots[3] = tsp_arr_transform_item(roots[0], i);
      TspValue call_args[3] = {roots[3], tsp_int((int64_t)i), roots[0]};
      TspValue mapped = tsp_call_value(roots[1], 3u, call_args);
      if (tsp_error_pending()) {
        tsp_gc_pop_roots(&frame);
        return tsp_undefined();
      }
      TspValue call_roots[1] = {mapped};
      TspRootFrame call_frame;
      tsp_gc_push_roots(&call_frame, call_roots, 1);
      tsp_arr_flat_append(call_roots[0], 1, false, roots[2]);
      tsp_gc_pop_roots(&call_frame);
    }
    TspValue made = roots[2];
    tsp_gc_pop_roots(&frame);
    return made;
  }
  if (strcmp(method, "clone") == 0) {
    TspValue result = tsp_array_new(0u, NULL);
    TspValue roots[2] = {receiver, result};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 2);
    uint32_t count = tsp_arr_transform_length(receiver);
    for (uint32_t i = 0; i < count; i++) {
      tsp_array_push(roots[1], tsp_arr_transform_item(receiver, i));
    }
    TspValue made = roots[1];
    tsp_gc_pop_roots(&frame);
    return made;
  }
  tsp_trap("array transform method not found");
}
