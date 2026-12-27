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
  // TC39 RegExp.escape, evaluated over UTF-16 code units.  Do not delegate
  // to the host implementation: older Node versions differ and lone
  // surrogates must remain lossless.
  const input = String(text);
  let out = "";
  for (let index = 0; index < input.length; index += 1) {
    const unit = input.charCodeAt(index);
    const next = index + 1 < input.length ? input.charCodeAt(index + 1) : 0;
    if (unit >= 0xd800 && unit <= 0xdbff && next >= 0xdc00 && next <= 0xdfff) {
      out += input[index] + input[index + 1];
      index += 1;
      continue;
    }
    if (unit >= 0xd800 && unit <= 0xdfff) {
      out += `\\u${unit.toString(16).padStart(4, "0")}`;
      continue;
    }
    const ch = String.fromCharCode(unit);
    if (index === 0 && /[A-Za-z0-9]/.test(ch)) {
      out += `\\x${unit.toString(16).padStart(2, "0")}`;
    } else if ("^$\\.*+?()[]{}|/".includes(ch)) {
      out += `\\${ch}`;
    } else if (unit >= 0x09 && unit <= 0x0d) {
      out += ({
        0x09: "\\t",
        0x0a: "\\n",
        0x0b: "\\v",
        0x0c: "\\f",
        0x0d: "\\r",
      })[unit];
    } else if (
      unit === 0x20 ||
      unit === 0xa0 ||
      [0x2c, 0x2d, 0x3d, 0x3c, 0x3e, 0x23, 0x26, 0x21, 0x25, 0x3a,
        0x3b, 0x40, 0x7e, 0x27, 0x60, 0x22].includes(unit)
    ) {
      out += `\\x${unit.toString(16).padStart(2, "0")}`;
    } else if (
      unit === 0xfeff ||
      unit === 0x1680 ||
      (unit >= 0x2000 && unit <= 0x200a) ||
      unit === 0x202f ||
      unit === 0x205f ||
      unit === 0x3000 ||
      unit === 0x2028 ||
      unit === 0x2029
    ) {
      out += `\\u${unit.toString(16).padStart(4, "0")}`;
    } else {
      out += ch;
    }
  }
  return out;
};

__tsp_std.RegExp = __tsp_regexp_constructor;
