/*
 * TSP native runtime public contract.
 *
 * This header is embedded into every generated C11 translation unit.  It
 * defines the tagged value representation, the shared object header used by
 * the garbage collector, static type metadata, and every runtime entry point
 * used by generated code.
 */

#if !defined(_WIN32) && !defined(_POSIX_C_SOURCE)
#define _POSIX_C_SOURCE 200809L
#endif

#ifndef TSP_RUNTIME_H
#define TSP_RUNTIME_H

#include <float.h>
#include <inttypes.h>
#include <limits.h>
#include <math.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef TSP_USE_BOEHM_GC
#include <gc.h>
#endif

typedef enum {
  TSP_VAL_UNDEFINED = 0,
  TSP_VAL_NULL,
  TSP_VAL_BOOL,
  TSP_VAL_INT,
  TSP_VAL_FLOAT,
  TSP_VAL_OBJ
} TspValTag;

typedef TspValTag TspTag;

typedef enum {
  TSP_OBJ_STRING = 0,
  TSP_OBJ_ARRAY,
  TSP_OBJ_TUPLE,
  TSP_OBJ_OBJECT,
  TSP_OBJ_ENUM,
  TSP_OBJ_CLOSURE,
  TSP_OBJ_BOX,
  TSP_OBJ_BOUND_METHOD,
  TSP_OBJ_PROMISE,
  TSP_OBJ_MAP,
  TSP_OBJ_SET,
  TSP_OBJ_ERROR,
  TSP_OBJ_CLASS,
  TSP_OBJ_BUILTIN,
  TSP_OBJ_ITERATOR,
  TSP_OBJ_REACTION,
  TSP_OBJ_GENERATOR,
  TSP_OBJ_DATE,
  TSP_OBJ_REGEXP,
  TSP_OBJ_ABORT_CONTROLLER,
  TSP_OBJ_ABORT_SIGNAL,
  TSP_OBJ_TIMER,
  TSP_OBJ_ABORT_LISTENER
} TspObjKind;

typedef struct TspHeader TspHeader;
struct TspHeader {
  TspObjKind kind;
  uint32_t type_id;
  uint8_t gc_mark;
  TspHeader *gc_next;
};

typedef struct {
  TspValTag tag;
  union {
    bool b;
    int64_t i;
    double f;
    TspHeader *obj;
  } as;
} TspValue;

typedef struct {
  bool rejected;
  TspValue value;
} TspResult;

typedef struct TspClassMeta TspClassMeta;
typedef struct TspEnumMeta TspEnumMeta;
typedef struct TspTypeDesc TspTypeDesc;
typedef struct TspClosure TspClosure;

typedef TspValue (*TspFn)(TspValue self, TspClosure *closure, uint32_t argc,
                          TspValue *args);

typedef struct {
  const char *name;
  TspFn fn;
  uint32_t min_args;
  uint32_t max_args;
} TspMethodEntry;

typedef struct {
  const char *name;
  uint32_t index;
} TspFieldEntry;

struct TspClassMeta {
  const char *name;
  uint32_t type_id;
  uint32_t parent_type_id;
  const uint32_t *interfaces;
  uint32_t interface_count;
  const TspMethodEntry *methods;
  uint32_t method_count;
  const TspMethodEntry *static_methods;
  uint32_t static_method_count;
  const TspFieldEntry *static_fields;
  uint32_t static_field_count;
  TspValue *static_values;
  const TspFieldEntry *fields;
  uint32_t field_count;
};

struct TspEnumMeta {
  const char *name;
  uint32_t type_id;
  const char *const *variant_names;
  uint32_t variant_count;
};

typedef enum {
  TSP_TYPE_UNKNOWN = 0,
  TSP_TYPE_INT,
  TSP_TYPE_FLOAT,
  TSP_TYPE_STRING,
  TSP_TYPE_BOOL,
  TSP_TYPE_NULL,
  TSP_TYPE_UNDEFINED,
  TSP_TYPE_CLASS,
  TSP_TYPE_INTERFACE,
  TSP_TYPE_ENUM,
  TSP_TYPE_UNION,
  TSP_TYPE_INTERSECTION
} TspTypeKind;

struct TspTypeDesc {
  TspTypeKind kind;
  uint32_t type_id;
  const char *name;
  const TspTypeDesc *const *members;
  uint32_t member_count;
};

