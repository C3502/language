function __tsp_regexp_constructor(pattern, flags) {
  try {
    return new RegExp(String(pattern), flags === undefined ? "" : String(flags));
  } catch (error) {
    __tsp_trap(`invalid regular expression: ${error.message}`);
  }
}
__tsp_regexp_constructor.parse = function parse(pattern, flags) {
  return new Promise((resolve, reject) => {
    try {
      resolve(new RegExp(String(pattern), flags === undefined ? "" : String(flags)));
    } catch (error) {
      reject(new Error(`RegExp.parse failed: ${error.message}`));
    }
  });
};
__tsp_regexp_constructor.escape = function escape(text) {
  return String(text).replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
};

__tsp_std.RegExp = __tsp_regexp_constructor;
