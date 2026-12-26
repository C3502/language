const __TSP_MAX_TIMEOUT_MS = 2147483647n;

function __tsp_timer_schedule_chunk(timer, remaining, on_elapsed) {
  const chunk = remaining > __TSP_MAX_TIMEOUT_MS ? __TSP_MAX_TIMEOUT_MS : remaining;
  timer._scheduled_ms = chunk;
  const preserve_unref = timer._unref_requested === true;
  timer._handle = globalThis.setTimeout(() => {
    timer._handle = null;
    const next = timer._remaining_ms - chunk;
    if (next <= 0n) {
      timer._remaining_ms = 0n;
      on_elapsed();
    } else {
      timer._remaining_ms = next;
      __tsp_timer_schedule_chunk(timer, next, on_elapsed);
    }
  }, Number(chunk));
  if (preserve_unref && typeof timer._handle.unref === "function") timer._handle.unref();
  return timer._handle;
}

class __TspTimer {
  constructor(milliseconds, callback) {
    this._handle = null;
    this._milliseconds = milliseconds;
    this._remaining_ms = milliseconds;
    this._scheduled_ms = 0n;
    this._callback = callback;
    this._unref_requested = false;
    this.active = true;
    this._arm();
  }
  _arm() {
    if (!this.active) return;
    __tsp_timer_schedule_chunk(this, this._remaining_ms, () => {
      if (!this.active) return;
      this.active = false;
      this._handle = null;
      this._callback();
    });
  }
  unref() {
    this._unref_requested = true;
    if (this._handle !== null && typeof this._handle.unref === "function") this._handle.unref();
    return this;
  }
  ref() {
    this._unref_requested = false;
    if (this._handle !== null && typeof this._handle.ref === "function") this._handle.ref();
    return this;
  }
  dispose() {
    if (!this.active) return;
    if (this._handle !== null) globalThis.clearTimeout(this._handle);
    this._handle = null;
    this.active = false;
  }
  reset(milliseconds) {
    const delay =
      milliseconds === undefined
        ? this._milliseconds
        : __tsp_i64(milliseconds);
    if (delay < 0n) __tsp_trap("Timer duration must be non-negative");
    this._milliseconds = delay;
    if (!this.active) return;
    if (this._handle !== null) globalThis.clearTimeout(this._handle);
    this._handle = null;
    this._remaining_ms = delay;
    this._arm();
  }
}

function __tsp_timer_sleep_chunks(milliseconds, signal) {
  return new Promise((resolve, reject) => {
    let remaining = milliseconds;
    let handle = null;
    let settled = false;
    const cleanup = () => {
      if (handle !== null) globalThis.clearTimeout(handle);
      handle = null;
      if (signal !== undefined && signal !== null) {
        signal._listeners.delete(onAbort);
      }
    };
    const onAbort = () => {
      if (settled) return;
      settled = true;
      cleanup();
      reject(signal.reason ?? new Error("timer aborted"));
    };
    const schedule = () => {
      const chunk = remaining > __TSP_MAX_TIMEOUT_MS ? __TSP_MAX_TIMEOUT_MS : remaining;
      handle = globalThis.setTimeout(() => {
        handle = null;
        remaining -= chunk;
        if (remaining <= 0n) {
          if (settled) return;
          settled = true;
          cleanup();
          resolve(undefined);
          return;
        }
        schedule();
      }, Number(chunk));
    };
    if (signal !== undefined && signal !== null) {
      if (signal.aborted) {
        settled = true;
        reject(signal.reason ?? new Error("timer aborted"));
        return;
      }
      signal._listeners.add(onAbort);
    }
    schedule();
  });
}

function __tsp_timer_timeout_task(milliseconds, task) {
  return new Promise((resolve, reject) => {
    let remaining = milliseconds;
    let handle = null;
    let settled = false;
    const clear = () => {
      if (handle !== null) globalThis.clearTimeout(handle);
      handle = null;
    };
    const schedule = () => {
      const chunk = remaining > __TSP_MAX_TIMEOUT_MS ? __TSP_MAX_TIMEOUT_MS : remaining;
      handle = globalThis.setTimeout(() => {
        handle = null;
        remaining -= chunk;
        if (remaining <= 0n) {
          if (!settled) {
            settled = true;
            reject(new Error("timer timed out"));
          }
          return;
        }
        schedule();
      }, Number(chunk));
    };
    schedule();
    task.then(
      (value) => {
        if (settled) return;
        settled = true;
        clear();
        resolve(value);
      },
      (error) => {
        if (settled) return;
        settled = true;
        clear();
        reject(error);
      }
    );
  });
}

function __tsp_timer_interval_schedule(milliseconds, callback) {
  let remaining = milliseconds;
  let handle = null;
  let disposed = false;
  const schedule = () => {
    if (disposed) return;
    const chunk = remaining > __TSP_MAX_TIMEOUT_MS ? __TSP_MAX_TIMEOUT_MS : remaining;
    handle = globalThis.setTimeout(() => {
      handle = null;
      remaining -= chunk;
      if (remaining > 0n) {
        schedule();
        return;
      }
      remaining = milliseconds;
      if (!disposed) callback();
    }, Number(chunk));
  };
  schedule();
  return () => {
    disposed = true;
    if (handle !== null) globalThis.clearTimeout(handle);
    handle = null;
  };
}


