#include "tsp_runtime.h"
/* Abort/timer builtins and object methods. */
static TspValue tsp_timer_sleep(uint32_t argc, TspValue *args) {
  uint64_t delay = tsp_delay_arg(argc, args, "Timer.sleep");
  TspAbortSignal *signal = NULL;
  if (argc > 1 && !tsp_is_nullish(args[1])) {
    if (!tsp_is_obj_kind(args[1], TSP_OBJ_ABORT_SIGNAL)) {
      tsp_trap("Timer.sleep expects an AbortSignal");
    }
    signal = (TspAbortSignal *)args[1].as.obj;
    if (signal->aborted) {
      TspValue failure = tsp_is_nullish(signal->reason)
          ? tsp_timers_error() : signal->reason;
      return tsp_promise_rejected(failure);
    }
  }
  TspValue roots[3] = {tsp_undefined(), tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 3u);
  roots[0] = tsp_promise_pending();
  TspTimer *timer = tsp_timer_new(TSP_TIMER_SLEEP, tsp_undefined());
  roots[1] = tsp_obj(&timer->header);
  timer->promise = roots[0];
  timer->delay_ms = delay;
  timer->signal = signal;
  if (signal != NULL) {
    TspAbortListener *node = tsp_listener_new(
        signal, tsp_undefined(), tsp_undefined(), timer, NULL);
    roots[2] = tsp_obj(&node->header);
    timer->listener = node;
  }
  tsp_timer_activate(timer);
  tsp_gc_pop_roots(&frame);
  return roots[0];
}

static TspValue tsp_timer_callback(uint32_t argc, TspValue *args) {
  uint64_t delay = tsp_delay_arg(argc, args, "Timer");
  if (argc < 2 || !tsp_timers_callable(args[1])) {
    tsp_trap("Timer callback must be callable");
  }
  TspValue roots[2] = {args[1], tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2u);
  TspTimer *timer = tsp_timer_new(TSP_TIMER_CALLBACK, roots[0]);
  roots[1] = tsp_obj(&timer->header);
  timer->delay_ms = delay;
  tsp_timer_activate(timer);
  tsp_gc_pop_roots(&frame);
  return roots[1];
}

static TspValue tsp_timer_interval(uint32_t argc, TspValue *args) {
  uint64_t delay = tsp_delay_arg(argc, args, "Timer.interval");
  TspValue signal = argc > 1 ? args[1] : tsp_undefined();
  if (!tsp_is_nullish(signal) && !tsp_is_obj_kind(signal, TSP_OBJ_ABORT_SIGNAL)) {
    tsp_trap("Timer.interval expects an AbortSignal");
  }
  return tsp_timer_interval_new(delay, signal);
}

static TspValue tsp_abort_timeout(uint32_t argc, TspValue *args) {
  uint64_t delay = tsp_delay_arg(argc, args, "AbortSignal.timeout");
  TspValue roots[3] = {tsp_signal_new(), tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 3u);
  roots[1] = tsp_std_error_new("Error", "aborted by timeout");
  TspTimer *timer = tsp_timer_new(TSP_TIMER_ABORT, tsp_undefined());
  roots[2] = tsp_obj(&timer->header);
  timer->signal = (TspAbortSignal *)roots[0].as.obj;
  timer->abort_reason = roots[1];
  timer->delay_ms = delay;
  tsp_timer_activate(timer);
  tsp_gc_pop_roots(&frame);
  return roots[0];
}

static TspValue tsp_abort_any(uint32_t argc, TspValue *args) {
  if (argc == 0) tsp_trap("AbortSignal.any expects an iterable");
  TspValue roots[4] = {tsp_undefined(), tsp_undefined(), tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4u);
  roots[0] = tsp_iterable_to_array(args[0]);
  if (tsp_error_pending()) {
    tsp_gc_pop_roots(&frame);
    return tsp_undefined();
  }
  roots[1] = tsp_signal_new();
  TspAbortSignal *combined = (TspAbortSignal *)roots[1].as.obj;
  TspArray *items = (TspArray *)roots[0].as.obj;
  for (uint32_t i = 0; i < items->length; i++) {
    roots[2] = items->items[i];
    if (!tsp_is_obj_kind(roots[2], TSP_OBJ_ABORT_SIGNAL)) {
      tsp_trap("AbortSignal.any expects AbortSignal values");
    }
    TspAbortSignal *source = (TspAbortSignal *)roots[2].as.obj;
    if (source->aborted) {
      tsp_abort_signal(combined, source->reason);
      break;
    }
    TspAbortListener *node = tsp_listener_new(
        source, tsp_undefined(), tsp_undefined(), NULL, combined);
    roots[3] = tsp_obj(&node->header);
    if (combined->aborted) break;
  }
  tsp_gc_pop_roots(&frame);
  return roots[1];
}

