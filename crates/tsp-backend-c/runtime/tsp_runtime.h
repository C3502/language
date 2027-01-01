#ifndef TSP_RUNTIME_H
#define TSP_RUNTIME_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <math.h>
#include <string.h>

typedef enum { TSP_VAL_UNDEFINED=0, TSP_VAL_NULL=1, TSP_VAL_BOOL=2, TSP_VAL_INT=3, TSP_VAL_FLOAT=4, TSP_VAL_OBJ=5 } TspValTag;
typedef enum { TSP_OBJ_STRING=0,TSP_OBJ_ARRAY,TSP_OBJ_TUPLE,TSP_OBJ_OBJECT,TSP_OBJ_ENUM,TSP_OBJ_CLOSURE,TSP_OBJ_BOX,TSP_OBJ_BOUND_METHOD,TSP_OBJ_PROMISE,TSP_OBJ_MAP,TSP_OBJ_SET,TSP_OBJ_ERROR,TSP_OBJ_CLASS,TSP_OBJ_BUILTIN,TSP_OBJ_ITERATOR,TSP_OBJ_REACTION,TSP_OBJ_GENERATOR,TSP_OBJ_DATE,TSP_OBJ_REGEXP,TSP_OBJ_ABORT_CONTROLLER,TSP_OBJ_ABORT_SIGNAL,TSP_OBJ_TIMER,TSP_OBJ_ABORT_LISTENER,TSP_OBJ_METHOD_GROUP,TSP_OBJ_ASYNC_TASK,TSP_OBJ_ASYNC_GENERATOR,TSP_OBJ_EFFECT_CONTROL } TspObjKind;
/*
 * `payload` is the only ABI-significant storage.  The named views in the
 * union keep source compatibility with older hand-written probes while all
 * generated code uses the tag/payload handle representation.
 */
typedef struct {
  uint32_t tag;
  union {
    uint64_t payload;
    int64_t i;
    double f;
    bool b;
    void *obj;
  } as;
} TspValue;
typedef TspValue TspClosure;
typedef struct { bool rejected; TspValue value; } TspResult;
typedef struct TspRootFrame { TspValue *slots; size_t count; struct TspRootFrame *prev; } TspRootFrame;
/*
 * Keep the callback slot permissive for C embedding probes compiled against
 * older headers.  The Rust ABI still invokes generated callbacks with
 * (self, closure-value, argc, args); an unspecified C prototype preserves
 * the same machine-level function-pointer representation without making
 * legacy callback declarations a hard compile error.
 */
typedef TspValue (*TspFn)();
typedef TspValue (*TspBuiltinCall)(const char *, uint32_t, const TspValue *);
typedef struct { const char *name; TspFn fn; uint32_t min_args; uint32_t max_args; } TspMethodEntry;
typedef struct { const char *name; uint32_t index; } TspFieldEntry;
typedef struct TspClassMeta { const char *name; uint32_t type_id,parent_type_id; const uint32_t *interfaces; uint32_t interface_count; const TspMethodEntry *methods; uint32_t method_count; const TspMethodEntry *static_methods; uint32_t static_method_count; const TspFieldEntry *static_fields; uint32_t static_field_count; TspValue *static_values; const TspFieldEntry *fields; uint32_t field_count; } TspClassMeta;
typedef struct TspEnumMeta { const char *name; uint32_t type_id; const char *const *variant_names; uint32_t variant_count; } TspEnumMeta;
typedef enum { TSP_TYPE_UNKNOWN=0,TSP_TYPE_INT,TSP_TYPE_FLOAT,TSP_TYPE_STRING,TSP_TYPE_BOOL,TSP_TYPE_NULL,TSP_TYPE_UNDEFINED,TSP_TYPE_CLASS,TSP_TYPE_INTERFACE,TSP_TYPE_ENUM,TSP_TYPE_UNION,TSP_TYPE_INTERSECTION } TspTypeKind;
typedef struct TspTypeDesc { TspTypeKind kind; uint32_t type_id; const char *name; const struct TspTypeDesc *const *members; uint32_t member_count; } TspTypeDesc;
typedef struct TspGeneratorFrame { int32_t state; int32_t ctrl; uint32_t ctrl_loop; TspValue *slots; TspValue self; bool dispose_requested; TspValue input; bool pending_effect; bool input_throw; } TspGeneratorFrame;
typedef TspGeneratorFrame TspGenerator;
typedef TspValue (*TspGeneratorStep)(TspGeneratorFrame *, bool *);
typedef struct TspAsyncFrame { int32_t state; int32_t ctrl; int32_t ctrl_loop; TspValue *slots; TspValue self; TspValue task; TspValue awaited_value; bool awaited_rejected; } TspAsyncFrame;
typedef TspValue (*TspAsyncStep)(TspAsyncFrame *, bool *);
enum { TSP_ASYNC_GEN_DONE=0, TSP_ASYNC_GEN_YIELD=1, TSP_ASYNC_GEN_AWAIT=2 };
typedef struct TspAsyncGenFrame { int32_t state; int32_t ctrl; int32_t ctrl_loop; TspValue *slots; TspValue self; TspValue generator; TspValue awaited_value; bool awaited_rejected; bool dispose_requested; } TspAsyncGenFrame;
typedef TspValue (*TspAsyncGenStep)(TspAsyncGenFrame *, uint8_t *);

