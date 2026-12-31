//! On-demand C prelude fragments for the standalone translation unit.
//!
//! Pure scalar programs receive only [`SCALAR_PRELUDE`]; the allocation and
//! array fragments are appended when the program actually uses classes or
//! arrays, so the generated C and the optimized binary stay small.

use super::super::scalar::SCALAR_PRELUDE;

const ALLOC_PRELUDE: &str = r#"typedef struct TspSaAllocation {
  void *pointer;
  struct TspSaAllocation *next;
} TspSaAllocation;

static TspSaAllocation *tsp_sa_allocations = NULL;

TSP_SA_INLINE void tsp_sa_free_all(void) {
  TspSaAllocation *node = tsp_sa_allocations;
  while (node != NULL) {
    TspSaAllocation *next = node->next;
    free(node->pointer);
    free(node);
    node = next;
  }
  tsp_sa_allocations = NULL;
}

TSP_SA_INLINE void *tsp_sa_alloc(size_t size) {
  TspSaAllocation *node;
  void *pointer = malloc(size == 0 ? 1 : size);
  if (pointer == NULL) {
    fputs("Trap: out of memory\n", stderr);
    exit(1);
  }
  node = (TspSaAllocation *)malloc(sizeof(*node));
  if (node == NULL) {
    free(pointer);
    fputs("Trap: out of memory\n", stderr);
    exit(1);
  }
  node->pointer = pointer;
  node->next = tsp_sa_allocations;
  tsp_sa_allocations = node;
  return pointer;
}

TSP_SA_INLINE void *tsp_sa_realloc(void *old_pointer, size_t size) {
  TspSaAllocation *node;
  void *pointer;
  if (old_pointer == NULL) {
    return tsp_sa_alloc(size);
  }
  node = tsp_sa_allocations;
  while (node != NULL && node->pointer != old_pointer) {
    node = node->next;
  }
  if (node == NULL) {
    fputs("Trap: out of memory\n", stderr);
    exit(1);
  }
  pointer = realloc(node->pointer, size == 0 ? 1 : size);
  if (pointer == NULL) {
    fputs("Trap: out of memory\n", stderr);
    exit(1);
  }
  node->pointer = pointer;
  return pointer;
}

"#;

const ARRAY_PRELUDE: &str = r#"typedef struct {
  int64_t *data;
  size_t len;
  size_t cap;
} TspArrI64;

typedef struct {
  double *data;
  size_t len;
  size_t cap;
} TspArrF64;

typedef struct {
  bool *data;
  size_t len;
  size_t cap;
} TspArrBool;

TSP_SA_INLINE size_t tsp_sa_array_growth(size_t cap) {
  size_t next = cap == 0 ? 4 : cap;
  if (next > SIZE_MAX / 2) {
    tsp_sa_trap("array capacity overflow");
  }
  next *= 2;
  return next;
}

TSP_SA_INLINE void tsp_sa_array_bounds(size_t len, int64_t index) {
  if (index < 0 || (uint64_t)index >= (uint64_t)len) {
    tsp_sa_trap("array index out of bounds");
  }
}

TSP_SA_INLINE TspArrI64 *tsp_sa_arr_i64_new(size_t len) {
  TspArrI64 *array = (TspArrI64 *)tsp_sa_alloc(sizeof(*array));
  array->len = len;
  array->cap = len;
  array->data =
      len == 0 ? NULL : (int64_t *)tsp_sa_alloc(len * sizeof(int64_t));
  return array;
}

TSP_SA_INLINE int64_t tsp_sa_arr_i64_push(TspArrI64 *array, int64_t value) {
  if (array->len == array->cap) {
    size_t next = tsp_sa_array_growth(array->cap);
    int64_t *data =
        (int64_t *)tsp_sa_realloc(array->data, next * sizeof(int64_t));
    array->data = data;
    array->cap = next;
  }
  array->data[array->len++] = value;
  return (int64_t)array->len;
}

