// ----- Console output -----

const __tsp_console = {
  info(...values) {
    globalThis.console.log(...values.map(__tsp_str));
  },
  log(...values) {
    globalThis.console.log(...values.map(__tsp_str));
  },
  warn(...values) {
    globalThis.console.warn(...values.map(__tsp_str));
  },
  error(...values) {
    globalThis.console.error(...values.map(__tsp_str));
  },
};

__tsp_std.Console = __tsp_console;
