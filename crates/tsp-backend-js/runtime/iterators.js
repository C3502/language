// ----- Iterator protocol -----

function __tsp_iterator_result(yielded, value) {
  return __tsp_enum(__TSP_ITERATOR_RESULT_ENUM, yielded ? 0 : 1, value);
}

function __tsp_wrap_iterator(iterator, mapValue) {
  let finished = false;
  return {
    next() {
      if (finished) return __tsp_iterator_result(false, undefined);
      const step = iterator.next();
      if (step.done) {
        finished = true;
        return __tsp_iterator_result(false, undefined);
      }
      const value = mapValue ? mapValue(step.value) : step.value;
      return __tsp_iterator_result(true, value);
    },
    iterator() {
      return this;
    },
  };
}

function __tsp_wrap_generator(genFn, isAsync) {
  if (isAsync === true) {
    let generator = null;
    let disposed = false;
    return {
      next() {
        if (disposed) return Promise.resolve(__tsp_iterator_result(false, undefined));
        if (generator === null) generator = genFn();
        let result;
        try {
          result = generator.next();
        } catch (error) {
          disposed = true;
          return Promise.reject(error);
        }
        return Promise.resolve(result).then((step) =>
          __tsp_iterator_result(!step.done, step.value),
        );
      },
      dispose() {
        if (generator === null) {
          disposed = true;
          return Promise.resolve();
        }
        if (disposed) return Promise.resolve();
        let result;
        try {
          result = generator.return();
        } catch (error) {
          disposed = true;
          return Promise.reject(error);
        }
        return Promise.resolve(result).then(() => {
          disposed = true;
        });
      },
      iterator() {
        return this;
      },
      [Symbol.iterator]() {
        return this;
      },
    };
  }
  let state = 0; // Created, Running, Suspended, Completed, Disposed
  let generator = null;

  function settled(step) {
    if (step.done) {
      state = 3;
      return __tsp_iterator_result(false, step.value);
    }
    state = 2;
    return __tsp_iterator_result(true, step.value);
  }

  function failed(error) {
    state = 3;
    throw error;
  }

  function isPromiseLike(value) {
    return value !== null && typeof value === "object" && typeof value.then === "function";
  }

  return {
    next() {
      if (state === 1) __tsp_trap("generator is already running");
      if (state === 4) return __tsp_iterator_result(false, undefined);
      if (state === 3) return __tsp_iterator_result(false, undefined);
      if (generator === null) generator = genFn();
      state = 1;
      let step;
      try {
        step = generator.next();
      } catch (error) {
        failed(error);
      }
      if (isPromiseLike(step)) {
        // Async generators return a promise for each step; adapt it to the
        // TSP IteratorResult enum once the step settles.
        return step.then(settled, failed);
      }
      return settled(step);
    },
    iterator() {
      return this;
    },
    [Symbol.iterator]() {
      return this;
    },
    dispose() {
      if (state === 1) __tsp_trap("cannot dispose a running generator");
      if (state === 0) {
        state = 4;
        return;
      }
      if (state === 2 && generator !== null) {
        state = 1;
        let result;
        try {
          result = generator.return();
        } catch (error) {
          state = 4;
          throw error;
        }
        if (isPromiseLike(result)) {
          return result.then(
            () => {
              state = 4;
            },
            (error) => {
              state = 4;
              throw error;
            },
          );
        }
        state = 4;
        return;
      }
      state = state === 3 ? 3 : 4;
    },
  };
}

async function* __tsp_delegate_async(value) {
  if (value === null || value === undefined) __tsp_trap("cannot delegate null or undefined");
  if (Array.isArray(value) || typeof value === "string") {
    for (const item of value) yield item;
    return;
  }
  const iterator = typeof value.iterator === "function"
    ? __tsp_call_method(value, "iterator", [])
    : value;
  let completed = false;
  try {
    while (true) {
      let step = await __tsp_call_method(iterator, "next", []);
      if (step && step.__tsp_enum === true) {
        step = {
          done: Number(step.tag) !== 0,
          value: step.payload.length > 0 ? step.payload[0] : undefined,
        };
      } else if (step && typeof step === "object") {
        step = { done: Boolean(step.done), value: step.value };
      } else {
        step = { done: Boolean(step), value: undefined };
      }
      if (step.done) {
        completed = true;
        return step.value;
      }
      yield step.value;
    }
  } finally {
    if (!completed) {
      await __tsp_call_method(iterator, "__tsp_dispose_if_present", []);
    }
  }
}

function* __tsp_delegate(value) {
  if (value === null || value === undefined) __tsp_trap("cannot delegate null or undefined");
  if (Array.isArray(value) || typeof value === "string") {
    for (const item of value) yield item;
    return;
  }
  const iterator = typeof value.iterator === "function"
    ? __tsp_call_method(value, "iterator", [])
    : value;
  let completed = false;
  try {
    while (true) {
      const step = __tsp_iterator_step(iterator);
      if (step.done) {
        completed = true;
        return step.value;
      }
      yield step.value;
    }
  } finally {
    if (!completed && iterator && typeof iterator.dispose === "function") {
      iterator.dispose();
    }
  }
}

function __tsp_iterator_step(iterator) {
  const step = __tsp_call_method(iterator, "next", []);
  if (step && step.__tsp_enum === true) {
    return {
      done: Number(step.tag) !== 0,
      value: step.payload.length > 0 ? step.payload[0] : undefined,
    };
  }
  return { done: Boolean(step.done), value: step.value };
}

