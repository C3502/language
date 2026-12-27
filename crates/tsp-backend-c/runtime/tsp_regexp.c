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
  TspValue roots[4] = {tsp_undefined(), tsp_undefined(), tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  roots[0] = tsp_str_from_literal(pattern ? pattern : "", pattern_len);
  TspRtBytes source = {NULL, 0};
  if (tsp_rt_regexp_source((const uint8_t *)(pattern ? pattern : ""),
                           pattern_len, &source) != TSP_RT_OK) {
    tsp_gc_pop_roots(&frame);
    tsp_trap("invalid regular expression source");
  }
  roots[1] = tsp_str_from_literal((const char *)source.data, source.len);
  tsp_rt_free_bytes(source.data, source.len);
  roots[2] = tsp_str_from_literal(flags ? flags : "", flags_len);
  TspRegExp *regexp = (TspRegExp *)tsp_alloc(sizeof(TspRegExp));
  regexp->header.kind = TSP_OBJ_REGEXP;
  regexp->header.type_id = 0;
  regexp->pattern = roots[0];
  regexp->source = roots[1];
  regexp->flags = roots[2];
  regexp->last_index = 0;
  roots[3] = tsp_obj(&regexp->header);
  TspRtBytes checked = {NULL, 0};
  TspString *p = (TspString *)roots[0].as.obj;
  TspString *f = (TspString *)roots[2].as.obj;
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
    roots[2] = tsp_str_from_literal(canonical, length);
    regexp->flags = roots[2];
  }
  tsp_gc_pop_roots(&frame);
  tsp_install_regexp_method(tsp_regexp_method);
  return roots[3];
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

static bool tsp_regexp_is_unicode(TspRegExp *regexp) {
  TspString *flags = (TspString *)regexp->flags.as.obj;
  return tsp_regexp_flag_count(flags, "u") != 0 ||
         tsp_regexp_flag_count(flags, "v") != 0;
}