typedef struct TspString {
  TspHeader header;
  size_t byte_len;
  size_t length;
  char bytes[];
} TspString;

typedef struct TspArray {
  TspHeader header;
  TspValue *items;
  uint32_t length;
  uint32_t capacity;
  /* RegExp.Match is an array with non-index metadata properties. */
  bool regexp_match;
  int64_t regexp_index;
  TspValue regexp_input;
  TspValue regexp_groups;
  TspValue regexp_indices;
} TspArray;

typedef struct TspTuple {
  TspHeader header;
  TspValue *items;
  uint32_t length;
  bool is_readonly;
} TspTuple;

typedef struct TspField {
  const char *name;
  TspValue value;
} TspField;

typedef struct TspBoundMethod TspBoundMethod;

typedef struct TspObject {
  TspHeader header;
  const TspClassMeta *meta;
  TspField *fields;
  uint32_t field_count;
  uint32_t field_capacity;
  TspBoundMethod **bound_cache;
  uint32_t bound_count;
  uint32_t bound_capacity;
} TspObject;

typedef struct TspEnum {
  TspHeader header;
  const TspEnumMeta *meta;
  uint32_t variant;
  uint32_t payload_count;
  TspValue *payload;
} TspEnum;

struct TspClosure {
  TspHeader header;
  TspFn fn;
  uint32_t capture_count;
  TspValue *captures;
};

typedef struct TspBox {
  TspHeader header;
  TspValue value;
} TspBox;

struct TspBoundMethod {
  TspHeader header;
  TspValue receiver;
  const char *name;
  const TspClassMeta *start_meta;
  const char *const *overloads;
  bool is_static;
};

typedef struct TspError {
  TspHeader header;
  TspValue name;
  TspValue message;
  TspValue cause;
  TspValue stack;
  TspValue errors;
} TspError;

typedef struct TspClass {
  TspHeader header;
  const TspClassMeta *meta;
  TspField *fields;
  uint32_t field_count;
  uint32_t field_capacity;
} TspClass;

typedef TspValue (*TspBuiltinCall)(const char *, uint32_t, TspValue *);

typedef struct TspBuiltin {
  TspHeader header;
  TspBuiltinCall call;
  const char *name;
  const char *member;
} TspBuiltin;

typedef struct TspDate {
  TspHeader header;
  double milliseconds;
  bool utc;
} TspDate;

typedef enum {
  TSP_ITERATOR_MODE_DEFAULT = 0,
  TSP_ITERATOR_MODE_KEYS = 1,
  TSP_ITERATOR_MODE_VALUES = 2,
  TSP_ITERATOR_MODE_ENTRIES = 3
} TspIteratorMode;

typedef struct TspIterator {
  TspHeader header;
  TspValue source;
  uint32_t index;
  uint8_t mode;
  TspValue aux;
  bool done;
  /* Optional module step: yields a value, or undefined when exhausted. */
  TspValue (*custom_next)(struct TspIterator *);
} TspIterator;

typedef enum {
  TSP_GENERATOR_CREATED = 0,
  TSP_GENERATOR_RUNNING,
  TSP_GENERATOR_SUSPENDED,
  TSP_GENERATOR_COMPLETED,
  TSP_GENERATOR_DISPOSED
} TspGeneratorStatus;

typedef struct TspGenerator TspGenerator;
typedef TspValue (*TspGeneratorStep)(TspGenerator *generator, bool *done);
struct TspGenerator {
  TspHeader header;
  TspGeneratorStep step_fn;
  int32_t state;
  TspGeneratorStatus status;
  TspValue *slots;
  uint32_t slot_count;
  TspValue self;
  TspValue sub_iter;
  TspValue return_value;
  int32_t ctrl;
  uint32_t ctrl_loop;
  bool dispose_requested;
};

typedef struct TspRegExp {
  TspHeader header;
  TspValue pattern;
  TspValue source;
  TspValue flags;
  int64_t last_index;
} TspRegExp;

typedef enum {
  TSP_PROMISE_PENDING = 0,
  TSP_PROMISE_FULFILLED = 1,
  TSP_PROMISE_REJECTED = 2
} TspPromiseState;

