const __tsp_promise_namespace = globalThis.Promise;
if (typeof __tsp_promise_namespace.withResolvers !== "function") {
  __tsp_promise_namespace.withResolvers = function withResolvers() {
    let resolve;
    let reject;
    const promise = new Promise((onResolve, onReject) => {
      resolve = onResolve;
      reject = onReject;
    });
    return { promise, resolve, reject };
  };
}


__tsp_promise_namespace.SettledResult = Object.freeze({
  Fulfilled: (value) => __tsp_enum(__TSP_PROMISE_SETTLED_RESULT_ENUM, 0, [value]),
  Rejected: (reason) => __tsp_enum(__TSP_PROMISE_SETTLED_RESULT_ENUM, 1, [reason]),
});

(function installPromiseCombinators() {
  const nativeAll = __tsp_promise_namespace.all.bind(__tsp_promise_namespace);
  __tsp_promise_namespace.all = function all(values, mode) {
    if (mode === undefined || mode === null) return nativeAll(values);
    const modeValue = typeof mode === "bigint" ? mode : (mode && typeof mode === "object" ? mode.tag : 0);
    if (modeValue !== 1) return nativeAll(values);
    return Promise.all(Array.from(values, (value) =>
      Promise.resolve(value).then(
        (fulfilled) => __tsp_enum(__TSP_PROMISE_SETTLED_RESULT_ENUM, 0, [fulfilled]),
        (reason) => __tsp_enum(__TSP_PROMISE_SETTLED_RESULT_ENUM, 1, [reason])
      )
    ));
  };
  if (typeof __tsp_promise_namespace.any !== "function") {
    __tsp_promise_namespace.any = function any(values) {
      return new Promise((resolve, reject) => {
        const items = Array.from(values);
        if (items.length === 0) {
          reject(new Error("AggregateError: all promises were rejected"));
          return;
        }
        let remaining = items.length;
        items.forEach((value) => Promise.resolve(value).then(resolve, () => {
          remaining -= 1;
          if (remaining === 0) reject(new Error("AggregateError: all promises were rejected"));
        }));
      });
    };
  }
})();

__tsp_std.Promise = __tsp_promise_namespace;
