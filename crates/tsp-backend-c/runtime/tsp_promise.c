/*
 * Cooperative single-thread Promise implementation.
 *
 * Promises settle synchronously, while reactions and combinators are queued
 * as microtasks.  The generated main function drains the queue and reports
 * unhandled rejections with a non-zero exit code.
 */

#include "tsp_runtime.h"

static const char *const tsp_promise_settled_variants[] = {"Fulfilled", "Rejected"};
const TspEnumMeta tsp_std_promise_settled_result_meta = {
    .name = "SettledResult",
    .type_id = 0xFFFFFF80u,
    .variant_names = tsp_promise_settled_variants,
    .variant_count = 2u,
};
static const char *const tsp_settle_mode_variants[] = {"FailFast", "AllSettled"};
const TspEnumMeta tsp_std_settle_mode_meta = {
    .name = "SettleMode",
    .type_id = 0xFFFFFF70u,
    .variant_names = tsp_settle_mode_variants,
    .variant_count = 2u,
};

static bool tsp_prom_ready = false;
static TspValue tsp_prom_pending_root;
static TspValue tsp_prom_unhandled_root;
static TspValue tsp_prom_microtask_root;
static TspPromiseReaction *tsp_prom_microtask_head = NULL;
static TspPromiseReaction *tsp_prom_microtask_tail = NULL;

static TspValue tsp_prom_obj(TspHeader *header) { return tsp_obj(header); }

static bool tsp_prom_report_pending_rejections(void);

static void tsp_promise_init(void) {
  if (tsp_prom_ready) {
    return;
  }
  tsp_prom_ready = true;
  tsp_prom_pending_root = tsp_undefined();
  tsp_prom_unhandled_root = tsp_undefined();
  tsp_prom_microtask_root = tsp_undefined();
  tsp_gc_add_root(&tsp_prom_pending_root, 1);
  tsp_gc_add_root(&tsp_prom_unhandled_root, 1);
  tsp_gc_add_root(&tsp_prom_microtask_root, 1);
  tsp_enable_promise_jobs(tsp_drain_microtasks, tsp_prom_report_pending_rejections);
}

static TspPromise *tsp_prom_pending_head(void) {
  if (tsp_prom_pending_root.tag != TSP_VAL_OBJ) {
    return NULL;
  }
  return (TspPromise *)tsp_prom_pending_root.as.obj;
}

static TspPromise *tsp_prom_unhandled_head(void) {
  if (tsp_prom_unhandled_root.tag != TSP_VAL_OBJ) {
    return NULL;
  }
  return (TspPromise *)tsp_prom_unhandled_root.as.obj;
}

static void tsp_prom_register_pending(TspPromise *promise) {
  promise->pending_next = tsp_prom_pending_head();
  tsp_prom_pending_root = tsp_prom_obj(&promise->header);
}

static void tsp_prom_remove_pending(TspPromise *promise) {
  TspPromise *previous = NULL;
  TspPromise *current = tsp_prom_pending_head();
  while (current != NULL) {
    if (current == promise) {
      if (previous == NULL) {
        if (current->pending_next == NULL) {
          tsp_prom_pending_root = tsp_undefined();
        } else {
          tsp_prom_pending_root = tsp_prom_obj(&current->pending_next->header);
        }
      } else {
        previous->pending_next = current->pending_next;
      }
      promise->pending_next = NULL;
      return;
    }
    previous = current;
    current = current->pending_next;
  }
}

static void tsp_prom_register_unhandled(TspPromise *promise) {
  promise->unhandled_prev = NULL;
  promise->unhandled_next = tsp_prom_unhandled_head();
  if (promise->unhandled_next != NULL) {
    promise->unhandled_next->unhandled_prev = promise;
  }
  promise->in_unhandled = true;
  tsp_prom_unhandled_root = tsp_prom_obj(&promise->header);
}

static void tsp_prom_unlink_unhandled(TspPromise *promise) {
  TspPromise *previous = promise->unhandled_prev;
  TspPromise *next = promise->unhandled_next;
  if (previous != NULL) {
    previous->unhandled_next = next;
  } else if (next != NULL) {
    tsp_prom_unhandled_root = tsp_prom_obj(&next->header);
  } else {
    tsp_prom_unhandled_root = tsp_undefined();
  }
  if (next != NULL) {
    next->unhandled_prev = previous;
  }
  promise->unhandled_prev = NULL;
  promise->unhandled_next = NULL;
  promise->in_unhandled = false;
}

static TspValue tsp_call_promise_method(TspValue receiver, const char *method,
                                        uint32_t argc, TspValue *args);

