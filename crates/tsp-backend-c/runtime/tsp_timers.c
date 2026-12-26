/* Cooperative AbortSignal/AbortController and single-threaded timers. */

#include "tsp_runtime.h"

static bool tsp_timers_ready = false;
static TspValue tsp_timers_active_root;
static TspTimer *tsp_timers_active = NULL;
static uint64_t tsp_timers_sequence = 0;

bool tsp_timers_callable(TspValue value) {
  return tsp_is_obj_kind(value, TSP_OBJ_CLOSURE) ||
         tsp_is_obj_kind(value, TSP_OBJ_BOUND_METHOD) ||
         tsp_is_obj_kind(value, TSP_OBJ_BUILTIN);
}

TspValue tsp_timers_error(void) {
  return tsp_std_error_new("Error", "timer aborted");
}

void tsp_timers_init(void) {
  if (tsp_timers_ready) return;
  tsp_timers_ready = true;
  tsp_timers_active_root = tsp_undefined();
  tsp_gc_add_root(&tsp_timers_active_root, 1u);
  tsp_enable_timer_jobs(tsp_timers_step);
}

void tsp_timer_remove(TspTimer *timer) {
  TspTimer **link = &tsp_timers_active;
  while (*link != NULL) {
    if (*link == timer) {
      *link = timer->next;
      timer->next = NULL;
      tsp_timers_active_root = tsp_timers_active == NULL
          ? tsp_undefined() : tsp_obj(&tsp_timers_active->header);
      return;
    }
    link = &(*link)->next;
  }
}

void tsp_listener_detach(TspAbortListener *listener) {
  if (listener == NULL || !listener->active) return;
  listener->active = false;
  TspAbortSignal *signal = listener->signal;
  if (signal == NULL) return;
  TspAbortListener **link = &signal->listeners_head;
  TspAbortListener *previous = NULL;
  while (*link != NULL) {
    if (*link == listener) {
      *link = listener->next;
      if (signal->listeners_tail == listener) {
        signal->listeners_tail = previous;
      }
      listener->next = NULL;
      return;
    }
    previous = *link;
    link = &(*link)->next;
  }
}

void tsp_timer_stop(TspTimer *timer) {
  if (timer->active) {
    tsp_timer_remove(timer);
    timer->active = false;
  }
  if (timer->listener != NULL) {
    tsp_listener_detach(timer->listener);
    timer->listener = NULL;
  }
}

static TspValue tsp_interval_result(bool yielded, TspValue value) {
  return tsp_enum_new(&tsp_iterator_result_meta, yielded ? 0u : 1u, 1u, &value);
}

static void tsp_interval_remove_head(TspTimerInterval *interval) {
  TspIntervalTick *tick = interval->head;
  interval->head = tick->pending_next;
  tick->pending_next = NULL;
  if (interval->head == NULL) interval->tail = NULL;
}

void tsp_timer_dispose(TspTimer *timer) {
  if (timer->kind != TSP_TIMER_INTERVAL) {
    tsp_timer_stop(timer);
    return;
  }
  TspTimerInterval *interval = (TspTimerInterval *)timer;
  if (interval->disposed) return;
  interval->disposed = true;
  tsp_timer_stop(timer);
  timer->signal = NULL;
  if (interval->head == NULL) return;

  TspValue roots[3] = {tsp_obj(&timer->header), tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 3u);
  /* Like the JS backend, both dispose and abort complete the iteration. */
  roots[1] = tsp_interval_result(false, tsp_undefined());
  while (interval->head != NULL) {
    TspIntervalTick *tick = interval->head;
    roots[2] = tick->timer.promise;
    tsp_interval_remove_head(interval);
    tsp_timer_stop(&tick->timer);
    tsp_promise_fulfill(roots[2], roots[1]);
  }
  tsp_gc_pop_roots(&frame);
}

void tsp_timer_activate(TspTimer *timer) {
  tsp_timers_init();
  uint64_t now = tsp_rt_timer_now_ms();
  timer->deadline_ms = timer->delay_ms > UINT64_MAX - now
      ? UINT64_MAX : now + timer->delay_ms;
  timer->sequence = ++tsp_timers_sequence;
  timer->next = tsp_timers_active;
  tsp_timers_active = timer;
  timer->active = true;
  tsp_timers_active_root = tsp_obj(&timer->header);
}

