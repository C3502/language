/* Console output, independently linkable from the other builtins. */
#include "tsp_runtime.h"

static TspValue tsp_std_console_write(FILE *stream, uint32_t argc,
                                      TspValue *args) {
  TspValue argument = argc > 0 ? args[0] : tsp_undefined();
  TspValue text = tsp_to_string(argument);
  tsp_str_write_utf8(text, stream);
  fputc('\n', stream);
  fflush(stream);
  return tsp_undefined();
}

TspValue tsp_console_info(uint32_t argc, TspValue *args) {
  return tsp_std_console_write(stdout, argc, args);
}

TspValue tsp_console_error(uint32_t argc, TspValue *args) {
  return tsp_std_console_write(stderr, argc, args);
}

TspValue tsp_console_call(const char *name, uint32_t argc, TspValue *args) {
  if (strcmp(name, "Console.info") == 0 || strcmp(name, "Console.log") == 0) {
    return tsp_console_info(argc, args);
  }
  if (strcmp(name, "Console.warn") == 0 || strcmp(name, "Console.error") == 0) {
    return tsp_console_error(argc, args);
  }
  tsp_trapf("unknown standard library builtin: %s", name);
}
