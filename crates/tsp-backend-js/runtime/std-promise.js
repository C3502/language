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
          iterator.dispose();
        }
        throw error;
      }
      return items;
    }
    return Array.from(values);
  }

  function __tsp_collect_or_reject(values) {
    try {
      return { items: __tsp_collect_iterable(values) };
    } catch (error) {
      // Traps are interpreter aborts and must not become recoverable Promise
      // rejections. Ordinary TSP exceptions, including iterator/next/return
      // failures, are specified to produce an already-rejected Promise.
      if (__tsp_is_internal_throw(error)) throw error;
      return { rejection: __tsp_native_promise.reject(error) };
    }
  }

  __tsp_promise_namespace.all = function all(values, mode) {
    const collected = __tsp_collect_or_reject(values);
    if (collected.rejection) return collected.rejection;
    const items = collected.items;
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
    const collected = __tsp_collect_or_reject(values);
    return collected.rejection || __tsp_native_promise.race(collected.items);
  };
  __tsp_promise_namespace.any = function any(values) {
    const collected = __tsp_collect_or_reject(values);
    if (collected.rejection) return collected.rejection;
    const items = collected.items;
    if (typeof __tsp_native_promise.any === "function") {
      return __tsp_native_promise.any(items);
    }
    const aggregate_error = (errors) => {
      if (typeof AggregateError === "function") {
        return new AggregateError(errors, "All promises were rejected");
      }
      const error = new Error("All promises were rejected");
      error.name = "AggregateError";
      error.errors = errors;
      return error;
    };
    return new __tsp_native_promise((resolve, reject) => {
      if (items.length === 0) {
        reject(aggregate_error([]));
        return;
      }
      let remaining = items.length;
      const errors = new Array(items.length);
      items.forEach((value, index) => __tsp_native_promise.resolve(value).then(resolve, (reason) => {
        errors[index] = reason;
        remaining -= 1;
        if (remaining === 0) reject(aggregate_error(errors));
      }));
    });
  };
})();

__tsp_std.Promise = __tsp_promise_namespace;