TspValue tsp_timers_builtin(const char *name, uint32_t argc, TspValue *args) {
  if (strcmp(name, "AbortController") == 0 ||
      strcmp(name, "AbortController.constructor") == 0) {
    return tsp_make_controller();
  }
  if (strcmp(name, "AbortSignal.abort") == 0) {
    TspValue value = tsp_signal_new();
    TspValue reason = argc > 0 ? args[0] : tsp_undefined();
    TspValue roots[2] = {value, reason};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 2u);
    tsp_abort_signal((TspAbortSignal *)roots[0].as.obj, roots[1]);
    tsp_gc_pop_roots(&frame);
    return roots[0];
  }
  if (strcmp(name, "AbortSignal.timeout") == 0) return tsp_abort_timeout(argc, args);
  if (strcmp(name, "AbortSignal.any") == 0) return tsp_abort_any(argc, args);
  if (strcmp(name, "Timer.sleep") == 0) return tsp_timer_sleep(argc, args);
  if (strcmp(name, "Timer.interval") == 0) return tsp_timer_interval(argc, args);
  if (strcmp(name, "Timer.delay") == 0 || strcmp(name, "Timer.timeout") == 0 ||
      strcmp(name, "Timer.setTimeout") == 0) return tsp_timer_callback(argc, args);
  if (strcmp(name, "Timer.cancel") == 0 || strcmp(name, "Timer.clearTimeout") == 0) {
    if (argc == 0) return tsp_undefined();
    if (!tsp_is_obj_kind(args[0], TSP_OBJ_TIMER)) {
      tsp_trap("Timer.cancel expects a Timer");
    }
    tsp_timer_dispose((TspTimer *)args[0].as.obj);
    return tsp_undefined();
  }
  tsp_trapf("unknown timer builtin: %s", name);
}

static void tsp_timers_dispose(TspValue receiver);

TspValue tsp_timers_method(TspValue receiver, const char *name, uint32_t argc,
                           TspValue *args) {
  if (strcmp(name, "__tsp_dispose_if_present") == 0) {
    tsp_timers_dispose(receiver);
    return tsp_undefined();
  }
  TspHeader *header = receiver.as.obj;
  if (header->kind == TSP_OBJ_ABORT_CONTROLLER) {
    TspAbortController *controller = (TspAbortController *)header;
    if (strcmp(name, "abort") == 0 || strcmp(name, "dispose") == 0) {
      TspValue reason = argc > 0 ? args[0] : tsp_undefined();
      TspValue roots[2] = {receiver, reason};
      TspRootFrame frame;
      tsp_gc_push_roots(&frame, roots, 2u);
      tsp_abort_signal(controller->signal, roots[1]);
      tsp_gc_pop_roots(&frame);
      return tsp_undefined();
    }
  } else if (header->kind == TSP_OBJ_ABORT_SIGNAL) {
    TspAbortSignal *signal = (TspAbortSignal *)header;
    if (strcmp(name, "onAbort") == 0) {
      TspValue callback = argc > 0 ? args[0] : tsp_undefined();
      TspValue roots[3] = {receiver, callback, tsp_undefined()};
      TspRootFrame frame;
      tsp_gc_push_roots(&frame, roots, 3u);
      if (signal->aborted) {
        if (tsp_timers_callable(roots[1])) {
          TspValue call_args[1] = {signal->reason};
          (void)tsp_call_value(roots[1], 1u, call_args);
          if (tsp_error_pending()) {
            tsp_gc_pop_roots(&frame);
            return tsp_undefined();
          }
        }
        TspAbortListener *inert = tsp_listener_new(
            NULL, tsp_undefined(), tsp_undefined(), NULL, NULL);
        roots[2] = tsp_obj(&inert->header);
      } else {
        TspAbortListener *node = tsp_listener_new(
            signal, roots[1], tsp_undefined(), NULL, NULL);
        roots[2] = tsp_obj(&node->header);
      }
      tsp_gc_pop_roots(&frame);
      return roots[2];
    }
    if (strcmp(name, "throwIfAborted") == 0) {
      if (signal->aborted) tsp_raise(signal->reason);
      return tsp_undefined();
    }
    if (strcmp(name, "waitAborted") == 0) {
      if (signal->aborted) return tsp_promise_resolved(signal->reason);
      TspValue roots[3] = {receiver, tsp_undefined(), tsp_undefined()};
      TspRootFrame frame;
      tsp_gc_push_roots(&frame, roots, 3u);
      roots[1] = tsp_promise_pending();
      TspAbortListener *node = tsp_listener_new(
          signal, tsp_undefined(), roots[1], NULL, NULL);
      roots[2] = tsp_obj(&node->header);
      tsp_gc_pop_roots(&frame);
      return roots[1];
    }
  } else if (header->kind == TSP_OBJ_TIMER) {
    TspTimer *timer = (TspTimer *)header;
    if (strcmp(name, "dispose") == 0) {
      tsp_timer_dispose(timer);
      return tsp_undefined();
    }
    if (timer->kind == TSP_TIMER_INTERVAL) {
      if (strcmp(name, "iterator") == 0) return receiver;
      if (strcmp(name, "next") == 0) {
        return tsp_timer_interval_next((TspTimerInterval *)timer);
      }
    } else if (strcmp(name, "reset") == 0) {
      if (argc > 0) timer->delay_ms = tsp_delay_arg(argc, args, "Timer");
      if (timer->active) {
        tsp_timer_remove(timer);
        tsp_timer_activate(timer);
      }
      return tsp_undefined();
    }
  } else if (header->kind == TSP_OBJ_ABORT_LISTENER) {
    if (strcmp(name, "dispose") == 0) {
      TspAbortListener *listener = (TspAbortListener *)header;
      tsp_listener_detach(listener);
      listener->timer = NULL;
      return tsp_undefined();
    }
  }
  tsp_trapf("timer method not found: %s", name);
}

static void tsp_timers_dispose(TspValue receiver) {
  if (receiver.tag != TSP_VAL_OBJ || receiver.as.obj == NULL) return;
  TspHeader *header = receiver.as.obj;
  if (header->kind == TSP_OBJ_ABORT_CONTROLLER) {
    tsp_abort_signal(((TspAbortController *)header)->signal, tsp_undefined());
  } else if (header->kind == TSP_OBJ_TIMER) {
    tsp_timer_dispose((TspTimer *)header);
  } else if (header->kind == TSP_OBJ_ABORT_LISTENER) {
    tsp_listener_detach((TspAbortListener *)header);
  }
}