void tsp_abort_signal(TspAbortSignal *signal, TspValue reason) {
  if (signal->aborted) return;
  signal->aborted = true;
  signal->reason = reason;
  TspAbortListener *head = signal->listeners_head;
  signal->listeners_head = NULL;
  signal->listeners_tail = NULL;
  size_t count = 0;
  for (TspAbortListener *node = head; node != NULL; node = node->next) count++;
  size_t root_bytes = tsp_size_mul(
      sizeof(TspValue), tsp_size_add(count, 2u));
  TspValue *roots = (TspValue *)tsp_buf_alloc_ptrs(root_bytes);
  if (roots == NULL) tsp_trap("out of memory");
  roots[0] = tsp_obj(&signal->header);
  roots[1] = reason;
  size_t index = 2;
  for (TspAbortListener *node = head; node != NULL; node = node->next) {
    roots[index++] = tsp_obj(&node->header);
  }
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, count + 2u);
  for (size_t i = 0; i < count; i++) {
    TspAbortListener *node = (TspAbortListener *)roots[i + 2u].as.obj;
    node->next = NULL;
    if (!node->active) continue;
    node->active = false;
    if (node->timer != NULL) {
      TspTimer *timer = node->timer;
      timer->listener = NULL;
      tsp_timer_dispose(timer);
      if (timer->kind == TSP_TIMER_SLEEP) {
        TspValue failure = tsp_is_nullish(roots[1]) ? tsp_timers_error() : roots[1];
        tsp_promise_reject_with(timer->promise, failure);
      }
      node->timer = NULL;
    } else if (tsp_timers_callable(node->callback)) {
      TspValue call_args[1] = {roots[1]};
      (void)tsp_call_value(node->callback, 1u, call_args);
      if (tsp_error_pending()) break;
    } else if (tsp_is_obj_kind(node->promise, TSP_OBJ_PROMISE)) {
      tsp_promise_fulfill(node->promise, roots[1]);
    } else if (node->target != NULL) {
      tsp_abort_signal(node->target, roots[1]);
      if (tsp_error_pending()) break;
    }
  }
  tsp_gc_pop_roots(&frame);
  tsp_buf_free_ptrs_accounted(roots, root_bytes);
}

TspValue tsp_signal_new(void) {
  tsp_install_timers_method(tsp_timers_method);
  TspAbortSignal *signal = (TspAbortSignal *)tsp_alloc(sizeof(TspAbortSignal));
  signal->header.kind = TSP_OBJ_ABORT_SIGNAL;
  signal->reason = tsp_undefined();
  return tsp_obj(&signal->header);
}

TspAbortListener *tsp_listener_new(TspAbortSignal *signal,
                                           TspValue callback, TspValue promise,
                                           TspTimer *timer, TspAbortSignal *target) {
  tsp_install_timers_method(tsp_timers_method);
  TspAbortListener *node = (TspAbortListener *)tsp_alloc(sizeof(TspAbortListener));
  node->header.kind = TSP_OBJ_ABORT_LISTENER;
  node->callback = callback;
  node->promise = promise;
  node->timer = timer;
  node->signal = signal;
  node->target = target;
  node->active = signal != NULL;
  /* onAbort on an already-aborted signal returns an inert listener. */
  if (signal == NULL) return node;
  if (signal->listeners_tail == NULL) {
    signal->listeners_head = node;
  } else {
    signal->listeners_tail->next = node;
  }
  signal->listeners_tail = node;
  return node;
}

TspValue tsp_make_controller(void) {
  TspAbortController *controller = (TspAbortController *)tsp_alloc(sizeof(TspAbortController));
  controller->header.kind = TSP_OBJ_ABORT_CONTROLLER;
  TspValue roots[2] = {tsp_obj(&controller->header), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2u);
  roots[1] = tsp_signal_new();
  controller->signal = (TspAbortSignal *)roots[1].as.obj;
  tsp_gc_pop_roots(&frame);
  return roots[0];
}

static TspTimer *tsp_timer_alloc(size_t size, uint8_t kind, TspValue callback) {
  tsp_timers_init();
  tsp_install_timers_method(tsp_timers_method);
  TspTimer *timer = tsp_alloc(size);
  timer->header.kind = TSP_OBJ_TIMER;
  timer->kind = kind;
  timer->callback = callback;
  timer->promise = tsp_undefined();
  timer->abort_reason = tsp_undefined();
  return timer;
}