typedef enum {
  TSP_REACTION_THEN = 0,
  TSP_REACTION_ADOPT = 1,
  TSP_REACTION_FINALLY = 2,
  TSP_REACTION_FINALLY_FORWARD = 3,
  TSP_REACTION_ALL = 4,
  TSP_REACTION_AWAIT = 5,
  TSP_REACTION_ANY = 6,
  TSP_REACTION_RACE = 7,
  TSP_REACTION_ALL_SETTLED = 8
} TspReactionKind;

typedef struct TspPromise TspPromise;
typedef struct TspPromiseReaction TspPromiseReaction;

typedef struct {
  TspHeader header;
  TspValue key;
  TspValue value;
  uint64_t hash;
  bool alive;
} TspMapEntry;

typedef struct {
  TspValue value;
  uint64_t hash;
  bool alive;
} TspSetEntry;

struct TspPromiseReaction {
  TspHeader header;
  TspReactionKind kind;
  TspPromise *child;
  TspPromise *aggregate;
  uint32_t index;
  TspValue on_fulfilled;
  TspValue on_rejected;
  TspValue callback;
  TspValue source_value;
  bool source_rejected;
  TspValue original_value;
  bool original_rejected;
  bool await_done;
  TspPromiseReaction *next;
};

struct TspPromise {
  TspHeader header;
  TspPromiseState state;
  bool handled;
  bool reported;
  TspValue value;
  TspPromiseReaction *reactions_head;
  TspPromiseReaction *reactions_tail;
  TspValue *all_values;
  uint32_t all_count;
  uint32_t all_remaining;
  TspPromise *pending_next;
  TspPromise *unhandled_prev;
  TspPromise *unhandled_next;
  bool in_unhandled;
};

typedef struct TspMap {
  TspHeader header;
  TspMapEntry *entries;
  uint32_t *index;
  uint32_t index_capacity;
  uint32_t index_used;
  uint32_t size;
  uint32_t count;
  uint32_t capacity;
} TspMap;

typedef struct TspSet {
  TspHeader header;
  TspSetEntry *items;
  uint32_t *index;
  uint32_t index_capacity;
  uint32_t index_used;
  uint32_t size;
  uint32_t count;
  uint32_t capacity;
} TspSet;

typedef struct TspRootFrame {
  TspValue *slots;
  size_t count;
  struct TspRootFrame *prev;
} TspRootFrame;

#if defined(__GNUC__) || defined(__clang__)
#define TSP_MAYBE_UNUSED __attribute__((unused))
#else
#define TSP_MAYBE_UNUSED
#endif

static inline TSP_MAYBE_UNUSED TspValue tsp_undefined(void) {
  TspValue value;
  value.tag = TSP_VAL_UNDEFINED;
  value.as.i = 0;
  return value;
}

static inline TSP_MAYBE_UNUSED TspValue tsp_null(void) {
  TspValue value;
  value.tag = TSP_VAL_NULL;
  value.as.i = 0;
  return value;
}

static inline TSP_MAYBE_UNUSED TspValue tsp_bool(bool b) {
  TspValue value;
  value.tag = TSP_VAL_BOOL;
  value.as.b = b;
  return value;
}

static inline TSP_MAYBE_UNUSED TspValue tsp_int(int64_t i) {
  TspValue value;
  value.tag = TSP_VAL_INT;
  value.as.i = i;
  return value;
}

static inline TSP_MAYBE_UNUSED TspValue tsp_float(double f) {
  TspValue value;
  value.tag = TSP_VAL_FLOAT;
  value.as.f = f;
  return value;
}

static inline TSP_MAYBE_UNUSED TspValue tsp_obj(TspHeader *header) {
  TspValue value;
  value.tag = TSP_VAL_OBJ;
  value.as.obj = header;
  return value;
}

static inline TSP_MAYBE_UNUSED bool tsp_is_obj_kind(TspValue value,
                                                    TspObjKind kind) {
  return value.tag == TSP_VAL_OBJ && value.as.obj != NULL &&
         value.as.obj->kind == kind;
}

static inline TSP_MAYBE_UNUSED bool tsp_is_nullish(TspValue value) {
  return value.tag == TSP_VAL_UNDEFINED || value.tag == TSP_VAL_NULL;
}

