/* Thin object wrapper over tsp-runtime's dependency-free regexp engine. */
#include "tsp_runtime.h"

static uint32_t tsp_regexp_flag_count(TspString *flags, const char *flag) {
  return strchr(flags->bytes, flag[0]) != NULL ? 1u : 0u;
}

static TspValue tsp_regexp_method(TspValue receiver, const char *name,
                                  uint32_t argc, TspValue *args);

static TspValue tsp_regexp_make(const char *pattern, size_t pattern_len,
                                const char *flags, size_t flags_len) {
  TspValue roots[3] = {tsp_undefined(), tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 3);
  roots[0] = tsp_str_from_literal(pattern, pattern_len);
  roots[1] = tsp_str_from_literal(flags ? flags : "", flags_len);
  TspRegExp *regexp = (TspRegExp *)tsp_alloc(sizeof(TspRegExp));
  regexp->header.kind = TSP_OBJ_REGEXP;
  regexp->header.type_id = 0;
  regexp->pattern = roots[0];
  regexp->flags = roots[1];
  regexp->last_index = 0;
  roots[2] = tsp_obj(&regexp->header);
  TspRtBytes checked = {NULL, 0};
  TspString *p = (TspString *)roots[0].as.obj;
  TspString *f = (TspString *)roots[1].as.obj;
  TspRtStatus status = tsp_rt_regexp_exec(
      (const uint8_t *)p->bytes, p->byte_len, (const uint8_t *)f->bytes,
      f->byte_len, (const uint8_t *)"", 0, 0, false, &checked);
  tsp_rt_free_bytes(checked.data, checked.len);
  if (status != TSP_RT_OK) {
    tsp_gc_pop_roots(&frame);
    tsp_trap("invalid regular expression");
  }
  tsp_gc_pop_roots(&frame);
  tsp_install_regexp_method(tsp_regexp_method);
  return roots[2];
}

TspValue tsp_regexp_literal(const char *pattern, size_t pattern_len,
                            const char *flags) {
  return tsp_regexp_make(pattern, pattern_len, flags, flags ? strlen(flags) : 0);
}

static bool tsp_regexp_is_global(TspRegExp *regexp) {
  TspString *flags = (TspString *)regexp->flags.as.obj;
  return tsp_regexp_flag_count(flags, "g") != 0;
}

static bool tsp_regexp_is_sticky(TspRegExp *regexp) {
  TspString *flags = (TspString *)regexp->flags.as.obj;
  return tsp_regexp_flag_count(flags, "y") != 0;
}