TspTimer *tsp_timer_new(uint8_t kind, TspValue callback) {
  return tsp_timer_alloc(sizeof(TspTimer), kind, callback);
}

TspValue tsp_timer_interval_new(uint64_t delay, TspValue signal_value) {
  TspValue roots[2] = {signal_value, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2u);
  TspTimer *timer = tsp_timer_alloc(sizeof(TspTimerInterval), TSP_TIMER_INTERVAL,
                                    tsp_undefined());
  roots[1] = tsp_obj(&timer->header);
  timer->delay_ms = delay;
  if (tsp_is_obj_kind(roots[0], TSP_OBJ_ABORT_SIGNAL)) {
    TspAbortSignal *signal = (TspAbortSignal *)roots[0].as.obj;
    if (signal->aborted) {
      ((TspTimerInterval *)timer)->disposed = true;
    } else {
      timer->signal = signal;
      timer->listener = tsp_listener_new(signal, tsp_undefined(), tsp_undefined(),
                                         timer, NULL);
    }
  }
  tsp_gc_pop_roots(&frame);
  return roots[1];
}

TspValue tsp_timer_interval_next(TspTimerInterval *interval) {
  if (interval->disposed) {
    return tsp_promise_resolved(tsp_interval_result(false, tsp_undefined()));
  }
  TspValue roots[2] = {tsp_obj(&interval->timer.header), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2u);
  roots[1] = tsp_promise_pending();
  TspTimer *timer = tsp_timer_alloc(sizeof(TspIntervalTick),
                                    TSP_TIMER_INTERVAL_TICK, tsp_undefined());
  TspIntervalTick *tick = (TspIntervalTick *)timer;
  tick->interval = interval;
  timer->promise = roots[1];
  timer->delay_ms = interval->timer.delay_ms;
  /* No work is scheduled until next() is requested. Each outstanding next()
   * uses the same duration; monotonic deadlines (and the timer sequence as a
   * tie-breaker) make ticks fire in the order they were requested. */
  if (interval->tail == NULL) {
    interval->head = tick;
  } else {
    interval->tail->pending_next = tick;
  }
  interval->tail = tick;
  tsp_timer_activate(timer);
  tsp_gc_pop_roots(&frame);
  return roots[1];
}

uint64_t tsp_delay_arg(uint32_t argc, TspValue *args, const char *label) {
  if (argc == 0 || args[0].tag != TSP_VAL_INT || args[0].as.i < 0) {
    tsp_trapf("%s duration must be a non-negative Int", label);
  }
  return (uint64_t)args[0].as.i;
}

static void tsp_timer_fire(TspTimer *timer) {
  TspValue root = tsp_obj(&timer->header);
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, &root, 1u);
  tsp_timer_stop(timer);
  if (timer->kind == TSP_TIMER_CALLBACK) {
    if (tsp_timers_callable(timer->callback)) {
      (void)tsp_call_value(timer->callback, 0u, NULL);
    }
  } else if (timer->kind == TSP_TIMER_SLEEP) {
    tsp_promise_fulfill(timer->promise, tsp_undefined());
  } else if (timer->kind == TSP_TIMER_ABORT && timer->signal != NULL) {
    tsp_abort_signal(timer->signal, timer->abort_reason);
  } else if (timer->kind == TSP_TIMER_INTERVAL_TICK) {
    TspTimerInterval *interval = ((TspIntervalTick *)timer)->interval;
    tsp_interval_remove_head(interval);
    if (interval->ticks > INT64_MAX) tsp_trap("Timer.interval tick count overflow");
    TspValue result = tsp_interval_result(true, tsp_int((int64_t)interval->ticks++));
    tsp_promise_fulfill(timer->promise, result);
  }
  tsp_gc_pop_roots(&frame);
}

bool tsp_timers_step(void) {
  tsp_timers_init();
  TspTimer *best = NULL;
  for (TspTimer *timer = tsp_timers_active; timer != NULL; timer = timer->next) {
    if (!timer->active) continue;
    if (best == NULL || timer->deadline_ms < best->deadline_ms ||
        (timer->deadline_ms == best->deadline_ms &&
         timer->sequence < best->sequence)) {
      best = timer;
    }
  }
  if (best == NULL) return false;
  uint64_t now = tsp_rt_timer_now_ms();
  if (best->deadline_ms > now) {
    (void)tsp_rt_timer_sleep_ms(best->deadline_ms - now);
  }
  if (best->active) tsp_timer_fire(best);
  return true;
}