static TspValue tsp_prom_new_pending(void) {
  tsp_promise_init();
  tsp_install_promise_method(tsp_call_promise_method);
  TspPromise *promise = (TspPromise *)tsp_alloc(sizeof(TspPromise));
  promise->header.kind = TSP_OBJ_PROMISE;
  promise->header.type_id = 0;
  promise->state = TSP_PROMISE_PENDING;
  promise->handled = false;
  promise->reported = false;
  promise->value = tsp_undefined();
  promise->reactions_head = NULL;
  promise->reactions_tail = NULL;
  promise->all_values = NULL;
  promise->all_count = 0;
  promise->all_remaining = 0;
  promise->pending_next = NULL;
  promise->unhandled_prev = NULL;
  promise->unhandled_next = NULL;
  promise->in_unhandled = false;
  tsp_prom_register_pending(promise);
  return tsp_prom_obj(&promise->header);
}

static TspValue tsp_prom_reaction_new(TspReactionKind kind) {
  TspPromiseReaction *reaction =
      (TspPromiseReaction *)tsp_alloc(sizeof(TspPromiseReaction));
  reaction->header.kind = TSP_OBJ_REACTION;
  reaction->header.type_id = 0;
  reaction->kind = kind;
  reaction->child = NULL;
  reaction->aggregate = NULL;
  reaction->index = 0;
  reaction->on_fulfilled = tsp_undefined();
  reaction->on_rejected = tsp_undefined();
  reaction->callback = tsp_undefined();
  reaction->source_value = tsp_undefined();
  reaction->source_rejected = false;
  reaction->original_value = tsp_undefined();
  reaction->original_rejected = false;
  reaction->await_done = false;
  reaction->next = NULL;
  return tsp_prom_obj(&reaction->header);
}

static void tsp_prom_enqueue(TspPromiseReaction *reaction) {
  reaction->next = NULL;
  if (tsp_prom_microtask_tail == NULL) {
    tsp_prom_microtask_head = reaction;
    tsp_prom_microtask_tail = reaction;
    tsp_prom_microtask_root = tsp_prom_obj(&reaction->header);
  } else {
    tsp_prom_microtask_tail->next = reaction;
    tsp_prom_microtask_tail = reaction;
  }
}

static void tsp_prom_schedule_reaction(TspPromise *promise,
                                       TspPromiseReaction *reaction) {
  reaction->source_value = promise->value;
  reaction->source_rejected = promise->state == TSP_PROMISE_REJECTED;
  reaction->next = NULL;
  tsp_prom_enqueue(reaction);
}

static void tsp_prom_append_pending_reaction(TspPromise *promise,
                                             TspPromiseReaction *reaction) {
  reaction->next = NULL;
  if (promise->reactions_tail == NULL) {
    promise->reactions_head = reaction;
    promise->reactions_tail = reaction;
  } else {
    promise->reactions_tail->next = reaction;
    promise->reactions_tail = reaction;
  }
}

static void tsp_prom_attach(TspValue source_value, TspValue reaction_value) {
  TspPromise *source = (TspPromise *)source_value.as.obj;
  TspPromiseReaction *reaction = (TspPromiseReaction *)reaction_value.as.obj;
  source->handled = true;
  if (source->in_unhandled) {
    tsp_prom_unlink_unhandled(source);
  }
  if (source->state == TSP_PROMISE_PENDING) {
    tsp_prom_append_pending_reaction(source, reaction);
  } else {
    tsp_prom_schedule_reaction(source, reaction);
  }
}

static void tsp_prom_settle(TspPromise *promise, TspPromiseState state,
                            TspValue value) {
  if (promise->state != TSP_PROMISE_PENDING) {
    return;
  }
  promise->state = state;
  promise->value = value;
  tsp_prom_remove_pending(promise);
  if (state == TSP_PROMISE_REJECTED && !promise->handled &&
      !promise->in_unhandled) {
    tsp_prom_register_unhandled(promise);
  }
  TspPromiseReaction *reaction = promise->reactions_head;
  promise->reactions_head = NULL;
  promise->reactions_tail = NULL;
  while (reaction != NULL) {
    TspPromiseReaction *next = reaction->next;
    tsp_prom_schedule_reaction(promise, reaction);
    reaction = next;
  }
}

static bool tsp_prom_is_callable(TspValue value) {
  return tsp_is_obj_kind(value, TSP_OBJ_CLOSURE) ||
         tsp_is_obj_kind(value, TSP_OBJ_BOUND_METHOD) ||
         tsp_is_obj_kind(value, TSP_OBJ_BUILTIN);
}