static size_t tsp_regexp_advance_index(TspString *input, size_t index,
                                       bool unicode) {
  if (index >= input->length) return input->length + 1u;
  size_t next = index + 1u;
  if (unicode && index + 1u < input->length) {
    uint16_t first = 0;
    uint16_t second = 0;
    if (tsp_str_unit_at(input, index, &first) &&
        tsp_str_unit_at(input, index + 1u, &second) &&
        first >= 0xD800u && first <= 0xDBFFu &&
        second >= 0xDC00u && second <= 0xDFFFu) {
      next = index + 2u;
    }
  }
  return next;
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
  TspString *flags = (TspString *)regexp->flags.as.obj;
  bool unicode_sets = tsp_regexp_flag_count(flags, "v") != 0;
  roots[1] = tsp_map_new(0u, NULL);
  typedef struct {
    size_t offset, length, capture;
  } TspRegExpName;
  TspRegExpName local[32], *names = local;
  size_t name_bytes = 0;
  size_t name_count = 0;
  size_t capture = 0;
  bool escaped = false;
  size_t class_depth = 0;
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
    if (ch == '[' && (class_depth == 0 || unicode_sets)) {
      class_depth++;
      continue;
    }
    if (ch == ']' && class_depth != 0) {
      class_depth--;
      continue;
    }
    if (class_depth != 0 || ch != '(') continue;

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
    if (named && name_end < pattern->byte_len && capture < (size_t)group_count) {
      if (names == local && name_count == sizeof local / sizeof *local) {
        name_bytes = tsp_size_mul((size_t)group_count, sizeof *names);
        names = tsp_buf_alloc_atomic(name_bytes);
        memcpy(names, local, sizeof local);
      }
      names[name_count++] =
          (TspRegExpName){name_start, name_end - name_start, capture};
    }
  }
  for (size_t n = 0; n < name_count; n++) {
    roots[2] = tsp_str_from_literal(pattern->bytes + names[n].offset,
                                     names[n].length);
    TspValue has_args[1] = {roots[2]};
    TspValue has = tsp_col_map_method(roots[1], "has", 1u, has_args);
    if (has.tag == TSP_VAL_BOOL && has.as.b) continue;
    int64_t begin = -1, finish = -1;
    for (size_t j = n; j < name_count; j++) {
      if (names[j].length != names[n].length ||
          memcmp(pattern->bytes + names[j].offset, pattern->bytes + names[n].offset,
                 names[n].length) != 0) continue;
      int64_t start = offsets[names[j].capture * 2u];
      int64_t end = offsets[names[j].capture * 2u + 1u];
      if (start < 0 || end < start) continue;
      begin = start;
      finish = end;
      break;
    }
    if (begin < 0) {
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
  if (names != local) tsp_buf_free_atomic_accounted(names, name_bytes);
  TspValue result = roots[1];
  tsp_gc_pop_roots(&frame);
  return result;
}

static TspValue tsp_regexp_exec_at_internal(TspRegExp *regexp, TspString *input,
                                            bool advance_empty,
                                            bool force_sticky) {
  TspValue input_value = tsp_obj(&input->header);
  TspValue regexp_value = tsp_obj(&regexp->header);
  TspValue roots[6] = {input_value, regexp_value, tsp_undefined(),
                       tsp_undefined(), tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 6);
  TspString *pattern = (TspString *)regexp->pattern.as.obj;
  TspString *flags = (TspString *)regexp->flags.as.obj;
  bool stateful = tsp_regexp_is_global(regexp) || tsp_regexp_is_sticky(regexp) ||
                  force_sticky;
  if (stateful && regexp->last_index > 0 &&
      (uint64_t)regexp->last_index > (uint64_t)input->length) {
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
      tsp_regexp_is_sticky(regexp) || force_sticky, &out);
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

static TspValue tsp_regexp_exec_at(TspRegExp *regexp, TspString *input,
                                   bool advance_empty) {
  return tsp_regexp_exec_at_internal(regexp, input, advance_empty, false);
}

/* ECMAScript GetSubstitution for the String overload. Tokens are ASCII, so
 * the replacement template can be scanned in WTF-8 without splitting a unit. */
static TspValue tsp_regexp_substitution(TspValue input, TspValue match_value,
                                         TspValue replacement_value,
                                         int64_t begin, int64_t end) {
  TspArray *match = (TspArray *)match_value.as.obj;
  TspString *replacement = (TspString *)replacement_value.as.obj;
  const char *bytes = replacement->bytes;
  size_t length = replacement->byte_len;
  if (memchr(bytes, '$', length) == NULL) return replacement_value;

  TspValue roots[2] = {tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2u);
  roots[0] = tsp_str_from_cstr("");
  size_t literal_start = 0;
  for (size_t i = 0; i + 1u < length; i++) {
    if (bytes[i] != '$') continue;
    size_t token_end = i + 2u;
    unsigned char token = (unsigned char)bytes[i + 1u];
    switch (token) {
      case '$': roots[1] = tsp_str_from_cstr("$"); break;
      case '&': roots[1] = match->items[0]; break;
      case '`': roots[1] = tsp_str_slice_units(input, 0, begin); break;
      case '\'':
        roots[1] = tsp_str_slice_units(input, end,
                                       (int64_t)((TspString *)input.as.obj)->length);
        break;
      case '<': {
        if (match->regexp_groups.tag == TSP_VAL_UNDEFINED) continue;
        const char *close = memchr(bytes + token_end, '>', length - token_end);
        if (close == NULL) continue;
        roots[1] = tsp_str_from_literal(bytes + token_end,
                                        (size_t)(close - (bytes + token_end)));
        roots[1] = tsp_col_map_method(match->regexp_groups, "get", 1u, &roots[1]);
        token_end = (size_t)(close - bytes) + 1u;
        break;
      }
      default: {
        if (token < '0' || token > '9') continue;
        uint32_t group = token - '0';
        if (token_end < length && bytes[token_end] >= '0' && bytes[token_end] <= '9') {
          uint32_t two_digits = group * 10u + (uint32_t)(bytes[token_end] - '0');
          if (two_digits > 0 && two_digits < match->length) {
            group = two_digits;
            token_end++;
          }
        }
        if (group == 0 || group >= match->length) continue;
        roots[1] = match->items[group];
        break;
      }
    }
    if (i > literal_start) {
      roots[0] = tsp_str_concat(roots[0], tsp_str_from_literal(
          bytes + literal_start, i - literal_start));
    }
    if (roots[1].tag != TSP_VAL_UNDEFINED) {
      roots[0] = tsp_str_concat(roots[0], roots[1]);
    }
    literal_start = token_end;
    i = token_end - 1u;
  }
  if (literal_start < length) {
    roots[0] = tsp_str_concat(roots[0], tsp_str_from_literal(
        bytes + literal_start, length - literal_start));
  }
  tsp_gc_pop_roots(&frame);
  return roots[0];
}

static TspValue tsp_regexp_call_replacer(TspValue callback, TspValue input,
                                          TspArray *match) {
  uint32_t extra = match->regexp_groups.tag == TSP_VAL_UNDEFINED ? 2u : 3u;
  uint32_t argc = match->length + extra;
  TspValue local[32];
  size_t bytes = tsp_size_mul(argc, sizeof *local);
  TspValue *call_args = argc <= sizeof local / sizeof *local
      ? local : tsp_buf_alloc_ptrs(bytes);
  memcpy(call_args, match->items, tsp_size_mul(match->length, sizeof *call_args));
  call_args[match->length] = tsp_int(match->regexp_index);
  call_args[match->length + 1u] = input;
  if (extra == 3u) call_args[match->length + 2u] = match->regexp_groups;
  TspRootFrame args_frame;
  tsp_gc_push_roots(&args_frame, call_args, argc);
  TspValue result = tsp_call_value(callback, argc, call_args);
  tsp_gc_pop_roots(&args_frame);
  if (call_args != local) tsp_buf_free_ptrs_accounted(call_args, bytes);
  return tsp_error_pending() ? tsp_undefined() : result;
}

static TspValue tsp_regexp_replace(TspValue receiver, TspValue input,
                                    TspValue replacement, bool all) {
  TspRegExp *regexp = (TspRegExp *)receiver.as.obj;
  bool global = tsp_regexp_is_global(regexp);
  if (all && !global) tsp_trap("String.replaceAll expects a global RegExp");
  bool repeat = all || global;
  bool string_replacement = tsp_is_obj_kind(replacement, TSP_OBJ_STRING);
  TspValue roots[7] = {receiver, input, replacement, tsp_undefined(),
                       tsp_undefined(), tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 7u);
  TspString *text = (TspString *)input.as.obj;
  if (global) regexp->last_index = 0;

  /* Collect the results before calling any replacer: user code must see the
   * post-exec lastIndex, and it cannot influence which matches are replaced.
   * exec_at's empty-match cursor comes from the engine's AdvanceStringIndex. */
  roots[3] = tsp_array_new(0u, NULL);
  do {
    roots[4] = tsp_regexp_exec_at(regexp, text, repeat);
    if (roots[4].tag == TSP_VAL_UNDEFINED) break;
    tsp_array_push(roots[3], roots[4]);
  } while (repeat);

  TspArray *matches = (TspArray *)roots[3].as.obj;
  if (matches->length == 0) {
    tsp_gc_pop_roots(&frame);
    return input;
  }
  roots[5] = tsp_str_from_cstr("");
  int64_t cursor = 0;
  for (uint32_t i = 0; i < matches->length; i++) {
    roots[4] = matches->items[i];
    TspArray *match = (TspArray *)roots[4].as.obj;
    int64_t begin = match->regexp_index;
    int64_t end = begin + (int64_t)((TspString *)match->items[0].as.obj)->length;
    if (string_replacement) {
      roots[6] = tsp_regexp_substitution(input, roots[4], replacement, begin, end);
    } else {
      roots[6] = tsp_regexp_call_replacer(replacement, input, match);
      if (tsp_error_pending()) break;
      roots[6] = tsp_to_string(roots[6]);
      if (tsp_error_pending()) break;
    }
    roots[5] = tsp_str_concat(roots[5], tsp_str_slice_units(input, cursor, begin));
    roots[5] = tsp_str_concat(roots[5], roots[6]);
    cursor = end;
  }
  if (global) regexp->last_index = 0;
  TspValue result = tsp_undefined();
  if (!tsp_error_pending()) {
    result = tsp_str_concat(roots[5],
                            tsp_str_slice_units(input, cursor, (int64_t)text->length));
  }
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
  clone->source = regexp->source;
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

static TspValue tsp_regexp_match(TspRegExp *regexp, TspString *input) {
  if (!tsp_regexp_is_global(regexp)) {
    return tsp_regexp_exec_at(regexp, input, false);
  }
  TspValue roots[3] = {tsp_obj(&input->header), tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 3);
  regexp->last_index = 0;
  roots[1] = tsp_array_new(0u, NULL);
  for (;;) {
    roots[2] = tsp_regexp_exec_at_internal(regexp, input, true, true);
    if (roots[2].tag == TSP_VAL_UNDEFINED) break;
    TspArray *match = (TspArray *)roots[2].as.obj;
    tsp_array_push(roots[1], match->items[0]);
  }
  regexp->last_index = 0;
  if (((TspArray *)roots[1].as.obj)->length == 0) {
    tsp_gc_pop_roots(&frame);
    return tsp_undefined();
  }
  TspValue result = roots[1];
  tsp_gc_pop_roots(&frame);
  return result;
}

static TspValue tsp_regexp_search(TspRegExp *regexp, TspString *input) {
  int64_t previous = regexp->last_index;
  regexp->last_index = 0;
  TspValue match = tsp_regexp_exec_at(regexp, input, false);
  int64_t index = match.tag == TSP_VAL_UNDEFINED
      ? -1 : ((TspArray *)match.as.obj)->regexp_index;
  regexp->last_index = previous;
  return tsp_int(index);
}

static TspValue tsp_regexp_split(TspRegExp *regexp, TspString *input,
                                 int64_t limit) {
  if (limit == 0) return tsp_array_new(0u, NULL);
  uint32_t max = limit < 0 || limit > INT32_MAX ? UINT32_MAX : (uint32_t)limit;
  TspValue roots[5] = {tsp_obj(&input->header), tsp_undefined(),
                       tsp_undefined(), tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 5);
  roots[1] = tsp_array_new(0u, NULL);
  int64_t saved = regexp->last_index;
  regexp->last_index = 0;
  int64_t p = 0;
  size_t cursor = 0;
  bool matched = false;
  bool last_match_empty = false;
  for (;;) {
    regexp->last_index = (int64_t)cursor;
    roots[2] = tsp_regexp_exec_at_internal(regexp, input, true, true);
    if (roots[2].tag == TSP_VAL_UNDEFINED) {
      if (cursor >= input->length) break;
      cursor = tsp_regexp_advance_index(input, cursor,
                                        tsp_regexp_is_unicode(regexp));
      continue;
    }
    matched = true;
    TspArray *match = (TspArray *)roots[2].as.obj;
    int64_t q = match->regexp_index;
    TspString *whole = (TspString *)match->items[0].as.obj;
    int64_t e = q + (int64_t)whole->length;
    last_match_empty = e == q;
    if (e != p) {
      roots[3] = tsp_str_slice_units(roots[0], p, q);
      tsp_array_push(roots[1], roots[3]);
      if (((TspArray *)roots[1].as.obj)->length >= max) break;
    }
    for (uint32_t i = 1; i < match->length; i++) {
      tsp_array_push(roots[1], match->items[i]);
      if (((TspArray *)roots[1].as.obj)->length >= max) break;
    }
    if (((TspArray *)roots[1].as.obj)->length >= max) break;
    if (e != p) p = e;
    cursor = regexp->last_index > (int64_t)cursor
                 ? (size_t)regexp->last_index
                 : tsp_regexp_advance_index(input, cursor,
                                            tsp_regexp_is_unicode(regexp));
    if (cursor > input->length) break;
  }
  if (input->length == 0 && matched) {
    ((TspArray *)roots[1].as.obj)->length = 0;
  } else if (!matched && input->length == 0) {
    tsp_array_push(roots[1], roots[0]);
  } else if (((TspArray *)roots[1].as.obj)->length < max &&
             (p < (int64_t)input->length || !last_match_empty)) {
    roots[3] = tsp_str_slice_units(roots[0], p, (int64_t)input->length);
    tsp_array_push(roots[1], roots[3]);
  }
  regexp->last_index = saved;
  roots[4] = roots[1];
  tsp_gc_pop_roots(&frame);
  return roots[4];
}

static TspValue tsp_regexp_method(TspValue receiver, const char *name, uint32_t argc,
                           TspValue *args) {
  TspRegExp *regexp = (TspRegExp *)receiver.as.obj;
  if (strcmp(name, "toString") == 0) {
    TspValue roots[4] = {tsp_undefined(), regexp->source,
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
      strcmp(name, "__tsp_match") == 0 || strcmp(name, "__tsp_search") == 0 ||
      strcmp(name, "__tsp_split") == 0 ||
      strcmp(name, "__tsp_match_all") == 0 ||
      strcmp(name, "__tsp_replace") == 0) {
    if (strcmp(name, "__tsp_replace") == 0) {
      if (argc < 3 || !tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
        tsp_trap("RegExp replacement expects a String");
      }
      return tsp_regexp_replace(
          receiver, args[0], args[1], args[2].tag == TSP_VAL_INT && args[2].as.i != 0);
    }
    if (argc == 0 || !tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
      tsp_trap("RegExp method expects a String");
    }
    TspString *input = (TspString *)args[0].as.obj;
    if (strcmp(name, "__tsp_match") == 0) return tsp_regexp_match(regexp, input);
    if (strcmp(name, "__tsp_search") == 0) return tsp_regexp_search(regexp, input);
    if (strcmp(name, "__tsp_split") == 0) {
      int64_t limit = argc > 1 && args[1].tag == TSP_VAL_INT ? args[1].as.i : -1;
      return tsp_regexp_split(regexp, input, limit);
    }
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