/* Garbage collector and allocation. */
void tsp_gc_init(void);
void *tsp_alloc(size_t size);
void tsp_gc_collect(void);
void tsp_gc_push_roots(TspRootFrame *frame, TspValue *slots, size_t count);
void tsp_gc_pop_roots(TspRootFrame *frame);
void tsp_gc_add_root(TspValue *slots, size_t count);
void tsp_gc_account_bytes(size_t bytes);
void tsp_gc_release_bytes(size_t bytes);
void *tsp_buf_alloc_ptrs(size_t bytes);
void *tsp_buf_calloc_ptrs(size_t count, size_t elem_size);
void *tsp_buf_realloc_ptrs(void *ptr, size_t bytes);
void *tsp_buf_realloc_ptrs_accounted(void *ptr, size_t old_bytes,
                                     size_t new_bytes);
void tsp_buf_free_ptrs(void *ptr);
void tsp_buf_free_ptrs_accounted(void *ptr, size_t bytes);
void *tsp_buf_alloc_atomic(size_t bytes);
void *tsp_buf_realloc_atomic(void *ptr, size_t bytes);
void *tsp_buf_realloc_atomic_accounted(void *ptr, size_t old_bytes,
                                       size_t new_bytes);
void tsp_buf_free_atomic(void *ptr);
void tsp_buf_free_atomic_accounted(void *ptr, size_t bytes);

/* Checked Int, Float, traps, and conversion to string. */
_Noreturn void tsp_trap(const char *msg);
_Noreturn void tsp_trapf(const char *format, ...);

static inline size_t tsp_size_add(size_t left, size_t right) {
  if (right > SIZE_MAX - left) {
    tsp_trap("size arithmetic overflow");
  }
  return left + right;
}

static inline size_t tsp_size_mul(size_t left, size_t right) {
  if (left != 0 && right > SIZE_MAX / left) {
    tsp_trap("size arithmetic overflow");
  }
  return left * right;
}
TspValue tsp_iadd(TspValue a, TspValue b);
TspValue tsp_isub(TspValue a, TspValue b);
TspValue tsp_imul(TspValue a, TspValue b);
TspValue tsp_idiv(TspValue a, TspValue b);
TspValue tsp_irem(TspValue a, TspValue b);
TspValue tsp_ipow(TspValue a, TspValue b);
TspValue tsp_ineg(TspValue a);
TspValue tsp_bitand(TspValue a, TspValue b);
TspValue tsp_bitor(TspValue a, TspValue b);
TspValue tsp_bitxor(TspValue a, TspValue b);
TspValue tsp_bitnot(TspValue a);
TspValue tsp_shl(TspValue a, TspValue b);
TspValue tsp_shr(TspValue a, TspValue b);
TspValue tsp_ushr(TspValue a, TspValue b);
TspValue tsp_fadd(TspValue a, TspValue b);
TspValue tsp_fsub(TspValue a, TspValue b);
TspValue tsp_fmul(TspValue a, TspValue b);
TspValue tsp_fdiv(TspValue a, TspValue b);
TspValue tsp_frem(TspValue a, TspValue b);
TspValue tsp_fpow(TspValue a, TspValue b);
TspValue tsp_fneg(TspValue a);
bool tsp_truthy(TspValue value);
TspValue tsp_to_string(TspValue value);
const char *tsp_value_to_cstr(TspValue value);
uint64_t tsp_float_hash_bits(double value);
int64_t tsp_float_hash_code(double value);
uint64_t tsp_string_hash_bytes(const char *bytes, size_t byte_len);

/* Strings. */
TspValue tsp_str_from_literal(const char *data, size_t byte_len);
TspValue tsp_str_from_cstr(const char *data);
TspValue tsp_str_from_utf16_units(const uint16_t *units, size_t length);
TspValue tsp_str_concat(TspValue a, TspValue b);
bool tsp_str_eq(TspValue a, TspValue b);
int tsp_str_cmp(TspValue a, TspValue b);
TspValue tsp_str_index(TspValue string, TspValue index);
TspValue tsp_str_slice_units(TspValue string, int64_t start, int64_t end);
bool tsp_str_unit_at(const TspString *string, size_t target, uint16_t *out_unit);
bool tsp_str_char_code_at(TspValue string, int64_t index, uint32_t *out_unit);
bool tsp_str_code_point_at(TspValue string, int64_t index,
                           uint32_t *out_code_point);
uint16_t *tsp_str_to_utf16_units(TspValue string, size_t *out_length,
                                 size_t *out_capacity);
