/* Thin object wrapper over tsp-runtime's dependency-free regexp engine. */
#include "tsp_runtime.h"

extern TspValue tsp_map_new(uint32_t argc, TspValue *args);
extern TspValue tsp_col_map_method(TspValue receiver, const char *method,
                                   uint32_t argc, TspValue *args);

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
  roots[0] = pattern_len == 0 ? tsp_str_from_cstr("(?:)")
                              : tsp_str_from_literal(pattern, pattern_len);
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
  /*
   * ECMAScript exposes flags in canonical `dgimsuvy` order regardless of the
   * order supplied to the constructor.  Keep the validated pattern but
   * replace the caller's spelling with that canonical representation.
   */
  {
    static const char order[] = "dgimsuvy";
    char canonical[sizeof order];
    size_t length = 0;
    for (size_t i = 0; i + 1u < sizeof order; i++) {
      if (strchr(f->bytes, order[i]) != NULL) {
        canonical[length++] = order[i];
      }
    }
    roots[1] = tsp_str_from_literal(canonical, length);
    regexp->flags = roots[1];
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

static TspValue tsp_regexp_named_groups(TspRegExp *regexp, TspValue input,
                                        const int64_t *offsets, int64_t group_count,
                                        bool indices) {
  /*
   * Keep the map and input rooted while constructing keys and sliced values.
   * The shadow collector may run from any allocation below (including map
   * growth), so returning an unrooted map here is not safe.
   */
  TspValue roots[4] = {input, tsp_undefined(), tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  TspString *pattern = (TspString *)regexp->pattern.as.obj;
  roots[1] = tsp_map_new(0u, NULL);
  size_t name_offsets[256], name_lengths[256];
  uint32_t name_capture[256];
  size_t name_count = 0;
  uint32_t capture = 0;
  bool escaped = false;
  bool in_class = false;
  for (size_t i = 0; i < pattern->byte_len; i++) {
    unsigned char ch = (unsigned char)pattern->bytes[i];
    if (escaped) {
      escaped = false;
      continue;
    }
    if (ch == '\\') {
      escaped = true;
      continue;
    }
    if (ch == '[') {
      in_class = true;
      continue;
    }
    if (ch == ']' && in_class) {
      in_class = false;
      continue;
    }
    if (in_class || ch != '(') continue;

    bool capturing = true;
    bool named = false;
    size_t name_start = 0;
    size_t name_end = 0;
    if (i + 1u < pattern->byte_len && pattern->bytes[i + 1u] == '?') {
      capturing = false;
      if (i + 3u < pattern->byte_len && pattern->bytes[i + 2u] == '<' &&
          pattern->bytes[i + 3u] != '=' && pattern->bytes[i + 3u] != '!') {
        capturing = true;
        named = true;
        name_start = i + 3u;
        name_end = name_start;
        while (name_end < pattern->byte_len && pattern->bytes[name_end] != '>') {
          name_end++;
        }
      }
    }
    if (!capturing) continue;

    capture++;
    if (named && name_end < pattern->byte_len &&
        capture < (uint32_t)group_count && name_count < 256u) {
      name_offsets[name_count] = name_start;
      name_lengths[name_count] = name_end - name_start;
      name_capture[name_count] = capture;
      name_count++;
    }
  }
  for (size_t n = 0; n < name_count; n++) {
    bool already = false;
    roots[2] = tsp_str_from_literal(pattern->bytes + name_offsets[n], name_lengths[n]);
    TspValue has_args[1] = {roots[2]};
    TspValue has = tsp_col_map_method(roots[1], "has", 1u, has_args);
    already = has.tag == TSP_VAL_BOOL && has.as.b;
    if (already) continue;
    uint32_t selected = name_capture[n];
    bool found = false;
    for (size_t j = n; j < name_count; j++) {
      if (name_lengths[j] != name_lengths[n] ||
          memcmp(pattern->bytes + name_offsets[j], pattern->bytes + name_offsets[n],
                 name_lengths[n]) != 0) continue;
      int64_t begin = offsets[name_capture[j] * 2];
      int64_t finish = offsets[name_capture[j] * 2 + 1];
      if (begin >= 0 && finish >= begin) {
        selected = name_capture[j];
        found = true;
        break;
      }
    }
    int64_t begin = offsets[selected * 2];
    int64_t finish = offsets[selected * 2 + 1];
    if (!found) {
      roots[3] = tsp_undefined();
    } else if (indices) {
      TspValue range_items[2] = {tsp_int(begin), tsp_int(finish)};
      roots[3] = tsp_array_new(2u, range_items);
    } else {
      roots[3] = tsp_str_slice_units(roots[0], begin, finish);
    }
    TspValue set_args[2] = {roots[2], roots[3]};
    (void)tsp_col_map_method(roots[1], "set", 2u, set_args);
  }
  TspValue result = roots[1];
  tsp_gc_pop_roots(&frame);
  return result;
}

static TspValue tsp_regexp_exec_at(TspRegExp *regexp, TspString *input,
                                   bool advance_empty) {
  TspValue input_value = tsp_obj(&input->header);
  TspValue regexp_value = tsp_obj(&regexp->header);
  TspValue roots[6] = {input_value, regexp_value, tsp_undefined(),
                       tsp_undefined(), tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 6);
  TspString *pattern = (TspString *)regexp->pattern.as.obj;
  TspString *flags = (TspString *)regexp->flags.as.obj;
  bool stateful = tsp_regexp_is_global(regexp) || tsp_regexp_is_sticky(regexp);
  if (stateful &&
      (regexp->last_index < 0 ||
       (uint64_t)regexp->last_index > (uint64_t)input->length)) {
    regexp->last_index = 0;
    tsp_gc_pop_roots(&frame);
    return tsp_undefined();
  }
  size_t start =
      stateful && regexp->last_index > 0 ? (size_t)regexp->last_index : 0;
  /*
   * The Rust ABI accepts a cursor at the end of the string, but not beyond
   * it.  `matchAll` advances an empty match by one code unit, so its final
   * probe necessarily lands just past the end and must terminate as a normal
   * failed match rather than trap.
   */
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
  if (out.len < 40u) {
    tsp_rt_free_bytes(out.data, out.len);
    tsp_gc_pop_roots(&frame);
    tsp_trap("regular expression returned a truncated result");
  }
  int64_t header[4];
  memcpy(header, out.data, sizeof(header));
  if (header[3] < 0 || header[3] > 65536 ||
      out.len < 40u + (size_t)header[3] * 16u) {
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
  match->regexp_groups = tsp_undefined();
  match->regexp_indices = tsp_undefined();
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
  if (tsp_regexp_flag_count(flags, "d") != 0) {
    roots[3] = tsp_array_new(0u, NULL);
    TspArray *indices = (TspArray *)roots[3].as.obj;
    /*
     * `indices` is itself an array, but carries the named-group table as
     * metadata (`match.indices.groups`).  Use a sentinel index to distinguish
     * it from the outer Match array without growing the public ABI layout.
     */
    indices->regexp_match = true;
    indices->regexp_index = INT64_MIN;
    indices->regexp_input = tsp_undefined();
    indices->regexp_groups = tsp_undefined();
    indices->regexp_indices = tsp_undefined();
    for (int64_t i = 0; i < header[3]; i++) {
      int64_t begin = offsets[i * 2];
      int64_t finish = offsets[i * 2 + 1];
      if (begin < 0 || finish < begin) {
        tsp_array_push(roots[3], tsp_undefined());
      } else {
        TspValue range_items[2] = {tsp_int(begin), tsp_int(finish)};
        TspValue range = tsp_array_new(2u, range_items);
        tsp_array_push(roots[3], range);
      }
    }
    match->regexp_indices = roots[3];
  }
  roots[4] =
      tsp_regexp_named_groups(regexp, roots[0], offsets, header[3], false);
  if (((TspMap *)roots[4].as.obj)->size > 0) {
    match->regexp_groups = roots[4];
    if (match->regexp_indices.tag == TSP_VAL_OBJ) {
      roots[5] =
          tsp_regexp_named_groups(regexp, roots[0], offsets, header[3], true);
      ((TspArray *)match->regexp_indices.as.obj)->regexp_groups = roots[5];
    }
  }
  const int64_t *tail = (const int64_t *)(out.data + 32u + (size_t)header[3] * 16u);
  if (stateful) {
    regexp->last_index = (advance_empty && header[1] == header[2])
                             ? tail[0] : header[2];
  }
  tsp_rt_free_bytes(out.data, out.len);
  TspValue result = roots[2];
  tsp_gc_pop_roots(&frame);
  return result;
}

static TspValue tsp_regexp_replace_callback(TspRegExp *regexp, TspValue input,
                                            TspValue callback, bool all) {
  if (all && !tsp_regexp_is_global(regexp)) {
    tsp_trap("String.replaceAll expects a global RegExp");
  }
  TspValue roots[6] = {input, callback, tsp_undefined(), tsp_str_from_cstr(""),
                       tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 6);
  int64_t saved_last_index = regexp->last_index;
  if (all) regexp->last_index = 0;
  size_t cursor = 0;
  bool replaced = false;
  for (;;) {
    roots[2] = tsp_regexp_exec_at(regexp, (TspString *)roots[0].as.obj, true);
    if (roots[2].tag == TSP_VAL_UNDEFINED) break;
    replaced = true;
    TspArray *match = (TspArray *)roots[2].as.obj;
    size_t begin = match->regexp_index < 0 ? 0u : (size_t)match->regexp_index;
    TspValue whole = match->length > 0 ? match->items[0] : tsp_undefined();
    size_t match_len = tsp_is_obj_kind(whole, TSP_OBJ_STRING)
                           ? ((TspString *)whole.as.obj)->length
                           : 0u;
    roots[4] =
        tsp_str_slice_units(roots[0], (int64_t)cursor, (int64_t)begin);
    roots[3] = tsp_str_concat(roots[3], roots[4]);
    uint32_t extra = match->regexp_groups.tag == TSP_VAL_UNDEFINED ? 2u : 3u;
    uint32_t argc = match->length + extra;
    if (argc > 256u) tsp_trap("too many RegExp captures for replacement callback");
    TspValue call_args[256];
    for (uint32_t i = 0; i < match->length; i++) call_args[i] = match->items[i];
    call_args[match->length] = tsp_int((int64_t)begin);
    call_args[match->length + 1u] = roots[0];
    if (extra == 3u) call_args[match->length + 2u] = match->regexp_groups;
    roots[5] = tsp_call_value(roots[1], argc, call_args);
    if (tsp_error_pending()) {
      regexp->last_index = saved_last_index;
      tsp_gc_pop_roots(&frame);
      return tsp_undefined();
    }
    roots[5] = tsp_to_string(roots[5]);
    if (tsp_error_pending()) {
      regexp->last_index = saved_last_index;
      tsp_gc_pop_roots(&frame);
      return tsp_undefined();
    }
    roots[3] = tsp_str_concat(roots[3], roots[5]);
    cursor = begin + match_len;
    if (all && match_len == 0 && begin < ((TspString *)roots[0].as.obj)->length) {
      roots[4] = tsp_str_slice_units(roots[0], (int64_t)begin,
                                     (int64_t)(begin + 1u));
      roots[3] = tsp_str_concat(roots[3], roots[4]);
      cursor = begin + 1u;
    }
    if (!all) break;
  }
  if (replaced) {
    roots[4] = tsp_str_slice_units(roots[0], (int64_t)cursor,
                                   (int64_t)((TspString *)roots[0].as.obj)->length);
    roots[3] = tsp_str_concat(roots[3], roots[4]);
  }
  if (all) regexp->last_index = 0;
  else regexp->last_index = saved_last_index;
  TspValue result = replaced ? roots[3] : roots[0];
  tsp_gc_pop_roots(&frame);
  return result;
}

static TspValue tsp_regexp_iterator_next(TspIterator *iterator) {
  if (iterator->done) return tsp_undefined();
  TspRegExp *regexp = (TspRegExp *)iterator->aux.as.obj;
  TspString *input = (TspString *)iterator->source.as.obj;
  TspValue match = tsp_regexp_exec_at(regexp, input, true);
  if (match.tag == TSP_VAL_UNDEFINED) iterator->done = true;
  return match;
}

static TspValue tsp_regexp_match_all(TspRegExp *regexp, TspString *input) {
  if (!tsp_regexp_is_global(regexp)) {
    tsp_trap("String.matchAll expects a global RegExp");
  }
  TspValue roots[3] = {tsp_obj(&input->header), tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 3);
  TspRegExp *clone = (TspRegExp *)tsp_alloc(sizeof(TspRegExp));
  clone->header.kind = TSP_OBJ_REGEXP;
  clone->header.type_id = 0;
  clone->pattern = regexp->pattern;
  clone->flags = regexp->flags;
  clone->last_index = regexp->last_index;
  roots[1] = tsp_obj(&clone->header);
  TspIterator *iterator = (TspIterator *)tsp_alloc(sizeof(TspIterator));
  iterator->header.kind = TSP_OBJ_ITERATOR;
  iterator->header.type_id = 0;
  iterator->source = roots[0];
  iterator->index = 0;
  iterator->mode = TSP_ITERATOR_MODE_DEFAULT;
  iterator->aux = roots[1];
  iterator->done = false;
  iterator->custom_next = tsp_regexp_iterator_next;
  roots[2] = tsp_obj(&iterator->header);
  roots[0] = roots[2];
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
      strcmp(name, "__tsp_match_all") == 0 ||
      strcmp(name, "__tsp_replace_callback") == 0) {
    if (strcmp(name, "__tsp_replace_callback") == 0) {
      if (argc < 3 || !tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
        tsp_trap("RegExp replacement callback expects a String");
      }
      return tsp_regexp_replace_callback(
          regexp, args[0], args[1], args[2].tag == TSP_VAL_INT && args[2].as.i != 0);
    }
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
