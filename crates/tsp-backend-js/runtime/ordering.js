function __tsp_ordering_value(order) {
  if (order !== null && order !== undefined && order.__tsp_enum === true) {
    return Number(order.tag);
  }
  if (typeof order === "bigint") return Number(order);
  if (typeof order === "number") return order;
  return 3;
}

function __tsp_ordering_to_comparison(order) {
  const value = __tsp_ordering_value(order);
  if (value === 0) return -1;
  if (value === 1) return 0;
  if (value === 2) return 1;
  return NaN;
}

function __tsp_cmp(left, right) {
  if (
    left !== null &&
    left !== undefined &&
    (typeof left === "object" || typeof left === "function") &&
    typeof left.compareTo === "function"
  ) {
    return __tsp_ordering_to_comparison(left.compareTo(right));
  }
  if (typeof left === "number" || typeof right === "number") {
    const a = Number(left);
    const b = Number(right);
    if (Number.isNaN(a) || Number.isNaN(b)) return NaN;
    if (a < b) return -1;
    if (a > b) return 1;
    return 0;
  }
  if (left === right) return 0;
  if (left < right) return -1;
  if (left > right) return 1;
  return 0;
}