static void tsp_prom_adopt(TspPromise *child, TspValue value) {
  if (child->state != TSP_PROMISE_PENDING) {
    return;
  }
  if (!tsp_is_obj_kind(value, TSP_OBJ_PROMISE)) {
    tsp_prom_settle(child, TSP_PROMISE_FULFILLED, value);
    return;
  }
  TspPromise *source = (TspPromise *)value.as.obj;
  if (source == child) {
    TspValue error = tsp_str_from_cstr("TypeError: Chaining cycle detected");
    tsp_prom_settle(child, TSP_PROMISE_REJECTED, error);
    return;
  }
  TspValue roots[2] = {value, tsp_prom_obj(&child->header)};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  TspValue reaction_value = tsp_prom_reaction_new(TSP_REACTION_ADOPT);
  TspPromiseReaction *reaction = (TspPromiseReaction *)reaction_value.as.obj;
  reaction->child = child;
  tsp_prom_attach(roots[0], reaction_value);
  tsp_gc_pop_roots(&frame);
}

TspValue tsp_promise_pending(void) {
  return tsp_prom_new_pending();
}

void tsp_promise_fulfill(TspValue promise, TspValue value) {
  if (!tsp_is_obj_kind(promise, TSP_OBJ_PROMISE)) return;
  tsp_prom_settle((TspPromise *)promise.as.obj, TSP_PROMISE_FULFILLED, value);
}

void tsp_promise_reject_with(TspValue promise, TspValue reason) {
  if (!tsp_is_obj_kind(promise, TSP_OBJ_PROMISE)) return;
  tsp_prom_settle((TspPromise *)promise.as.obj, TSP_PROMISE_REJECTED, reason);
}

