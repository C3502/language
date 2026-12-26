/* First-class builtin namespaces and members. */
#include "tsp_runtime.h"

TspValue tsp_std_builtin(const char *name, TspBuiltinCall call) {
  TspBuiltin *builtin = (TspBuiltin *)tsp_alloc(sizeof(TspBuiltin));
  builtin->header.kind = TSP_OBJ_BUILTIN;
  builtin->header.type_id = 0;
  builtin->call = call;
  builtin->name = name;
  builtin->member = NULL;
  return tsp_obj(&builtin->header);
}

TspValue tsp_builtin_member(TspValue object, const char *name) {
  if (!tsp_is_obj_kind(object, TSP_OBJ_BUILTIN)) {
    tsp_trap("expected a builtin namespace");
  }
  TspBuiltin *builtin = (TspBuiltin *)object.as.obj;
  if (builtin->member != NULL) {
    tsp_trapf("nested builtin member not supported: %s", name);
  }
  TspBuiltin *member = (TspBuiltin *)tsp_alloc(sizeof(TspBuiltin));
  member->header.kind = TSP_OBJ_BUILTIN;
  member->header.type_id = 0;
  member->call = builtin->call;
  member->name = builtin->name;
  member->member = name;
  return tsp_obj(&member->header);
}

/* A first-class builtin carries its own feature-local dispatch function. */
static TspValue tsp_invoke_builtin(TspBuiltin *builtin, const char *method,
                                   uint32_t argc, TspValue *args) {
  const char *parts[] = {builtin->name, builtin->member, method};
  if (parts[1] == NULL && parts[2] == NULL) {
    return builtin->call(builtin->name, argc, args);
  }
  size_t len = 1u;
  for (size_t i = 0; i < 3u; i++) {
    if (parts[i] == NULL) continue;
    size_t part_len = strlen(parts[i]);
    if (part_len >= SIZE_MAX - len) tsp_trap("builtin name is too long");
    len += part_len + 1u;
  }
  char *full = (char *)tsp_buf_alloc_atomic(len);
  if (full == NULL) tsp_trap("out of memory");
  char *end = full;
  for (size_t i = 0; i < 3u; i++) {
    if (parts[i] == NULL) continue;
    if (i > 0) *end++ = '.';
    size_t part_len = strlen(parts[i]);
    memcpy(end, parts[i], part_len);
    end += part_len;
  }
  *end = '\0';
  TspValue result = builtin->call(full, argc, args);
  tsp_buf_free_atomic_accounted(full, len);
  return result;
}

TspValue tsp_call_builtin_method(TspValue object, const char *name,
                                 uint32_t argc, TspValue *args) {
  if (!tsp_is_obj_kind(object, TSP_OBJ_BUILTIN)) {
    tsp_trap("expected a builtin namespace");
  }
  return tsp_invoke_builtin((TspBuiltin *)object.as.obj, name, argc, args);
}

TspValue tsp_call_builtin_value(TspValue object, uint32_t argc, TspValue *args) {
  return tsp_call_builtin_method(object, NULL, argc, args);
}