static inline __attribute__((unused)) TspValue tsp_undefined(void){TspValue v={.tag=TSP_VAL_UNDEFINED,.as={.payload=0}};return v;}
static inline __attribute__((unused)) TspValue tsp_null(void){TspValue v={.tag=TSP_VAL_NULL,.as={.payload=0}};return v;}
static inline __attribute__((unused)) TspValue tsp_bool(bool x){TspValue v={.tag=TSP_VAL_BOOL,.as={.payload=x?1u:0u}};return v;}
static inline __attribute__((unused)) TspValue tsp_int(int64_t x){TspValue v={.tag=TSP_VAL_INT,.as={.payload=(uint64_t)x}};return v;}
static inline __attribute__((unused)) TspValue tsp_float(double x){union{double f;uint64_t u;}u={.f=x};TspValue v={.tag=TSP_VAL_FLOAT,.as={.payload=u.u}};return v;}
static inline __attribute__((unused)) bool tsp_is_nullish(TspValue v){return v.tag==TSP_VAL_UNDEFINED||v.tag==TSP_VAL_NULL;}

void tsp_gc_init(void); void tsp_gc_collect(void); void tsp_gc_push_roots(TspRootFrame*,TspValue*,size_t); void tsp_gc_pop_roots(TspRootFrame*); void tsp_gc_add_root(TspValue*,size_t);
_Noreturn void tsp_trap(const char*);
#define TSP_DECL2(n) TspValue n(TspValue,TspValue)
TSP_DECL2(tsp_iadd);TSP_DECL2(tsp_isub);TSP_DECL2(tsp_imul);TSP_DECL2(tsp_idiv);TSP_DECL2(tsp_irem);TSP_DECL2(tsp_ipow);TSP_DECL2(tsp_bitand);TSP_DECL2(tsp_bitor);TSP_DECL2(tsp_bitxor);TSP_DECL2(tsp_shl);TSP_DECL2(tsp_shr);TSP_DECL2(tsp_ushr);TSP_DECL2(tsp_fadd);TSP_DECL2(tsp_fsub);TSP_DECL2(tsp_fmul);TSP_DECL2(tsp_fdiv);TSP_DECL2(tsp_frem);TSP_DECL2(tsp_fpow);bool tsp_eq(TspValue,TspValue);TSP_DECL2(tsp_lt);TSP_DECL2(tsp_le);TSP_DECL2(tsp_gt);TSP_DECL2(tsp_ge);
TspValue tsp_ineg(TspValue);TspValue tsp_bitnot(TspValue);TspValue tsp_fneg(TspValue);bool tsp_truthy(TspValue);TspValue tsp_to_string(TspValue);const char *tsp_value_to_cstr(TspValue);
TspValue tsp_str_from_literal(const char*,size_t);TspValue tsp_str_from_cstr(const char*);TspValue tsp_str_concat(TspValue,TspValue);bool tsp_str_eq(TspValue,TspValue);int tsp_str_cmp(TspValue,TspValue);TspValue tsp_str_index(TspValue,TspValue);TspValue tsp_str_slice_units(TspValue,int64_t,int64_t);size_t tsp_str_code_point_count(TspValue);
uint32_t tsp_obj_type_id(TspValue);bool tsp_is_obj_kind(TspValue,uint32_t);void tsp_register_class_meta(const TspClassMeta*);TspValue tsp_obj_new(const TspClassMeta*);TspValue tsp_class_new(const TspClassMeta*);TspValue tsp_box_new(TspValue);TspValue tsp_box_get(TspValue);void tsp_box_set(TspValue,TspValue);TspValue tsp_closure_new(TspFn,uint32_t,const TspValue*);TspValue tsp_closure_capture(TspValue,uint32_t);
void tsp_cap_push(uint32_t,const char*const*,const TspValue*);void tsp_cap_pop(void);TspValue tsp_cap_get(const char*);TspValue tsp_call_value_caps(TspValue,uint32_t,const TspValue*,uint32_t,const char*const*,const TspValue*);TspValue tsp_call_fn_caps(TspFn,TspValue,TspValue,uint32_t,const TspValue*,uint32_t,const char*const*,const TspValue*);TspValue tsp_call_method_caps(TspValue,const char*,uint32_t,const TspValue*,uint32_t,const char*const*,const TspValue*);TspValue tsp_call_super_method_caps(TspValue,const TspClassMeta*,const char*,uint32_t,const TspValue*,uint32_t,const char*const*,const TspValue*);TspValue tsp_call_value(TspValue,uint32_t,const TspValue*);TspValue tsp_call_method(TspValue,const char*,uint32_t,const TspValue*);TspValue tsp_call_super_method(TspValue,const TspClassMeta*,const char*,uint32_t,const TspValue*);TspValue tsp_member_get(TspValue,const char*);void tsp_member_set(TspValue,const char*,TspValue);TspValue tsp_member_get_super(TspValue,const TspClassMeta*,const char*);void tsp_member_set_super(TspValue,const TspClassMeta*,const char*,TspValue);TspValue tsp_get_method_group(TspValue,const TspClassMeta*,const char *const*,uint32_t);TspValue tsp_get_static_method_group(TspValue,const TspClassMeta*,const char *const*,uint32_t);TspValue tsp_index_get(TspValue,TspValue);void tsp_index_set(TspValue,TspValue,TspValue);
TspValue tsp_enum_new(const TspEnumMeta*,uint32_t,uint32_t,const TspValue*);TspValue tsp_enum_tag(TspValue);TspValue tsp_enum_field(TspValue,uint32_t);TspValue tsp_array_new(uint32_t,const TspValue*);TspValue tsp_tuple_new(uint32_t,const TspValue*,bool);TspValue tsp_map_new(uint32_t,const TspValue*);TspValue tsp_set_new(uint32_t,const TspValue*);TspValue tsp_for_in_keys(TspValue);bool tsp_instanceof(TspValue,const TspTypeDesc*);TspValue tsp_checked_cast(TspValue,const TspTypeDesc*);TspValue tsp_call_collection_method(TspValue,const char*,uint32_t,TspValue*);
TspValue tsp_std_builtin(const char*,TspBuiltinCall);TspValue tsp_builtin_member(TspValue,const char*);TspValue tsp_console_info(uint32_t,const TspValue*);TspValue tsp_console_error(uint32_t,const TspValue*);TspValue tsp_console_call(const char*,uint32_t,const TspValue*);TspValue tsp_math_call(const char*,uint32_t,const TspValue*);TspValue tsp_process_call(const char*,uint32_t,const TspValue*);TspValue tsp_primitive_builtin(const char*,uint32_t,const TspValue*);TspValue tsp_collections_builtin(const char*,uint32_t,const TspValue*);TspValue tsp_call_json_builtin(const char*,uint32_t,const TspValue*);TspValue tsp_call_regexp_builtin(const char*,uint32_t,const TspValue*);TspValue tsp_date_builtin(const char*,uint32_t,const TspValue*);TspValue tsp_encoding_builtin(const char*,uint32_t,const TspValue*);TspValue tsp_timers_builtin(const char*,uint32_t,const TspValue*);TspValue tsp_promise_builtin(const char*,uint32_t,const TspValue*);TspValue tsp_regexp_literal(const char*,size_t,const char*);
void tsp_raise(TspValue);TspValue tsp_dispose_chain(TspValue,TspValue);bool tsp_error_pending(void);TspResult tsp_try_take(void);TspValue tsp_await(TspValue);TspValue tsp_async_return(TspValue);TspValue tsp_promise_resolved(TspValue);TspValue tsp_promise_rejected(TspValue);TspValue tsp_promise_pending(void);void tsp_drain_microtasks(void);bool tsp_step_timer_jobs(void);int tsp_finish_program(void);void tsp_init_program(int,char**);
TspValue tsp_std_error_new(const char*,const char*);TspValue tsp_error_init(TspValue,uint32_t,const TspValue*);
TspValue tsp_async_new(TspAsyncStep,uint32_t,TspValue);void tsp_async_set_slot(TspValue,uint32_t,TspValue);void tsp_async_suspend(TspAsyncFrame*,TspValue);TspValue tsp_async_start(TspValue);
TspValue tsp_async_gen_new(TspAsyncGenStep,uint32_t,TspValue);void tsp_async_gen_set_slot(TspValue,uint32_t,TspValue);void tsp_async_gen_suspend_await(TspAsyncGenFrame*,TspValue);
TspValue tsp_generator_new(TspGeneratorStep,uint32_t,TspValue);TspValue tsp_generator_next(TspValue);TspValue tsp_generator_dispose(TspValue);TspValue tsp_generator_iterator(TspValue);void tsp_generator_set_slot(TspValue,uint32_t,TspValue);void tsp_static_set(uint32_t,uint32_t,TspValue);
TspValue tsp_effect_new(TspGeneratorStep,uint32_t,TspValue);TspValue tsp_effect_async_new(TspGeneratorStep,uint32_t,TspValue);TspValue tsp_effect_generator_new(TspGeneratorStep,uint32_t,TspValue);bool tsp_effect_is(TspValue);bool tsp_effect_generator_pending_is(TspValue);TspValue tsp_effect_generator_pending_unwrap(TspValue);TspValue tsp_effect_next(TspValue,bool,TspValue,bool,bool*);TspValue tsp_effect_abort(TspValue);TspValue tsp_effect_run(TspValue);TspValue tsp_effect_take_return(bool*);TspValue tsp_effect_take_control(int*,int*);int tsp_effect_take_jump(int,int*);int tsp_effect_marker_kind(TspValue);int tsp_effect_control_int(TspValue,int);TspValue tsp_effect_ctrl_new(int,int,TspValue);int tsp_effect_ctrl_kind(TspValue);int tsp_effect_ctrl_target(TspValue);TspValue tsp_effect_ctrl_value(TspValue);void tsp_effect_raise_jump(int,int);void tsp_effect_raise_control(int,int,TspValue);
extern const TspEnumMeta tsp_iterator_result_meta,tsp_std_json_value_meta,tsp_std_ordering_meta,tsp_std_month_meta,tsp_std_weekday_meta,tsp_std_base64_alphabet_meta,tsp_std_text_encoding_meta,tsp_std_promise_settled_result_meta,tsp_std_settle_mode_meta;
/*
 * C11 inline fast paths for the hot primitive operators.  Each wrapper
 * computes directly in C when both operands carry the matching primitive tag
 * and the operation cannot trap.  Anything else (custom operator protocol
 * objects, numeric coercion from other tags, overflow, divide-by-zero, and
 * out-of-range shifts) falls through to the Rust runtime entry point so the
 * observable semantics and trap messages stay identical.
 */
