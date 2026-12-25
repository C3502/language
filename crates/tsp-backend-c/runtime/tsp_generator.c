/*
 * Explicit state-machine generator object used by native code generation.
 *
 * Each generator owns a heap-allocated array of persistent value slots
 * (locals, captures, and temporaries) scanned by the garbage collector.
 * Resumption and disposal never use stack switching or non-standard C
 * extensions, and both keep the generator rooted while its step function runs.
 */

#include "tsp_runtime.h"

TspValue tsp_generator_new(TspGeneratorStep step_fn, uint32_t slot_count,
                           TspValue self) {
  TspValue roots[1] = {self};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 1);

  TspGenerator *generator = (TspGenerator *)tsp_alloc(sizeof(TspGenerator));
  generator->header.kind = TSP_OBJ_GENERATOR;
  generator->header.type_id = 0;
  generator->step_fn = step_fn;
  generator->state = 0;
  generator->status = TSP_GENERATOR_CREATED;
  generator->slot_count = slot_count;
  generator->slots = NULL;
  if (slot_count > 0) {
    generator->slots = (TspValue *)malloc(sizeof(TspValue) * slot_count);
    if (generator->slots == NULL) {
      tsp_trap("out of memory");
    }
    tsp_gc_account_bytes(sizeof(TspValue) * (size_t)slot_count);
    for (uint32_t index = 0; index < slot_count; index++) {
      generator->slots[index] = tsp_undefined();
    }
  }
  generator->self = roots[0];
  generator->sub_iter = tsp_undefined();
  generator->return_value = tsp_undefined();
  generator->ctrl = 0;
  generator->ctrl_loop = 0;
  generator->dispose_requested = false;

  tsp_gc_pop_roots(&frame);
  return tsp_obj(&generator->header);
}

TspValue tsp_generator_next(TspValue value) {
  if (!tsp_is_obj_kind(value, TSP_OBJ_GENERATOR)) {
    tsp_trap("expected a generator");
  }
  TspGenerator *generator = (TspGenerator *)value.as.obj;
  if (generator->status == TSP_GENERATOR_RUNNING) {
    tsp_trap("generator is already running");
  }
  if (generator->status == TSP_GENERATOR_COMPLETED ||
      generator->status == TSP_GENERATOR_DISPOSED) {
    TspValue payload[1] = {tsp_undefined()};
    return tsp_enum_new(&tsp_iterator_result_meta, 1u, 1u, payload);
  }
  if (tsp_error_pending()) {
    generator->status = TSP_GENERATOR_COMPLETED;
    return tsp_undefined();
  }

  TspValue roots[2] = {value, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);

  generator->status = TSP_GENERATOR_RUNNING;
  bool done = false;
  roots[1] = generator->step_fn(generator, &done);
  if (tsp_error_pending()) {
    generator->status = TSP_GENERATOR_COMPLETED;
    tsp_gc_pop_roots(&frame);
    return tsp_undefined();
  }
  generator->status = done ? TSP_GENERATOR_COMPLETED : TSP_GENERATOR_SUSPENDED;
  if (done) {
    generator->return_value = roots[1];
    TspValue payload[1] = {roots[1]};
    TspValue result = tsp_enum_new(&tsp_iterator_result_meta, 1u, 1u, payload);
    tsp_gc_pop_roots(&frame);
    return result;
  }
  TspValue payload[1] = {roots[1]};
  TspValue result = tsp_enum_new(&tsp_iterator_result_meta, 0u, 1u, payload);
  tsp_gc_pop_roots(&frame);
  return result;
}

TspValue tsp_generator_iterator(TspValue generator) {
  if (!tsp_is_obj_kind(generator, TSP_OBJ_GENERATOR)) {
    tsp_trap("expected a generator");
  }
  return generator;
}

TspValue tsp_generator_dispose(TspValue value) {
  if (!tsp_is_obj_kind(value, TSP_OBJ_GENERATOR)) {
    return tsp_undefined();
  }
  TspGenerator *generator = (TspGenerator *)value.as.obj;
  if (generator->status == TSP_GENERATOR_RUNNING) {
    tsp_trap("cannot dispose a running generator");
  }
  if (tsp_error_pending()) {
    generator->status = TSP_GENERATOR_DISPOSED;
    return tsp_undefined();
  }
  if (generator->status == TSP_GENERATOR_CREATED) {
    generator->status = TSP_GENERATOR_DISPOSED;
    return tsp_undefined();
  }
  if (generator->status == TSP_GENERATOR_SUSPENDED) {
    TspValue roots[1] = {value};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 1);

    generator->dispose_requested = true;
    generator->status = TSP_GENERATOR_RUNNING;
    bool done = false;
    (void)generator->step_fn(generator, &done);
    generator->status = TSP_GENERATOR_DISPOSED;

    tsp_gc_pop_roots(&frame);
    if (tsp_error_pending()) {
      return tsp_undefined();
    }
  }
  return tsp_undefined();
}
