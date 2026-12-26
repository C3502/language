/* Startup and shutdown without static dependencies on optional features. */
#include "tsp_runtime.h"

#ifdef _WIN32
#include <fcntl.h>
#include <io.h>

static void tsp_set_binary_output(FILE *stream) {
  int fd = _fileno(stream);
  if (fd >= 0) (void)_setmode(fd, _O_BINARY);
}
#endif

int tsp_program_argc;
char **tsp_program_argv;

void tsp_init_program(int argc, char **argv) {
#ifdef _WIN32
  /* Keep the same UTF-8 bytes and LF newlines as the JS backend. */
  tsp_set_binary_output(stdout);
  tsp_set_binary_output(stderr);
#endif
  tsp_program_argc = argc;
  tsp_program_argv = argv;
}

/* The single-threaded runtime enables these hooks only on first use. */
static void (*tsp_drain_jobs)(void);
static bool (*tsp_report_rejections)(void);
static bool (*tsp_timer_step)(void);

void tsp_enable_promise_jobs(void (*drain)(void), bool (*report)(void)) {
  tsp_drain_jobs = drain;
  tsp_report_rejections = report;
}

void tsp_enable_timer_jobs(bool (*step)(void)) { tsp_timer_step = step; }

bool tsp_step_timer_jobs(void) {
  return tsp_timer_step != NULL && tsp_timer_step();
}

int tsp_finish_program(void) {
  do {
    if (tsp_drain_jobs != NULL) tsp_drain_jobs();
  } while (tsp_step_timer_jobs());
  if (tsp_error_pending()) {
    TspResult taken = tsp_try_take();
    fprintf(stderr, "Uncaught %s\n", tsp_value_to_cstr(taken.value));
    fflush(stderr);
    return 1;
  }
  return tsp_report_rejections != NULL && tsp_report_rejections();
}
