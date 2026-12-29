/*
 * C ABI for the pure-Rust `tsp-runtime` static library.
 *
 * `tsp_runtime.h` includes this section for generated programs and runtime
 * modules.  Keep the layout assertions in lock-step with
 * `crates/tsp-runtime/src/abi.rs`.
 */

#ifndef TSP_RUNTIME_FFI_H
#define TSP_RUNTIME_FFI_H

typedef enum {
  TSP_RT_OK = 0,
  TSP_RT_INVALID_ARGUMENT = 1,
  TSP_RT_ALLOCATION_FAILED = 2,
  TSP_RT_INVALID_UTF8 = 3,
  TSP_RT_INVALID_BASE64 = 4,
  TSP_RT_OUT_OF_RANGE = 5,
  TSP_RT_IO_ERROR = 6
} TspRtStatus;

typedef struct {
  uint8_t *data;
  size_t len;
} TspRtBytes;

typedef struct {
  TspRtBytes bytes;
  const uint8_t *error;
  size_t error_len;
  size_t error_position;
} TspRtJsonOutcome;

typedef bool (*TspRtLocalToUtcFn)(int64_t year, int32_t month_index,
                                  int32_t day, int32_t hour, int32_t minute,
                                  int32_t second, int64_t *out_seconds);
typedef bool (*TspRtLocalComponentsFn)(double milliseconds, int64_t *out);

TspRtStatus tsp_rt_encoding_base64_encode(const uint8_t *bytes, size_t len,
                                          uint32_t alphabet, TspRtBytes *out);
TspRtStatus tsp_rt_encoding_base64_decode(const uint8_t *text, size_t len,
                                          uint32_t alphabet, TspRtBytes *out);
TspRtStatus tsp_rt_encoding_utf8_decode(const uint8_t *bytes, size_t len,
                                        TspRtBytes *out);
TspRtStatus tsp_rt_encoding_utf8_encode(const uint8_t *bytes, size_t len,
                                        TspRtBytes *out);

double tsp_rt_math_pow(double base, double exponent);
TspRtStatus tsp_rt_math_clamp_f64(double value, double lower, double upper,
                                  double *result);
double tsp_rt_math_minimum(double left, double right);
double tsp_rt_math_maximum(double left, double right);
double tsp_rt_math_sign(double value);
TspRtStatus tsp_rt_math_sum_precise(const double *values, size_t count,
                                    double *result);

TspRtStatus tsp_rt_unicode_to_upper(const uint8_t *bytes, size_t len,
                                    TspRtBytes *out);
TspRtStatus tsp_rt_unicode_to_lower(const uint8_t *bytes, size_t len,
                                    TspRtBytes *out);
TspRtStatus tsp_rt_unicode_trim(const uint8_t *bytes, size_t len,
                                TspRtBytes *out);
TspRtStatus tsp_rt_unicode_trim_start(const uint8_t *bytes, size_t len,
                                      TspRtBytes *out);
TspRtStatus tsp_rt_unicode_trim_end(const uint8_t *bytes, size_t len,
                                    TspRtBytes *out);
TspRtStatus tsp_rt_unicode_to_well_formed(const uint8_t *bytes, size_t len,
                                          TspRtBytes *out);
int32_t tsp_rt_str_compare(const uint8_t *left, size_t left_len,
                           const uint8_t *right, size_t right_len);
TspRtStatus tsp_rt_str_repeat(const uint8_t *value, size_t len, int64_t count,
                               TspRtBytes *out);
TspRtStatus tsp_rt_str_pad(const uint8_t *value, size_t len,
                            const uint8_t *fill, size_t fill_len, int64_t target,
                            bool at_start, TspRtBytes *out);
TspRtStatus tsp_rt_str_replace(const uint8_t *value, size_t len,
                                const uint8_t *search, size_t search_len,
                                const uint8_t *replacement,
                                size_t replacement_len, bool all,
                                TspRtBytes *out);
TspRtStatus tsp_rt_str_normalize(const uint8_t *value, size_t len, uint32_t form,
                                  TspRtBytes *out);