size_t tsp_str_code_point_count(TspValue string);
TspValue tsp_str_code_point_at_ordinal(TspValue string, size_t ordinal);
bool tsp_str_next_code_point(TspValue string, size_t *cursor, TspValue *out);
void tsp_str_write_utf8(TspValue string, FILE *stream);

/* Objects, enums, closures, methods, equality, RTTI. */
void tsp_register_class_meta(const TspClassMeta *meta);
const TspClassMeta *tsp_class_meta_by_id(uint32_t type_id);
const TspClassMeta *tsp_class_meta_for_value(TspValue value);
TspValue tsp_obj_new(const TspClassMeta *meta);
TspValue tsp_class_new(const TspClassMeta *meta);
TspValue tsp_box_new(TspValue initial);
TspValue tsp_box_get(TspValue box);
void tsp_box_set(TspValue box, TspValue value);
TspValue tsp_closure_new(TspFn fn, uint32_t capture_count, TspValue *captures);
TspValue tsp_call_value(TspValue callee, uint32_t argc, TspValue *args);
TspValue tsp_call_method(TspValue object, const char *name, uint32_t argc,
                         TspValue *args);
TspValue tsp_for_in_keys(TspValue value);
TspValue tsp_call_super_method(TspValue self, const TspClassMeta *base,
                               const char *name, uint32_t argc, TspValue *args);
TspValue tsp_get_bound_method(TspValue receiver, const char *name);
TspValue tsp_get_method_group(TspValue receiver, const TspClassMeta *base,
                              const char *const *slots);
TspValue tsp_member_get(TspValue object, const char *name);
void tsp_member_set(TspValue object, const char *name, TspValue value);
TspValue tsp_member_get_super(TspValue self, const TspClassMeta *base,
                              const char *name);
void tsp_member_set_super(TspValue self, const TspClassMeta *base,
                          const char *name, TspValue value);
TspValue tsp_get_static_method_group(TspValue receiver,
                                     const TspClassMeta *base,
                                     const char *const *slots);
TspValue tsp_enum_new(const TspEnumMeta *meta, uint32_t variant,
                      uint32_t payload_count, TspValue *payload);
TspValue tsp_enum_tag(TspValue value);
TspValue tsp_enum_field(TspValue value, uint32_t index);
bool tsp_eq(TspValue a, TspValue b);
bool tsp_has_instance_method(TspValue value, const char *name);
int tsp_cmp(TspValue a, TspValue b, bool *unordered);
int tsp_ordering_comparison(TspValue value, bool *unordered);
bool tsp_array_extra_method(TspValue receiver, const char *method, uint32_t argc,
                            TspValue *args, TspValue *out);
TspValue tsp_lt(TspValue a, TspValue b);
TspValue tsp_le(TspValue a, TspValue b);
TspValue tsp_gt(TspValue a, TspValue b);
TspValue tsp_ge(TspValue a, TspValue b);
bool tsp_instanceof(TspValue value, const TspTypeDesc *desc);
TspValue tsp_checked_cast(TspValue value, const TspTypeDesc *desc);

/* Arrays, tuples, indices, and builtins. */
TspValue tsp_array_new(uint32_t count, TspValue *items);
void tsp_array_push(TspValue array, TspValue value);
TspValue tsp_tuple_new(uint32_t count, TspValue *items, bool is_readonly);
TspValue tsp_index_get(TspValue object, TspValue index);
void tsp_index_set(TspValue object, TspValue index, TspValue value);
TspValue tsp_std_builtin(const char *name, TspBuiltinCall call);
TspValue tsp_builtin_member(TspValue object, const char *name);
TspValue tsp_call_builtin_method(TspValue object, const char *name,
                                 uint32_t argc, TspValue *args);
TspValue tsp_call_primitive_method(TspValue object, const char *name,
                                   uint32_t argc, TspValue *args);
TspValue tsp_call_builtin_value(TspValue object, uint32_t argc, TspValue *args);
TspValue tsp_console_info(uint32_t argc, TspValue *args);
TspValue tsp_console_error(uint32_t argc, TspValue *args);
TspValue tsp_console_call(const char *name, uint32_t argc, TspValue *args);
TspValue tsp_std_int_to_string_radix(int64_t value, int64_t radix);
TspValue tsp_primitive_builtin(const char *name, uint32_t argc, TspValue *args);
TspValue tsp_math_call(const char *name, uint32_t argc, TspValue *args);
TspValue tsp_process_call(const char *name, uint32_t argc, TspValue *args);
TspValue tsp_iterator_new(TspValue source);
TspValue tsp_col_iterator_new_mode(TspValue source, uint8_t mode);
TspValue tsp_iterator_next(TspValue iterator);
TspValue tsp_generator_new(TspGeneratorStep step_fn, uint32_t slot_count,
                           TspValue self);
