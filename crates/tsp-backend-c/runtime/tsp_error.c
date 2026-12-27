/*
 * Runtime error propagation slots and Error object construction.
 */

#include "tsp_runtime.h"

bool tsp_pending_error_flag = false;
TspValue tsp_pending_error_value;

void tsp_raise(TspValue error) {
  tsp_pending_error_flag = true;
  tsp_pending_error_value = error;
}

bool tsp_error_pending(void) {
  return tsp_pending_error_flag;
}

TspResult tsp_try_take(void) {
  TspResult result;
  if (tsp_pending_error_flag) {
    result.rejected = true;
    result.value = tsp_pending_error_value;
    tsp_pending_error_flag = false;
    tsp_pending_error_value = tsp_undefined();
  } else {
    result.rejected = false;
    result.value = tsp_undefined();
  }
  return result;
}

TspValue tsp_std_error_new(const char *name, const char *message) {
  TspError *error = (TspError *)tsp_alloc(sizeof(TspError));
  error->header.kind = TSP_OBJ_ERROR;
  error->header.type_id = 0;
  error->name = tsp_undefined();
  error->message = tsp_undefined();
  error->cause = tsp_undefined();
  error->stack = tsp_undefined();
  error->errors = tsp_undefined();
  TspValue error_value = tsp_obj(&error->header);
  TspValue roots[4] = {error_value, tsp_undefined(), tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  roots[1] = tsp_str_from_cstr(name);
  roots[2] = tsp_str_from_cstr(message);
  error->name = roots[1];
  error->message = roots[2];
  error->cause = tsp_undefined();
  size_t name_len = strlen(name);
  size_t message_len = strlen(message);
  size_t stack_len =
      tsp_size_add(name_len, message_len > 0 ? tsp_size_add(message_len, 2u) : 0u);
  if (stack_len == 0) {
    roots[3] = tsp_str_from_cstr("Error");
  } else {
    char *stack_text =
        (char *)tsp_buf_alloc_atomic(tsp_size_add(stack_len, 1u));
    if (stack_text == NULL) {
      tsp_trap("out of memory");
    }
    memcpy(stack_text, name, name_len);
    if (message_len > 0) {
      stack_text[name_len] = ':';
      stack_text[name_len + 1u] = ' ';
      memcpy(stack_text + name_len + 2u, message, message_len);
    }
    stack_text[stack_len] = '\0';
    roots[3] = tsp_str_from_cstr(stack_text);
    tsp_buf_free_atomic_accounted(stack_text,
                                  tsp_size_add(stack_len, 1u));
  }
  error->stack = roots[3];
  tsp_gc_pop_roots(&frame);
  return error_value;
}

TspValue tsp_std_error_create(uint32_t argc, TspValue *args) {
  TspValue message = argc > 0 ? tsp_to_string(args[0])
                              : tsp_str_from_cstr("");
  TspValue roots[2] = {message, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  TspString *text = (TspString *)roots[0].as.obj;
  char *copy =
      (char *)tsp_buf_alloc_atomic(tsp_size_add(text->byte_len, 1u));
  if (copy == NULL) {
    tsp_trap("out of memory");
  }
  memcpy(copy, text->bytes, text->byte_len);
  copy[text->byte_len] = '\0';
  roots[1] = tsp_std_error_new("Error", copy);
  tsp_buf_free_atomic_accounted(copy,
                                tsp_size_add(text->byte_len, 1u));
  TspError *error = (TspError *)roots[1].as.obj;
  error->cause = argc > 1 ? args[1] : tsp_undefined();
  tsp_gc_pop_roots(&frame);
  return roots[1];
}