TspRtStatus tsp_rt_str_split(const uint8_t *value, size_t len,
                              const uint8_t *separator, size_t separator_len,
                              bool has_separator, int64_t limit,
                              TspRtBytes *out);

double tsp_rt_float_min_value(void);
TspRtStatus tsp_rt_float_to_string(double value, TspRtBytes *out);
TspRtStatus tsp_rt_float_to_radix(double value, int32_t radix,
                                  TspRtBytes *out);
TspRtStatus tsp_rt_float_to_fixed(double value, int32_t digits,
                                  TspRtBytes *out);
TspRtStatus tsp_rt_float_to_exponential(double value, int32_t fraction_digits,
                                        TspRtBytes *out);
TspRtStatus tsp_rt_float_to_precision(double value, int32_t precision,
                                      TspRtBytes *out);
TspRtStatus tsp_rt_int_to_radix(int64_t value, int64_t radix, TspRtBytes *out);
TspRtStatus tsp_rt_int_parse(const uint8_t *text, size_t len, int64_t radix,
                             int64_t *out);
TspRtStatus tsp_rt_float_parse(const uint8_t *text, size_t len, double *out);
TspRtStatus tsp_rt_date_from_parts(int64_t year, int64_t month_index,
                                    int64_t day, int64_t hour, int64_t minute,
                                    int64_t second, int64_t millisecond,
                                    bool has_offset, int64_t offset_minutes,
                                    TspRtLocalToUtcFn local_to_utc,
                                    double *out);
TspRtStatus tsp_rt_date_parse_iso(const uint8_t *text, size_t len,
                                  TspRtLocalToUtcFn local_to_utc, double *out);
TspRtStatus tsp_rt_date_format_iso(double milliseconds, TspRtBytes *out);
TspRtStatus tsp_rt_date_components(double milliseconds, bool utc,
                                   TspRtLocalComponentsFn local_components,
                                   int64_t *out);
TspRtStatus tsp_rt_date_timestamp(double milliseconds, int64_t *out);
double tsp_rt_date_now_ms(void);
TspRtStatus tsp_rt_json_parse(const uint8_t *text, size_t len,
                              TspRtJsonOutcome *out);
TspRtStatus tsp_rt_json_stringify(const uint8_t *tokens, size_t len,
                                  uint32_t indent, TspRtJsonOutcome *out);

TspRtStatus tsp_rt_process_env(const uint8_t *name, size_t len,
                               TspRtBytes *out);
TspRtStatus tsp_rt_process_env_with_presence(const uint8_t *name, size_t len,
                                             TspRtBytes *out, bool *present);
TspRtStatus tsp_rt_process_current_dir(TspRtBytes *out);
TspRtStatus tsp_rt_process_flush_stdout(void);
TspRtStatus tsp_rt_process_flush_stderr(void);
_Noreturn void tsp_rt_process_exit(int32_t code);
uint64_t tsp_rt_timer_now_ms(void);
TspRtStatus tsp_rt_timer_sleep_ms(uint64_t milliseconds);


TspRtStatus tsp_rt_regexp_exec(const uint8_t *pattern, size_t pattern_len,
    const uint8_t *flags, size_t flags_len, const uint8_t *text,
    size_t text_len, size_t start, bool sticky, TspRtBytes *out);
TspRtStatus tsp_rt_regexp_escape(const uint8_t *text, size_t text_len,
    TspRtBytes *out);
TspRtStatus tsp_rt_regexp_source(const uint8_t *text, size_t text_len,
                                 TspRtBytes *out);

void tsp_rt_free_bytes(uint8_t *data, size_t len);

static inline TSP_MAYBE_UNUSED TspValue tsp_rt_string_result(
    TspRtStatus status, TspRtBytes bytes, const char *operation) {
  if (status != TSP_RT_OK) {
    tsp_rt_free_bytes(bytes.data, bytes.len);
    tsp_trapf("%s failed with status %d", operation, (int)status);
  }
  TspValue result = tsp_str_from_literal((const char *)bytes.data, bytes.len);
  tsp_rt_free_bytes(bytes.data, bytes.len);
  return result;
}