TSP_SA_INLINE int64_t tsp_sa_arr_i64_get(const TspArrI64 *array,
                                         int64_t index) {
  tsp_sa_array_bounds(array->len, index);
  return array->data[(size_t)index];
}

TSP_SA_INLINE void tsp_sa_arr_i64_set(TspArrI64 *array, int64_t index,
                                      int64_t value) {
  tsp_sa_array_bounds(array->len, index);
  array->data[(size_t)index] = value;
}

TSP_SA_INLINE int64_t tsp_sa_arr_i64_pop(TspArrI64 *array) {
  if (array->len == 0) {
    return 0;
  }
  return array->data[--array->len];
}

TSP_SA_INLINE TspArrF64 *tsp_sa_arr_f64_new(size_t len) {
  TspArrF64 *array = (TspArrF64 *)tsp_sa_alloc(sizeof(*array));
  array->len = len;
  array->cap = len;
  array->data = len == 0 ? NULL : (double *)tsp_sa_alloc(len * sizeof(double));
  return array;
}

TSP_SA_INLINE int64_t tsp_sa_arr_f64_push(TspArrF64 *array, double value) {
  if (array->len == array->cap) {
    size_t next = tsp_sa_array_growth(array->cap);
    double *data = (double *)tsp_sa_realloc(array->data, next * sizeof(double));
    array->data = data;
    array->cap = next;
  }
  array->data[array->len++] = value;
  return (int64_t)array->len;
}

TSP_SA_INLINE double tsp_sa_arr_f64_get(const TspArrF64 *array,
                                        int64_t index) {
  tsp_sa_array_bounds(array->len, index);
  return array->data[(size_t)index];
}

TSP_SA_INLINE void tsp_sa_arr_f64_set(TspArrF64 *array, int64_t index,
                                      double value) {
  tsp_sa_array_bounds(array->len, index);
  array->data[(size_t)index] = value;
}

TSP_SA_INLINE double tsp_sa_arr_f64_pop(TspArrF64 *array) {
  if (array->len == 0) {
    return 0.0;
  }
  return array->data[--array->len];
}

TSP_SA_INLINE TspArrBool *tsp_sa_arr_bool_new(size_t len) {
  TspArrBool *array = (TspArrBool *)tsp_sa_alloc(sizeof(*array));
  array->len = len;
  array->cap = len;
  array->data = len == 0 ? NULL : (bool *)tsp_sa_alloc(len * sizeof(bool));
  return array;
}

TSP_SA_INLINE int64_t tsp_sa_arr_bool_push(TspArrBool *array, bool value) {
  if (array->len == array->cap) {
    size_t next = tsp_sa_array_growth(array->cap);
    bool *data = (bool *)tsp_sa_realloc(array->data, next * sizeof(bool));
    array->data = data;
    array->cap = next;
  }
  array->data[array->len++] = value;
  return (int64_t)array->len;
}

TSP_SA_INLINE bool tsp_sa_arr_bool_get(const TspArrBool *array,
                                       int64_t index) {
  tsp_sa_array_bounds(array->len, index);
  return array->data[(size_t)index];
}

TSP_SA_INLINE void tsp_sa_arr_bool_set(TspArrBool *array, int64_t index,
                                       bool value) {
  tsp_sa_array_bounds(array->len, index);
  array->data[(size_t)index] = value;
}

TSP_SA_INLINE bool tsp_sa_arr_bool_pop(TspArrBool *array) {
  if (array->len == 0) {
    return false;
  }
  return array->data[--array->len];
}

"#;

/// Assembles the prelude fragments the emitted program needs.
pub(crate) fn prelude(uses_alloc: bool, uses_arrays: bool) -> String {
    let mut source = String::from(SCALAR_PRELUDE);
    if uses_alloc {
        source.push_str(ALLOC_PRELUDE);
    }
    if uses_arrays {
        source.push_str(ARRAY_PRELUDE);
    }
    source
}
