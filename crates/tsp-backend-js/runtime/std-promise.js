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
  const nativeAll = __tsp_promise_namespace.all;
  __tsp_promise_namespace.all = function all(values, mode) {
    if (mode === undefined || mode === null) return nativeAll(values);
    const modeValue = typeof mode === "bigint" ? mode : (mode && typeof mode === "object" ? mode.tag : 0);
    if (modeValue !== 1) return nativeAll(values);
    return __tsp_native_promise.all(Array.from(values, (value) =>
      __tsp_native_promise.resolve(value).then(
        (fulfilled) => __tsp_enum(__TSP_PROMISE_SETTLED_RESULT_ENUM, 0, [fulfilled]),
        (reason) => __tsp_enum(__TSP_PROMISE_SETTLED_RESULT_ENUM, 1, [reason])
      )
    ));
  };
  if (typeof __tsp_native_promise.any === "function") {
    __tsp_promise_namespace.any = __tsp_native_promise.any.bind(__tsp_native_promise);
  } else {
    __tsp_promise_namespace.any = function any(values) {
      return new __tsp_native_promise((resolve, reject) => {
        const items = Array.from(values);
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
  }
})();

__tsp_std.Promise = __tsp_promise_namespace;