static inline TSP_MAYBE_UNUSED void tsp_rt_format_result(
    TspRtStatus status, TspRtBytes bytes, char *buffer, size_t capacity,
    const char *operation) {
  if (status != TSP_RT_OK) {
    tsp_rt_free_bytes(bytes.data, bytes.len);
    tsp_trapf("%s failed with status %d", operation, (int)status);
  }
  if (bytes.len >= capacity) {
    tsp_rt_free_bytes(bytes.data, bytes.len);
    tsp_trapf("%s result buffer is too small", operation);
  }
  if (bytes.len > 0u) {
    memcpy(buffer, bytes.data, bytes.len);
  }
  buffer[bytes.len] = '\0';
  tsp_rt_free_bytes(bytes.data, bytes.len);
}

_Static_assert(TSP_OBJ_STRING == 0, "TspObjKind first discriminant");
_Static_assert(TSP_OBJ_REGEXP == 18, "TspObjKind regexp discriminant");
_Static_assert(TSP_OBJ_ABORT_LISTENER == 22, "TspObjKind last discriminant");
_Static_assert(TSP_ITERATOR_MODE_ENTRIES == 3, "TspIteratorMode discriminant");
_Static_assert(TSP_GENERATOR_DISPOSED == 4, "TspGeneratorStatus discriminant");
_Static_assert(TSP_PROMISE_REJECTED == 2, "TspPromiseState discriminant");
_Static_assert(TSP_REACTION_THEN == 0, "TspReactionKind THEN discriminant");
_Static_assert(TSP_REACTION_ADOPT == 1, "TspReactionKind ADOPT discriminant");
_Static_assert(TSP_REACTION_FINALLY == 2,
               "TspReactionKind FINALLY discriminant");
_Static_assert(TSP_REACTION_FINALLY_FORWARD == 3,
               "TspReactionKind FINALLY_FORWARD discriminant");
_Static_assert(TSP_REACTION_ALL == 4, "TspReactionKind ALL discriminant");
_Static_assert(TSP_REACTION_AWAIT == 5, "TspReactionKind discriminant");
_Static_assert(TSP_REACTION_ANY == 6, "TspReactionKind ANY discriminant");
_Static_assert(TSP_REACTION_RACE == 7, "TspReactionKind RACE discriminant");
_Static_assert(TSP_REACTION_ALL_SETTLED == 8,
               "TspReactionKind ALL_SETTLED discriminant");
_Static_assert(TSP_RT_OUT_OF_RANGE == 5, "TspRtStatus discriminant");
_Static_assert(TSP_RT_IO_ERROR == 6, "TspRtStatus discriminant");
_Static_assert(sizeof(TspValTag) == 4, "TspValTag size");
_Static_assert(sizeof(TspTag) == 4, "TspTag size");
_Static_assert(sizeof(TspObjKind) == 4, "TspObjKind size");
_Static_assert(sizeof(TspRtStatus) == 4, "TspRtStatus size");
_Static_assert(sizeof(TspIteratorMode) == 4, "TspIteratorMode size");
_Static_assert(sizeof(TspGeneratorStatus) == 4, "TspGeneratorStatus size");
_Static_assert(sizeof(TspPromiseState) == 4, "TspPromiseState size");
_Static_assert(sizeof(TspReactionKind) == 4, "TspReactionKind size");