TspValue tsp_promise_resolved(TspValue value) {
  if (tsp_is_obj_kind(value, TSP_OBJ_PROMISE)) {
    return value;
  }
  TspValue roots[2] = {value, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  roots[1] = tsp_prom_new_pending();
  tsp_prom_settle((TspPromise *)roots[1].as.obj, TSP_PROMISE_FULFILLED,
                  roots[0]);
  tsp_gc_pop_roots(&frame);
  return roots[1];
}

TspValue tsp_promise_rejected(TspValue reason) {
  TspValue roots[2] = {reason, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  roots[1] = tsp_prom_new_pending();
  tsp_prom_settle((TspPromise *)roots[1].as.obj, TSP_PROMISE_REJECTED,
                  roots[0]);
  tsp_gc_pop_roots(&frame);
  return roots[1];
}

static TspValue tsp_prom_then(TspValue promise_value, uint32_t argc,
                              TspValue *args) {
  TspValue on_fulfilled = argc > 0 ? args[0] : tsp_undefined();
  TspValue on_rejected = argc > 1 ? args[1] : tsp_undefined();
  TspValue roots[4] = {promise_value, on_fulfilled, on_rejected,
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  roots[3] = tsp_prom_new_pending();
  TspValue reaction_value = tsp_prom_reaction_new(TSP_REACTION_THEN);
  TspPromiseReaction *reaction = (TspPromiseReaction *)reaction_value.as.obj;
  reaction->child = (TspPromise *)roots[3].as.obj;
  reaction->on_fulfilled = roots[1];
  reaction->on_rejected = roots[2];
  tsp_prom_attach(roots[0], reaction_value);
  tsp_gc_pop_roots(&frame);
  return roots[3];
}

static TspValue tsp_prom_finally(TspValue promise_value, uint32_t argc,
                                 TspValue *args) {
  TspValue callback = argc > 0 ? args[0] : tsp_undefined();
  TspValue roots[4] = {promise_value, callback, tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  roots[2] = tsp_prom_new_pending();
  TspValue reaction_value = tsp_prom_reaction_new(TSP_REACTION_FINALLY);
  TspPromiseReaction *reaction = (TspPromiseReaction *)reaction_value.as.obj;
  reaction->child = (TspPromise *)roots[2].as.obj;
  reaction->callback = roots[1];
  tsp_prom_attach(roots[0], reaction_value);
  tsp_gc_pop_roots(&frame);
  return roots[2];
}

static void tsp_prom_run_finally(TspPromiseReaction *reaction) {
  TspValue roots[4] = {tsp_prom_obj(&reaction->header), tsp_undefined(),
                       tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  TspPromise *child = reaction->child;
  if (!tsp_prom_is_callable(reaction->callback)) {
    tsp_prom_settle(child,
                    reaction->source_rejected ? TSP_PROMISE_REJECTED
                                              : TSP_PROMISE_FULFILLED,
                    reaction->source_value);
    tsp_gc_pop_roots(&frame);
    return;
  }
  roots[1] = tsp_call_value(reaction->callback, 0u, NULL);
  if (tsp_error_pending()) {
    TspResult taken = tsp_try_take();
    roots[2] = taken.value;
    tsp_prom_settle(child, TSP_PROMISE_REJECTED, roots[2]);
    tsp_gc_pop_roots(&frame);
    return;
  }
  if (tsp_is_obj_kind(roots[1], TSP_OBJ_PROMISE)) {
    TspValue forward_value =
        tsp_prom_reaction_new(TSP_REACTION_FINALLY_FORWARD);
    TspPromiseReaction *forward =
        (TspPromiseReaction *)forward_value.as.obj;
    forward->child = child;
    forward->original_value = reaction->source_value;
    forward->original_rejected = reaction->source_rejected;
    tsp_prom_attach(roots[1], forward_value);
  } else {
    tsp_prom_settle(child,
                    reaction->source_rejected ? TSP_PROMISE_REJECTED
                                              : TSP_PROMISE_FULFILLED,
                    reaction->source_value);
  }
  tsp_gc_pop_roots(&frame);
}

static void tsp_prom_run_all(TspPromiseReaction *reaction) {
  TspPromise *aggregate = reaction->aggregate;
  if (aggregate->state != TSP_PROMISE_PENDING) {
    return;
  }
  if (reaction->source_rejected) {
    tsp_prom_settle(aggregate, TSP_PROMISE_REJECTED,
                    reaction->source_value);
    return;
  }
  if (reaction->index >= aggregate->all_count) {
    return;
  }
  aggregate->all_values[reaction->index] = reaction->source_value;
  if (aggregate->all_remaining > 0) {
    aggregate->all_remaining--;
  }
  if (aggregate->all_remaining != 0) {
    return;
  }
  TspValue roots[2] = {tsp_prom_obj(&aggregate->header), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  roots[1] = tsp_array_new(aggregate->all_count, aggregate->all_values);
  tsp_prom_settle(aggregate, TSP_PROMISE_FULFILLED, roots[1]);
  tsp_gc_pop_roots(&frame);
}

static void tsp_prom_run_settled(TspPromiseReaction *reaction) {
  TspPromise *aggregate = reaction->aggregate;
  if (aggregate->state != TSP_PROMISE_PENDING || reaction->index >= aggregate->all_count) return;
  TspValue payload[1] = {reaction->source_value};
  TspValue outcome = tsp_enum_new(&tsp_std_promise_settled_result_meta,
      reaction->source_rejected ? 1u : 0u, 1u, payload);
  aggregate->all_values[reaction->index] = outcome;
  if (aggregate->all_remaining > 0) aggregate->all_remaining--;
  if (aggregate->all_remaining == 0) {
    TspValue roots[2] = {tsp_prom_obj(&aggregate->header), tsp_undefined()};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 2);
    roots[1] = tsp_array_new(aggregate->all_count, aggregate->all_values);
    tsp_prom_settle(aggregate, TSP_PROMISE_FULFILLED, roots[1]);
    tsp_gc_pop_roots(&frame);
  }
}

static void tsp_prom_run_any(TspPromiseReaction *reaction) {
  TspPromise *aggregate = reaction->aggregate;
  if (aggregate->state != TSP_PROMISE_PENDING) return;
  if (!reaction->source_rejected) {
    TspValue roots[2] = {tsp_prom_obj(&aggregate->header), reaction->source_value};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 2);
    tsp_prom_settle(aggregate, TSP_PROMISE_FULFILLED, roots[1]);
    tsp_gc_pop_roots(&frame);
    return;
  }
  if (reaction->index < aggregate->all_count && aggregate->all_values != NULL) {
    aggregate->all_values[reaction->index] = reaction->source_value;
  }
  if (aggregate->all_remaining > 0) aggregate->all_remaining--;
  if (aggregate->all_remaining == 0) {
    TspValue roots[3] = {tsp_prom_obj(&aggregate->header), tsp_undefined(),
                         tsp_undefined()};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 3);
    roots[1] = tsp_std_error_new("AggregateError", "All promises were rejected");
    roots[2] = tsp_array_new(aggregate->all_count, aggregate->all_values);
    ((TspError *)roots[1].as.obj)->errors = roots[2];
    tsp_prom_settle(aggregate, TSP_PROMISE_REJECTED, roots[1]);
    tsp_gc_pop_roots(&frame);
  }
}

static void tsp_prom_run_race(TspPromiseReaction *reaction) {
  TspPromise *aggregate = reaction->aggregate;
  if (aggregate->state != TSP_PROMISE_PENDING) return;
  TspValue roots[2] = {tsp_prom_obj(&aggregate->header), reaction->source_value};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  tsp_prom_settle(aggregate,
      reaction->source_rejected ? TSP_PROMISE_REJECTED : TSP_PROMISE_FULFILLED,
      roots[1]);
  tsp_gc_pop_roots(&frame);
}

static void tsp_prom_run_reaction(TspValue reaction_value) {
  TspPromiseReaction *reaction = (TspPromiseReaction *)reaction_value.as.obj;
  if (reaction->kind == TSP_REACTION_AWAIT) {
    reaction->await_done = true;
    return;
  }
  if (reaction->kind == TSP_REACTION_ALL) {
    tsp_prom_run_all(reaction);
    return;
  }
  if (reaction->kind == TSP_REACTION_ALL_SETTLED) {
    tsp_prom_run_settled(reaction);
    return;
  }
  if (reaction->kind == TSP_REACTION_ANY) {
    tsp_prom_run_any(reaction);
    return;
  }
  if (reaction->kind == TSP_REACTION_RACE) {
    tsp_prom_run_race(reaction);
    return;
  }
  if (reaction->kind == TSP_REACTION_FINALLY) {
    tsp_prom_run_finally(reaction);
    return;
  }
  TspValue roots[2] = {reaction_value, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  TspPromise *child = reaction->child;
  if (reaction->kind == TSP_REACTION_ADOPT ||
      reaction->kind == TSP_REACTION_FINALLY_FORWARD) {
    if (reaction->kind == TSP_REACTION_ADOPT) {
      if (reaction->source_rejected) {
        tsp_prom_settle(child, TSP_PROMISE_REJECTED,
                        reaction->source_value);
      } else {
        tsp_prom_adopt(child, reaction->source_value);
      }
    } else if (reaction->source_rejected) {
      tsp_prom_settle(child, TSP_PROMISE_REJECTED, reaction->source_value);
    } else {
      tsp_prom_settle(child,
                      reaction->original_rejected ? TSP_PROMISE_REJECTED
                                                  : TSP_PROMISE_FULFILLED,
                      reaction->original_value);
    }
    tsp_gc_pop_roots(&frame);
    return;
  }
  TspValue handler = reaction->source_rejected ? reaction->on_rejected
                                               : reaction->on_fulfilled;
  if (!tsp_prom_is_callable(handler)) {
    tsp_prom_settle(child,
                    reaction->source_rejected ? TSP_PROMISE_REJECTED
                                              : TSP_PROMISE_FULFILLED,
                    reaction->source_value);
    tsp_gc_pop_roots(&frame);
    return;
  }
  TspValue call_args[1] = {reaction->source_value};
  roots[1] = tsp_call_value(handler, 1u, call_args);
  if (tsp_error_pending()) {
    TspResult taken = tsp_try_take();
    roots[1] = taken.value;
    tsp_prom_settle(child, TSP_PROMISE_REJECTED, roots[1]);
  } else {
    tsp_prom_adopt(child, roots[1]);
  }
  tsp_gc_pop_roots(&frame);
}

static bool tsp_prom_step_microtask(void) {
  TspPromiseReaction *reaction = tsp_prom_microtask_head;
  if (reaction == NULL) {
    return false;
  }
  tsp_prom_microtask_head = reaction->next;
  if (tsp_prom_microtask_head == NULL) {
    tsp_prom_microtask_tail = NULL;
    tsp_prom_microtask_root = tsp_undefined();
  } else {
    tsp_prom_microtask_root = tsp_prom_obj(&tsp_prom_microtask_head->header);
  }
  reaction->next = NULL;
  TspValue reaction_value = tsp_prom_obj(&reaction->header);
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, &reaction_value, 1);
  tsp_prom_run_reaction(reaction_value);
  tsp_gc_pop_roots(&frame);
  return true;
}

void tsp_drain_microtasks(void) {
  tsp_promise_init();
  while (tsp_prom_step_microtask()) {
  }
}

TspValue tsp_await(TspValue value) {
  tsp_promise_init();
  TspValue roots[3] = {value, tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 3);
  /* Awaiting a non-promise still yields to the microtask queue: wrap the
   * value in a fulfilled promise so the resumption marker below is queued
   * exactly like a real reaction job. */
  roots[0] = tsp_promise_resolved(roots[0]);
  TspPromise *promise = (TspPromise *)roots[0].as.obj;
  roots[1] = tsp_prom_reaction_new(TSP_REACTION_AWAIT);
  TspPromiseReaction *marker = (TspPromiseReaction *)roots[1].as.obj;
  /* Attaching queues the marker at the tail of the microtask list right now
   * when the promise is already settled, or when it settles later.  This
   * mirrors `await`'s PerformPromiseThen and preserves FIFO job ordering. */
  tsp_prom_attach(roots[0], roots[1]);
  while (!marker->await_done) {
    if (!tsp_prom_step_microtask() && !tsp_step_timer_jobs()) {
      tsp_gc_pop_roots(&frame);
      tsp_trap("await on an unresolved Promise");
    }
  }
  bool rejected = promise->state == TSP_PROMISE_REJECTED;
  TspValue result = promise->value;
  tsp_gc_pop_roots(&frame);
  if (rejected) {
    tsp_raise(result);
    return tsp_undefined();
  }
  return result;
}

TspValue tsp_async_return(TspValue value) {
  if (tsp_error_pending()) {
    TspResult taken = tsp_try_take();
    return tsp_promise_rejected(taken.value);
  }
  TspValue roots[2] = {value, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  roots[1] = tsp_prom_new_pending();
  tsp_prom_adopt((TspPromise *)roots[1].as.obj, roots[0]);
  tsp_gc_pop_roots(&frame);
  return roots[1];
}

/*
 * Promise combinators must turn a non-iterable argument into a rejected
 * promise, not let the generic conversion helper trap before the combinator
 * gets a chance to settle its result.  Objects are iterable when they expose
 * the runtime's `iterator()` protocol; all other object kinds handled by
 * `tsp_iterable_to_array` are intrinsically iterable.
 */
static TspValue tsp_prom_iterable_to_array(TspValue value) {
  bool valid = tsp_is_obj_kind(value, TSP_OBJ_ARRAY) ||
               tsp_is_obj_kind(value, TSP_OBJ_TUPLE) ||
               tsp_is_obj_kind(value, TSP_OBJ_STRING) ||
               tsp_is_obj_kind(value, TSP_OBJ_MAP) ||
               tsp_is_obj_kind(value, TSP_OBJ_SET) ||
               tsp_is_obj_kind(value, TSP_OBJ_ITERATOR) ||
               tsp_is_obj_kind(value, TSP_OBJ_GENERATOR);
  if (tsp_is_obj_kind(value, TSP_OBJ_OBJECT)) {
    TspValue iterator = tsp_member_get(value, "iterator");
    if (tsp_error_pending()) {
      return tsp_undefined();
    }
    valid = tsp_prom_is_callable(iterator);
  }
  if (!valid) {
    tsp_raise(tsp_std_error_new("TypeError", "value is not iterable"));
    return tsp_undefined();
  }
  return tsp_iterable_to_array(value);
}

static TspValue tsp_prom_all(uint32_t argc, TspValue *args) {
  TspValue iterable = argc > 0 ? args[0] : tsp_undefined();
  bool settled = false;
  if (argc > 1) {
    if (args[1].tag == TSP_VAL_INT) {
      settled = args[1].as.i == 1;
    } else if (tsp_is_obj_kind(args[1], TSP_OBJ_ENUM)) {
      settled = ((TspEnum *)args[1].as.obj)->variant == 1u;
    }
  }
  TspValue roots[4] = {iterable, tsp_undefined(), tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  roots[1] = tsp_prom_iterable_to_array(iterable);
  if (tsp_error_pending()) {
    TspResult taken = tsp_try_take();
    roots[1] = taken.value;
    roots[2] = tsp_prom_new_pending();
    tsp_prom_settle((TspPromise *)roots[2].as.obj, TSP_PROMISE_REJECTED,
                    roots[1]);
    tsp_gc_pop_roots(&frame);
    return roots[2];
  }
  if (!tsp_is_obj_kind(roots[1], TSP_OBJ_ARRAY) ||
      roots[1].as.obj == NULL) {
    roots[2] = tsp_prom_new_pending();
    roots[3] = tsp_std_error_new("TypeError", "value is not iterable");
    tsp_prom_settle((TspPromise *)roots[2].as.obj, TSP_PROMISE_REJECTED,
                    roots[3]);
    tsp_gc_pop_roots(&frame);
    return roots[2];
  }
  TspArray *items = (TspArray *)roots[1].as.obj;
  roots[2] = tsp_prom_new_pending();
  TspPromise *aggregate = (TspPromise *)roots[2].as.obj;
  aggregate->all_count = items->length;
  aggregate->all_remaining = items->length;
  if (items->length > 0) {
    aggregate->all_values =
        (TspValue *)tsp_buf_alloc_ptrs(
            tsp_size_mul(sizeof(TspValue), (size_t)items->length));
    if (aggregate->all_values == NULL) {
      tsp_trap("out of memory");
    }
    for (uint32_t i = 0; i < items->length; i++) {
      aggregate->all_values[i] = tsp_undefined();
    }
  }
  for (uint32_t i = 0; i < items->length; i++) {
    roots[3] = items->items[i];
    roots[3] = tsp_promise_resolved(roots[3]);
    TspValue reaction_value = tsp_prom_reaction_new(
        settled ? TSP_REACTION_ALL_SETTLED : TSP_REACTION_ALL);
    TspPromiseReaction *reaction =
        (TspPromiseReaction *)reaction_value.as.obj;
    reaction->aggregate = aggregate;
    reaction->index = i;
    tsp_prom_attach(roots[3], reaction_value);
  }
  if (items->length == 0) {
    roots[3] = tsp_array_new(0u, NULL);
    tsp_prom_settle(aggregate, TSP_PROMISE_FULFILLED, roots[3]);
  }
  tsp_gc_pop_roots(&frame);
  return roots[2];
}

static TspValue tsp_prom_race(uint32_t argc, TspValue *args) {
  TspValue iterable = argc > 0 ? args[0] : tsp_undefined();
  TspValue roots[4] = {iterable, tsp_undefined(), tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  roots[1] = tsp_prom_iterable_to_array(iterable);
  if (tsp_error_pending()) {
    TspResult taken = tsp_try_take();
    roots[1] = taken.value;
    roots[2] = tsp_prom_new_pending();
    tsp_prom_settle((TspPromise *)roots[2].as.obj, TSP_PROMISE_REJECTED,
                    roots[1]);
    tsp_gc_pop_roots(&frame);
    return roots[2];
  }
  if (!tsp_is_obj_kind(roots[1], TSP_OBJ_ARRAY) ||
      roots[1].as.obj == NULL) {
    roots[2] = tsp_prom_new_pending();
    roots[3] = tsp_std_error_new("TypeError", "value is not iterable");
    tsp_prom_settle((TspPromise *)roots[2].as.obj, TSP_PROMISE_REJECTED,
                    roots[3]);
    tsp_gc_pop_roots(&frame);
    return roots[2];
  }
  TspArray *items = (TspArray *)roots[1].as.obj;
  roots[2] = tsp_prom_new_pending();
  TspPromise *aggregate = (TspPromise *)roots[2].as.obj;
  aggregate->all_count = items->length;
  for (uint32_t i = 0; i < items->length; i++) {
    roots[3] = items->items[i];
    roots[3] = tsp_promise_resolved(roots[3]);
    TspValue reaction_value = tsp_prom_reaction_new(TSP_REACTION_RACE);
    TspPromiseReaction *reaction =
        (TspPromiseReaction *)reaction_value.as.obj;
    reaction->aggregate = aggregate;
    tsp_prom_attach(roots[3], reaction_value);
  }
  tsp_gc_pop_roots(&frame);
  return roots[2];
}

static TspValue tsp_prom_any(uint32_t argc, TspValue *args) {
  TspValue iterable = argc > 0 ? args[0] : tsp_undefined();
  TspValue roots[4] = {iterable, tsp_undefined(), tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  roots[1] = tsp_prom_iterable_to_array(iterable);
  if (tsp_error_pending()) {
    TspResult taken = tsp_try_take();
    roots[1] = taken.value;
    roots[2] = tsp_prom_new_pending();
    tsp_prom_settle((TspPromise *)roots[2].as.obj, TSP_PROMISE_REJECTED,
                    roots[1]);
    tsp_gc_pop_roots(&frame);
    return roots[2];
  }
  if (!tsp_is_obj_kind(roots[1], TSP_OBJ_ARRAY) ||
      roots[1].as.obj == NULL) {
    roots[2] = tsp_prom_new_pending();
    roots[3] = tsp_std_error_new("TypeError", "value is not iterable");
    tsp_prom_settle((TspPromise *)roots[2].as.obj, TSP_PROMISE_REJECTED,
                    roots[3]);
    tsp_gc_pop_roots(&frame);
    return roots[2];
  }
  TspArray *items = (TspArray *)roots[1].as.obj;
  roots[2] = tsp_prom_new_pending();
  TspPromise *aggregate = (TspPromise *)roots[2].as.obj;
  aggregate->all_count = items->length;
  aggregate->all_remaining = items->length;
  if (items->length > 0) {
    aggregate->all_values =
        (TspValue *)tsp_buf_alloc_ptrs(
            tsp_size_mul(sizeof(TspValue), (size_t)items->length));
    if (aggregate->all_values == NULL) tsp_trap("out of memory");
    for (uint32_t i = 0; i < items->length; i++) aggregate->all_values[i] = tsp_undefined();
  }
  if (items->length == 0) {
    roots[3] = tsp_std_error_new("AggregateError", "All promises were rejected");
    TspValue errors = tsp_array_new(0u, NULL);
    ((TspError *)roots[3].as.obj)->errors = errors;
    tsp_prom_settle(aggregate, TSP_PROMISE_REJECTED, roots[3]);
  }
  for (uint32_t i = 0; i < items->length; i++) {
    roots[3] = items->items[i];
    roots[3] = tsp_promise_resolved(roots[3]);
    TspValue reaction_value = tsp_prom_reaction_new(TSP_REACTION_ANY);
    TspPromiseReaction *reaction =
        (TspPromiseReaction *)reaction_value.as.obj;
    reaction->aggregate = aggregate;
    reaction->index = i;
    tsp_prom_attach(roots[3], reaction_value);
  }
  tsp_gc_pop_roots(&frame);
  return roots[2];
}

static TspValue tsp_prom_with_resolvers(void) {
  TspValue roots[3] = {tsp_prom_new_pending(), tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 3);
  roots[1] = tsp_get_bound_method(roots[0], "resolve");
  roots[2] = tsp_get_bound_method(roots[0], "reject");
  static const TspClassMeta meta = {
      .name = "Promise.WithResolvers", .type_id = 0};
  TspValue record = tsp_obj_new(&meta);
  tsp_member_set(record, "promise", roots[0]);
  tsp_member_set(record, "resolve", roots[1]);
  tsp_member_set(record, "reject", roots[2]);
  tsp_gc_pop_roots(&frame);
  return record;
}

static TspValue tsp_prom_constructor(uint32_t argc, TspValue *args) {
  TspValue executor = argc > 0 ? args[0] : tsp_undefined();
  if (!tsp_prom_is_callable(executor)) {
    tsp_trap("Promise constructor expects an executor function");
  }
  TspValue roots[4] = {executor, tsp_undefined(), tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  roots[1] = tsp_prom_new_pending();
  roots[2] = tsp_get_bound_method(roots[1], "resolve");
  roots[3] = tsp_get_bound_method(roots[1], "reject");
  TspValue executor_args[2] = {roots[2], roots[3]};
  (void)tsp_call_value(roots[0], 2u, executor_args);
  if (tsp_error_pending()) {
    TspResult taken = tsp_try_take();
    roots[2] = taken.value;
    tsp_prom_settle((TspPromise *)roots[1].as.obj, TSP_PROMISE_REJECTED,
                    roots[2]);
  }
  tsp_gc_pop_roots(&frame);
  return roots[1];
}

static TspValue tsp_call_promise_method(TspValue receiver, const char *method,
                                 uint32_t argc, TspValue *args) {
  TspPromise *promise = (TspPromise *)receiver.as.obj;
  if (strcmp(method, "then") == 0) {
    return tsp_prom_then(receiver, argc, args);
  }
  if (strcmp(method, "catch") == 0) {
    TspValue handler = argc > 0 ? args[0] : tsp_undefined();
    TspValue call_args[2] = {tsp_undefined(), handler};
    return tsp_prom_then(receiver, 2u, call_args);
  }
  if (strcmp(method, "finally") == 0) {
    return tsp_prom_finally(receiver, argc, args);
  }
  if (strcmp(method, "resolve") == 0) {
    TspValue value = argc > 0 ? args[0] : tsp_undefined();
    TspValue roots[2] = {receiver, value};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 2);
    tsp_prom_adopt(promise, roots[1]);
    tsp_gc_pop_roots(&frame);
    return tsp_undefined();
  }
  if (strcmp(method, "reject") == 0) {
    TspValue reason = argc > 0 ? args[0] : tsp_undefined();
    tsp_prom_settle(promise, TSP_PROMISE_REJECTED, reason);
    return tsp_undefined();
  }
  tsp_trapf("Promise method not found: %s", method);
}

TspValue tsp_promise_builtin(const char *name, uint32_t argc,
                             TspValue *args) {
  if (strcmp(name, "Promise") == 0 ||
      strcmp(name, "Promise.constructor") == 0) {
    return tsp_prom_constructor(argc, args);
  }
  if (strcmp(name, "Promise.resolve") == 0) {
    return tsp_promise_resolved(argc > 0 ? args[0] : tsp_undefined());
  }
  if (strcmp(name, "Promise.reject") == 0) {
    return tsp_promise_rejected(argc > 0 ? args[0] : tsp_undefined());
  }
  if (strcmp(name, "Promise.all") == 0) {
    return tsp_prom_all(argc, args);
  }
  if (strcmp(name, "Promise.race") == 0) {
    return tsp_prom_race(argc, args);
  }
  if (strcmp(name, "Promise.any") == 0) {
    return tsp_prom_any(argc, args);
  }
  if (strcmp(name, "Promise.withResolvers") == 0) {
    return tsp_prom_with_resolvers();
  }
  tsp_trapf("unknown Promise builtin: %s", name);
}

static void tsp_prom_report_unhandled(TspPromise *promise) {
  const char *text = tsp_value_to_cstr(promise->value);
  fprintf(stderr, "Uncaught (in promise) %s\n", text);
  fflush(stderr);
  promise->reported = true;
}

static bool tsp_prom_report_pending_rejections(void) {
  bool unhandled = false;
  TspPromise *promise = tsp_prom_unhandled_head();
  while (promise != NULL) {
    if (promise->state == TSP_PROMISE_REJECTED && !promise->handled &&
        !promise->reported) {
      tsp_prom_report_unhandled(promise);
      unhandled = true;
    }
    promise = promise->unhandled_next;
  }
  return unhandled;
}