const __tsp_timer_namespace = {
  sleep(milliseconds, signal) {
    const delay = __tsp_i64(milliseconds);
    if (delay < 0n) __tsp_trap("Timer.sleep duration must be non-negative");
    return __tsp_timer_sleep_chunks(delay, signal);
  },
  timeout(milliseconds, task) {
    const delay = __tsp_i64(milliseconds);
    if (delay < 0n) __tsp_trap("Timer.timeout duration must be non-negative");
    if (task !== null && typeof task === "object" && typeof task.then === "function") {
      return __tsp_timer_timeout_task(delay, task);
    }
    let timer;
    const fire = () => {
      timer.active = false;
      if (typeof task === "function") task();
    };
    timer = new __TspTimer(delay, fire);
    return timer;
  },
  interval(milliseconds, signal) {
    const delay = __tsp_i64(milliseconds);
    if (delay < 0n) __tsp_trap("Timer.interval duration must be non-negative");
    let counter = 0n;
    let pending = null;
    let disposed = false;
    let stop = null;
    let abortListener = null;
    const dispose = () => {
      if (disposed) return;
      disposed = true;
      if (stop !== null) stop();
      stop = null;
      if (abortListener !== null && signal !== undefined && signal !== null) {
        signal._listeners.delete(abortListener);
        abortListener = null;
      }
      if (pending) {
        pending.resolve(__tsp_iterator_result(false, undefined));
        pending = null;
      }
    };
    if (signal !== undefined && signal !== null) {
      abortListener = dispose;
      if (signal.aborted) dispose();
      else signal._listeners.add(abortListener);
    }
    const nextTick = () =>
      new Promise((resolve) => {
        if (disposed) {
          resolve(__tsp_iterator_result(false, undefined));
          return;
        }
        pending = { resolve };
        stop = __tsp_timer_interval_schedule(delay, () => {
          stop = null;
          pending = null;
          if (!disposed) {
            const value = counter;
            counter += 1n;
            resolve(__tsp_iterator_result(true, value));
          }
        });
      });
    return {
      next: nextTick,
      iterator() {
        return this;
      },
      dispose,
    };
  },
};

__tsp_timer_namespace.delay = __tsp_timer_namespace.timeout;
__tsp_timer_namespace.setTimeout = __tsp_timer_namespace.timeout;
__tsp_timer_namespace.cancel = (timer) => {
  if (timer !== null && timer !== undefined) timer.dispose();
};
__tsp_timer_namespace.clearTimeout = __tsp_timer_namespace.cancel;

class __TspAbortSignal {
  constructor() {
    this.aborted = false;
    this.reason = undefined;
    this._listeners = new Set();
  }
  onAbort(listener) {
    if (this.aborted) {
      listener(this.reason);
      return { dispose() {} };
    }
    this._listeners.add(listener);
    return {
      dispose: () => {
        this._listeners.delete(listener);
      },
    };
  }
  throwIfAborted() {
    if (this.aborted) throw this.reason;
  }
  waitAborted() {
    if (this.aborted) return Promise.resolve(this.reason);
    return new Promise((resolve) => {
      this._listeners.add(() => resolve(this.reason));
    });
  }
}

class __TspAbortController {
  constructor() {
    this.signal = new __TspAbortSignal();
  }
  abort(reason) {
    if (this.signal.aborted) return;
    this.signal.aborted = true;
    this.signal.reason = reason;
    for (const listener of [...this.signal._listeners]) listener(reason);
    this.signal._listeners.clear();
  }
  dispose() {
    this.abort();
  }
}

function __tsp_abort_controller_constructor() {
  return new __TspAbortController();
}

const __tsp_abort_signal_namespace = {
  abort(reason) {
    const controller = new __TspAbortController();
    controller.abort(reason);
    return controller.signal;
  },
  timeout(milliseconds) {
    const delay = __tsp_int_count(milliseconds, "milliseconds");
    if (delay < 0) __tsp_trap("AbortSignal.timeout duration must be non-negative");
    const controller = new __TspAbortController();
    globalThis.setTimeout(() => controller.abort(new Error("aborted by timeout")), delay);
    return controller.signal;
  },
  any(signals) {
    const controller = new __TspAbortController();
    for (const signal of __tsp_to_array(signals)) {
      if (signal.aborted) {
        controller.abort(signal.reason);
        return controller.signal;
      }
      signal.onAbort((reason) => controller.abort(reason));
    }
    return controller.signal;
  },
};


__tsp_std.Timer = __tsp_timer_namespace;
__tsp_std.AbortController = __tsp_abort_controller_constructor;
__tsp_std.AbortSignal = __tsp_abort_signal_namespace;