#ifndef TSP_INLINE
#if defined(__GNUC__) || defined(__clang__)
#define TSP_INLINE static inline __attribute__((unused))
#else
#define TSP_INLINE static inline
#endif
#endif
TSP_INLINE double tsp_inline_double(TspValue v) {
  union { uint64_t u; double d; } bits;
  bits.u = v.as.payload;
  return bits.d;
}
TSP_INLINE TspValue tsp_iadd_inline(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_INT && b.tag == TSP_VAL_INT) {
    int64_t x = (int64_t)a.as.payload;
    int64_t y = (int64_t)b.as.payload;
#if defined(__clang__) || defined(__GNUC__)
    int64_t r;
    if (!__builtin_add_overflow(x, y, &r)) return tsp_int(r);
#else
    if (!((y > 0 && x > INT64_MAX - y) || (y < 0 && x < INT64_MIN - y))) return tsp_int(x + y);
#endif
  }
  return tsp_iadd(a, b);
}
TSP_INLINE TspValue tsp_isub_inline(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_INT && b.tag == TSP_VAL_INT) {
    int64_t x = (int64_t)a.as.payload;
    int64_t y = (int64_t)b.as.payload;
#if defined(__clang__) || defined(__GNUC__)
    int64_t r;
    if (!__builtin_sub_overflow(x, y, &r)) return tsp_int(r);
#else
    if (!((y < 0 && x > INT64_MAX + y) || (y > 0 && x < INT64_MIN + y))) return tsp_int(x - y);
#endif
  }
  return tsp_isub(a, b);
}
TSP_INLINE bool tsp_inline_mul_overflow(int64_t a, int64_t b, int64_t *out) {
  if (a == 0 || b == 0) { *out = 0; return false; }
  if (a == -1) { if (b == INT64_MIN) return true; *out = -b; return false; }
  if (b == -1) { if (a == INT64_MIN) return true; *out = -a; return false; }
  {
    bool negative = (a < 0) != (b < 0);
    uint64_t ua = a < 0 ? (uint64_t)(-(a + 1)) + 1u : (uint64_t)a;
    uint64_t ub = b < 0 ? (uint64_t)(-(b + 1)) + 1u : (uint64_t)b;
    uint64_t limit = negative ? (uint64_t)INT64_MAX + 1u : (uint64_t)INT64_MAX;
    uint64_t product;
    if (ua > limit / ub) return true;
    product = ua * ub;
    if (negative) {
      if (product == (uint64_t)INT64_MAX + 1u) { *out = INT64_MIN; return false; }
      *out = -(int64_t)product;
    } else {
      *out = (int64_t)product;
    }
    return false;
  }
}
TSP_INLINE TspValue tsp_imul_inline(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_INT && b.tag == TSP_VAL_INT) {
    int64_t x = (int64_t)a.as.payload;
    int64_t y = (int64_t)b.as.payload;
#if defined(__clang__) || defined(__GNUC__)
    int64_t r;
    if (!__builtin_mul_overflow(x, y, &r)) return tsp_int(r);
#else
    int64_t r;
    if (!tsp_inline_mul_overflow(x, y, &r)) return tsp_int(r);
#endif
  }
  return tsp_imul(a, b);
}
TSP_INLINE TspValue tsp_idiv_inline(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_INT && b.tag == TSP_VAL_INT) {
    int64_t x = (int64_t)a.as.payload;
    int64_t y = (int64_t)b.as.payload;
    if (y != 0 && !(x == INT64_MIN && y == -1)) return tsp_int(x / y);
  }
  return tsp_idiv(a, b);
}
TSP_INLINE TspValue tsp_irem_inline(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_INT && b.tag == TSP_VAL_INT) {
    int64_t x = (int64_t)a.as.payload;
    int64_t y = (int64_t)b.as.payload;
    if (y != 0) {
      if (x == INT64_MIN && y == -1) return tsp_int(0);
      return tsp_int(x % y);
    }
  }
  return tsp_irem(a, b);
}
TSP_INLINE TspValue tsp_bitand_inline(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_INT && b.tag == TSP_VAL_INT) return tsp_int((int64_t)(a.as.payload & b.as.payload));
  return tsp_bitand(a, b);
}
TSP_INLINE TspValue tsp_bitor_inline(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_INT && b.tag == TSP_VAL_INT) return tsp_int((int64_t)(a.as.payload | b.as.payload));
  return tsp_bitor(a, b);
}
TSP_INLINE TspValue tsp_bitxor_inline(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_INT && b.tag == TSP_VAL_INT) return tsp_int((int64_t)(a.as.payload ^ b.as.payload));
  return tsp_bitxor(a, b);
}
TSP_INLINE TspValue tsp_shl_inline(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_INT && b.tag == TSP_VAL_INT) {
    int64_t x = (int64_t)a.as.payload;
    int64_t count = (int64_t)b.as.payload;
    if (count >= 0 && count < 64) return tsp_int((int64_t)((uint64_t)x << (uint32_t)count));
  }
  return tsp_shl(a, b);
}
TSP_INLINE TspValue tsp_shr_inline(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_INT && b.tag == TSP_VAL_INT) {
    int64_t x = (int64_t)a.as.payload;
    int64_t count = (int64_t)b.as.payload;
    if (count >= 0 && count < 64) {
      uint64_t u = (uint64_t)x;
      int64_t r = x >= 0 ? (int64_t)(u >> (uint32_t)count) : (int64_t)~(~u >> (uint32_t)count);
      return tsp_int(r);
    }
  }
  return tsp_shr(a, b);
}
TSP_INLINE TspValue tsp_ushr_inline(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_INT && b.tag == TSP_VAL_INT) {
    int64_t x = (int64_t)a.as.payload;
    int64_t count = (int64_t)b.as.payload;
    if (count >= 0 && count < 64) return tsp_int((int64_t)((uint64_t)x >> (uint32_t)count));
  }
  return tsp_ushr(a, b);
}
TSP_INLINE TspValue tsp_fadd_inline(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_FLOAT && b.tag == TSP_VAL_FLOAT) return tsp_float(tsp_inline_double(a) + tsp_inline_double(b));
  return tsp_fadd(a, b);
}
TSP_INLINE TspValue tsp_fsub_inline(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_FLOAT && b.tag == TSP_VAL_FLOAT) return tsp_float(tsp_inline_double(a) - tsp_inline_double(b));
  return tsp_fsub(a, b);
}
TSP_INLINE TspValue tsp_fmul_inline(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_FLOAT && b.tag == TSP_VAL_FLOAT) return tsp_float(tsp_inline_double(a) * tsp_inline_double(b));
  return tsp_fmul(a, b);
}
TSP_INLINE TspValue tsp_fdiv_inline(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_FLOAT && b.tag == TSP_VAL_FLOAT) return tsp_float(tsp_inline_double(a) / tsp_inline_double(b));
  return tsp_fdiv(a, b);
}
TSP_INLINE TspValue tsp_ineg_inline(TspValue v) {
  if (v.tag == TSP_VAL_INT) {
    int64_t x = (int64_t)v.as.payload;
    if (x != INT64_MIN) return tsp_int(-x);
  }
  return tsp_ineg(v);
}
TSP_INLINE TspValue tsp_fneg_inline(TspValue v) {
  if (v.tag == TSP_VAL_FLOAT) return tsp_float(-tsp_inline_double(v));
  return tsp_fneg(v);
}
TSP_INLINE TspValue tsp_bitnot_inline(TspValue v) {
  if (v.tag == TSP_VAL_INT) return tsp_int((int64_t)~((uint64_t)v.as.payload));
  return tsp_bitnot(v);
}
TSP_INLINE bool tsp_eq_inline(TspValue a, TspValue b) {
  if (a.tag != b.tag) return false;
  switch (a.tag) {
    case TSP_VAL_UNDEFINED:
    case TSP_VAL_NULL:
      return true;
    case TSP_VAL_BOOL:
    case TSP_VAL_INT:
      return a.as.payload == b.as.payload;
    case TSP_VAL_FLOAT:
      return tsp_inline_double(a) == tsp_inline_double(b);
    default:
      return tsp_eq(a, b);
  }
}
TSP_INLINE TspValue tsp_lt_inline(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_INT && b.tag == TSP_VAL_INT) return tsp_bool((int64_t)a.as.payload < (int64_t)b.as.payload);
  if (a.tag == TSP_VAL_FLOAT && b.tag == TSP_VAL_FLOAT) return tsp_bool(tsp_inline_double(a) < tsp_inline_double(b));
  return tsp_lt(a, b);
}
TSP_INLINE TspValue tsp_le_inline(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_INT && b.tag == TSP_VAL_INT) return tsp_bool((int64_t)a.as.payload <= (int64_t)b.as.payload);
  if (a.tag == TSP_VAL_FLOAT && b.tag == TSP_VAL_FLOAT) return tsp_bool(tsp_inline_double(a) <= tsp_inline_double(b));
  return tsp_le(a, b);
}
TSP_INLINE TspValue tsp_gt_inline(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_INT && b.tag == TSP_VAL_INT) return tsp_bool((int64_t)a.as.payload > (int64_t)b.as.payload);
  if (a.tag == TSP_VAL_FLOAT && b.tag == TSP_VAL_FLOAT) return tsp_bool(tsp_inline_double(a) > tsp_inline_double(b));
  return tsp_gt(a, b);
}
TSP_INLINE TspValue tsp_ge_inline(TspValue a, TspValue b) {
  if (a.tag == TSP_VAL_INT && b.tag == TSP_VAL_INT) return tsp_bool((int64_t)a.as.payload >= (int64_t)b.as.payload);
  if (a.tag == TSP_VAL_FLOAT && b.tag == TSP_VAL_FLOAT) return tsp_bool(tsp_inline_double(a) >= tsp_inline_double(b));
  return tsp_ge(a, b);
}
TSP_INLINE bool tsp_truthy_inline(TspValue v) {
  switch (v.tag) {
    case TSP_VAL_UNDEFINED:
    case TSP_VAL_NULL:
      return false;
    case TSP_VAL_BOOL:
      return v.as.payload != 0;
    case TSP_VAL_INT:
      return (int64_t)v.as.payload != 0;
    case TSP_VAL_FLOAT: {
      double d = tsp_inline_double(v);
      return d != 0.0 && d == d;
    }
    default:
      return tsp_truthy(v);
  }
}

