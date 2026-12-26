/* Dispatch table for the full Array/Tuple prototype surface. */
#include "tsp_runtime.h"

TspValue tsp_array_extra_callback(TspValue receiver, const char *method,
                                  uint32_t argc, TspValue *args);
TspValue tsp_array_extra_mutation(TspValue receiver, const char *method,
                                  uint32_t argc, TspValue *args);
TspValue tsp_array_extra_transform(TspValue receiver, const char *method,
                                   uint32_t argc, TspValue *args);

bool tsp_array_extra_method(TspValue receiver, const char *method,
                            uint32_t argc, TspValue *args, TspValue *out) {
  static const char *const callbacks[] = {
      "forEach", "every", "some", "reduce", "reduceRight", "find",
      "findFirst", "findFirstIndex", "findIndex", "findLast", "findLastIndex"};
  static const char *const mutations[] = {
      "reverse", "toReversed", "sort", "toSorted", "splice", "toSpliced",
      "with", "shift", "unshift", "concat", "fill", "copyWithin"};
  static const char *const transforms[] = {"flat", "flatMap", "clone"};
  for (size_t i = 0; i < sizeof callbacks / sizeof callbacks[0]; i++) {
    if (strcmp(method, callbacks[i]) == 0) {
      *out = tsp_array_extra_callback(receiver, method, argc, args);
      return true;
    }
  }
  for (size_t i = 0; i < sizeof mutations / sizeof mutations[0]; i++) {
    if (strcmp(method, mutations[i]) == 0) {
      *out = tsp_array_extra_mutation(receiver, method, argc, args);
      return true;
    }
  }
  for (size_t i = 0; i < sizeof transforms / sizeof transforms[0]; i++) {
    if (strcmp(method, transforms[i]) == 0) {
      *out = tsp_array_extra_transform(receiver, method, argc, args);
      return true;
    }
  }
  return false;
}
