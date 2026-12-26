class __TspTimer {
  constructor(handle, milliseconds, callback) {
    this._handle = handle;
    this._milliseconds = milliseconds;
    this._callback = callback;
    this.active = true;
  }
  dispose() {
    if (!this.active) return;
    globalThis.clearTimeout(this._handle);
    globalThis.clearInterval(this._handle);
    this.active = false;
  }
  reset(milliseconds) {
    const delay =
      milliseconds === undefined
        ? this._milliseconds
        : __tsp_int_count(milliseconds, "milliseconds");
    if (delay < 0) __tsp_trap("Timer duration must be non-negative");
    this._milliseconds = delay;
    if (!this.active) return;
    globalThis.clearTimeout(this._handle);
    this._handle = globalThis.setTimeout(() => this._callback(), delay);
  }
}

const __tsp_timer_namespace = {
  sleep(milliseconds, signal) {
    const delay = __tsp_int_count(milliseconds, "milliseconds");
    if (delay < 0) __tsp_trap("Timer.sleep duration must be non-negative");
    if (signal !== undefined && signal !== null) {
      if (signal.aborted) return Promise.reject(signal.reason ?? new Error("timer aborted"));
      return new Promise((resolve, reject) => {
        const cleanup = () => signal._listeners.delete(onAbort);
        const handle = globalThis.setTimeout(() => {
          cleanup();
          resolve(undefined);
        }, delay);
        const onAbort = () => {
          globalThis.clearTimeout(handle);
          cleanup();
          reject(signal.reason ?? new Error("timer aborted"));
        };
        signal._listeners.add(onAbort);
      });
    }
    return new Promise((resolve) => {
      globalThis.setTimeout(() => resolve(undefined), delay);
    });
  },
  timeout(milliseconds, task) {
    const delay = __tsp_int_count(milliseconds, "milliseconds");
    if (delay < 0) __tsp_trap("Timer.timeout duration must be non-negative");
    if (task !== null && typeof task === "object" && typeof task.then === "function") {
      return new Promise((resolve, reject) => {
        const handle = globalThis.setTimeout(() => reject(new Error("timer timed out")), delay);
        task.then(
          (value) => {
            globalThis.clearTimeout(handle);
            resolve(value);
          },
          (error) => {
            globalThis.clearTimeout(handle);
            reject(error);
          }
        );
      });
    }
    let timer;
    const fire = () => {
      timer.active = false;
      if (typeof task === "function") task();
    };
    const handle = globalThis.setTimeout(() => fire(), delay);
    timer = new __TspTimer(handle, delay, fire);
    return timer;
  },
  interval(milliseconds, signal) {
    const delay = __tsp_int_count(milliseconds, "milliseconds");
    if (delay < 0) __tsp_trap("Timer.interval duration must be non-negative");
    let counter = 0n;
    let pending = null;
    let disposed = false;
    let handle = null;
    let abortListener = null;
    const dispose = () => {
      if (disposed) return;
      disposed = true;
      if (handle !== null) globalThis.clearTimeout(handle);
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
        handle = globalThis.setTimeout(() => {
          handle = null;
          pending = null;
          const value = counter;
          counter += 1n;
          resolve(__tsp_iterator_result(true, value));
        }, delay);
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