TspValue tsp_generator_next(TspValue generator);
TspValue tsp_generator_iterator(TspValue generator);
TspValue tsp_generator_dispose(TspValue generator);

/* Explicit error propagation for try/catch/finally. */
void tsp_raise(TspValue error);
bool tsp_error_pending(void);
TspResult tsp_try_take(void);
TspValue tsp_await(TspValue value);
TspValue tsp_unsupported(const char *what);

/* Collections. */
TspValue tsp_collections_builtin(const char *name, uint32_t argc, TspValue *args);
TspValue tsp_call_collection_method(TspValue receiver, const char *method,
                                    uint32_t argc, TspValue *args);
TspValue tsp_map_new(uint32_t argc, TspValue *args);
TspValue tsp_set_new(uint32_t argc, TspValue *args);
TspValue tsp_iterable_to_array(TspValue value);

/* Optional instance dispatch, installed by the object constructors. */
typedef TspValue (*TspMethodHook)(TspValue, const char *, uint32_t, TspValue *);
void tsp_install_date_method(TspMethodHook hook);
void tsp_install_regexp_method(TspMethodHook hook);
void tsp_install_timers_method(TspMethodHook hook);
void tsp_install_promise_method(TspMethodHook hook);

/* Regular expressions. */
TspValue tsp_regexp_literal(const char *pattern, size_t pattern_len, const char *flags);
TspValue tsp_call_regexp_builtin(const char *name, uint32_t argc, TspValue *args);

/* Promises and microtasks. */
TspValue tsp_promise_builtin(const char *name, uint32_t argc, TspValue *args);
TspValue tsp_promise_pending(void);
TspValue tsp_promise_resolved(TspValue value);
TspValue tsp_promise_rejected(TspValue reason);
void tsp_promise_fulfill(TspValue promise, TspValue value);
void tsp_promise_reject_with(TspValue promise, TspValue reason);
TspValue tsp_async_return(TspValue value);
void tsp_drain_microtasks(void);
int tsp_finish_program(void);
void tsp_enable_promise_jobs(void (*drain)(void), bool (*report)(void));
void tsp_enable_timer_jobs(bool (*step)(void));
bool tsp_step_timer_jobs(void);

/* Process bridge. */
extern int tsp_program_argc;
extern char **tsp_program_argv;
void tsp_init_program(int argc, char **argv);

/* Cooperative aborts and monotonic timers. */
typedef struct TspAbortSignal TspAbortSignal;
typedef struct TspTimer TspTimer;
typedef struct TspAbortListener {
  TspHeader header;
  TspValue callback;
  TspValue promise;
  TspTimer *timer;
  TspAbortSignal *signal;
  TspAbortSignal *target;
  struct TspAbortListener *next;
  bool active;
} TspAbortListener;
struct TspTimer {
  TspHeader header;
  TspValue callback;
  TspValue promise;
  TspValue abort_reason;
  TspAbortSignal *signal;
  TspAbortListener *listener;
  TspTimer *next;
  uint64_t deadline_ms;
  uint64_t delay_ms;
  uint64_t sequence;
  uint8_t kind;
  bool active;
};
typedef struct TspIntervalTick TspIntervalTick;
typedef struct TspTimerInterval {
  TspTimer timer;
  TspIntervalTick *head;
  TspIntervalTick *tail;
  uint64_t ticks;
  bool disposed;
} TspTimerInterval;
struct TspIntervalTick {
  TspTimer timer;
  TspTimerInterval *interval;
  TspIntervalTick *pending_next;
};
struct TspAbortSignal {
  TspHeader header;
  TspValue reason;
  TspAbortListener *listeners_head;
  TspAbortListener *listeners_tail;
  bool aborted;
};
typedef struct TspAbortController {
  TspHeader header;
  TspAbortSignal *signal;
} TspAbortController;

void tsp_timers_init(void);
enum {
  TSP_TIMER_SLEEP = 1,
  TSP_TIMER_CALLBACK = 2,
  TSP_TIMER_ABORT = 3,
  TSP_TIMER_INTERVAL,
  TSP_TIMER_INTERVAL_TICK
};

