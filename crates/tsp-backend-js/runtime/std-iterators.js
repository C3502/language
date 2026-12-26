const __tsp_iterator_namespace = {
  from(iterable) {
    if (iterable !== null && typeof iterable === "object" && typeof iterable.next === "function") return iterable;
    const values = __tsp_to_array(iterable);
    let index = 0;
    return {
      next() {
        if (index >= values.length) return __tsp_iterator_result(false, undefined);
        const value = values[index];
        index += 1;
        return __tsp_iterator_result(true, value);
      },
      iterator() {
        return this;
      },
    };
  },
  concat(...iterables) {
    const values = [];
    for (const iterable of iterables) {
      __tsp_iterate(iterable, (value) => values.push(value));
    }
    return __tsp_iterator_namespace.from(values);
  },
};

__tsp_std.Iterator = __tsp_iterator_namespace;