#if UINTPTR_MAX == UINT64_MAX
#define TSP_STATIC_ASSERT_LAYOUT(type, size, align)                           \
  _Static_assert(sizeof(type) == (size), #type " size");                     \
  _Static_assert(_Alignof(type) == (align), #type " alignment")

TSP_STATIC_ASSERT_LAYOUT(TspHeader, 24, 8);
_Static_assert(offsetof(TspHeader, kind) == 0, "TspHeader.kind");
_Static_assert(offsetof(TspHeader, type_id) == 4, "TspHeader.type_id");
_Static_assert(offsetof(TspHeader, gc_mark) == 8, "TspHeader.gc_mark");
_Static_assert(offsetof(TspHeader, gc_next) == 16, "TspHeader.gc_next");
TSP_STATIC_ASSERT_LAYOUT(TspValue, 16, 8);
_Static_assert(offsetof(TspValue, tag) == 0, "TspValue.tag");
_Static_assert(offsetof(TspValue, as) == 8, "TspValue.as");
TSP_STATIC_ASSERT_LAYOUT(TspResult, 24, 8);
_Static_assert(offsetof(TspResult, rejected) == 0, "TspResult.rejected");
_Static_assert(offsetof(TspResult, value) == 8, "TspResult.value");
TSP_STATIC_ASSERT_LAYOUT(TspRtBytes, 16, 8);
_Static_assert(offsetof(TspRtBytes, data) == 0, "TspRtBytes.data");
_Static_assert(offsetof(TspRtBytes, len) == 8, "TspRtBytes.len");
TSP_STATIC_ASSERT_LAYOUT(TspRtJsonOutcome, 40, 8);
_Static_assert(offsetof(TspRtJsonOutcome, bytes) == 0,
               "TspRtJsonOutcome.bytes");
_Static_assert(offsetof(TspRtJsonOutcome, error) == 16,
               "TspRtJsonOutcome.error");
_Static_assert(offsetof(TspRtJsonOutcome, error_len) == 24,
               "TspRtJsonOutcome.error_len");
_Static_assert(offsetof(TspRtJsonOutcome, error_position) == 32,
               "TspRtJsonOutcome.error_position");
_Static_assert(sizeof(TspFn) == sizeof(void *), "TspFn size");
_Static_assert(_Alignof(TspFn) == _Alignof(void *), "TspFn alignment");
TSP_STATIC_ASSERT_LAYOUT(TspMethodEntry, 24, 8);
TSP_STATIC_ASSERT_LAYOUT(TspFieldEntry, 16, 8);
TSP_STATIC_ASSERT_LAYOUT(TspClassMeta, 104, 8);
TSP_STATIC_ASSERT_LAYOUT(TspEnumMeta, 32, 8);
TSP_STATIC_ASSERT_LAYOUT(TspTypeDesc, 32, 8);
TSP_STATIC_ASSERT_LAYOUT(TspString, 40, 8);
_Static_assert(offsetof(TspString, byte_len) == 24, "TspString.byte_len");
_Static_assert(offsetof(TspString, length) == 32, "TspString.length");
_Static_assert(offsetof(TspString, bytes) == 40, "TspString.bytes");
TSP_STATIC_ASSERT_LAYOUT(TspArray, 104, 8);
_Static_assert(offsetof(TspArray, header) == 0, "TspArray.header");
_Static_assert(offsetof(TspArray, items) == 24, "TspArray.items");
_Static_assert(offsetof(TspArray, length) == 32, "TspArray.length");
_Static_assert(offsetof(TspArray, capacity) == 36, "TspArray.capacity");
_Static_assert(offsetof(TspArray, regexp_match) == 40, "TspArray.regexp_match");
_Static_assert(offsetof(TspArray, regexp_index) == 48, "TspArray.regexp_index");
_Static_assert(offsetof(TspArray, regexp_input) == 56, "TspArray.regexp_input");
_Static_assert(offsetof(TspArray, regexp_groups) == 72, "TspArray.regexp_groups");
_Static_assert(offsetof(TspArray, regexp_indices) == 88, "TspArray.regexp_indices");
TSP_STATIC_ASSERT_LAYOUT(TspTuple, 40, 8);
_Static_assert(offsetof(TspTuple, is_readonly) == 36, "TspTuple.is_readonly");
TSP_STATIC_ASSERT_LAYOUT(TspField, 24, 8);
TSP_STATIC_ASSERT_LAYOUT(TspBoundMethod, 72, 8);
TSP_STATIC_ASSERT_LAYOUT(TspObject, 64, 8);
TSP_STATIC_ASSERT_LAYOUT(TspEnum, 48, 8);
_Static_assert(offsetof(TspEnum, payload) == 40, "TspEnum.payload");
TSP_STATIC_ASSERT_LAYOUT(TspClosure, 48, 8);
_Static_assert(offsetof(TspClosure, fn) == 24, "TspClosure.fn");
_Static_assert(offsetof(TspClosure, captures) == 40, "TspClosure.captures");
TSP_STATIC_ASSERT_LAYOUT(TspBox, 40, 8);
_Static_assert(offsetof(TspBox, value) == 24, "TspBox.value");
TSP_STATIC_ASSERT_LAYOUT(TspError, 104, 8);
TSP_STATIC_ASSERT_LAYOUT(TspClass, 48, 8);
TSP_STATIC_ASSERT_LAYOUT(TspBuiltin, 48, 8);
_Static_assert(offsetof(TspBuiltin, header) == 0, "TspBuiltin.header");
_Static_assert(offsetof(TspBuiltin, call) == 24, "TspBuiltin.call");
_Static_assert(offsetof(TspBuiltin, name) == 32, "TspBuiltin.name");
_Static_assert(offsetof(TspBuiltin, member) == 40, "TspBuiltin.member");
TSP_STATIC_ASSERT_LAYOUT(TspDate, 40, 8);
TSP_STATIC_ASSERT_LAYOUT(TspRootFrame, 24, 8);
TSP_STATIC_ASSERT_LAYOUT(TspIterator, 80, 8);
_Static_assert(offsetof(TspIterator, source) == 24, "TspIterator.source");
_Static_assert(offsetof(TspIterator, index) == 40, "TspIterator.index");
_Static_assert(offsetof(TspIterator, mode) == 44, "TspIterator.mode");
_Static_assert(offsetof(TspIterator, aux) == 48, "TspIterator.aux");
_Static_assert(offsetof(TspIterator, done) == 64, "TspIterator.done");
_Static_assert(offsetof(TspIterator, custom_next) == 72, "TspIterator.custom_next");
TSP_STATIC_ASSERT_LAYOUT(TspGenerator, 120, 8);
_Static_assert(offsetof(TspGenerator, step_fn) == 24, "TspGenerator.step_fn");
_Static_assert(offsetof(TspGenerator, status) == 36, "TspGenerator.status");
_Static_assert(offsetof(TspGenerator, self) == 56, "TspGenerator.self");
_Static_assert(offsetof(TspGenerator, dispose_requested) == 112,
               "TspGenerator.dispose_requested");
TSP_STATIC_ASSERT_LAYOUT(TspPromiseReaction, 160, 8);
_Static_assert(offsetof(TspPromiseReaction, kind) == 24,
               "TspPromiseReaction.kind");
_Static_assert(offsetof(TspPromiseReaction, source_rejected) == 120,
               "TspPromiseReaction.source_rejected");
_Static_assert(offsetof(TspPromiseReaction, next) == 152,
               "TspPromiseReaction.next");
TSP_STATIC_ASSERT_LAYOUT(TspPromise, 112, 8);
_Static_assert(offsetof(TspPromise, state) == 24, "TspPromise.state");
_Static_assert(offsetof(TspPromise, value) == 32, "TspPromise.value");
_Static_assert(offsetof(TspPromise, reactions_head) == 48,
               "TspPromise.reactions_head");
_Static_assert(offsetof(TspPromise, in_unhandled) == 104,
               "TspPromise.in_unhandled");
TSP_STATIC_ASSERT_LAYOUT(TspMapEntry, 72, 8);
TSP_STATIC_ASSERT_LAYOUT(TspSetEntry, 32, 8);
TSP_STATIC_ASSERT_LAYOUT(TspMap, 64, 8);
TSP_STATIC_ASSERT_LAYOUT(TspSet, 64, 8);

#undef TSP_STATIC_ASSERT_LAYOUT
#endif

#endif