/* Shared by the timer queue and its builtin bindings. */
bool tsp_timers_callable(TspValue value);
TspValue tsp_timers_error(void);
void tsp_timer_remove(TspTimer *timer);
void tsp_listener_detach(TspAbortListener *listener);
void tsp_timer_stop(TspTimer *timer);
void tsp_timer_dispose(TspTimer *timer);
void tsp_timer_activate(TspTimer *timer);
void tsp_abort_signal(TspAbortSignal *signal, TspValue reason);
TspValue tsp_signal_new(void);
TspAbortListener *tsp_listener_new(TspAbortSignal *signal, TspValue callback,
                                    TspValue promise, TspTimer *timer,
                                    TspAbortSignal *target);
TspValue tsp_make_controller(void);
TspTimer *tsp_timer_new(uint8_t kind, TspValue callback);
TspValue tsp_timer_interval_new(uint64_t delay, TspValue signal);
TspValue tsp_timer_interval_next(TspTimerInterval *interval);
uint64_t tsp_delay_arg(uint32_t argc, TspValue *args, const char *label);
TspValue tsp_timers_builtin(const char *name, uint32_t argc, TspValue *args);
TspValue tsp_timers_method(TspValue receiver, const char *name, uint32_t argc,
                           TspValue *args);
bool tsp_timers_step(void);

/* Math, encoding, and date standard library modules. */
TspValue tsp_encoding_builtin(const char *name, uint32_t argc, TspValue *args);
TspValue tsp_date_builtin(const char *name, uint32_t argc, TspValue *args);
void tsp_install_date_formatter(void (*format)(double, char *, size_t));

/* Standard library error construction, string helpers, and JSON support. */
TspValue tsp_std_error_new(const char *name, const char *message);
TspValue tsp_std_error_create(uint32_t argc, TspValue *args);
TspValue tsp_std_int_parse(uint32_t argc, TspValue *args);
TspValue tsp_std_float_parse(uint32_t argc, TspValue *args);
TspValue tsp_std_string_from_char_codes(uint32_t argc, TspValue *args);
TspValue tsp_std_string_from_code_points(uint32_t argc, TspValue *args);
TspValue tsp_std_string_method(TspValue object, const char *name,
                               uint32_t argc, TspValue *args);
enum {
  TSP_JSON_VARIANT_NULL = 0,
  TSP_JSON_VARIANT_BOOLEAN = 1,
  TSP_JSON_VARIANT_NUMBER = 2,
  TSP_JSON_VARIANT_STRING = 3,
  TSP_JSON_VARIANT_ARRAY = 4,
  TSP_JSON_VARIANT_OBJECT = 5
};

/* Token tags; keep in sync with `crates/tsp-runtime/src/core/json.rs`. */
enum {
  TSP_JSON_TOKEN_NULL = 0,
  TSP_JSON_TOKEN_FALSE = 1,
  TSP_JSON_TOKEN_TRUE = 2,
  TSP_JSON_TOKEN_NUMBER = 3,
  TSP_JSON_TOKEN_STRING = 4,
  TSP_JSON_TOKEN_ARRAY_START = 5,
  TSP_JSON_TOKEN_ARRAY_END = 6,
  TSP_JSON_TOKEN_OBJECT_START = 7,
  TSP_JSON_TOKEN_OBJECT_END = 8
};

TspValue tsp_json_parse(uint32_t argc, TspValue *args);
TspValue tsp_json_wrap(uint32_t variant, TspValue payload);
TspValue tsp_call_json_builtin(const char *name, uint32_t argc, TspValue *args);
void tsp_format_ecmascript_double(double value, char *buf, size_t capacity);

extern const TspEnumMeta tsp_iterator_result_meta;
extern const TspEnumMeta tsp_std_json_value_meta;
extern const TspEnumMeta tsp_std_ordering_meta;
extern const TspEnumMeta tsp_std_month_meta;
extern const TspEnumMeta tsp_std_weekday_meta;
extern const TspEnumMeta tsp_std_base64_alphabet_meta;
extern const TspEnumMeta tsp_std_text_encoding_meta;
extern const TspEnumMeta tsp_std_promise_settled_result_meta;
extern const TspEnumMeta tsp_std_settle_mode_meta;

#include "tsp_runtime_ffi.h"

#endif
