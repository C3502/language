const __tsp_native_promise = globalThis.Promise;
function __TspPromise(executor) {
  return new __tsp_native_promise(executor);
}
__TspPromise.prototype = __tsp_native_promise.prototype;
Object.setPrototypeOf(__TspPromise, __tsp_native_promise);
const __tsp_promise_namespace = __TspPromise;
__tsp_promise_namespace.all = __tsp_native_promise.all.bind(__tsp_native_promise);
__tsp_promise_namespace.race = __tsp_native_promise.race.bind(__tsp_native_promise);
__tsp_promise_namespace.resolve = __tsp_native_promise.resolve.bind(__tsp_native_promise);
__tsp_promise_namespace.reject = __tsp_native_promise.reject.bind(__tsp_native_promise);
__tsp_promise_namespace.withResolvers = function withResolvers() {
  let resolve;
  let reject;
  const promise = new __tsp_native_promise((onResolve, onReject) => {
    resolve = onResolve;
    reject = onReject;
  });
  return { promise, resolve, reject };
};


__tsp_promise_namespace.SettledResult = Object.freeze({
  Fulfilled: (value) => __tsp_enum(__TSP_PROMISE_SETTLED_RESULT_ENUM, 0, [value]),
  Rejected: (reason) => __tsp_enum(__TSP_PROMISE_SETTLED_RESULT_ENUM, 1, [reason]),
});

(function installPromiseCombinators() {
  function __tsp_collect_iterable(values) {
    if (Array.isArray(values)) return values;
    if (values !== null && values !== undefined && typeof values.iterator === "function") {
      const iterator = __tsp_call_method(values, "iterator", []);
      const items = [];
      let completed = false;
      try {
        while (true) {
          const step = __tsp_iterator_step(iterator);
          if (step.done) {
            completed = true;
            break;
          }
          items.push(step.value);
        }
      } catch (error) {
        if (!completed && iterator && typeof iterator.dispose === "function") {
          try {
            iterator.dispose();
          } catch {}
        }
        throw error;
      }
      return items;
    }
    return Array.from(values);
  }

  __tsp_promise_namespace.all = function all(values, mode) {
    const items = __tsp_collect_iterable(values);
    if (mode === undefined || mode === null) return __tsp_native_promise.all(items);
    const modeValue = typeof mode === "bigint" ? mode : (mode && typeof mode === "object" ? mode.tag : 0);
    if (modeValue !== 1) return __tsp_native_promise.all(items);
    return __tsp_native_promise.all(items.map((value) =>
      __tsp_native_promise.resolve(value).then(
        (fulfilled) => __tsp_enum(__TSP_PROMISE_SETTLED_RESULT_ENUM, 0, [fulfilled]),
        (reason) => __tsp_enum(__TSP_PROMISE_SETTLED_RESULT_ENUM, 1, [reason])
      )
    ));
  };
  __tsp_promise_namespace.race = function race(values) {
    return __tsp_native_promise.race(__tsp_collect_iterable(values));
  };
  __tsp_promise_namespace.any = function any(values) {
    const items = __tsp_collect_iterable(values);
    if (typeof __tsp_native_promise.any === "function") {
      return __tsp_native_promise.any(items);
    }
    return new __tsp_native_promise((resolve, reject) => {
      if (items.length === 0) {
        reject(new Error("AggregateError: all promises were rejected"));
        return;
      }
      let remaining = items.length;
      items.forEach((value) => __tsp_native_promise.resolve(value).then(resolve, () => {
        remaining -= 1;
        if (remaining === 0) reject(new Error("AggregateError: all promises were rejected"));
      }));
    });
  };
})();

__tsp_std.Promise = __tsp_promise_namespace;
