const __tsp_process = Object.freeze({
  getCurrentProcess() {
    return __tsp_process;
  },
  getArguments() {
    return globalThis.process ? globalThis.process.argv.slice(1) : [];
  },
  getEnvironmentVariable(name) {
    if (!globalThis.process || !globalThis.process.env) return undefined;
    const key = String(name);
    if (Object.prototype.hasOwnProperty.call(globalThis.process.env, key)) {
      return globalThis.process.env[key];
    }
    return undefined;
  },
  getCurrentWorkingDirectory() {
    return globalThis.process ? globalThis.process.cwd() : "";
  },
  exit(code = 0n) {
    globalThis.process.exit(__tsp_int_count(code, "exit code"));
  },
});


__tsp_std.Process = __tsp_process;