/* Native-value helpers used by Phase B1 scalar fast functions. */
TSP_INLINE int64_t tsp_fast_arg_int(TspValue v) {
  if (v.tag == TSP_VAL_INT) return (int64_t)v.as.payload;
  if (v.tag == TSP_VAL_FLOAT) {
    double d = tsp_inline_double(v);
    if (d == d && d != INFINITY && d != -INFINITY && trunc(d) == d &&
        d >= -9223372036854775808.0 && d <= 9223372036854775808.0) {
      if (d >= 9223372036854775808.0) return INT64_MAX;
      return (int64_t)d;
    }
  }
  tsp_trap("expected an Int value");
}
TSP_INLINE double tsp_fast_arg_float(TspValue v) {
  if (v.tag == TSP_VAL_FLOAT) return tsp_inline_double(v);
  if (v.tag == TSP_VAL_INT) return (double)(int64_t)v.as.payload;
  tsp_trap("expected a Float value");
}
TSP_INLINE bool tsp_fast_arg_bool(TspValue v) {
  return tsp_truthy_inline(v);
}
TSP_INLINE int64_t tsp_fast_iadd(int64_t a, int64_t b) {
  int64_t r;
#if defined(__clang__) || defined(__GNUC__)
  if (__builtin_add_overflow(a, b, &r)) tsp_trap("integer overflow in addition");
#else
  if ((b > 0 && a > INT64_MAX - b) || (b < 0 && a < INT64_MIN - b))
    tsp_trap("integer overflow in addition");
  r = a + b;
#endif
  return r;
}
TSP_INLINE int64_t tsp_fast_isub(int64_t a, int64_t b) {
  int64_t r;
#if defined(__clang__) || defined(__GNUC__)
  if (__builtin_sub_overflow(a, b, &r)) tsp_trap("integer overflow in subtraction");
#else
  if ((b < 0 && a > INT64_MAX + b) || (b > 0 && a < INT64_MIN + b))
    tsp_trap("integer overflow in subtraction");
  r = a - b;
#endif
  return r;
}
TSP_INLINE int64_t tsp_fast_imul(int64_t a, int64_t b) {
  int64_t r;
#if defined(__clang__) || defined(__GNUC__)
  if (__builtin_mul_overflow(a, b, &r)) tsp_trap("integer overflow in multiplication");
#else
  if (!tsp_inline_mul_overflow(a, b, &r)) tsp_trap("integer overflow in multiplication");
#endif
  return r;
}
TSP_INLINE int64_t tsp_fast_idiv(int64_t a, int64_t b) {
  if (b == 0) tsp_trap("division by zero");
  if (a == INT64_MIN && b == -1) tsp_trap("integer overflow in division");
  return a / b;
}
TSP_INLINE int64_t tsp_fast_irem(int64_t a, int64_t b) {
  if (b == 0) tsp_trap("division by zero");
  if (a == INT64_MIN && b == -1) return 0;
  return a % b;
}
TSP_INLINE int64_t tsp_fast_ipow_mul(int64_t a,
                                                                int64_t b) {
  int64_t r;
#if defined(__clang__) || defined(__GNUC__)
  if (__builtin_mul_overflow(a, b, &r))
    tsp_trap("integer overflow in exponentiation");
#else
  if (!tsp_inline_mul_overflow(a, b, &r))
    tsp_trap("integer overflow in exponentiation");
#endif
  return r;
}
TSP_INLINE int64_t tsp_fast_ipow(int64_t base, int64_t exponent) {
  int64_t result = 1;
  if (exponent < 0) tsp_trap("negative exponent in integer power");
  while (exponent > 0) {
    if ((exponent & 1) != 0)
      result = tsp_fast_ipow_mul(result, base);
    exponent >>= 1;
    if (exponent > 0) base = tsp_fast_ipow_mul(base, base);
  }
  return result;
}
TSP_INLINE int64_t tsp_fast_ineg(int64_t value) {
  if (value == INT64_MIN) tsp_trap("integer overflow in negation");
  return -value;
}
TSP_INLINE uint32_t tsp_fast_shift_count(int64_t count) {
  if (count < 0 || count >= 64) tsp_trap("shift count out of range");
  return (uint32_t)count;
}
TSP_INLINE int64_t tsp_fast_shl(int64_t value, int64_t count) {
  return (int64_t)((uint64_t)value << tsp_fast_shift_count(count));
}
TSP_INLINE int64_t tsp_fast_shr(int64_t value, int64_t count) {
  uint32_t shift = tsp_fast_shift_count(count);
  if (value >= 0) return value >> shift;
  return (int64_t)~((~(uint64_t)value) >> shift);
}
TSP_INLINE int64_t tsp_fast_ushr(int64_t value, int64_t count) {
  return (int64_t)((uint64_t)value >> tsp_fast_shift_count(count));
}
TSP_INLINE double tsp_fast_frem(double left, double right) {
  return fmod(left, right);
}
TSP_INLINE bool tsp_fast_is_odd_integer(double value) {
  double magnitude;
  if (!isfinite(value)) return false;
  magnitude = value < 0.0 ? -value : value;
  if (magnitude > 9007199254740992.0) return false;
  return (double)(int64_t)magnitude == magnitude && fmod(magnitude, 2.0) == 1.0;
}
TSP_INLINE double tsp_fast_fpow(double base, double exponent) {
  if (isnan(exponent)) return NAN;
  if (exponent == 0.0) return 1.0;
  if (isnan(base)) return NAN;
  if (fabs(base) == 1.0 && isinf(exponent)) return NAN;
  if (isinf(base)) {
    if (exponent > 0.0)
      return signbit(base) && tsp_fast_is_odd_integer(exponent) ? -INFINITY : INFINITY;
    return signbit(base) && tsp_fast_is_odd_integer(exponent) ? -0.0 : 0.0;
  }
  if (base == 0.0) {
    if (exponent > 0.0)
      return signbit(base) && tsp_fast_is_odd_integer(exponent) ? -0.0 : 0.0;
    return signbit(base) && tsp_fast_is_odd_integer(exponent) ? -INFINITY : INFINITY;
  }
  return pow(base, exponent);
}
_Static_assert(sizeof(TspValue)==16,"TspValue ABI");_Static_assert(_Alignof(TspValue)==8,"TspValue alignment");_Static_assert(sizeof(TspResult)==24,"TspResult ABI");_Static_assert(sizeof(TspRootFrame)==24,"Root ABI");
#endif
