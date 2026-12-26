const __tsp_array_namespace = {
  from(items, mapper) {
    const values = __tsp_to_array(items);
    if (mapper === undefined) return values;
    const mapped = values.map((value, index) =>
      typeof mapper === "function" ? mapper(value, BigInt(index)) : value
    );
    if (mapped.some((value) => value !== null && typeof value === "object" && typeof value.then === "function")) {
      return Promise.all(mapped);
    }
    return mapped;
  },
};

__tsp_std.Array = __tsp_array_namespace;
