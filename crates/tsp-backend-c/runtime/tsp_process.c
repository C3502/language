/*
 * `std/process` host bridge: current process arguments, environment
 * variables, working directory, and process termination.
 */

#include "tsp_runtime.h"
#ifdef _WIN32
#include <direct.h>
#include <io.h>
#else
#include <unistd.h>
#endif

static int tsp_process_argc = 0;
static char **tsp_process_argv = NULL;
static TspValue tsp_process_singleton;
static bool tsp_process_singleton_ready = false;

void tsp_process_set_arguments(int argc, char **argv) {
  tsp_process_argc = argc;
  tsp_process_argv = argv;
#ifdef _WIN32
  (void)_setmode(_fileno(stdout), _O_BINARY);
  (void)_setmode(_fileno(stderr), _O_BINARY);
#endif
}

static TspValue tsp_process_arguments(void) {
  TspArray *array = (TspArray *)tsp_alloc(sizeof(TspArray));
  array->header.kind = TSP_OBJ_ARRAY;
  array->header.type_id = 0;
  array->length = (uint32_t)tsp_process_argc;
  array->capacity = array->length;
  array->items = NULL;
  TspValue array_value = tsp_obj(&array->header);
  TspValue roots[2] = {array_value, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  if (array->length > 0) {
    array->items = (TspValue *)malloc(sizeof(TspValue) * array->length);
    if (array->items == NULL) {
      tsp_trap("out of memory");
    }
    tsp_gc_account_bytes(sizeof(TspValue) * (size_t)array->length);
    for (uint32_t i = 0; i < array->length; i++) {
      roots[1] = tsp_str_from_cstr(tsp_process_argv[i]);
      array->items[i] = roots[1];
    }
  }
  tsp_gc_pop_roots(&frame);
  return array_value;
}

static TspValue tsp_process_current(void) {
  if (!tsp_process_singleton_ready) {
    tsp_process_singleton = tsp_std_builtin("process", "Process");
    tsp_gc_add_root(&tsp_process_singleton, 1u);
    tsp_process_singleton_ready = true;
  }
  return tsp_process_singleton;
}

static TspValue tsp_process_environment(const char *name) {
  const char *value = getenv(name);
  if (value == NULL) {
    return tsp_undefined();
  }
  return tsp_str_from_cstr(value);
}

static TspValue tsp_process_working_directory(void) {
  size_t capacity = 256;
  char *buffer = (char *)malloc(capacity);
  if (buffer == NULL) {
    tsp_trap("out of memory");
  }
  for (;;) {
#ifdef _WIN32
    if (_getcwd(buffer, (int)capacity) != NULL) {
#else
    if (getcwd(buffer, capacity) != NULL) {
#endif
      TspValue result = tsp_str_from_cstr(buffer);
      free(buffer);
      return result;
    }
    if (capacity >= 65536u) {
      free(buffer);
      tsp_trap("working directory path is too long");
    }
    capacity *= 2u;
    char *grown = (char *)realloc(buffer, capacity);
    if (grown == NULL) {
      free(buffer);
      tsp_trap("out of memory");
    }
    buffer = grown;
  }
}

bool tsp_process_builtin(const char *name, uint32_t argc, TspValue *args,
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
    TspString *string = (TspString *)args[0].as.obj;
    char *copy = (char *)malloc(string->byte_len + 1u);
    if (copy == NULL) {
      tsp_trap("out of memory");
    }
    memcpy(copy, string->bytes, string->byte_len);
    copy[string->byte_len] = '\0';
    *out = tsp_process_environment(copy);
    free(copy);
    return true;
  }
  if (strcmp(name, "Process.getCurrentWorkingDirectory") == 0) {
    *out = tsp_process_working_directory();
    return true;
  }
  if (strcmp(name, "Process.exit") == 0) {
    int code = 0;
    if (argc > 0 && args[0].tag == TSP_VAL_INT) {
      code = (int)args[0].as.i;
    }
    fflush(NULL);
    exit(code);
  }
  return false;
}
