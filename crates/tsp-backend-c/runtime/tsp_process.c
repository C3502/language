/* GC and handle wrapper for the portable tsp-runtime process bridge. */

#include "tsp_runtime.h"

static TspValue tsp_process_singleton;
static bool tsp_process_singleton_ready = false;

static TspValue tsp_process_arguments(void) {
  if (tsp_program_argc < 0 || (uint64_t)tsp_program_argc > UINT32_MAX) {
    tsp_trap("process argument count overflow");
  }
  TspArray *array = (TspArray *)tsp_alloc(sizeof(TspArray));
  array->header.kind = TSP_OBJ_ARRAY;
  array->length = (uint32_t)tsp_program_argc;
  array->capacity = array->length;
  TspValue value = tsp_obj(&array->header);
  TspValue roots[2] = {value, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  if (array->length > 0) {
    array->items = (TspValue *)tsp_buf_alloc_ptrs(
        tsp_size_mul(sizeof(TspValue), (size_t)array->length));
    if (array->items == NULL) tsp_trap("out of memory");
    for (uint32_t i = 0; i < array->length; i++) {
      roots[1] = tsp_str_from_cstr(tsp_program_argv[i]);
      array->items[i] = roots[1];
    }
  }
  tsp_gc_pop_roots(&frame);
  return value;
}

static TspValue tsp_process_current(void) {
  if (!tsp_process_singleton_ready) {
    tsp_process_singleton = tsp_std_builtin("Process", tsp_process_call);
    tsp_gc_add_root(&tsp_process_singleton, 1u);
    tsp_process_singleton_ready = true;
  }
  return tsp_process_singleton;
}

static TspValue tsp_process_value(TspRtBytes bytes, const char *operation) {
  if (bytes.len == 0 && bytes.data == NULL) return tsp_undefined();
  return tsp_rt_string_result(TSP_RT_OK, bytes, operation);
}

static bool tsp_process_builtin(const char *name, uint32_t argc, TspValue *args,
                         TspValue *out) {
  if (strcmp(name, "Process.getCurrentProcess") == 0) {
    *out = tsp_process_current();
    return true;
  }
  if (strcmp(name, "Process.getArguments") == 0) {
    *out = tsp_process_arguments();
    return true;
  }
  if (strcmp(name, "Process.getEnvironmentVariable") == 0) {
    if (argc == 0 || !tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
      tsp_trap("getEnvironmentVariable expects a String");
    }
    TspString *text = (TspString *)args[0].as.obj;
    TspRtBytes bytes = {NULL, 0};
    TspRtStatus status = tsp_rt_process_env(
        (const uint8_t *)text->bytes, text->byte_len, &bytes);
    if (status != TSP_RT_OK) tsp_trap("getEnvironmentVariable failed");
    *out = tsp_process_value(bytes, "Process.getEnvironmentVariable");
    return true;
  }
  if (strcmp(name, "Process.getCurrentWorkingDirectory") == 0) {
    TspRtBytes bytes = {NULL, 0};
    TspRtStatus status = tsp_rt_process_current_dir(&bytes);
    if (status != TSP_RT_OK || (bytes.len == 0 && bytes.data == NULL)) {
      tsp_trap("working directory is unavailable");
    }
    *out = tsp_rt_string_result(status, bytes, name);
    return true;
  }
  if (strcmp(name, "Process.exit") == 0) {
    tsp_rt_process_flush_stdout();
    tsp_rt_process_flush_stderr();
    int32_t code = 0;
    if (argc > 0 && args[0].tag == TSP_VAL_INT) {
      if (args[0].as.i < INT32_MIN || args[0].as.i > INT32_MAX) {
        tsp_trap("Process.exit code is outside the int32 range");
      }
      code = (int32_t)args[0].as.i;
    }
    tsp_rt_process_exit(code);
  }
  return false;
}

TspValue tsp_process_call(const char *name, uint32_t argc, TspValue *args) {
  TspValue result;
  if (tsp_process_builtin(name, argc, args, &result)) return result;
  tsp_trapf("unknown Process builtin: %s", name);
}