static TspValue tsp_regexp_exec_at(TspRegExp *regexp, TspString *input,
                                   bool advance_empty) {
  TspValue input_value = tsp_obj(&input->header);
  TspValue regexp_value = tsp_obj(&regexp->header);
  TspValue roots[4] = {input_value, regexp_value, tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  TspString *pattern = (TspString *)regexp->pattern.as.obj;
  TspString *flags = (TspString *)regexp->flags.as.obj;
  size_t start = (size_t)regexp->last_index;
  /*
   * The Rust ABI accepts a cursor at the end of the string, but not beyond
   * it.  `matchAll` advances an empty match by one code unit, so its final
   * probe necessarily lands just past the end and must terminate as a normal
   * failed match rather than trap.
   */
  if (regexp->last_index < 0 || start > input->length) {
    if (tsp_regexp_is_global(regexp) || tsp_regexp_is_sticky(regexp)) {
      regexp->last_index = 0;
    }
    tsp_gc_pop_roots(&frame);
    return tsp_undefined();
  }
  TspRtBytes out = {NULL, 0};
  TspRtStatus status = tsp_rt_regexp_exec(
      (const uint8_t *)pattern->bytes, pattern->byte_len,
      (const uint8_t *)flags->bytes, flags->byte_len,
      (const uint8_t *)input->bytes, input->byte_len, start,
      tsp_regexp_is_sticky(regexp), &out);
  if (status != TSP_RT_OK) {
    tsp_rt_free_bytes(out.data, out.len);
    tsp_gc_pop_roots(&frame);
    tsp_trap("regular expression execution failed");
  }
  if (out.len < 32u) {
    tsp_rt_free_bytes(out.data, out.len);
    tsp_gc_pop_roots(&frame);
    tsp_trap("regular expression returned a truncated result");
  }
  int64_t header[4];
  memcpy(header, out.data, sizeof(header));
  if (header[3] < 0 || header[3] > 65536 ||
      out.len < 32u + (size_t)header[3] * 16u) {
    tsp_rt_free_bytes(out.data, out.len);
    tsp_gc_pop_roots(&frame);
    tsp_trap("regular expression returned an invalid result");
  }
  if (!header[0]) {
    tsp_rt_free_bytes(out.data, out.len);
    if (tsp_regexp_is_global(regexp) || tsp_regexp_is_sticky(regexp)) {
      regexp->last_index = 0;
    }
    tsp_gc_pop_roots(&frame);
    return tsp_undefined();
  }
  roots[2] = tsp_array_new(0u, NULL);
  TspArray *match = (TspArray *)roots[2].as.obj;
  match->regexp_match = true;
  match->regexp_index = header[1];
  match->regexp_input = roots[0];
  const int64_t *offsets = (const int64_t *)(out.data + 32u);
  for (int64_t i = 0; i < header[3]; i++) {
    int64_t begin = offsets[i * 2];
    int64_t end = offsets[i * 2 + 1];
    if (begin < 0 || end < begin || (uint64_t)end > input->length) {
      tsp_array_push(roots[2], tsp_undefined());
    } else {
      tsp_array_push(roots[2], tsp_str_slice_units(roots[0], begin, end));
    }
  }
  tsp_rt_free_bytes(out.data, out.len);
  if (tsp_regexp_is_global(regexp) || tsp_regexp_is_sticky(regexp)) {
    regexp->last_index = advance_empty && header[1] == header[2]
                             ? header[2] + 1
                             : header[2];
  }
  TspValue result = roots[2];
  tsp_gc_pop_roots(&frame);
  return result;
}

static TspValue tsp_regexp_match_all(TspRegExp *regexp, TspString *input) {
  if (!tsp_regexp_is_global(regexp)) {
    tsp_trap("String.matchAll expects a global RegExp");
  }
  TspValue roots[2] = {tsp_obj(&input->header), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  roots[1] = tsp_array_new(0u, NULL);
  int64_t saved_index = regexp->last_index;
  regexp->last_index = 0;
  for (;;) {
    TspValue match = tsp_regexp_exec_at(regexp, input, true);
    if (match.tag == TSP_VAL_UNDEFINED) break;
    tsp_array_push(roots[1], match);
  }
  regexp->last_index = saved_index;
  roots[0] = tsp_iterator_new(roots[1]);
  TspValue result = roots[0];
  tsp_gc_pop_roots(&frame);
  return result;
}

static TspValue tsp_regexp_method(TspValue receiver, const char *name, uint32_t argc,
                           TspValue *args) {
  TspRegExp *regexp = (TspRegExp *)receiver.as.obj;
  if (strcmp(name, "toString") == 0) {
    TspValue roots[4] = {tsp_undefined(), regexp->pattern,
                         tsp_undefined(), regexp->flags};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 4);
    roots[0] = tsp_str_from_cstr("/");
    roots[2] = tsp_str_from_cstr("/");
    roots[0] = tsp_str_concat(roots[0], roots[1]);
    roots[0] = tsp_str_concat(roots[0], roots[2]);
    roots[0] = tsp_str_concat(roots[0], roots[3]);
    TspValue result = roots[0];
    tsp_gc_pop_roots(&frame);
    return result;
  }
  if (strcmp(name, "exec") == 0 || strcmp(name, "test") == 0 ||
      strcmp(name, "__tsp_match_all") == 0) {
    if (argc == 0 || !tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
      tsp_trap("RegExp method expects a String");
    }
    TspString *input = (TspString *)args[0].as.obj;
    if (strcmp(name, "__tsp_match_all") == 0) {
      return tsp_regexp_match_all(regexp, input);
    }
    TspValue match = tsp_regexp_exec_at(regexp, input, false);
    return strcmp(name, "test") == 0 ? tsp_bool(match.tag != TSP_VAL_UNDEFINED) : match;
  }
  return tsp_unsupported(name);
}

TspValue tsp_call_regexp_builtin(const char *name, uint32_t argc, TspValue *args) {
  if (strcmp(name, "RegExp") == 0 || strcmp(name, "RegExp.constructor") == 0 ||
      strcmp(name, "RegExp.parse") == 0) {
    TspValue roots[2] = {tsp_undefined(), tsp_undefined()};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 2);
    roots[0] = argc > 0 ? tsp_to_string(args[0]) : tsp_str_from_cstr("");
    roots[1] = argc > 1 && args[1].tag != TSP_VAL_UNDEFINED
                   ? tsp_to_string(args[1])
                   : tsp_str_from_cstr("");
    TspString *p = (TspString *)roots[0].as.obj;
    TspString *f = (TspString *)roots[1].as.obj;
    TspValue regexp;
    if (strcmp(name, "RegExp.parse") == 0) {
      TspValue promise;
      /* Construct through a small validation probe, converting failures to rejections. */
      TspRtBytes checked = {NULL, 0};
      TspRtStatus status = tsp_rt_regexp_exec(
          (const uint8_t *)p->bytes, p->byte_len, (const uint8_t *)f->bytes,
          f->byte_len, (const uint8_t *)"", 0, 0, false, &checked);
      tsp_rt_free_bytes(checked.data, checked.len);
      if (status == TSP_RT_OK) {
        regexp = tsp_regexp_literal(p->bytes, p->byte_len, f->bytes);
        promise = tsp_promise_resolved(regexp);
      } else {
        promise = tsp_promise_rejected(tsp_std_error_new("Error", "RegExp.parse failed"));
      }
      tsp_gc_pop_roots(&frame);
      return promise;
    }
    regexp = tsp_regexp_literal(p->bytes, p->byte_len, f->bytes);
    tsp_gc_pop_roots(&frame);
    return regexp;
  }
  if (strcmp(name, "RegExp.escape") == 0) {
    if (argc == 0) return tsp_str_from_cstr("");
    TspValue text = tsp_to_string(args[0]);
    TspString *s = (TspString *)text.as.obj;
    TspRtBytes out = {NULL, 0};
    TspRtStatus status = tsp_rt_regexp_escape(
        (const uint8_t *)s->bytes, s->byte_len, &out);
    return tsp_rt_string_result(status, out, name);
  }
  return tsp_unsupported(name);
}