function __tsp_iterate(iterable, callback) {
  if (iterable === null || iterable === undefined) __tsp_trap("cannot iterate null or undefined");
  if (typeof iterable === "string" || Array.isArray(iterable)) {
    let index = 0;
    for (const value of iterable) {
      callback(value, index);
      index += 1;
    }
    return;
  }
  if (typeof iterable.iterator === "function") {
    const iterator = __tsp_call_method(iterable, "iterator", []);
    let index = 0;
    while (true) {
      const step = __tsp_iterator_step(iterator);
      if (step.done) break;
      callback(step.value, index);
      index += 1;
    }
    return;
  }
  if (typeof iterable[Symbol.iterator] === "function") {
    let index = 0;
    for (const value of iterable) {
      callback(value, index);
      index += 1;
    }
    return;
  }
  __tsp_trap("value is not iterable");
}

function __tsp_to_array(iterable) {
  if (Array.isArray(iterable)) return iterable.slice();
  const values = [];
  __tsp_iterate(iterable, (value) => values.push(value));
  return values;
}


// Effectful generators distinguish ordinary user yields from a pending effect
// request. `next` returns either a TSP IteratorResult or a pending descriptor
// whose `iterator` is this wrapper, so a suspending consumer can drive it.
function __tsp_wrap_effect_generator(genFn, isAsync) {
  if (isAsync === true) {
    let generator = null;
    let finished = false;
    let disposed = false;
    let running = false;
    const wrapper = {
      async next(value) {
        if (disposed || finished) return __tsp_iterator_result(false, undefined);
        if (running) __tsp_trap("generator is already running");
        if (generator === null) generator = genFn();
        running = true;
        let step;
        try {
          step = await generator.next(value);
        } catch (error) {
          finished = true;
          throw error;
        } finally {
          running = false;
        }
        if (step.done) {
          finished = true;
          return __tsp_iterator_result(false, step.value);
        }
        if (step.value && step.value.__tsp_effect === 1) {
          return { __tsp_effect_pending: 1, effect: step.value, iterator: wrapper };
        }
        return __tsp_iterator_result(true, step.value);
      },
      async throw(error) {
        if (disposed || finished) throw error;
        if (running) __tsp_trap("generator is already running");
        if (generator === null) generator = genFn();
        running = true;
        let step;
        try {
          step = await generator.throw(error);
        } catch (caught) {
          finished = true;
          throw caught;
        } finally {
          running = false;
        }
        if (step.done) {
          finished = true;
          return __tsp_iterator_result(false, step.value);
        }
        if (step.value && step.value.__tsp_effect === 1) {
          return { __tsp_effect_pending: 1, effect: step.value, iterator: wrapper };
        }
        return __tsp_iterator_result(true, step.value);
      },
      async return(value) {
        if (disposed || finished) return __tsp_iterator_result(false, undefined);
        if (generator === null) {
          disposed = true;
          return __tsp_iterator_result(false, undefined);
        }
        if (running) __tsp_trap("cannot dispose a running generator");
        running = true;
        try {
          await generator.return(value);
        } finally {
          running = false;
          disposed = true;
          finished = true;
        }
        return __tsp_iterator_result(false, undefined);
      },
      dispose() {
        return this.return();
      },
      iterator() {
        return this;
      },
      [Symbol.iterator]() {
        return this;
      },
    };
    return wrapper;
  }
  let generator = null;
  let finished = false;
  let disposed = false;
  let running = false;
  const wrapper = {
    next(value) {
      if (disposed || finished) return __tsp_iterator_result(false, undefined);
      if (running) __tsp_trap("generator is already running");
      if (generator === null) generator = genFn();
      running = true;
      let step;
      try {
        step = generator.next(value);
      } catch (error) {
        finished = true;
        throw error;
      } finally {
        running = false;
      }
      if (step.done) {
        finished = true;
        return __tsp_iterator_result(false, step.value);
      }
      if (step.value && step.value.__tsp_effect === 1) {
        return { __tsp_effect_pending: 1, effect: step.value, iterator: wrapper };
      }
      return __tsp_iterator_result(true, step.value);
    },
    throw(error) {
      if (disposed || finished) throw error;
      if (running) __tsp_trap("generator is already running");
      if (generator === null) generator = genFn();
      running = true;
      let step;
      try {
        step = generator.throw(error);
      } catch (caught) {
        finished = true;
        throw caught;
      } finally {
        running = false;
      }
      if (step.done) {
        finished = true;
        return __tsp_iterator_result(false, step.value);
      }
      if (step.value && step.value.__tsp_effect === 1) {
        return { __tsp_effect_pending: 1, effect: step.value, iterator: wrapper };
      }
      return __tsp_iterator_result(true, step.value);
    },
    return(value) {
      if (disposed || finished) return __tsp_iterator_result(false, undefined);
      if (generator === null) {
        disposed = true;
        return __tsp_iterator_result(false, undefined);
      }
      if (running) __tsp_trap("cannot dispose a running generator");
      running = true;
      try {
        generator.return(value);
      } catch (error) {
        disposed = true;
        finished = true;
        throw error;
      } finally {
        running = false;
      }
      disposed = true;
      finished = true;
      return __tsp_iterator_result(false, undefined);
    },
    dispose() {
      return this.return();
    },
    iterator() {
      return this;
    },
    [Symbol.iterator]() {
      return this;
    },
  };
  return wrapper;
}
