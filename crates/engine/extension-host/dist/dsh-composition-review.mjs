// trusted nonexecuting DSH composition reviewer; third-party notices: LICENSES.txt
var __create = Object.create;
var __defProp = Object.defineProperty;
var __getOwnPropDesc = Object.getOwnPropertyDescriptor;
var __getOwnPropNames = Object.getOwnPropertyNames;
var __getProtoOf = Object.getPrototypeOf;
var __hasOwnProp = Object.prototype.hasOwnProperty;
var __esm = (fn, res, err) => function __init() {
  if (err) throw err[0];
  try {
    return fn && (res = (0, fn[__getOwnPropNames(fn)[0]])(fn = 0)), res;
  } catch (e) {
    throw err = [e], e;
  }
};
var __commonJS = (cb, mod) => function __require() {
  try {
    return mod || (0, cb[__getOwnPropNames(cb)[0]])((mod = { exports: {} }).exports, mod), mod.exports;
  } catch (e) {
    throw mod = 0, e;
  }
};
var __export = (target, all) => {
  for (var name in all)
    __defProp(target, name, { get: all[name], enumerable: true });
};
var __copyProps = (to, from2, except, desc) => {
  if (from2 && typeof from2 === "object" || typeof from2 === "function") {
    for (let key of __getOwnPropNames(from2))
      if (!__hasOwnProp.call(to, key) && key !== except)
        __defProp(to, key, { get: () => from2[key], enumerable: !(desc = __getOwnPropDesc(from2, key)) || desc.enumerable });
  }
  return to;
};
var __toESM = (mod, isNodeMode, target) => (target = mod != null ? __create(__getProtoOf(mod)) : {}, __copyProps(
  // If the importer is in node compatibility mode or this is not an ESM
  // file that has been converted to a CommonJS file using a Babel-
  // compatible transform (i.e. "__esModule" has not been set), then set
  // "default" to the CommonJS "module.exports" for node compatibility.
  isNodeMode || !mod || !mod.__esModule ? __defProp(target, "default", { value: mod, enumerable: true }) : target,
  mod
));

// node_modules/@deepseek-ai/cosmokit/lib/index.js
function isNullable(value) {
  return value === null || value === void 0;
}
function isNonNullable(value) {
  return !isNullable(value);
}
function isPlainObject(data2) {
  return data2 && typeof data2 === "object" && !Array.isArray(data2);
}
function filterKeys(object, filter) {
  return Object.fromEntries(Object.entries(object).filter(([key, value]) => filter(key, value)));
}
function mapValues(object, transform) {
  return Object.fromEntries(Object.entries(object).map(([key, value]) => [key, transform(value, key)]));
}
function pick(source, keys, forced) {
  if (!keys) return { ...source };
  const result = {};
  for (const key of keys) if (forced || source[key] !== void 0) result[key] = source[key];
  return result;
}
function omit(source, keys) {
  if (!keys) return { ...source };
  const result = { ...source };
  for (const key of keys) Reflect.deleteProperty(result, key);
  return result;
}
function defineProperty(object, key, value) {
  return Object.defineProperty(object, key, {
    writable: true,
    value,
    enumerable: false
  });
}
function snapshot(value, ancestors = /* @__PURE__ */ new Set()) {
  if (typeof value === "function") throw new TypeError("volatile config cannot contain functions");
  if (value === null || typeof value !== "object") return value;
  if (ancestors.has(value)) throw new TypeError("volatile config cannot contain cycles");
  ancestors.add(value);
  try {
    if (Array.isArray(value)) return Object.freeze(value.map((item) => snapshot(item, ancestors)));
    if (Object.getPrototypeOf(value) !== Object.prototype && Object.getPrototypeOf(value) !== null) throw new TypeError("volatile config objects must be plain objects or arrays");
    return Object.freeze(Object.fromEntries(Object.entries(value).map(([key, item]) => [key, snapshot(item, ancestors)])));
  } finally {
    ancestors.delete(value);
  }
}
function createVolatile(value) {
  let current2 = snapshot(value);
  return Object.freeze({
    get: () => current2,
    [write]: (value2) => {
      current2 = value2;
    }
  });
}
function isVolatile(value) {
  return typeof value === "object" && value !== null && write in value;
}
function volatileEntries(value) {
  const ancestors = /* @__PURE__ */ new Set();
  function visit3(value2, path2) {
    if (isVolatile(value2)) return [{
      path: path2,
      ref: value2
    }];
    if (!value2 || typeof value2 !== "object" || ancestors.has(value2)) return [];
    if (!Array.isArray(value2) && Object.getPrototypeOf(value2) !== Object.prototype && Object.getPrototypeOf(value2) !== null) return [];
    ancestors.add(value2);
    try {
      return Object.entries(value2).flatMap(([key, child]) => visit3(child, [...path2, key]));
    } finally {
      ancestors.delete(value2);
    }
  }
  return visit3(value, []);
}
function updateVolatile(target, source) {
  target[write](source.get());
}
function is(type, value) {
  if (arguments.length === 1) return (value2) => is(type, value2);
  return type in globalThis && value instanceof globalThis[type] || Object.prototype.toString.call(value).slice(8, -1) === type;
}
function isArrayBufferLike(value) {
  return is("ArrayBuffer", value) || is("SharedArrayBuffer", value);
}
function isArrayBufferSource(value) {
  return isArrayBufferLike(value) || ArrayBuffer.isView(value);
}
function clone(source, refs = /* @__PURE__ */ new Map()) {
  if (!source || typeof source !== "object") return source;
  if (is("Date", source)) return new Date(source.valueOf());
  if (is("RegExp", source)) return new RegExp(source.source, source.flags);
  if (isArrayBufferLike(source)) return source.slice(0);
  if (ArrayBuffer.isView(source)) return source.buffer.slice(source.byteOffset, source.byteOffset + source.byteLength);
  const cached = refs.get(source);
  if (cached) return cached;
  if (Array.isArray(source)) {
    const result2 = [];
    refs.set(source, result2);
    source.forEach((value, index) => {
      result2[index] = Reflect.apply(clone, null, [value, refs]);
    });
    return result2;
  }
  const result = Object.create(Object.getPrototypeOf(source));
  refs.set(source, result);
  for (const key of Reflect.ownKeys(source)) {
    const descriptor2 = { ...Reflect.getOwnPropertyDescriptor(source, key) };
    if ("value" in descriptor2) descriptor2.value = Reflect.apply(clone, null, [descriptor2.value, refs]);
    Reflect.defineProperty(result, key, descriptor2);
  }
  return result;
}
function deepEqual(a, b, strict) {
  const ancestors = /* @__PURE__ */ new Set();
  function compare(a2, b2) {
    if (a2 === b2) return true;
    if (isVolatile(a2) || isVolatile(b2)) return isVolatile(a2) && isVolatile(b2);
    if (!strict && isNullable(a2) && isNullable(b2)) return true;
    if (typeof a2 !== typeof b2 || typeof a2 !== "object" || !a2 || !b2) return false;
    if (ancestors.has(a2)) return false;
    function check(test, then) {
      return test(a2) ? test(b2) ? then(a2, b2) : false : test(b2) ? false : void 0;
    }
    ancestors.add(a2);
    try {
      return check(Array.isArray, (a3, b3) => {
        if (a3.length !== b3.length) return false;
        for (let index = 0; index < a3.length; index++) if (!compare(a3[index], b3[index])) return false;
        return true;
      }) ?? check(is("Date"), (a3, b3) => a3.valueOf() === b3.valueOf()) ?? check(is("URL"), (a3, b3) => a3.href === b3.href) ?? check(is("RegExp"), (a3, b3) => a3.source === b3.source && a3.flags === b3.flags) ?? check(isArrayBufferLike, (a3, b3) => {
        if (a3.byteLength !== b3.byteLength) return false;
        const viewA = new Uint8Array(a3);
        const viewB = new Uint8Array(b3);
        for (let i2 = 0; i2 < viewA.length; i2++) if (viewA[i2] !== viewB[i2]) return false;
        return true;
      }) ?? ((!strict || [a2, b2].every((value) => Object.getPrototypeOf(value) === Object.prototype || Object.getPrototypeOf(value) === null)) && Object.keys({
        ...a2,
        ...b2
      }).every((key) => compare(a2[key], b2[key])));
    } finally {
      ancestors.delete(a2);
    }
  }
  return compare(a, b);
}
function tokenize(source, delimiters, delimiter) {
  const output = [];
  let state = 0;
  for (let i2 = 0; i2 < source.length; i2++) {
    const code = source.charCodeAt(i2);
    if (code >= 65 && code <= 90) {
      if (state === 1) {
        const next = source.charCodeAt(i2 + 1);
        if (next >= 97 && next <= 122) output.push(delimiter);
        output.push(code + 32);
      } else {
        if (state !== 0) output.push(delimiter);
        output.push(code + 32);
      }
      state = 1;
    } else if (code >= 97 && code <= 122) {
      output.push(code);
      state = 2;
    } else if (delimiters.includes(code)) {
      if (state !== 0) output.push(delimiter);
      state = 0;
    } else output.push(code);
  }
  return String.fromCharCode(...output);
}
function paramCase(source) {
  return tokenize(source, [45, 95], 45);
}
var write, Binary, base64ToArrayBuffer, arrayBufferToBase64, hexToArrayBuffer, arrayBufferToHex, hyphenate, Time;
var init_lib = __esm({
  "node_modules/@deepseek-ai/cosmokit/lib/index.js"() {
    write = /* @__PURE__ */ Symbol.for("cosmokit.volatile.write");
    (function(Binary2) {
      Binary2.is = isArrayBufferLike;
      Binary2.isSource = isArrayBufferSource;
      function fromSource(source) {
        if (ArrayBuffer.isView(source)) return source.buffer.slice(source.byteOffset, source.byteOffset + source.byteLength);
        else return source;
      }
      Binary2.fromSource = fromSource;
      function toBase64(source) {
        source = fromSource(source);
        if (typeof Buffer !== "undefined") return Buffer.from(source).toString("base64");
        let binary2 = "";
        const bytes = new Uint8Array(source);
        for (let i2 = 0; i2 < bytes.byteLength; i2++) binary2 += String.fromCharCode(bytes[i2]);
        return btoa(binary2);
      }
      Binary2.toBase64 = toBase64;
      function fromBase64(source) {
        if (typeof Buffer !== "undefined") return fromSource(Buffer.from(source, "base64"));
        return Uint8Array.from(atob(source), (c) => c.charCodeAt(0));
      }
      Binary2.fromBase64 = fromBase64;
      function toHex(source) {
        source = fromSource(source);
        if (typeof Buffer !== "undefined") return Buffer.from(source).toString("hex");
        return Array.from(new Uint8Array(source), (byte) => byte.toString(16).padStart(2, "0")).join("");
      }
      Binary2.toHex = toHex;
      function fromHex(source) {
        if (typeof Buffer !== "undefined") return fromSource(Buffer.from(source, "hex"));
        const hex = source.length % 2 === 0 ? source : source.slice(0, source.length - 1);
        const buffer = [];
        for (let i2 = 0; i2 < hex.length; i2 += 2) buffer.push(parseInt(`${hex[i2]}${hex[i2 + 1]}`, 16));
        return Uint8Array.from(buffer).buffer;
      }
      Binary2.fromHex = fromHex;
    })(Binary || (Binary = {}));
    base64ToArrayBuffer = Binary.fromBase64;
    arrayBufferToBase64 = Binary.toBase64;
    hexToArrayBuffer = Binary.fromHex;
    arrayBufferToHex = Binary.toHex;
    hyphenate = paramCase;
    (function(Time2) {
      Time2.millisecond = 1;
      Time2.second = 1e3;
      Time2.minute = Time2.second * 60;
      Time2.hour = Time2.minute * 60;
      Time2.day = Time2.hour * 24;
      Time2.week = Time2.day * 7;
      let timezoneOffset = (/* @__PURE__ */ new Date()).getTimezoneOffset();
      function setTimezoneOffset(offset2) {
        timezoneOffset = offset2;
      }
      Time2.setTimezoneOffset = setTimezoneOffset;
      function getTimezoneOffset() {
        return timezoneOffset;
      }
      Time2.getTimezoneOffset = getTimezoneOffset;
      function getDateNumber(date2 = /* @__PURE__ */ new Date(), offset2) {
        if (typeof date2 === "number") date2 = new Date(date2);
        if (offset2 === void 0) offset2 = timezoneOffset;
        return Math.floor((date2.valueOf() / Time2.minute - offset2) / 1440);
      }
      Time2.getDateNumber = getDateNumber;
      function fromDateNumber(value, offset2) {
        const date2 = new Date(value * Time2.day);
        if (offset2 === void 0) offset2 = timezoneOffset;
        return new Date(+date2 + offset2 * Time2.minute);
      }
      Time2.fromDateNumber = fromDateNumber;
      const numeric = /\d+(?:\.\d+)?/.source;
      const timeRegExp = new RegExp(`^${[
        "w(?:eek(?:s)?)?",
        "d(?:ay(?:s)?)?",
        "h(?:our(?:s)?)?",
        "m(?:in(?:ute)?(?:s)?)?",
        "s(?:ec(?:ond)?(?:s)?)?"
      ].map((unit) => `(${numeric}${unit})?`).join("")}$`);
      function parseTime(source) {
        const capture = timeRegExp.exec(source);
        if (!capture) return 0;
        return (parseFloat(capture[1]) * Time2.week || 0) + (parseFloat(capture[2]) * Time2.day || 0) + (parseFloat(capture[3]) * Time2.hour || 0) + (parseFloat(capture[4]) * Time2.minute || 0) + (parseFloat(capture[5]) * Time2.second || 0);
      }
      Time2.parseTime = parseTime;
      function parseDate(date2) {
        const parsed = parseTime(date2);
        if (parsed) date2 = Date.now() + parsed;
        else if (/^\d{1,2}(:\d{1,2}){1,2}$/.test(date2)) date2 = `${(/* @__PURE__ */ new Date()).toLocaleDateString()}-${date2}`;
        else if (/^\d{1,2}-\d{1,2}-\d{1,2}(:\d{1,2}){1,2}$/.test(date2)) date2 = `${(/* @__PURE__ */ new Date()).getFullYear()}-${date2}`;
        return date2 ? new Date(date2) : /* @__PURE__ */ new Date();
      }
      Time2.parseDate = parseDate;
      function format(ms) {
        const abs = Math.abs(ms);
        if (abs >= Time2.day - Time2.hour / 2) return Math.round(ms / Time2.day) + "d";
        else if (abs >= Time2.hour - Time2.minute / 2) return Math.round(ms / Time2.hour) + "h";
        else if (abs >= Time2.minute - Time2.second / 2) return Math.round(ms / Time2.minute) + "m";
        else if (abs >= Time2.second) return Math.round(ms / Time2.second) + "s";
        return ms + "ms";
      }
      Time2.format = format;
      function toDigits(source, length = 2) {
        return source.toString().padStart(length, "0");
      }
      Time2.toDigits = toDigits;
      function template(template2, time = /* @__PURE__ */ new Date()) {
        return template2.replace("yyyy", time.getFullYear().toString()).replace("yy", time.getFullYear().toString().slice(2)).replace("MM", toDigits(time.getMonth() + 1)).replace("dd", toDigits(time.getDate())).replace("hh", toDigits(time.getHours())).replace("mm", toDigits(time.getMinutes())).replace("ss", toDigits(time.getSeconds())).replace("SSS", toDigits(time.getMilliseconds(), 3));
      }
      Time2.template = template;
    })(Time || (Time = {}));
  }
});

// node_modules/@deepseek-ai/cordis/lib/index.js
function isConstructor(func) {
  if (!func.prototype) return false;
  if (func instanceof GeneratorFunction) return false;
  if (AsyncGeneratorFunction !== Function && func instanceof AsyncGeneratorFunction) return false;
  return true;
}
function joinPrototype(proto1, proto2) {
  if (proto1 === Object.prototype) return proto2;
  const result = Object.create(joinPrototype(Object.getPrototypeOf(proto1), proto2));
  for (const key of Reflect.ownKeys(proto1)) Object.defineProperty(result, key, Object.getOwnPropertyDescriptor(proto1, key));
  return result;
}
function isObject(value) {
  return value && (typeof value === "object" || typeof value === "function");
}
function getPropertyDescriptor(target, prop) {
  let proto = target;
  while (proto) {
    const desc = Reflect.getOwnPropertyDescriptor(proto, prop);
    if (desc) return desc;
    proto = Object.getPrototypeOf(proto);
  }
}
function getTraceable(ctx, value) {
  if (!isObject(value)) return value;
  if (Object.hasOwn(value, symbols.shadow)) return Object.getPrototypeOf(value);
  const tracker = value[symbols.tracker];
  if (!tracker) return value;
  return createTraceable(ctx, value, tracker);
}
function withProps(target, props) {
  if (!props) return target;
  return new Proxy(target, {
    get: (target2, prop, receiver) => {
      if (prop in props && prop !== "constructor") return Reflect.get(props, prop, receiver);
      return Reflect.get(target2, prop, receiver);
    },
    set: (target2, prop, value, receiver) => {
      if (prop in props && prop !== "constructor") return Reflect.set(props, prop, value, receiver);
      return Reflect.set(target2, prop, value, receiver);
    }
  });
}
function withProp(target, prop, value) {
  return withProps(target, Object.defineProperty(/* @__PURE__ */ Object.create(null), prop, {
    value,
    writable: false
  }));
}
function createShadow(useSite, target, property2, receiver) {
  if (!property2) return receiver;
  const value = getPropertyDescriptor(target, property2)?.value;
  if (!value) return receiver;
  const defSite = value[symbols.shadow] ?? value;
  return withProp(receiver, property2, useSite.extend({ [symbols.shadow]: defSite }));
}
function createShadowMethod(ctx, value, outer, shadow) {
  return new Proxy(value, { apply: (target, thisArg, args) => {
    if (thisArg === outer) thisArg = shadow;
    return getTraceable(ctx, Reflect.apply(target, thisArg, args));
  } });
}
function createTraceable(ctx, value, tracker) {
  const defSite = ctx[symbols.shadow] ?? ctx;
  const useSite = ctx[symbols.shadow] ? Object.getPrototypeOf(ctx) : ctx;
  const proxy = new Proxy(value, {
    get: (target, prop, receiver) => {
      if (prop === symbols.original) return target;
      if (prop === symbols.caller) return defSite;
      if (prop === tracker.property) return useSite;
      if (typeof prop === "symbol") return Reflect.get(target, prop, receiver);
      const associated = tracker.associate && normalizeServiceName(`${tracker.associate}:${prop}`);
      if (associated && useSite.reflect.props[associated]) return Reflect.get(ctx, associated, withProp(ctx, symbols.receiver, receiver));
      let shadow, innerValue;
      const desc = getPropertyDescriptor(target, prop);
      if (desc && "value" in desc) innerValue = desc.value;
      else {
        shadow = createShadow(useSite, target, tracker.property, receiver);
        innerValue = Reflect.get(target, prop, shadow);
      }
      const innerTracker = innerValue?.[symbols.tracker];
      if (innerTracker) return createTraceable(useSite, innerValue, innerTracker);
      else if (!tracker.noShadow && typeof innerValue === "function") {
        shadow ??= createShadow(useSite, target, tracker.property, receiver);
        return createShadowMethod(useSite, innerValue, receiver, shadow);
      } else return innerValue;
    },
    set: (target, prop, value2, receiver) => {
      if (prop === symbols.original) return false;
      if (prop === symbols.caller) return false;
      if (prop === tracker.property) return false;
      if (typeof prop === "symbol") return Reflect.set(target, prop, value2, receiver);
      const associated = tracker.associate && normalizeServiceName(`${tracker.associate}:${prop}`);
      if (associated && useSite.reflect.props[associated]) return Reflect.set(ctx, associated, value2, withProp(ctx, symbols.receiver, receiver));
      const shadow = createShadow(useSite, target, tracker.property, receiver);
      return Reflect.set(target, prop, value2, shadow);
    },
    apply: (target, thisArg, args) => {
      return applyTraceable(tracker.noShadow ? proxy : createShadow(useSite, target, tracker.property, proxy), target, thisArg, args);
    }
  });
  return proxy;
}
function applyTraceable(proxy, value, thisArg, args) {
  if (!value[symbols.invoke]) return Reflect.apply(value, thisArg, args);
  return value[symbols.invoke].apply(proxy, args);
}
function createCallable(name, proto, tracker) {
  const self = function(...args) {
    const proxy = createTraceable(self["ctx"], self, tracker);
    return Reflect.apply(proxy, this, args);
  };
  defineProperty(self, "name", name);
  return Object.setPrototypeOf(self, proto);
}
function handleError(info, reason, getOuterStack) {
  const innerLines = info.error.stack.split("\n");
  if (typeof reason?.stack !== "string") {
    const outerError = new Error(reason);
    const lines2 = outerError.stack.split("\n");
    lines2.splice(1, Infinity, ...getOuterStack());
    outerError.stack = lines2.join("\n");
    throw outerError;
  }
  const lines = reason.stack.split("\n");
  let index = lines.indexOf(innerLines[2]);
  if (index === -1) throw reason;
  index -= info.offset;
  while (index > 0) {
    if (!lines[index - 1].endsWith(" (<anonymous>)")) break;
    index -= 1;
  }
  lines.splice(index, Infinity, ...getOuterStack());
  reason.stack = lines.join("\n");
  throw reason;
}
function composeError(callback, getOuterStack = buildOuterStack()) {
  const info = {
    offset: 1,
    error: /* @__PURE__ */ new Error()
  };
  try {
    const result = callback(info);
    if (isObject(result) && "then" in result) return result.then(void 0, (reason) => handleError(info, reason, getOuterStack));
    else return result;
  } catch (reason) {
    handleError(info, reason, getOuterStack);
  }
}
function buildOuterStack(offset2 = 0) {
  const outerError = /* @__PURE__ */ new Error();
  return () => outerError.stack.split("\n").slice(3 + offset2);
}
function normalizeServiceName(name) {
  return name.includes(".") ? name.replaceAll(".", ":") : name;
}
function resolveConfig(runtime, config) {
  if (!runtime.Config) return config;
  const result = runtime.Config["~standard"].validate(config);
  if ("then" in result) throw new TypeError("Async config validation is not supported");
  if (result.issues) throw new ValidationError(result.issues);
  else return result.value;
}
function runDisposable(dispose) {
  const result = dispose();
  return effectInertia.get(dispose)?.() ?? result;
}
function emitPluginDisposed(context, fiber) {
  const args = ["internal/plugin", fiber];
  let callbacks;
  try {
    callbacks = context.events.dispatch("emit", args);
  } catch (error) {
    context.logger.error(error);
    return;
  }
  for (const callback of callbacks) try {
    const returned = callback(...args);
    Promise.resolve(returned).catch((error) => context.logger.error(error));
  } catch (error) {
    context.logger.error(error);
  }
}
function isBailed(value) {
  return value !== null && value !== false && value !== void 0;
}
function aggregate(name, errors) {
  if (!errors.length) return;
  const label2 = typeof name === "symbol" ? String(name) : `"${name}"`;
  throw new AggregateError(errors, `one or more listeners of event ${label2} failed`);
}
function enhanceAccessError(placeholder) {
  const error = new Error(placeholder.message);
  const lines = error.stack.split("\n");
  lines.splice(0, 3, `Error: ${error.message}`);
  error.stack = lines.join("\n");
  return error;
}
function createAccessError(message) {
  const error = Object.create(Error.prototype);
  error.message = message;
  return error;
}
function isSpecialProperty(prop) {
  return typeof prop === "symbol" || RESERVED_WORDS.includes(prop) || parseInt(prop).toString() === prop || prop.startsWith("_");
}
function locate(ctx, name) {
  name = normalizeServiceName(name);
  const key = ctx[symbols.isolate][name];
  let table = ctx[symbols.isolate];
  let fiber = ctx.fiber;
  while (true) {
    let impl;
    for (const provision of fiber.provisions) if (provision.name === name && provision.ctx[symbols.isolate][name] === key) impl = provision;
    if (impl) return { impl };
    while (table !== fiber.ctx[symbols.isolate]) {
      if (!table || Object.hasOwn(table, name)) return;
      table = Object.getPrototypeOf(table);
    }
    impl = fiber.committed?.[name];
    if (impl || name in fiber.inject) return {
      fiber,
      impl
    };
    if (!fiber.runtime) return;
    fiber = fiber.parent.fiber;
  }
}
function isAggregateError(error) {
  return error instanceof Error && Array.isArray(error["errors"]);
}
function isApplicable(object) {
  return object && typeof object === "object" && typeof object.apply === "function";
}
function Inject(name, config) {
  return function(value, decorator) {
    if (decorator.kind === "class") {
      if (!Object.hasOwn(value, "inject")) {
        defineProperty(value, "inject", Object.create(Object.getPrototypeOf(value).inject ?? null));
        defineProperty(value.inject, symbols.checkProto, true);
      }
      value.inject[name] = config;
    } else if (decorator.kind === "method") {
      const inject = (value[symbols.decorator] ??= {}).inject ??= /* @__PURE__ */ Object.create(null);
      inject[name] = config;
      decorator.addInitializer(function() {
        const property2 = this[symbols.tracker]?.property;
        (this[symbols.initHooks] ??= []).push(() => {
          this.ctx.inject(inject, (ctx) => {
            return value.call(property2 ? withProps(this, { [property2]: ctx }) : this);
          });
        });
      });
    } else throw new Error("@Inject() can only be used on class or class methods");
  };
}
var DisposableList, symbols, GeneratorFunction, AsyncGeneratorFunction, kValidationError, ValidationError, effectInertia, CordisError, INACTIVE, Fiber, EventsService, RESERVED_WORDS, NamespaceHandler, ReflectService, Service, defaultFormatters, Logger, c16, c256, LoggerService, RegistryService, Context;
var init_lib2 = __esm({
  "node_modules/@deepseek-ai/cordis/lib/index.js"() {
    init_lib();
    DisposableList = class {
      sn = 0;
      map = /* @__PURE__ */ new Map();
      weak = /* @__PURE__ */ new WeakMap();
      get length() {
        return this.map.size;
      }
      push(value) {
        const sn = ++this.sn;
        this.map.set(sn, value);
        this.weak.set(value, sn);
        return () => this.map.delete(sn);
      }
      delete(value) {
        const sn = this.weak.get(value);
        if (!sn) return false;
        return this.map.delete(sn);
      }
      clear() {
        const values = [...this.map.values()];
        this.map.clear();
        return values.reverse();
      }
      [Symbol.iterator]() {
        return this.map.values();
      }
      [/* @__PURE__ */ Symbol.for("nodejs.util.inspect.custom")]() {
        return [...this];
      }
    };
    symbols = {
      shadow: /* @__PURE__ */ Symbol.for("cordis.shadow"),
      caller: /* @__PURE__ */ Symbol.for("cordis.caller"),
      receiver: /* @__PURE__ */ Symbol.for("cordis.receiver"),
      original: /* @__PURE__ */ Symbol.for("cordis.original"),
      decorator: /* @__PURE__ */ Symbol.for("cordis.decorator"),
      initHooks: /* @__PURE__ */ Symbol.for("cordis.initHooks"),
      checkProto: /* @__PURE__ */ Symbol.for("cordis.checkProto"),
      root: /* @__PURE__ */ Symbol.for("cordis.root"),
      effect: /* @__PURE__ */ Symbol.for("cordis.effect"),
      filter: /* @__PURE__ */ Symbol.for("cordis.filter"),
      isolate: /* @__PURE__ */ Symbol.for("cordis.isolate"),
      intercept: /* @__PURE__ */ Symbol.for("cordis.intercept"),
      init: /* @__PURE__ */ Symbol.for("cordis.init"),
      check: /* @__PURE__ */ Symbol.for("cordis.check"),
      invoke: /* @__PURE__ */ Symbol.for("cordis.invoke"),
      metadata: /* @__PURE__ */ Symbol.for("cordis.metadata"),
      extend: /* @__PURE__ */ Symbol.for("cordis.extend"),
      tracker: /* @__PURE__ */ Symbol.for("cordis.tracker"),
      mergeIntercept: /* @__PURE__ */ Symbol.for("cordis.mergeIntercept"),
      resolveIntercept: /* @__PURE__ */ Symbol.for("cordis.resolveIntercept")
    };
    GeneratorFunction = function* () {
    }.constructor;
    AsyncGeneratorFunction = async function* () {
    }.constructor;
    kValidationError = /* @__PURE__ */ Symbol.for("ValidationError");
    ValidationError = class ValidationError2 extends TypeError {
      issues;
      name = "ValidationError";
      /**
      * Build the aggregated message from schema issues.
      *
      * @param issues — the standard-schema issues, one message line each.
      */
      constructor(issues) {
        super(`invalid config:
` + issues.map((issue) => {
          if (issue.path?.length) return `  - ${issue.message} (at ${ValidationError2.formatPath(issue.path)})`;
          else return `  - ${issue.message}`;
        }).join("\n"));
        this.issues = issues;
      }
      /**
      * Test whether a value is a config `ValidationError`, including one from another copy of Cordis.
      *
      * @param error — the value to test.
      * @returns `true` if `error` carries the global validation-error brand.
      */
      static is(error) {
        return !!error?.[kValidationError];
      }
      /**
      * Convert an issue path to plain property keys.
      *
      * @param path — the standard-schema issue path; segments may be `{ key }` objects.
      * @returns the property keys, or an empty array when the issue has no path.
      */
      static normalizePath(path2 = []) {
        return path2.map((segment) => typeof segment === "object" ? segment.key : segment);
      }
      /**
      * Format an issue path as a dotted string.
      *
      * @param path — the standard-schema issue path.
      * @returns the keys joined with `.`.
      */
      static formatPath(path2) {
        return ValidationError2.normalizePath(path2).map(String).join(".");
      }
    };
    Object.defineProperty(ValidationError.prototype, kValidationError, { value: true });
    effectInertia = /* @__PURE__ */ new WeakMap();
    CordisError = class CordisError2 extends Error {
      code;
      /**
      * @param code — the stable error code; also the default message.
      * @param message — optional human-readable override.
      */
      constructor(code, message) {
        super(message ?? CordisError2.Code[code]);
        this.code = code;
      }
    };
    (function(CordisError3) {
      CordisError3.Code = { INACTIVE_EFFECT: "cannot create effect on inactive context" };
    })(CordisError || (CordisError = {}));
    INACTIVE = "__INACTIVE__";
    Fiber = class {
      parent;
      inject;
      runtime;
      /** Unique id within the registry; 0 for the root fiber, `null` once disposed. */
      uid;
      /** The context this fiber's plugin runs in (extends the parent context). */
      ctx;
      /** Raw plugin input retained for the next activation. */
      config;
      /** Current lifecycle state; transitions emit `internal/status`. */
      state = 0;
      /** Dispose this fiber: unload the plugin, then settle once cleanup finished. */
      dispose;
      /** Required implementations retained through dependent teardown. */
      committed;
      /** Service implementations owned by this fiber, including isolated provisions. */
      provisions = /* @__PURE__ */ new Set();
      /** The in-flight load/unload transition, if one is currently running. */
      inertia;
      _hooks = /* @__PURE__ */ Object.create(null);
      _disposables = new DisposableList();
      context;
      _error;
      _execution;
      _revision = 0;
      _configRevision = 0;
      _effectiveConfig;
      _runner;
      _store = /* @__PURE__ */ Object.create(null);
      _release;
      /**
      * Create a fiber. Plugin authors normally obtain fibers from `ctx.plugin()`
      * rather than constructing them directly.
      *
      * @param parent — the context the plugin was loaded from.
      * @param config — raw config, validated against the runtime's schema.
      * @param inject — resolved dependency map (service name → intercept config).
      * @param runtime — the shared plugin runtime, or `null` for the root fiber.
      * @param getOuterStack — captures the caller stack for effect diagnostics.
      */
      constructor(parent, config, inject, runtime, getOuterStack) {
        this.parent = parent;
        this.inject = inject;
        this.runtime = runtime;
        this.config = config;
        const collect = (dispose) => {
          this._disposables.push(dispose);
        };
        if (runtime) {
          this.uid = parent.registry.counter;
          this.ctx = this.context = parent.extend({ fiber: this });
          this._runner = {
            epoch: INACTIVE,
            getOuterStack,
            execute: function() {
              const config2 = this.resolveConfig(this.config);
              this._effectiveConfig = config2;
              if (isConstructor(runtime.callback)) {
                const instance = new runtime.callback(this.ctx, config2);
                for (const hook of instance?.[symbols.initHooks] ?? []) hook();
                return instance?.[symbols.init]?.();
              } else return runtime.callback(this.ctx, config2);
            },
            collect
          };
          this.dispose = parent.fiber.effect(() => {
            const remove = runtime.fibers.push(this);
            return async () => {
              this.uid = null;
              emitPluginDisposed(this.context, this);
              if (this.ctx.registry.has(runtime.callback)) {
                remove();
                if (!runtime.fibers.length) this.ctx.registry.delete(runtime.callback);
              }
              this._setEpoch(INACTIVE);
              if (!this.inertia) this._updateState(() => {
                this.inertia = this._unload();
                return 5;
              });
              while (this.inertia) await this.inertia;
              this._updateState(() => {
              });
            };
          }, "ctx.plugin()");
          try {
            this.context.emit("internal/plugin", this);
          } catch (error) {
            Promise.resolve(this.dispose()).catch((reason) => this.ctx.logger.error(reason));
            throw error;
          }
          if (this.uid !== null && parent.fiber.state !== 5) {
            for (const name of Object.keys(this.inject)) this._checkImpl(name);
            this._refresh();
          }
        } else {
          this.uid = 0;
          this.ctx = this.context = parent;
          this.state = 2;
          this.committed = /* @__PURE__ */ Object.create(null);
          this._runner = {
            epoch: "0",
            getOuterStack,
            execute: () => {
            },
            collect
          };
          this.dispose = () => this.restart();
        }
      }
      /** The plugin's display name, inherited from the nearest named ancestor, else `'root'`. */
      get name() {
        let fiber = this;
        do {
          if (fiber.runtime?.name) return fiber.runtime.name;
          fiber = fiber.parent.fiber;
        } while (fiber !== fiber.parent.fiber);
        return "root";
      }
      /**
      * Throw if the fiber has already been disposed.
      *
      * @returns nothing when the fiber is still active.
      * @throws {CordisError} `INACTIVE_EFFECT` when the fiber's uid has been cleared.
      */
      assertActive() {
        if (this.uid !== null) return;
        throw new CordisError("INACTIVE_EFFECT");
      }
      get _isRunning() {
        return this.uid !== null && (this.state === 1 || this.state === 2);
      }
      /**
      * Abort signal for this fiber, aborted when the fiber starts unloading.
      */
      get signal() {
        const fiber = this.ctx.fiber;
        if (!fiber._isRunning) return AbortSignal.abort();
        const execution = fiber._execution ??= { tasks: /* @__PURE__ */ new Set() };
        return (execution.controller ??= new AbortController()).signal;
      }
      /**
      * Run `callback` as an active task on this fiber, delaying effect disposal during unloading until the task settles.
      *
      * @param callback — the task body, invoked immediately.
      * @returns a promise for the task's result.
      * @throws {CordisError} `INACTIVE_EFFECT` when the fiber is not running.
      */
      task(callback) {
        const fiber = this.ctx.fiber;
        if (!fiber._isRunning) throw new CordisError("INACTIVE_EFFECT");
        const execution = fiber._execution ??= { tasks: /* @__PURE__ */ new Set() };
        const promise = Promise.resolve(callback()).finally(() => execution.tasks.delete(promise));
        execution.tasks.add(promise);
        return promise;
      }
      _execute(runner) {
        const oldEpoch = runner.epoch;
        return composeError((info) => {
          const safeCollect = (dispose) => {
            if (typeof dispose === "function") runner.collect(dispose);
            else if (!isNullable(dispose)) throw new TypeError("Invalid effect");
          };
          const effect = runner.execute.call(this);
          if (typeof effect === "function") return runner.collect(effect);
          else if (isNullable(effect)) {
          } else if (!isObject(effect)) throw new TypeError("Invalid effect");
          else if ("then" in effect) return effect.then(safeCollect);
          else if (Symbol.iterator in effect) {
            info.error = /* @__PURE__ */ new Error();
            const iter = effect[Symbol.iterator]();
            while (true) {
              const result = iter.next();
              safeCollect(result.value);
              if (result.done) return;
            }
          } else if (Symbol.asyncIterator in effect) {
            const iter = effect[Symbol.asyncIterator]();
            return (async () => {
              await Promise.resolve();
              info.error = /* @__PURE__ */ new Error();
              while (true) {
                if (runner.epoch !== oldEpoch) return;
                const result = await iter.next();
                safeCollect(result.value);
                if (result.done) return;
              }
            })();
          } else throw new TypeError("Invalid effect");
        }, runner.getOuterStack);
      }
      effect(execute, label2 = "anonymous") {
        this.assertActive();
        if (this.state === 5) throw new CordisError("INACTIVE_EFFECT");
        const disposables = [];
        let disposing = false;
        let disposalTask;
        const dispose = () => {
          if (disposing) return disposalTask;
          disposing = true;
          let task2;
          for (const disposable of disposables.splice(0).reverse()) if (task2) task2 = task2.then(() => runDisposable(disposable));
          else {
            const result = runDisposable(disposable);
            if (isObject(result) && "then" in result) task2 = result;
          }
          return disposalTask = task2;
        };
        const meta = {
          label: label2,
          children: []
        };
        const runner = {
          execute,
          epoch: true,
          collect: (dispose2) => {
            disposables.push(dispose2);
            this._disposables.delete(dispose2);
            if (dispose2[symbols.effect]) meta.children.push(dispose2[symbols.effect]);
          },
          getOuterStack: buildOuterStack()
        };
        let task;
        let executing = true;
        let resolveSetup;
        let rejectSetup;
        let setupBarrier;
        let setupFailed = false;
        let inFlight;
        let removeWrapper = () => false;
        const waitForSetup = () => {
          setupBarrier ??= new Promise((resolve9, reject) => {
            resolveSetup = resolve9;
            rejectSetup = reject;
          });
          return setupBarrier;
        };
        const disposeAfter = (setup) => {
          return Promise.resolve(setup).then(() => dispose(), async (reason) => {
            await dispose();
            throw reason;
          });
        };
        const finalizeDisposal = (callback) => {
          let result;
          try {
            result = callback();
          } catch (error) {
            removeWrapper();
            throw error;
          }
          if (isObject(result) && "then" in result) {
            const pending = Promise.resolve(result).finally(() => {
              removeWrapper();
              if (inFlight === pending) inFlight = void 0;
            });
            return inFlight = pending;
          }
          removeWrapper();
          return result;
        };
        const wrapper = defineProperty(() => {
          if (!runner.epoch) return setupFailed ? inFlight : void 0;
          runner.epoch = false;
          return finalizeDisposal(() => {
            if (executing) return disposeAfter(waitForSetup());
            return task ? disposeAfter(task) : dispose();
          });
        }, symbols.effect, meta);
        effectInertia.set(wrapper, () => inFlight);
        removeWrapper = this._disposables.push(wrapper);
        try {
          task = this._execute(runner);
        } catch (reason) {
          executing = false;
          setupFailed = true;
          runner.epoch = false;
          let cleanup;
          try {
            cleanup = finalizeDisposal(dispose);
          } finally {
            rejectSetup?.(reason);
          }
          if (isObject(cleanup) && "then" in cleanup) cleanup.catch((error) => this.ctx.logger.error(error));
          throw reason;
        }
        executing = false;
        if (setupBarrier) Promise.resolve(task).then(resolveSetup, rejectSetup);
        task?.catch(() => {
          if (!runner.epoch) return dispose();
          return finalizeDisposal(dispose);
        }).catch((error) => this.ctx.logger.error(error));
        const disposeAsync = () => {
          if (!runner.epoch) return;
          runner.epoch = false;
          return finalizeDisposal(dispose);
        };
        wrapper.then = async (onFulfilled, onRejected) => {
          return Promise.resolve(task).then(() => disposeAsync).then(onFulfilled, onRejected);
        };
        return wrapper;
      }
      /**
      * Return metadata for currently registered effects.
      *
      * @returns one {@link EffectMeta} tree per labeled live effect.
      */
      getEffects() {
        return [...this._disposables].map((dispose) => dispose[symbols.effect]).filter(Boolean);
      }
      _getState() {
        if (this.uid === null) return 4;
        if (this._error) return 3;
        if (this._runner.epoch !== INACTIVE) return 2;
        return 0;
      }
      _updateState(callback) {
        const oldState = this.state;
        this.state = callback() ?? this._getState();
        if (oldState === this.state) return;
        this.context.emit("internal/status", this, oldState);
        if (oldState !== 2 && this.state !== 2) return;
        for (const key of Reflect.ownKeys(this.ctx.reflect.store)) {
          const impl = this.ctx.reflect.store[key];
          if (impl.ctx.fiber !== this) continue;
          this.ctx.isolate(impl.name, impl.isolate).reflect.notify([impl.name]);
        }
      }
      _checkImpl(name) {
        const impl = this.ctx.reflect._getImpl(name, true);
        if (!impl) return delete this._store[name];
        try {
          if (impl.check && !impl.check.call(getTraceable(this.ctx, impl.value))) return delete this._store[name];
        } catch (error) {
          impl.ctx.logger.error(error);
          return delete this._store[name];
        }
        this._store[name] = impl;
      }
      _refresh() {
        let epoch = `${this._revision}`;
        for (const name of Object.keys(this.inject)) {
          const impl = this._store[name];
          if (!impl) {
            epoch = INACTIVE;
            break;
          }
          epoch += ":" + impl.uid;
        }
        this._setEpoch(epoch);
      }
      _setEpoch(epoch) {
        const oldEpoch = this._runner.epoch;
        if (epoch === oldEpoch) return;
        if (this._error) return;
        this._runner.epoch = epoch;
        if (this.inertia) return;
        this._updateState(() => {
          if (epoch !== INACTIVE && oldEpoch === INACTIVE) {
            this.inertia = this._reload();
            return 1;
          } else {
            this.inertia = this._unload();
            return 5;
          }
        });
      }
      /** Raw input retained for the next activation, without evaluating expressions or validating it. */
      get rawConfig() {
        return this.ctx.fiber.config;
      }
      /** Retain raw input without changing the running config or triggering an update. */
      set rawConfig(config) {
        this.ctx.fiber.config = config;
        this.ctx.fiber._configRevision++;
      }
      /**
      * The object passed to plugin activation or the latest successful update that retained the instance.
      * Candidate resolution does not publish it; volatile updates retain its references.
      * Undefined before activation and readable after unload; callers requiring a live instance check `state`.
      */
      get effectiveConfig() {
        return this.ctx.fiber._effectiveConfig;
      }
      /**
      * Evaluate and validate a candidate using this fiber's `internal/config` hooks and runtime schema.
      * Does not publish the result, replace raw input, or commit running volatile references.
      * Required injections must be available when a hook uses them.
      * @param config Raw candidate input.
      * @returns The candidate's resolved config, retaining the schema's result identity.
      * @throws {ValidationError} when the runtime schema rejects the candidate; hook errors propagate.
      */
      resolveConfig(config) {
        const fiber = this.ctx.fiber;
        return fiber.context.waterfall("internal/config", fiber, () => config);
      }
      async _reload() {
        this.committed = { ...this._store };
        for (const impl of Object.values(this.committed)) {
          if (impl.ctx.fiber === this) continue;
          impl.dependents.add(this);
        }
        const oldEpoch = this._runner.epoch;
        try {
          await Promise.resolve();
          if (this._runner.epoch === oldEpoch) await this._execute(this._runner);
        } catch (reason) {
          this.ctx.logger.error(reason);
          if (this._runner.epoch === oldEpoch) {
            this._error = reason;
            this._runner.epoch = INACTIVE;
          }
        }
        this._updateState(() => {
          if (this._runner.epoch === oldEpoch) this.inertia = void 0;
          else {
            this.inertia = this._unload();
            return 5;
          }
        });
      }
      async _unload() {
        if (this._execution) await Promise.resolve();
        const execution = this._execution;
        this._execution = void 0;
        execution?.controller?.abort();
        while ([...this.provisions].some((impl) => impl.dependents.size)) await new Promise((resolve9) => this._release = resolve9);
        this._release = void 0;
        if (execution) await Promise.allSettled(execution.tasks);
        await Promise.all(this._disposables.clear().map(async (dispose) => {
          try {
            await composeError(async (info) => {
              await Promise.resolve();
              info.error = /* @__PURE__ */ new Error();
              await runDisposable(dispose);
            }, this._runner.getOuterStack);
          } catch (reason) {
            this.ctx.logger.error(reason);
          }
        }));
        for (const impl of Object.values(this.committed ?? {})) {
          if (!impl.dependents.delete(this) || impl.dependents.size) continue;
          impl.release?.();
          impl.ctx.fiber._release?.();
        }
        this.committed = void 0;
        this._updateState(() => {
          if (this._runner.epoch === INACTIVE) this.inertia = void 0;
          else {
            this.inertia = this._reload();
            return 1;
          }
        });
      }
      /**
      * Wait for current lifecycle work and rethrow startup errors.
      *
      * @returns this fiber, once it has settled into a stable state.
      * @throws the config-validation or plugin-startup error, if any.
      */
      async await() {
        while (this.inertia) await this.inertia;
        if (this._error) throw this._error;
        return this;
      }
      /**
      * Dispose and immediately reload this plugin with its current config.
      *
      * @returns a promise resolving once the reload settled.
      * @throws {CordisError} `INACTIVE_EFFECT` when the fiber is already disposed.
      */
      async restart() {
        const fiber = this.ctx.fiber;
        fiber.assertActive();
        fiber._revision++;
        fiber._refresh();
        await fiber.await();
      }
      /**
      * Resolve a candidate, retain its raw config and apply it through the update waterfall.
      * @param config Raw config; pending fibers defer resolution until activation.
      * @param noSave Suppress the persistence notification when true.
      * @returns The awaited update/restart result, or undefined when a synchronous listener handles it.
      * @throws {ValidationError} when an active fiber's candidate is invalid.
      */
      update(config, noSave = false) {
        const fiber = this.ctx.fiber;
        fiber.assertActive();
        const loaded = fiber._runner.epoch !== INACTIVE;
        const resolved = loaded ? fiber.resolveConfig(config) : void 0;
        if (!noSave) fiber.context.emit("internal/commit", fiber, config);
        fiber.config = config;
        fiber._error = void 0;
        const configRevision = ++fiber._configRevision;
        const epoch = fiber._runner.epoch;
        const committed = fiber.committed;
        let restarted = false;
        const restart = () => {
          restarted = true;
          return fiber.restart();
        };
        const publish = () => {
          if (!restarted && fiber.uid !== null && fiber._configRevision === configRevision && fiber._runner.epoch === epoch && fiber.committed === committed) fiber._effectiveConfig = resolved;
        };
        const result = loaded ? fiber.context.waterfall(fiber, "internal/update", resolved, restart) : restart();
        if (result === void 0) {
          publish();
          return;
        }
        const task = Promise.resolve(result).then(publish);
        task.catch(() => {
        });
        return task;
      }
    };
    EventsService = class {
      ctx;
      _hooks = /* @__PURE__ */ Object.create(null);
      constructor(ctx) {
        this.ctx = ctx;
        defineProperty(this, symbols.tracker, {
          property: "ctx",
          noShadow: true
        });
        this.on("internal/listener", function(name, listener, options) {
          if (name === "internal/update" && !options.global) {
            const hooks = this.fiber._hooks["internal/update"] ??= new DisposableList();
            const method = options.prepend ? "unshift" : "push";
            return this.fiber.effect(() => {
              let removed = false;
              const dispose = hooks[method](function(config, next) {
                return removed ? next() : listener.call(this, config, next);
              });
              return () => {
                removed = true;
                return dispose();
              };
            }, 'ctx.on("internal/update")');
          }
        });
        this.on("internal/update", function(config, next) {
          const cbs = [...this._hooks["internal/update"] || []];
          const _next = () => {
            return (cbs.shift() ?? next).call(this, config, _next);
          };
          return _next();
        }, {
          global: true,
          prepend: true
        });
        this.on("internal/config", (fiber, next) => {
          const config = next();
          return fiber.runtime ? resolveConfig(fiber.runtime, config) : config;
        });
      }
      _resolve(type, args) {
        const thisArg = typeof args[0] === "object" || typeof args[0] === "function" ? args.shift() : null;
        const name = args.shift();
        if ((typeof name !== "string" || !name.startsWith("internal/")) && this._hooks["internal/dispatch"]?.length) this.emit("internal/dispatch", type, name, args, thisArg);
        const filter = thisArg?.[Context.filter];
        return [
          thisArg,
          (this._hooks[name] || []).filter((hook) => hook.global || !filter || filter.call(thisArg, hook.ctx)),
          name
        ];
      }
      /**
      * Resolve bound callbacks using the event's context filter.
      *
      * DSH retains callback enumeration so a caller can contain each observer
      * failure separately. A callback whose listener was unregistered before it
      * is called does not run; in `waterfall` mode it calls `next` instead.
      *
      * @param type Dispatch mode reported to observers.
      * @param args Dispatch arguments, consumed through the event name.
      * @returns Matching callbacks bound to the dispatch receiver.
      */
      dispatch(type, args) {
        const [thisArg, hooks] = this._resolve(type, args);
        return hooks.map((hook) => (...args2) => {
          if (hook.removed) {
            if (type === "waterfall") return args2.at(-1)();
            return;
          }
          return Reflect.apply(hook.callback, thisArg, args2);
        });
      }
      /**
      * Run listeners concurrently and wait for all of them.
      *
      * @param args — optional `this`, the event name, then listener arguments.
      * @returns a promise resolving once every listener has settled.
      */
      async parallel(...args) {
        const [thisArg, hooks, name] = this._resolve("parallel", args);
        aggregate(name, (await Promise.allSettled(hooks.map(async (hook) => {
          if (!hook.removed) return Reflect.apply(hook.callback, thisArg, args);
        }))).filter((result) => result.status === "rejected").map((error) => error.reason));
      }
      /**
      * Run listeners synchronously without waiting for returned promises.
      *
      * Every listener runs: a synchronous throw is collected and rethrown as one
      * {@link AggregateError} after the remaining listeners, while a rejected
      * promise returned by a listener is logged through that listener's logger.
      *
      * @param args — optional `this`, the event name, then listener arguments.
      */
      emit(...args) {
        const [thisArg, hooks, name] = this._resolve("emit", args);
        const errors = [];
        for (const hook of hooks) {
          if (hook.removed) continue;
          try {
            const result = Reflect.apply(hook.callback, thisArg, args);
            if (isObject(result)) Promise.resolve(result).catch((error) => hook.ctx.logger.error(error));
          } catch (error) {
            errors.push(error);
          }
        }
        aggregate(name, errors);
      }
      /**
      * Run listeners in order, awaiting each, until one returns a bail value.
      *
      * @param args — optional `this`, the event name, then listener arguments.
      * @returns the first bail value (see {@link isBailed}), if any.
      */
      async serial(...args) {
        const [thisArg, hooks] = this._resolve("serial", args);
        for (const hook of hooks) {
          if (hook.removed) continue;
          const result = await Reflect.apply(hook.callback, thisArg, args);
          if (isBailed(result)) return result;
        }
      }
      /**
      * Run listeners synchronously until one returns a bail value.
      *
      * @param args — optional `this`, the event name, then listener arguments.
      * @returns the first bail value (see {@link isBailed}), if any.
      */
      bail(...args) {
        const [thisArg, hooks] = this._resolve("bail", args);
        for (const hook of hooks) {
          if (hook.removed) continue;
          const result = Reflect.apply(hook.callback, thisArg, args);
          if (isBailed(result)) return result;
        }
      }
      /**
      * Compose listeners around the final `next` callback.
      *
      * The last dispatch argument is treated as the innermost `next`. Listeners
      * run outermost-first; a listener that does not call `next()` vetoes the
      * rest of the chain, including the built-in behavior.
      *
      * @param args — optional `this`, the event name, listener arguments, then `next`.
      * @returns the outermost listener's return value.
      */
      waterfall(...args) {
        const [thisArg, hooks] = this._resolve("waterfall", args);
        const inner = args.pop();
        let index = 0;
        const dispatch = () => {
          while (hooks[index]?.removed) index++;
          const hook = hooks[index++];
          if (!hook) return inner();
          let called = false;
          const next = () => {
            if (called) throw new Error("next() called multiple times");
            called = true;
            return dispatch();
          };
          return Reflect.apply(hook.callback, thisArg, [...args, next]);
        };
        return dispatch();
      }
      register(label2, name, callback, options) {
        const method = options.prepend ? "unshift" : "push";
        return this.ctx.fiber.effect(() => {
          const hooks = this._hooks[name] ??= [];
          const hook = {
            ctx: this.ctx,
            callback,
            ...options
          };
          hooks[method](hook);
          return () => this.unregister(name, hook);
        }, label2);
      }
      unregister(name, hook) {
        hook.removed = true;
        const hooks = this._hooks[name];
        if (!hooks) return;
        const index = hooks.indexOf(hook);
        if (index >= 0) {
          hooks.splice(index, 1);
          if (!hooks.length) delete this._hooks[name];
          return true;
        }
      }
      /**
      * Register an event listener owned by the current fiber.
      *
      * The listener is removed automatically when the fiber unloads. Throws
      * `CordisError('INACTIVE_EFFECT')` if the fiber is already disposed.
      *
      * @param name — the event name to listen for.
      * @param listener — called with the dispatch arguments.
      * @param options — listener options.
      * @returns a disposer removing the listener; `true` if it was still registered.
      */
      on(name, listener, options = {}) {
        this.ctx.fiber.assertActive();
        listener = this.ctx.reflect.bind(listener);
        const result = this.bail(this.ctx, "internal/listener", name, listener, options);
        if (result) return result;
        const label2 = `ctx.on(${typeof name === "string" ? JSON.stringify(name) : name.toString()})`;
        return this.register(label2, name, listener, options);
      }
      /**
      * Register an event listener that disposes itself after the first call.
      *
      * @param name — the event name to listen for.
      * @param listener — called at most once with the dispatch arguments.
      * @param options — listener options.
      * @returns a disposer removing the listener; `true` if it was still registered.
      */
      once(name, listener, options) {
        const dispose = this.on(name, function(...args) {
          dispose();
          return listener.apply(this, args);
        }, options);
        return dispose;
      }
    };
    RESERVED_WORDS = ["prototype", "then"];
    NamespaceHandler = class {
      ctx;
      prefix;
      constructor(ctx, prefix) {
        this.ctx = ctx;
        this.prefix = prefix;
      }
      get(target, prop) {
        if (prop === symbols.original) return target;
        if (isSpecialProperty(prop)) return Reflect.get(target, prop);
        return Reflect.get(this.ctx, this.prefix + prop);
      }
      set(target, prop, value) {
        if (isSpecialProperty(prop)) return false;
        return Reflect.set(this.ctx, this.prefix + prop, value);
      }
      has(target, prop) {
        if (isSpecialProperty(prop)) return Reflect.has(target, prop);
        return Reflect.has(this.ctx, this.prefix + prop);
      }
    };
    ReflectService = class {
      ctx;
      /** Proxy traps implementing service resolution for every context object. */
      static handler = {
        get: (target, prop, ctx) => {
          if (isSpecialProperty(prop)) return Reflect.get(target, prop, ctx);
          if (Reflect.has(target, prop)) return getTraceable(ctx, Reflect.get(target, prop, ctx));
          const name = normalizeServiceName(prop);
          const error = createAccessError(`cannot get property "${name}" without inject`);
          try {
            const def = target.reflect.props[name];
            if (def?.type === "accessor") return def.get.call(ctx, ctx[symbols.receiver], error);
            const defSite = ctx[symbols.shadow] ?? ctx;
            if (!defSite.fiber.runtime) return ctx.reflect.get(name, false);
            return ctx.events.waterfall("internal/get", ctx, name, error, () => {
              const result = locate(defSite, name);
              if (!result) throw error;
              if (result.impl) return getTraceable(ctx, result.impl.value);
              error.message = `cannot get required service "${name}" in inactive context`;
              throw error;
            });
          } catch (e) {
            throw e === error ? enhanceAccessError(e) : e;
          }
        },
        set: (target, prop, value, ctx) => {
          if (isSpecialProperty(prop)) return Reflect.set(target, prop, value, ctx);
          const name = normalizeServiceName(prop);
          const error = createAccessError(`cannot set property "${name}" without provide`);
          const def = target.reflect.props[name];
          if (!def) {
            if (!ctx.fiber.runtime) return Reflect.set(target, prop, value, ctx);
            throw enhanceAccessError(error);
          }
          try {
            if (def.type === "accessor") {
              if (!def.set) return false;
              return def.set.call(ctx, value, ctx[symbols.receiver], error);
            }
            return ctx.events.waterfall("internal/set", ctx, name, value, error, () => {
              return ctx.reflect.set(name, value, error);
            });
          } catch (e) {
            throw e === error ? enhanceAccessError(e) : e;
          }
        },
        has: (target, prop) => {
          if (isSpecialProperty(prop)) return Reflect.has(target, prop);
          if (Reflect.has(target, prop)) return true;
          return !!target.reflect.props[normalizeServiceName(prop)];
        }
      };
      /** Service implementations, keyed by isolation label. */
      store = /* @__PURE__ */ Object.create(null);
      /** Declared context properties (services and accessors), by name. */
      props = /* @__PURE__ */ Object.create(null);
      _implCounter = 0;
      constructor(ctx) {
        this.ctx = ctx;
        defineProperty(this, symbols.tracker, {
          property: "ctx",
          noShadow: true
        });
        this.mixin("reflect", [
          "get",
          "set",
          "provide",
          "accessor",
          "mixin"
        ]);
        this.mixin("fiber", ["runtime", "effect"]);
        this.mixin("registry", ["inject", "plugin"]);
        this.mixin("events", [
          "on",
          "once",
          "parallel",
          "emit",
          "serial",
          "bail",
          "waterfall"
        ]);
      }
      /**
      * Read a service from the store without the inject requirement.
      *
      * @param name — the service name.
      * @param strict — when `true`, only return implementations whose providing
      * fiber is currently active.
      * @returns the service value, or `undefined` when not (yet) provided.
      */
      get(name, strict = true) {
        return getTraceable(this.ctx, this._getImpl(name, strict)?.value);
      }
      _getImpl(name, strict = true) {
        name = normalizeServiceName(name);
        const key = this.ctx[symbols.isolate][name];
        const impl = key && this.store[key];
        if (!impl) return;
        if (strict && impl.ctx.fiber.state !== 2) return;
        return impl;
      }
      /**
      * Overwrite a provided service's value.
      *
      * @param name — the service name.
      * @param value — the new service value.
      * @param error — the context proxy's stack-less access-failure placeholder; unused.
      * @returns `true` on success.
      * @throws when `name` was never provided, or was provided by another fiber.
      */
      set(name, value, error) {
        name = normalizeServiceName(name);
        const key = this.ctx[symbols.isolate][name];
        const impl = this.store[key];
        if (!impl) throw new Error(`cannot set property "${name}" without provide`);
        if (impl.ctx.fiber !== this.ctx.fiber) throw new Error(`cannot set property "${name}" in multiple fibers`);
        impl.value = value;
        return true;
      }
      /**
      * Register a service implementation owned by the current fiber.
      *
      * See the `ctx.provide()` overload above for the full contract.
      *
      * @param name — the service name.
      * @param value — the service value.
      * @param check — optional availability predicate for dependents.
      * @returns a disposer that unregisters the service.
      */
      provide(name, value, check) {
        name = normalizeServiceName(name);
        return this.ctx.fiber.effect(() => {
          if (!this.props[name]) this.props[name] ??= { type: "service" };
          else if (this.props[name].type !== "service") throw new Error(`property "${name}" is already declared as ${this.props[name].type}`);
          this.props[name] = { type: "service" };
          this.ctx[symbols.root][symbols.isolate][name] ??= Symbol(name);
          const key = this.ctx[symbols.isolate][name];
          const impl = {
            uid: ++this._implCounter,
            name,
            value,
            ctx: this.ctx,
            check,
            isolate: key,
            dependents: /* @__PURE__ */ new Set()
          };
          if (this.store[key]) throw new Error(`service "${name}" has been registered at <${this.store[key].ctx.fiber.name}>`);
          this.store[key] = impl;
          this.ctx.fiber.provisions.add(impl);
          if (this.ctx.fiber.state === 2) this.notify([name]);
          return async () => {
            if (this.store[impl.isolate] === impl) delete this.store[impl.isolate];
            this.ctx.isolate(name, impl.isolate).reflect.notify([name]);
            await new Promise((resolve9) => {
              impl.release = resolve9;
              if (!impl.dependents.size) resolve9();
            });
            impl.release = void 0;
            this.ctx.fiber.provisions.delete(impl);
          };
        }, `ctx.provide(${JSON.stringify(name)})`);
      }
      /**
      * Re-evaluate every fiber that requires one of the given services.
      *
      * @param names — the service names that changed.
      * @param filter — restricts notification to matching isolation scopes.
      */
      notify(names, filter = (ctx, name) => ctx[symbols.isolate][name] === this.ctx[symbols.isolate][name]) {
        names = names.map(normalizeServiceName);
        for (const runtime of this.ctx.registry.values()) for (const fiber of runtime.fibers) {
          let hasUpdate = false;
          for (const name of names) {
            if (!(name in fiber.inject)) continue;
            if (!filter(fiber.ctx, name)) continue;
            hasUpdate = true;
            fiber._checkImpl(name);
          }
          if (!hasUpdate) continue;
          fiber._refresh();
        }
        for (const name of names) {
          const self = Object.create(this.ctx);
          self[symbols.filter] = (target) => filter(target, name);
          this.ctx.events.emit(self, "internal/service", name, this._getImpl(name, false)?.value);
        }
      }
      /**
      * Define a computed context property backed by get/set hooks.
      *
      * @param name — the context property name.
      * @param options — the `get` hook and optional `set` hook.
      * @returns a disposer that removes the accessor.
      */
      accessor(name, options) {
        name = normalizeServiceName(name);
        return this.ctx.fiber.effect(() => {
          if (name in this.props) throw new Error(`property "${name}" is already declared as ${this.props[name].type}`);
          this.props[name] = {
            type: "accessor",
            ...options
          };
          return () => delete this.props[name];
        }, `ctx.accessor(${JSON.stringify(name)})`);
      }
      /**
      * Expose `name:key` as `ctx[name][key]` in the accessing context.
      *
      * @param name — the namespace prefix.
      * @returns a disposer removing the namespace accessor.
      */
      namespace(name) {
        const target = Object.freeze(/* @__PURE__ */ Object.create(null));
        const prefix = name + ":";
        return this.accessor(name, { get() {
          return new Proxy(target, new NamespaceHandler(this, prefix));
        } });
      }
      /**
      * Expose selected members of a service directly on `ctx`.
      *
      * See the `ctx.mixin()` overload above for the full contract.
      *
      * @param source — a context property name or a source object.
      * @param mixins — keys to forward, or a source-key → ctx-key map.
      * @returns a disposer that removes all created accessors.
      */
      mixin(source, mixins) {
        const self = this;
        return this.ctx.fiber.effect(function* () {
          const entries = Array.isArray(mixins) ? mixins.map((key) => [key, key]) : Object.entries(mixins);
          const getTarget = (ctx, error) => {
            return ctx[source];
          };
          for (const [key, value] of entries) yield self.accessor(value, {
            get(receiver, error) {
              const service = getTarget(this, error);
              if (isNullable(service)) return service;
              const mixin = receiver ? withProps(receiver, service) : service;
              const value2 = Reflect.get(service, key, mixin);
              if (typeof value2 !== "function") return value2;
              return value2.bind(mixin ?? service);
            },
            set(value2, receiver, error) {
              const service = getTarget(this, error);
              const mixin = receiver ? withProps(receiver, service) : service;
              return Reflect.set(service, key, value2, mixin);
            }
          });
        }, `ctx.mixin(${JSON.stringify(source)})`);
      }
      /**
      * Attach this context's tracing wrapper to a value.
      *
      * @param value — the value to wrap.
      * @returns the traceable wrapper (or the value itself when not applicable).
      */
      trace(value) {
        return getTraceable(this.ctx, value);
      }
      /**
      * Wrap a callback so calls trace `this` and arguments to this context.
      *
      * @param callback — the function to wrap.
      * @returns a proxy delegating to `callback` with traced values.
      */
      bind(callback) {
        return new Proxy(callback, {
          apply: (target, thisArg, args) => {
            return Reflect.apply(target, this.trace(thisArg), args.map((arg) => this.trace(arg)));
          },
          construct: (target, args, newTarget) => {
            return Reflect.construct(target, args.map((arg) => this.trace(arg)), newTarget);
          }
        });
      }
    };
    Service = class Service2 {
      ctx;
      /** Symbol key of an instance method run after construction (class plugins). */
      static init = symbols.init;
      /** Symbol key of the availability predicate passed to `ctx.provide()`. */
      static check = symbols.check;
      /** Symbol key of the call body making a service callable (e.g. `ctx.logger()`). */
      static invoke = symbols.invoke;
      /** Symbol key of the phantom intercept-metadata type parameter. */
      static metadata = symbols.metadata;
      /** Symbol key of the helper deriving an extended service instance. */
      static extend = symbols.extend;
      /** Symbol key of the tracker metadata used for context tracing. */
      static tracker = symbols.tracker;
      /** Symbol key of the intercept-metadata merge hook below. */
      static mergeIntercept = symbols.mergeIntercept;
      /** Symbol key of the intercept-metadata resolution helper below. */
      static resolveIntercept = symbols.resolveIntercept;
      /** The service name this instance is registered under. */
      name;
      /**
      * Register this instance as `name` in the current context.
      *
      * Calls `ctx.reflect.provide(name, this, this[Service.check])`, so the
      * service is unregistered automatically when the owning fiber unloads.
      * Services with a `[Service.invoke]` body return a callable instance.
      *
      * @param ctx — the context to register in (stored as `this.ctx`).
      * @param name — the service name; defaults to the static `provide` field.
      */
      constructor(ctx, name) {
        this.ctx = ctx;
        name ??= this.constructor["provide"];
        if (typeof name === "string") name = normalizeServiceName(name);
        let self = this;
        const tracker = {
          associate: name,
          property: "ctx"
        };
        if (self[symbols.invoke]) self = createCallable(name, joinPrototype(Object.getPrototypeOf(this), Function.prototype), tracker);
        self.ctx = ctx;
        self.name = name;
        defineProperty(self, symbols.tracker, tracker);
        self.ctx.reflect.provide(name, self, this[symbols.check]);
        return self;
      }
      [symbols.filter](ctx) {
        return ctx[symbols.isolate][this.name] === this.ctx[symbols.isolate][this.name];
      }
      [symbols.extend](props) {
        let self;
        if (this[Service2.invoke]) self = createCallable(this.name, this, this[symbols.tracker]);
        else self = Object.create(this);
        return Object.assign(self, props);
      }
      /**
      * Merge intercept metadata values, lowest precedence first.
      *
      * Override to customize merging; the default is a shallow `Object.assign`.
      *
      * @param values — the metadata values in increasing precedence.
      * @returns the merged metadata.
      */
      [symbols.mergeIntercept](...values) {
        return Object.assign({}, ...values);
      }
      /**
      * Resolve the intercept metadata visible to the current caller.
      *
      * The metadata injected by the fiber that admits the access applies first,
      * then intercepts added by ancestor contexts, closest to the root first.
      * The values are combined with `[Service.mergeIntercept]`.
      *
      * @returns the merged metadata.
      */
      [symbols.resolveIntercept]() {
        const values = [];
        let intercept = this.ctx[Context.intercept];
        while (this.name in intercept) {
          if (Object.hasOwn(intercept, this.name)) values.unshift(intercept[this.name]);
          intercept = Object.getPrototypeOf(intercept);
        }
        const value = locate(this[symbols.caller] ?? this.ctx, this.name)?.fiber?.inject[this.name];
        if (!isNullable(value)) values.unshift(value);
        return (this[symbols.mergeIntercept] ?? Service2.prototype[symbols.mergeIntercept]).apply(this, values);
      }
      static [Symbol.hasInstance](instance) {
        if (!instance) return false;
        let constructor = instance.constructor;
        while (constructor) {
          constructor = constructor.prototype?.constructor;
          if (constructor === this) return true;
          constructor &&= Object.getPrototypeOf(constructor);
        }
        return false;
      }
    };
    defaultFormatters = {
      s: (value) => String(value),
      d: (value) => Math.trunc(Number(value)),
      i: (value) => Math.trunc(Number(value)),
      f: (value) => Number(value),
      o: (value) => JSON.stringify(value),
      O: (value) => JSON.stringify(value),
      c: () => "",
      C: (value, exporter, message) => {
        return Logger.color(exporter, Logger.code(message.name, exporter.colors), value);
      }
    };
    Logger = class {
      service;
      static color(exporter, code, value, decoration = "") {
        if (!exporter.colors) return "" + value;
        return `\x1B[3${code < 8 ? code : "8;5;" + code}${exporter.colors >= 2 ? decoration : ""}m${value}\x1B[0m`;
      }
      static code(name, level) {
        let hash2 = 0;
        for (let i2 = 0; i2 < name.length; i2++) {
          hash2 = (hash2 << 3) - hash2 + name.charCodeAt(i2) + 13;
          hash2 |= 0;
        }
        const colors = !level ? [] : level >= 2 ? c256 : c16;
        return colors[Math.abs(hash2) % colors.length];
      }
      static format(exporter, message) {
        const args = message.args.slice();
        if (args[0] instanceof Error) {
          args[0] = args[0].stack || args[0].message;
          args.unshift("%s");
        } else if (typeof args[0] !== "string") args.unshift("%o");
        let format = args.shift();
        format = format.replace(/%([a-zA-Z%])/g, (match, char) => {
          if (match === "%%") return "%";
          const formatter = exporter.formatters?.[char] ?? defaultFormatters[char];
          if (typeof formatter === "function") return formatter(args.shift(), exporter, message);
          return match;
        });
        const oFormatter = exporter.formatters?.o ?? defaultFormatters.o;
        for (let arg of args) {
          if (typeof arg === "object" && arg) arg = oFormatter(arg, exporter, message);
          format += " " + arg;
        }
        const { maxLength = 10240 } = exporter;
        return format.split(/\r?\n/g).map((line) => {
          return line.slice(0, maxLength) + (line.length > maxLength ? "..." : "");
        }).join("\n");
      }
      constructor(options, service) {
        this.service = service;
        Object.assign(this, options);
        this.error = this._method("error", 0);
        this.info = this._method("info", 2);
        this.warn = this._method("warn", 1);
        this.debug = this._method("debug", 3);
      }
      _method(type, level) {
        return (...args) => {
          if (args.length === 1 && args[0] instanceof Error) {
            if (args[0].cause) this[type](args[0].cause);
            else if (isAggregateError(args[0]) && args[0].errors.length) {
              args[0].errors.forEach((error) => this[type](error));
              return;
            }
          }
          const sn = ++this.service._snMessage;
          const ts = Date.now();
          for (const exporter of this.service.exporters.values()) {
            if ((exporter.levels?.[this.name] ?? exporter.levels?.default ?? this.level ?? 2) < level) continue;
            const message = {
              sn,
              ts,
              type,
              level,
              name: this.name,
              ...this.meta,
              args
            };
            exporter.export(message);
          }
        };
      }
    };
    c16 = [
      6,
      2,
      3,
      4,
      5,
      1
    ];
    c256 = [
      20,
      21,
      26,
      27,
      32,
      33,
      38,
      39,
      40,
      41,
      42,
      43,
      44,
      45,
      56,
      57,
      62,
      63,
      68,
      69,
      74,
      75,
      76,
      77,
      78,
      79,
      80,
      81,
      92,
      93,
      98,
      99,
      112,
      113,
      129,
      134,
      135,
      148,
      149,
      160,
      161,
      162,
      163,
      164,
      165,
      166,
      167,
      168,
      169,
      170,
      171,
      172,
      173,
      178,
      179,
      184,
      185,
      196,
      197,
      198,
      199,
      200,
      201,
      202,
      203,
      204,
      205,
      206,
      207,
      208,
      209,
      214,
      215,
      220,
      221
    ];
    LoggerService = class LoggerService2 {
      bufferSize = 1e3;
      buffer = [];
      ctx;
      _snMessage = 0;
      _snExporter = 0;
      exporters = /* @__PURE__ */ new Map();
      constructor(ctx) {
        const tracker = {
          property: "ctx",
          noShadow: true
        };
        const self = createCallable("logger", joinPrototype(Object.getPrototypeOf(this), Function.prototype), tracker);
        Object.assign(self, this);
        self.ctx = ctx;
        defineProperty(self, symbols.tracker, tracker);
        self.exporter({
          colors: 3,
          export: (message) => {
            self.buffer.push(message);
            const overflow = self.buffer.length - self.bufferSize;
            if (overflow === 1) self.buffer.shift();
            else if (overflow > 1) self.buffer.splice(0, overflow);
          }
        });
        return self;
      }
      /**
      * Register an exporter and dispose it with the current fiber.
      *
      * @param exporter — the sink that receives structured log messages.
      * @returns a disposer that removes the exporter.
      */
      exporter(exporter) {
        return this.ctx.effect(() => {
          const id = ++this._snExporter;
          this.exporters.set(id, exporter);
          return () => this.exporters.delete(id);
        }, "ctx.logger.exporter()");
      }
      [symbols.invoke](name) {
        const caller = this[symbols.caller];
        const config = Service.prototype[Service.resolveIntercept].call(this);
        const fiber = (caller ?? this.ctx).fiber;
        name ??= config.name;
        name ??= hyphenate(fiber.name);
        return new Logger({
          name,
          level: config.level,
          meta: { fiber: new WeakRef(fiber) }
        }, this);
      }
      static {
        for (const type of [
          "error",
          "info",
          "warn",
          "debug"
        ]) LoggerService2.prototype[type] = function(...args) {
          return this()[type](...args);
        };
      }
    };
    (function(Inject3) {
      function resolve9(inject, result = /* @__PURE__ */ Object.create(null)) {
        if (!inject) return result;
        if (Array.isArray(inject)) for (const name of inject) result[normalizeServiceName(name)] = null;
        else if (Reflect.has(inject, symbols.checkProto)) {
          Object.assign(result, resolve9(Object.getPrototypeOf(inject)));
          for (const name of Object.keys(inject)) result[normalizeServiceName(name)] = inject[name] ?? null;
        } else for (const name of Object.keys(inject)) result[normalizeServiceName(name)] = inject[name] ?? null;
        return result;
      }
      Inject3.resolve = resolve9;
    })(Inject || (Inject = {}));
    RegistryService = class {
      ctx;
      _counter = 0;
      _internal = /* @__PURE__ */ new Map();
      constructor(ctx) {
        this.ctx = ctx;
        defineProperty(this, symbols.tracker, {
          property: "ctx",
          noShadow: true
        });
      }
      /** Allocate the next fiber uid (increments on every read). */
      get counter() {
        return ++this._counter;
      }
      /** Number of registered plugin runtimes. */
      get size() {
        return this._internal.size;
      }
      /**
      * Resolve a supported plugin shape to its executable callback.
      *
      * @param plugin — a function, class, or `{ apply }` object plugin.
      * @returns the callback identifying the plugin, or `undefined` if invalid.
      */
      resolve(plugin) {
        try {
          if (typeof plugin === "function") return plugin;
          if (isApplicable(plugin)) return plugin.apply;
        } catch {
        }
      }
      /**
      * Look up the runtime record for a plugin.
      *
      * @param plugin — any supported plugin shape.
      * @returns the runtime, or `undefined` when the plugin is not registered.
      */
      get(plugin) {
        const key = this.resolve(plugin);
        return key && this._internal.get(key);
      }
      /**
      * Check whether a plugin has a registered runtime.
      *
      * @param plugin — any supported plugin shape.
      * @returns `true` when at least one fiber of the plugin exists.
      */
      has(plugin) {
        const key = this.resolve(plugin);
        return !!key && this._internal.has(key);
      }
      /**
      * Dispose every running fiber for a plugin and remove its runtime record.
      *
      * @param plugin — any supported plugin shape.
      * @returns the removed runtime, or `undefined` when none was registered.
      */
      delete(plugin) {
        const key = this.resolve(plugin);
        const runtime = key && this._internal.get(key);
        if (!runtime) return;
        this._internal.delete(key);
        for (const fiber of runtime.fibers) fiber.dispose();
        return runtime;
      }
      /** Iterate the registered plugin callbacks. */
      keys() {
        return this._internal.keys();
      }
      /** Iterate the registered plugin runtimes. */
      values() {
        return this._internal.values();
      }
      /** Iterate `[callback, runtime]` pairs. */
      entries() {
        return this._internal.entries();
      }
      /**
      * Visit every registered runtime.
      *
      * @param callback — receives each runtime and its identifying callback.
      */
      forEach(callback) {
        return this._internal.forEach(callback);
      }
      /**
      * Start a callback once the requested dependencies are available.
      *
      * @param inject — required services, as an array or a name → config map.
      * @param callback — plugin body called with `(ctx, config)`.
      * @returns the fiber; awaiting it settles once loading finished.
      */
      inject(inject, callback) {
        return this.plugin({
          inject,
          apply: callback,
          name: callback.name
        });
      }
      /**
      * Start a plugin in the current context and return its fiber.
      *
      * Creates (or reuses) the plugin's runtime record, then starts a new fiber
      * under the current context. Throws if `plugin` is not a supported shape or
      * if the current fiber is already disposed.
      *
      * @param plugin — a function, class, or `{ apply }` object plugin.
      * @param config — the plugin config, validated against its `Config` schema.
      * @param getOuterStack — captures the caller stack for effect diagnostics.
      * @returns the fiber; awaiting it settles once loading finished.
      */
      plugin(plugin, config, getOuterStack = buildOuterStack()) {
        const callback = this.resolve(plugin);
        if (!callback) throw new Error('invalid plugin, expect function or object with an "apply" method, received ' + typeof plugin);
        this.ctx.fiber.assertActive();
        let runtime = this._internal.get(callback);
        if (!runtime) {
          let name = plugin.name;
          if (name === "apply") name = void 0;
          runtime = {
            name,
            callback,
            fibers: new DisposableList(),
            Config: plugin.Config
          };
          this._internal.set(callback, runtime);
        }
        const fiber = new Fiber(this.ctx, config, Inject.resolve(plugin.inject), runtime, getOuterStack);
        const wrapped = Object.create(fiber);
        wrapped.then = (onFulfilled, onRejected) => {
          return fiber.await().then(onFulfilled, onRejected);
        };
        return wrapped;
      }
    };
    Context = class Context2 {
      /** Symbol key of the root context: `ctx[Context.root]` is the application's root context, shared by every child context. */
      static root = symbols.root;
      /** Symbol key under which a disposer exposes its {@link EffectMeta} diagnostics tree. */
      static effect = symbols.effect;
      /** Symbol key for a context's listener filter, consulted on every event dispatch. */
      static filter = symbols.filter;
      /** Symbol key of the isolation map: `ctx[Context.isolate]` maps each service name to its scope label. */
      static isolate = symbols.isolate;
      /** Symbol key of the intercept map: `ctx[Context.intercept]` maps each service name to its intercept metadata. */
      static intercept = symbols.intercept;
      /**
      * Returns true for Cordis context proxies and context prototypes.
      *
      * Works across realms and across multiple copies of cordis, because the
      * brand is keyed by a global symbol rather than by `instanceof`.
      *
      * @param value — the value to test.
      * @returns `true` if `value` is a Cordis context, narrowing its type.
      */
      static is(value) {
        return !!value?.[Context2.is];
      }
      static {
        Context2.is[Symbol.toPrimitive] = () => /* @__PURE__ */ Symbol.for("cordis.is");
        Context2.prototype[Context2.is] = true;
      }
      /** Create the root context and install the built-in services. */
      constructor() {
        this[symbols.isolate] = /* @__PURE__ */ Object.create(null);
        this[symbols.intercept] = /* @__PURE__ */ Object.create(null);
        const self = new Proxy(this, ReflectService.handler);
        this[symbols.root] = self;
        this.baseUrl = void 0;
        this.fiber = new Fiber(self, {}, /* @__PURE__ */ Object.create(null), null, () => []);
        this.reflect = new ReflectService(self);
        this.registry = new RegistryService(self);
        this.events = new EventsService(self);
        this.logger = new LoggerService(self);
        this.reflect.namespace("std");
        this.fiber._disposables.clear();
        return self;
      }
      [/* @__PURE__ */ Symbol.for("nodejs.util.inspect.custom")]() {
        return `Context <${this.fiber.name}>`;
      }
      /**
      * Create a child context with extra metadata on top of the current scope.
      *
      * The child prototypally inherits every property of this context; own
      * properties of `meta` shadow the inherited ones. The parent is not mutated.
      *
      * @param meta — own properties (including symbol keys) to define on the child.
      * @returns a child context inheriting from this one.
      */
      extend(meta = {}) {
        const shadow = Reflect.getOwnPropertyDescriptor(this, symbols.shadow)?.value;
        const self = Object.create(getTraceable(this, this));
        for (const prop of Reflect.ownKeys(meta)) Object.defineProperty(self, prop, Reflect.getOwnPropertyDescriptor(meta, prop));
        if (!shadow) return self;
        return Object.assign(Object.create(self), { [symbols.shadow]: shadow });
      }
      /**
      * Create a child context with an independent service scope for `name`.
      *
      * Below the returned context, reads and writes of the service `name`
      * resolve against the new label instead of the parent's, so a different
      * implementation can be provided without affecting the parent scope.
      * Passing the same `label` to two `isolate()` calls joins their scopes.
      * The returned context and plugins started below it never fall back to the
      * enclosing plugin's injected `name`, even when `label` equals the parent's
      * label; until a provider in the new scope supplies `name`, reading it throws.
      *
      * @param name — the service name to isolate.
      * @param label — scope label to join; defaults to a fresh unique symbol.
      * @returns a child context whose `name` service resolves in the new scope.
      */
      isolate(name, label2) {
        name = normalizeServiceName(name);
        const shadow = Object.create(this[symbols.isolate]);
        shadow[name] = label2 ?? Symbol(name);
        return this.extend({ [symbols.isolate]: shadow });
      }
      intercept(name, config) {
        name = normalizeServiceName(name);
        const intercept = Object.create(this[symbols.intercept]);
        intercept[name] = config;
        return this.extend({ [symbols.intercept]: intercept });
      }
    };
  }
});

// src/dsh/fiber-state.ts
var FiberState;
var init_fiber_state = __esm({
  "src/dsh/fiber-state.ts"() {
    "use strict";
    FiberState = {
      PENDING: 0,
      LOADING: 1,
      ACTIVE: 2,
      FAILED: 3,
      DISPOSED: 4,
      UNLOADING: 5
    };
  }
});

// src/dsh/upstream/loader/src/config/utils.ts
function interpolate(ctx, value) {
  if (isJsExpr(value)) {
    return evaluate(ctx, value.__jsExpr);
  } else if (!value || typeof value !== "object") {
    return value;
  } else if (Array.isArray(value)) {
    return value.map((item) => interpolate(ctx, item));
  } else {
    return mapValues(value, (item) => interpolate(ctx, item));
  }
}
function isJsExpr(value) {
  return value instanceof Object && typeof value.__jsExpr === "string";
}
function formatLocation(location) {
  return `${location.filename}:${location.line}:${location.column}`;
}
function formatIssue(message, location, path2) {
  const where = [path2, location && formatLocation(location)].filter(Boolean).join(", ");
  return where ? `  - ${message} (at ${where})` : `  - ${message}`;
}
function formatIssues(title, issues, locate2) {
  const lines = issues.map(({ message, path: path2 }) => {
    return formatIssue(message, locate2?.(path2), path2.length ? path2.map(String).join(".") : void 0);
  });
  return `${title}:
${lines.join("\n")}`;
}
function relocate(error, message, frames) {
  error.message = message;
  error.stack = [`${error.name}: ${message}`, ...frames].join("\n");
}
function isPlainObject2(value) {
  return !!value && typeof value === "object" && !Array.isArray(value) && !isJsExpr(value);
}
function validateOptions(options, sep4, deep = false) {
  if (!isPlainObject2(options)) return [{ message: "entry must be an object", path: [] }];
  const issues = [];
  const check = (key, expected, valid, required = false) => {
    const value = options[key];
    if (value === void 0 || value === null) {
      if (required) issues.push({ message: `${key} is required`, path: [key] });
    } else if (!valid(value)) {
      issues.push({ message: `${key} must be ${expected}`, path: [key] });
    }
  };
  check("id", "a string", (value) => typeof value === "string");
  check("name", "a string", (value) => typeof value === "string", true);
  check("group", "a boolean", (value) => typeof value === "boolean");
  check("disabled", "a boolean", (value) => typeof value === "boolean" || isJsExpr(value));
  if (options.group === true) check("config", "an array", Array.isArray, true);
  check("inject", "an array or an object", (value) => Array.isArray(value) || isPlainObject2(value));
  if (Array.isArray(options.inject)) {
    options.inject.forEach((name, index) => {
      if (typeof name === "string") return;
      issues.push({ message: `inject.${index} must be a string`, path: ["inject", index] });
    });
  }
  check("intercept", "an object", isPlainObject2);
  check("isolate", "an object", isPlainObject2);
  if (isPlainObject2(options.isolate)) {
    for (const [name, label2] of Object.entries(options.isolate)) {
      if (label2 === true || typeof label2 === "string") continue;
      issues.push({ message: `isolate.${name} must be true or a string`, path: ["isolate", name] });
    }
  }
  if (deep && options.group === true && Array.isArray(options.config)) {
    options.config.forEach((child, index) => {
      for (const { message, path: path2 } of validateOptions(child, sep4, true)) {
        issues.push({ message, path: ["config", index, ...path2] });
      }
    });
  }
  return issues;
}
var evaluate, EntryValidationError;
var init_utils = __esm({
  "src/dsh/upstream/loader/src/config/utils.ts"() {
    "use strict";
    init_lib();
    evaluate = new Function("ctx", "expr", `
  with (ctx) {
    return eval(expr)
  }
`);
    EntryValidationError = class extends TypeError {
      constructor(issues) {
        super(formatIssues("invalid entry options", issues));
        this.issues = issues;
      }
      issues;
      name = "EntryValidationError";
    };
  }
});

// src/dsh/upstream/loader/src/config/group.ts
var EntryGroup, Group;
var init_group = __esm({
  "src/dsh/upstream/loader/src/config/group.ts"() {
    "use strict";
    init_lib2();
    init_lib();
    init_entry();
    init_tree();
    init_utils();
    EntryGroup = class {
      constructor(ctx, tree) {
        this.ctx = ctx;
        this.tree = tree;
        const entry = ctx.fiber.entry;
        if (entry) entry.subgroup = this;
      }
      ctx;
      tree;
      static key = /* @__PURE__ */ Symbol.for("cordis.group");
      data = [];
      get context() {
        return this.ctx;
      }
      /**
       * Create or replace the entry for `options`. Invalid options reject with `EntryValidationError` and dispose any entry already registered under their id.
       * @returns The full entry id.
       */
      async create(options) {
        const issues = validateOptions(options, EntryTree.sep);
        if (issues.length) throw this._reject(options, issues);
        const id = this.tree.ensureId(options);
        const entry = this.tree.store[id] ??= new Entry(this.ctx.loader);
        entry.parent = this;
        await entry.update(options, true, true);
        return entry.id;
      }
      /**
       * Stack frames for an entry of this group, followed by those of the owning entries.
       * @param id - Tree-local entry id.
       * @returns Frames that point at the entries' source positions.
       */
      getOuterStack(id) {
        const location = this.tree.getLocation(id, []);
        const frames = location ? [`    at ${id} (${formatLocation(location)})`] : [];
        return [...frames, ...this.ctx.fiber.entry?.getOuterStack() ?? []];
      }
      _reject(options, issues) {
        const error = new EntryValidationError(issues);
        const id = options?.id;
        if (isNullable(id)) return error;
        const entry = this.tree.store[id];
        if (entry) {
          delete this.tree.store[id];
          entry.fiber?.dispose();
          this.context.emit("loader/partial-dispose", entry, entry.options, false);
        }
        const frames = this.getOuterStack(id);
        if (!frames.length) return error;
        const locate2 = (path2) => this.tree.getLocation(id, path2);
        relocate(error, formatIssues("invalid entry options", issues, locate2), frames);
        return error;
      }
      unlink(options) {
        const config = this.data;
        const index = config.indexOf(options);
        if (index >= 0) config.splice(index, 1);
      }
      remove(id, isDispose = false) {
        const entry = this.tree.store[id];
        if (!entry || entry.parent !== this) return;
        delete this.tree.store[id];
        entry.fiber?.dispose();
        if (!isDispose) {
          this.unlink(entry.options);
        }
        this.context.emit("loader/partial-dispose", entry, entry.options, false);
      }
      async update(config) {
        const oldConfig = this.data;
        this.data = config;
        const oldMap = Object.fromEntries(oldConfig.map((options) => [options?.id, options]));
        const newMap = Object.fromEntries(config.map((options) => [options?.id ?? /* @__PURE__ */ Symbol("anonymous"), options]));
        const ids = Reflect.ownKeys({ ...oldMap, ...newMap });
        await Promise.all(ids.map(async (id) => {
          if (newMap[id]) {
            await this.create(newMap[id]).catch((error) => {
              this.ctx.logger.error(error);
            });
          } else {
            this.remove(id);
          }
        }));
      }
      stop() {
        for (const options of this.data) {
          this.remove(options.id, true);
        }
      }
    };
    Group = class extends EntryGroup {
      constructor(ctx, config) {
        super(ctx, ctx.fiber.entry.parent.tree);
        this.ctx = ctx;
        this.config = config;
        ctx.on("internal/update", (config2) => this.update(config2));
      }
      ctx;
      config;
      static initial = [];
      static [EntryGroup.key] = true;
      async *[Service.init]() {
        yield () => this.stop();
        await this.update(this.config);
      }
    };
  }
});

// src/dsh/upstream/loader/src/config/tree.ts
function members(entry) {
  const { tree } = entry.parent;
  const result = [entry];
  const group = entry.subgroup;
  if (group?.tree !== tree) return result;
  for (const options of group.data) {
    const member = tree.store[options.id];
    if (member?.parent === group) result.push(...members(member));
  }
  return result;
}
var ModuleNotFoundError, EntryTree;
var init_tree = __esm({
  "src/dsh/upstream/loader/src/config/tree.ts"() {
    "use strict";
    init_lib();
    init_entry();
    init_group();
    init_utils();
    ModuleNotFoundError = class extends Error {
      /**
       * @param specifier - Entry `name` that failed to resolve.
       * @param message - Node's description and hints, without its importer.
       */
      constructor(specifier, message) {
        super(message);
        this.specifier = specifier;
      }
      specifier;
      name = "ModuleNotFoundError";
      code = "ERR_MODULE_NOT_FOUND";
    };
    EntryTree = class _EntryTree {
      static sep = ":";
      ctx;
      enableLogs;
      root;
      store = /* @__PURE__ */ Object.create(null);
      constructor(ctx) {
        this.ctx = ctx.extend({ baseUrl: ctx.baseUrl });
        this.root = new EntryGroup(this.ctx, this);
        const entry = this.ctx.fiber.entry;
        if (entry) entry.subtree = this;
      }
      get context() {
        return this.ctx;
      }
      /** Iterate entries in this tree and any nested subtrees. */
      *entries() {
        for (const entry of Object.values(this.store)) {
          yield entry;
          if (!entry.subtree) continue;
          yield* entry.subtree.entries();
        }
      }
      /** Return pending import and lifecycle tasks owned by this tree. */
      getTasks() {
        return [...this.entries()].map((entry) => entry._initTask || entry.fiber?.inertia).filter(isNonNullable);
      }
      /** Wait until this tree has no pending import or lifecycle tasks. */
      async await() {
        while (true) {
          const tasks = this.getTasks();
          if (!tasks.length) return;
          await Promise.allSettled(tasks);
        }
      }
      /**
       * Assign a random tree-local id when `options.id` is absent. Explicit ids
       * may contain `EntryTree.sep`; `resolve()` and `resolveGroup()` cannot
       * address such entries by nested path.
       * @param options - Entry options; a generated id is written to `options.id`.
       * @returns The existing or generated id.
       */
      ensureId(options) {
        if (!options.id) {
          do {
            options.id = Math.random().toString(16).slice(2, 10);
          } while (this.store[options.id]);
        }
        return options.id;
      }
      /** Resolve an entry by id, including nested ids separated by `EntryTree.sep`. */
      resolve(id) {
        const parts = id.split(_EntryTree.sep);
        let tree = this;
        const final = parts.pop();
        for (const part of parts) {
          tree = tree.store[part]?.subtree;
          if (!tree) throw new Error(`cannot resolve entry ${id}`);
        }
        const entry = tree.store[final];
        if (!entry) throw new Error(`cannot resolve entry ${id}`);
        return entry;
      }
      resolveGroup(id) {
        if (!id) return this.root;
        const entry = this.resolve(id);
        if (!entry.subgroup) throw new Error(`entry ${id} is not a group`);
        return entry.subgroup;
      }
      /** Create an entry in the root group or a nested group. */
      async create(options, parent = null, position = Infinity) {
        const group = this.resolveGroup(parent);
        const issues = validateOptions(options, _EntryTree.sep, true);
        if (issues.length) throw new EntryValidationError(issues);
        const id = group.tree.ensureId(options);
        group.data.splice(position, 0, options);
        group.tree.commit({ id, group, options });
        return group.create(options);
      }
      /** Stop and remove an entry from its parent group. */
      remove(id) {
        const entry = this.resolve(id);
        const group = entry.parent;
        const legacy = entry.options;
        group.remove(legacy.id);
        group.tree.commit({ id: legacy.id, group, legacy });
      }
      /** Update an entry and optionally move it to another group. */
      async update(id, options, parent, position) {
        const entry = this.resolve(id);
        const source = entry.parent;
        const legacy = { ...entry.options };
        const issues = validateOptions(Entry.merge({ ...legacy }, options), _EntryTree.sep, true);
        if (issues.length) throw new EntryValidationError(issues);
        if (parent !== void 0) {
          const target = this.resolveGroup(parent);
          const moved = target.tree === source.tree ? [] : members(entry);
          for (const member of moved) {
            const { id: id2 } = member.options;
            if (target.tree.store[id2]) throw new Error(`entry ${id2} already exists in the target tree`);
          }
          source.unlink(entry.options);
          target.data.splice(position ?? Infinity, 0, entry.options);
          entry.parent = target;
          for (const member of moved) {
            delete source.tree.store[member.options.id];
            target.tree.store[member.options.id] = member;
            if (member.subgroup?.tree === source.tree) member.subgroup.tree = target.tree;
          }
        }
        const task = entry.update(options, false, true);
        if (entry.parent.tree !== source.tree) {
          source.tree.commit({ id: legacy.id, group: source, legacy });
          entry.parent.tree.commit({ id: legacy.id, group: entry.parent, options: entry.options });
        } else {
          const from2 = entry.parent === source ? void 0 : source;
          entry.parent.tree.commit({ id: legacy.id, group: entry.parent, from: from2, options: entry.options, legacy });
        }
        return task;
      }
      /** Resolve a `cordis:` builtin; the Codewhale host supplies every other module from its reviewed closure. */
      import(name, _getOuterStack) {
        if (name.startsWith("cordis:")) {
          return this.ctx.loader.builtins[name.slice(7)];
        }
        throw new ModuleNotFoundError(name, `Cannot find module ${JSON.stringify(name)} in the reviewed module closure`);
      }
      /**
       * Where a value of the entry options is written. A path that leaves the
       * source falls back to its deepest written ancestor.
       * @param _id - Tree-local entry id.
       * @param _path - Path inside the entry options.
       * @returns The source position, or undefined for trees without a source file.
       */
      getLocation(_id, _path) {
        return void 0;
      }
    };
  }
});

// src/dsh/upstream/loader/src/config/diff.ts
function isSchemastery(schema4) {
  return schema4?.["~standard"].vendor === "schemastery";
}
function isRecord(value) {
  if (!value || typeof value !== "object" || isJsExpr(value)) return false;
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
}
function equal(a, b, schema4, ancestors) {
  if (schema4?.meta?.volatile) return true;
  if (schema4?.type !== "object" || !schema4.dict || ancestors.has(schema4)) return deepEqual(a, b, true);
  const left = a ?? schema4.meta?.default;
  const right = b ?? schema4.meta?.default;
  if (!isRecord(left) || !isRecord(right)) return deepEqual(left, right, true);
  const { dict } = schema4;
  ancestors.add(schema4);
  try {
    return Object.keys({ ...left, ...right }).every(
      (key) => equal(left[key], right[key], Object.hasOwn(dict, key) ? dict[key] : void 0, ancestors)
    );
  } finally {
    ancestors.delete(schema4);
  }
}
function equalExceptVolatile(previous, next, schema4) {
  return isSchemastery(schema4) ? equal(previous, next, schema4, /* @__PURE__ */ new Set()) : deepEqual(previous, next, true);
}
var init_diff = __esm({
  "src/dsh/upstream/loader/src/config/diff.ts"() {
    "use strict";
    init_lib();
    init_utils();
  }
});

// src/dsh/upstream/loader/src/config/entry.ts
function takeEntries(object, keys) {
  const indexed = object;
  const result = [];
  for (const key of keys) {
    if (!(key in object)) continue;
    result.push([key, indexed[key]]);
    delete indexed[key];
  }
  return result;
}
function sortKeys(object, prepend = ["id", "name"], append = ["config"]) {
  const part1 = takeEntries(object, prepend);
  const part2 = takeEntries(object, append);
  const rest = takeEntries(object, Object.keys(object)).sort(([a], [b]) => a.localeCompare(b));
  return Object.assign(object, Object.fromEntries([...part1, ...rest, ...part2]));
}
var Entry;
var init_entry = __esm({
  "src/dsh/upstream/loader/src/config/entry.ts"() {
    "use strict";
    init_lib2();
    init_lib();
    init_tree();
    init_utils();
    init_diff();
    init_fiber_state();
    Entry = class _Entry {
      constructor(loader) {
        this.loader = loader;
        this.ctx = loader.ctx.extend({ [_Entry.key]: this });
        this.context.emit("loader/entry-init", this);
      }
      loader;
      static key = /* @__PURE__ */ Symbol.for("cordis.entry");
      ctx;
      fiber;
      /** Raw import result before export normalization; HMR updates it after a successful reload. */
      moduleNamespace;
      parent;
      // safety: call `entry.update()` immediately after creating an entry
      options = {};
      subgroup;
      subtree;
      _initTask;
      /**
       * Merge partial options into `target`; a nullish value deletes its key.
       * @param target - Options to modify in place.
       * @param options - Changes to apply.
       * @returns `target`.
       */
      static merge(target, options) {
        for (const [key, value] of Object.entries(options)) {
          if (isNullable(value)) {
            delete target[key];
          } else {
            target[key] = value;
          }
        }
        return target;
      }
      get context() {
        return this.ctx;
      }
      get id() {
        let id = this.options.id;
        if (this.parent.tree.ctx.fiber.entry) {
          id = this.parent.tree.ctx.fiber.entry.id + EntryTree.sep + id;
        }
        return id;
      }
      /** True when this entry or any owning parent entry is disabled. */
      get disabled() {
        if (this.options.group) return false;
        let entry = this;
        do {
          if (this._resolveDisabled(entry.options)) return true;
          entry = entry.parent.ctx.fiber.entry;
        } while (entry);
        return false;
      }
      /**
       * Effective disabled state: a `!!js` expression evaluates against the loader
       * context. The raw node stays in the options, so write-back keeps the form.
       */
      _resolveDisabled(options) {
        return isJsExpr(options.disabled) ? Boolean(this.evaluate(options.disabled.__jsExpr)) : Boolean(options.disabled);
      }
      evaluate(expr) {
        return evaluate(this.ctx, expr);
      }
      async _patchContext(diff) {
        await this.context.waterfall("loader/patch-context", this, async () => {
          Object.setPrototypeOf(this.ctx, this.parent.ctx);
          if (this.fiber?.uid && (diff.includes("config") || this.options.group)) {
            const fiber = this.fiber.ctx.fiber;
            for (const name of Object.keys(fiber.inject)) fiber._checkImpl(name);
            await fiber.update(this.options.config, true);
          }
        });
      }
      async refresh() {
        if (this.fiber) return;
        if (this.disabled) return;
        await this.init();
      }
      /** Merge new options, restart as needed, and persist through the parent tree. */
      async update(options, create = false, force = false) {
        const legacy = { ...this.options };
        if (create) {
          this.options = options;
        } else {
          _Entry.merge(this.options, options);
        }
        sortKeys(this.options);
        if (this.disabled) {
          await this.fiber?.dispose();
          return;
        }
        if (this.fiber?.uid) {
          const changes = Object.keys({ ...this.options, ...legacy }).filter((key) => !deepEqual(
            this.options[key],
            legacy[key],
            key === "config"
          ));
          const volatileOnly = changes.length === 1 && changes[0] === "config" && this.fiber.state === FiberState.ACTIVE && Object.getPrototypeOf(this.ctx) === this.parent.ctx && equalExceptVolatile(legacy.config, this.options.config, this.fiber.runtime?.Config);
          if (volatileOnly) this.fiber.rawConfig = this.options.config;
          const pending = volatileOnly && this._commitVolatile() ? [] : changes;
          if (!pending.length && !force) return;
          this.context.emit("loader/partial-dispose", this, legacy, true);
          await this._patchContext(pending);
        } else {
          await this.init();
        }
      }
      /**
       * Parse a volatile-only raw config change and commit its values into the running fiber's references.
       * An invalid candidate is logged and leaves the running references unchanged; the raw config stays retained for the next activation.
       * @returns `false` when an ordinary effective value changed, so the caller applies the ordinary update lifecycle.
       */
      _commitVolatile() {
        const fiber = this.fiber.ctx.fiber;
        const refs = volatileEntries(fiber.effectiveConfig);
        if (!refs.length) return true;
        const raw = this.options.config;
        let candidate;
        try {
          candidate = fiber.resolveConfig(raw);
        } catch (error) {
          this.ctx.logger.warn("volatile config update failed for %C", this.options.id);
          this.ctx.logger.warn(error);
          return true;
        }
        if (!deepEqual(fiber.effectiveConfig, candidate, true)) {
          this.ctx.logger.debug("ordinary config values of %C changed with its volatile values; applying the ordinary update", this.options.id);
          return false;
        }
        const paths = refs.flatMap(({ path: path2, ref: ref2 }) => {
          const source = path2.reduce((value, key) => Reflect.get(value, key), candidate);
          if (deepEqual(ref2.get(), source.get(), true)) return [];
          updateVolatile(ref2, source);
          return [path2];
        });
        if (!paths.length) return true;
        const self = Object.create(fiber.ctx);
        Reflect.set(self, Context.filter, (owner) => owner.fiber === fiber);
        try {
          fiber.ctx.emit(self, "loader/volatile-update", paths);
        } catch (error) {
          this.ctx.logger.warn(error);
        }
        return true;
      }
      /**
       * Where a value of this entry's options is written.
       * @param path - Path inside the entry options; empty for the entry itself.
       * @returns The source position, or undefined when the tree has no source.
       */
      getLocation(path2 = []) {
        return this.parent.tree.getLocation(this.options.id, path2);
      }
      /** Stack frames from this entry out through its owning entries, each with its source position when known. */
      getOuterStack = () => this.parent.getOuterStack(this.options.id);
      /**
       * Rewrite a config validation error to list each issue with its source position, when this entry has a source.
       * @param error - Error to rewrite in place.
       */
      traceValidation(error) {
        const frames = this.getOuterStack();
        if (!frames.length) return;
        const issues = error.issues.map(({ message, path: path2 }) => ({ message, path: ValidationError.normalizePath(path2) }));
        const locate2 = (path2) => this.getLocation(["config", ...path2]);
        relocate(error, formatIssues("invalid config", issues, locate2), frames);
      }
      _reportImport(error) {
        if (error instanceof ModuleNotFoundError) {
          const location = this.getLocation(["name"]);
          if (location) {
            const [first2, ...hints] = error.message.split("\n");
            relocate(error, [`${first2} (at name, ${formatLocation(location)})`, ...hints].join("\n"), this.getOuterStack());
          }
        }
        this.ctx.logger.error(error);
      }
      /** Import and start the configured plugin if it is not already running. */
      async init() {
        try {
          await (this._initTask ??= this._init());
        } finally {
          this._initTask = void 0;
        }
        this.fiber?.await().catch(() => {
        }).finally(() => {
          if (this.loader.getTasks().length) return;
          this.ctx.reflect.notify(["loader"]);
        });
      }
      async _init() {
        let moduleNamespace;
        try {
          moduleNamespace = await this.parent.tree.import(this.options.name, this.getOuterStack);
        } catch (error) {
          this._reportImport(error);
          return;
        }
        const plugin = this.loader.unwrapExports(moduleNamespace);
        await this._patchContext([]);
        this.loader.showLog(this, "apply");
        this.fiber = this.ctx.registry.plugin(plugin, this.options.config, this.getOuterStack);
        this.moduleNamespace = moduleNamespace;
      }
    };
  }
});

// src/dsh/upstream/loader/src/config/isolate.ts
function normalizeRecord(source) {
  if (!source) return void 0;
  const result = /* @__PURE__ */ Object.create(null);
  for (const [key, value] of Object.entries(source)) {
    result[normalizeServiceName(key)] = value;
  }
  return result;
}
function swap(target, source) {
  for (const key of Reflect.ownKeys(target)) {
    Reflect.deleteProperty(target, key);
  }
  for (const key of Reflect.ownKeys(source || {})) {
    Reflect.defineProperty(target, key, Reflect.getOwnPropertyDescriptor(source, key));
  }
}
function isolate(ctx) {
  const realms = /* @__PURE__ */ Object.create(null);
  const delims = /* @__PURE__ */ Object.create(null);
  function access2(entry, name, create = false) {
    let realm;
    const label2 = normalizeRecord(entry.options.isolate)?.[name];
    if (!label2) return;
    if (label2 === true) {
      realm = entry.realm ??= new LocalRealm(entry);
    } else if (create) {
      realm = realms[label2] ??= new GlobalRealm(label2);
    } else {
      realm = realms[label2];
    }
    return realm?.access(name, create);
  }
  ctx.on("loader/entry-init", (entry) => {
    entry.ctx[Context.intercept] = Object.create(entry.ctx[Context.intercept]);
    entry.ctx[Context.isolate] = Object.create(entry.ctx[Context.isolate]);
  });
  ctx.on("loader/patch-context", async (entry, next) => {
    const newMap = Object.create(entry.parent.ctx[Context.isolate]);
    for (const name of Object.keys(normalizeRecord(entry.options.isolate) ?? {})) {
      newMap[name] = access2(entry, name, true);
    }
    const diff = /* @__PURE__ */ Object.create(null);
    const oldMap = entry.ctx[Context.isolate];
    for (const name in { ...newMap, ...delims }) {
      if (newMap[name] === oldMap[name]) continue;
      const delim = delims[name] ??= /* @__PURE__ */ Symbol(`delim:${name}`);
      entry.ctx[delim] = /* @__PURE__ */ Symbol(`${name}#${entry.id}`);
      for (const symbol of [oldMap[name], newMap[name]]) {
        const impl = symbol && entry.ctx.reflect.store[symbol];
        if (!impl) continue;
        const fiber = impl.ctx.fiber;
        if (!fiber) {
          entry.ctx.logger.warn(new Error(`expected service ${name} to be implemented`));
          continue;
        }
        diff[name] = [oldMap[name], newMap[name], entry.ctx[delim], fiber.ctx[delim]];
        if (entry.ctx[delim] !== fiber.ctx[delim]) break;
      }
    }
    Object.setPrototypeOf(entry.ctx[Context.isolate], entry.parent.ctx[Context.isolate]);
    Object.setPrototypeOf(entry.ctx[Context.intercept], entry.parent.ctx[Context.intercept]);
    swap(entry.ctx[Context.isolate], newMap);
    swap(entry.ctx[Context.intercept], normalizeRecord(entry.options.intercept));
    await next();
    for (const [symbol1, symbol2, flag1, flag2] of Object.values(diff)) {
      const impl = entry.ctx.reflect.store[symbol1];
      if (flag1 === flag2 && impl && !entry.ctx.reflect.store[symbol2]) {
        entry.ctx.reflect.store[symbol2] = impl;
        delete entry.ctx.reflect.store[symbol1];
        impl.isolate = symbol2;
      }
    }
    ctx.reflect.notify(Object.keys(diff), (ctx2, name) => {
      const [symbol1, symbol2, flag1, flag2] = diff[name];
      const symbol3 = ctx2[Context.isolate][name];
      const flag3 = ctx2[delims[name]];
      return (symbol1 === symbol3 || symbol2 === symbol3) && flag1 === flag3 !== (flag1 === flag2);
    });
    for (const name in delims) {
      if (!Reflect.ownKeys(newMap).includes(name)) {
        delete entry.ctx[delims[name]];
      }
    }
  });
  ctx.on("loader/partial-dispose", (entry, legacy, active) => {
    const activeIsolate = normalizeRecord(entry.options.isolate);
    for (const [name, label2] of Object.entries(normalizeRecord(legacy.isolate) ?? {})) {
      if (label2 === true) continue;
      if (active && activeIsolate?.[name] === label2) continue;
      const realm = realms[label2];
      if (!realm) continue;
      for (const entry2 of ctx.loader.entries()) {
        if (normalizeRecord(entry2.options.isolate)?.[name] === realm.label) return;
      }
      realm.delete(name);
      if (!realm.size) {
        delete realms[realm.label];
      }
    }
  });
}
var Realm, LocalRealm, GlobalRealm;
var init_isolate = __esm({
  "src/dsh/upstream/loader/src/config/isolate.ts"() {
    "use strict";
    init_lib2();
    Realm = class {
      store = /* @__PURE__ */ Object.create(null);
      access(key, create = false) {
        if (create) {
          return this.store[key] ??= /* @__PURE__ */ Symbol(`${key}${this.suffix}`);
        } else {
          return this.store[key] ?? /* @__PURE__ */ Symbol(`${key}${this.suffix}`);
        }
      }
      delete(key) {
        delete this.store[key];
      }
      get size() {
        return Object.keys(this.store).length;
      }
    };
    LocalRealm = class extends Realm {
      constructor(entry) {
        super();
        this.entry = entry;
      }
      entry;
      get suffix() {
        return "#" + this.entry.options.id;
      }
    };
    GlobalRealm = class extends Realm {
      constructor(label2) {
        super();
        this.label = label2;
      }
      label;
      get suffix() {
        return "@" + this.label;
      }
    };
  }
});

// src/dsh/upstream/loader/src/internal.ts
import { createRequire } from "node:module";
var ModuleLoader;
var init_internal = __esm({
  "src/dsh/upstream/loader/src/internal.ts"() {
    "use strict";
    ((ModuleLoader2) => {
      let _cachedLoader;
      function requireInternal(id) {
        const require3 = createRequire(import.meta.url);
        if (process.execArgv.includes("--expose-internals")) {
          try {
            return require3(id);
          } catch {
          }
        }
        try {
          return require3("node-addon-require-builtin").requireBuiltin(id);
        } catch {
        }
      }
      function fromInternal() {
        if (_cachedLoader) return _cachedLoader;
        const [major] = process.versions.node.split(".").map(Number);
        if (major < 22) return;
        const raw = requireInternal("internal/modules/esm/loader")?.getOrInitializeCascadedLoader();
        if (!raw) return;
        const version2 = typeof raw.getOrCreateModuleJob === "function" ? "v2" : typeof raw.getModuleJobForImport === "function" ? "v1" : void 0;
        if (!version2) return;
        return _cachedLoader = Object.assign(raw, { version: version2 });
      }
      ModuleLoader2.fromInternal = fromInternal;
    })(ModuleLoader || (ModuleLoader = {}));
  }
});

// src/dsh/upstream/loader/src/index.ts
var Loader;
var init_src = __esm({
  "src/dsh/upstream/loader/src/index.ts"() {
    "use strict";
    init_lib2();
    init_lib();
    init_entry();
    init_group();
    init_isolate();
    init_tree();
    init_utils();
    init_fiber_state();
    init_entry();
    init_group();
    init_isolate();
    init_tree();
    init_utils();
    init_internal();
    Loader = class extends EntryTree {
      constructor(ctx, config = {}) {
        super(ctx);
        this.config = config;
        if (config.baseUrl) {
          this.ctx.baseUrl = config.baseUrl;
        }
        const self = this;
        defineProperty(this, Service.tracker, {
          associate: "loader",
          property: "ctx",
          noShadow: true
        });
        ctx.reflect.provide("loader", this, this[Service.check]);
        const sources = /* @__PURE__ */ new WeakMap();
        ctx.on("internal/config", (fiber, next) => {
          if (!fiber.entry || fiber.parent.fiber?.entry === fiber.entry) return next();
          try {
            return next();
          } catch (error) {
            if (ValidationError.is(error) && sources.get(fiber) === fiber.entry.options.config) {
              fiber.entry.traceValidation(error);
            }
            throw error;
          }
        }, { prepend: true });
        ctx.on("internal/config", (fiber, next) => {
          const config2 = next();
          if (!fiber.entry || fiber.parent.fiber?.entry === fiber.entry) return config2;
          sources.set(fiber, config2);
          if (fiber.runtime?.callback?.[EntryGroup.key]) return config2;
          return interpolate(fiber.ctx, config2);
        });
        ctx.on("internal/commit", (fiber, config2) => {
          if (!fiber.entry || fiber.parent.fiber?.entry === fiber.entry) return;
          const schema4 = fiber.runtime?.Config;
          const unparse = schema4?.simplify;
          const { entry } = fiber;
          const legacy = { ...entry.options };
          entry.options.config = unparse ? unparse.call(schema4, config2) : config2;
          entry.parent.tree.commit({ id: entry.options.id, group: entry.parent, options: entry.options, legacy });
        });
        ctx.on("internal/update", function(config2, next) {
          if (!this.entry || this.parent.fiber?.entry === this.entry) return next();
          self.showLog(this.entry, "reload");
          return next();
        }, { global: true });
        ctx.on("internal/plugin", (fiber) => {
          if (fiber.parent[Entry.key] && !fiber.entry) {
            fiber.entry = fiber.parent[Entry.key];
            Inject.resolve(fiber.entry.options.inject, fiber.inject);
          }
          if (fiber.uid) return;
          if (!fiber.entry) return;
          if (fiber.parent.fiber?.entry === fiber.entry) return;
          if (!ctx.registry.has(fiber.runtime.callback)) return;
          if (!fiber.entry.parent.tree.ctx.fiber.uid) return;
          const { entry } = fiber;
          this.showLog(entry, "unload");
          if (fiber.parent.fiber.state === FiberState.UNLOADING) return;
          if (entry.parent.tree.store[entry.options.id] !== entry) return;
          if (entry.disabled) return;
          const legacy = { ...entry.options };
          entry.options.disabled = true;
          entry.parent.tree.commit({ id: entry.options.id, group: entry.parent, options: entry.options, legacy });
        });
        ctx.plugin(isolate);
      }
      config;
      envData = process.env.CORDIS_SHARED ? JSON.parse(process.env.CORDIS_SHARED) : { startTime: Date.now() };
      name = "loader";
      // Codewhale host delta: native internals/addon probing is unavailable.
      // EntryTree.import() refuses every specifier except `cordis:` builtins.
      internal = void 0;
      builtins = /* @__PURE__ */ Object.create(null);
      commit(_change) {
      }
      [Service.check]() {
        const config = Service.prototype[Service.resolveIntercept].call(this);
        if (config.await && this.getTasks().length) return false;
        return true;
      }
      showLog(entry, type) {
        if (entry.options.group || !entry.parent.tree.enableLogs) return;
        this.ctx[Context.root].logger?.("loader").info("%s plugin %C", type, entry.options.name);
      }
      /** Return the loader entry id that owns `fiber`, if any. */
      locate(fiber = this.ctx.fiber) {
        while (1) {
          if (fiber.entry) return fiber.entry.id;
          const next = fiber.parent.fiber;
          if (fiber === next) return;
          fiber = next;
        }
      }
      /** Hook for hosts that can restart the process on full-reload requests. */
      exit() {
      }
      /** Normalize ESM/CJS/default export shapes before applying a plugin. */
      unwrapExports(exports) {
        if (isNullable(exports)) return exports;
        exports = exports.default ?? exports;
        if (!exports.__esModule) return exports;
        return exports.default ?? exports;
      }
    };
  }
});

// node_modules/yaml/browser/dist/nodes/identity.js
function isCollection(node) {
  if (node && typeof node === "object")
    switch (node[NODE_TYPE]) {
      case MAP:
      case SEQ:
        return true;
    }
  return false;
}
function isNode(node) {
  if (node && typeof node === "object")
    switch (node[NODE_TYPE]) {
      case ALIAS:
      case MAP:
      case SCALAR:
      case SEQ:
        return true;
    }
  return false;
}
var ALIAS, DOC, MAP, PAIR, SCALAR, SEQ, NODE_TYPE, isAlias, isDocument, isMap, isPair, isScalar, isSeq, hasAnchor;
var init_identity = __esm({
  "node_modules/yaml/browser/dist/nodes/identity.js"() {
    ALIAS = /* @__PURE__ */ Symbol.for("yaml.alias");
    DOC = /* @__PURE__ */ Symbol.for("yaml.document");
    MAP = /* @__PURE__ */ Symbol.for("yaml.map");
    PAIR = /* @__PURE__ */ Symbol.for("yaml.pair");
    SCALAR = /* @__PURE__ */ Symbol.for("yaml.scalar");
    SEQ = /* @__PURE__ */ Symbol.for("yaml.seq");
    NODE_TYPE = /* @__PURE__ */ Symbol.for("yaml.node.type");
    isAlias = (node) => !!node && typeof node === "object" && node[NODE_TYPE] === ALIAS;
    isDocument = (node) => !!node && typeof node === "object" && node[NODE_TYPE] === DOC;
    isMap = (node) => !!node && typeof node === "object" && node[NODE_TYPE] === MAP;
    isPair = (node) => !!node && typeof node === "object" && node[NODE_TYPE] === PAIR;
    isScalar = (node) => !!node && typeof node === "object" && node[NODE_TYPE] === SCALAR;
    isSeq = (node) => !!node && typeof node === "object" && node[NODE_TYPE] === SEQ;
    hasAnchor = (node) => (isScalar(node) || isCollection(node)) && !!node.anchor;
  }
});

// node_modules/yaml/browser/dist/visit.js
function visit(node, visitor) {
  const visitor_ = initVisitor(visitor);
  if (isDocument(node)) {
    const cd = visit_(null, node.contents, visitor_, Object.freeze([node]));
    if (cd === REMOVE)
      node.contents = null;
  } else
    visit_(null, node, visitor_, Object.freeze([]));
}
function visit_(key, node, visitor, path2) {
  const ctrl = callVisitor(key, node, visitor, path2);
  if (isNode(ctrl) || isPair(ctrl)) {
    replaceNode(key, path2, ctrl);
    return visit_(key, ctrl, visitor, path2);
  }
  if (typeof ctrl !== "symbol") {
    if (isCollection(node)) {
      path2 = Object.freeze(path2.concat(node));
      for (let i2 = 0; i2 < node.items.length; ++i2) {
        const ci = visit_(i2, node.items[i2], visitor, path2);
        if (typeof ci === "number")
          i2 = ci - 1;
        else if (ci === BREAK)
          return BREAK;
        else if (ci === REMOVE) {
          node.items.splice(i2, 1);
          i2 -= 1;
        }
      }
    } else if (isPair(node)) {
      path2 = Object.freeze(path2.concat(node));
      const ck = visit_("key", node.key, visitor, path2);
      if (ck === BREAK)
        return BREAK;
      else if (ck === REMOVE)
        node.key = null;
      const cv = visit_("value", node.value, visitor, path2);
      if (cv === BREAK)
        return BREAK;
      else if (cv === REMOVE)
        node.value = null;
    }
  }
  return ctrl;
}
async function visitAsync(node, visitor) {
  const visitor_ = initVisitor(visitor);
  if (isDocument(node)) {
    const cd = await visitAsync_(null, node.contents, visitor_, Object.freeze([node]));
    if (cd === REMOVE)
      node.contents = null;
  } else
    await visitAsync_(null, node, visitor_, Object.freeze([]));
}
async function visitAsync_(key, node, visitor, path2) {
  const ctrl = await callVisitor(key, node, visitor, path2);
  if (isNode(ctrl) || isPair(ctrl)) {
    replaceNode(key, path2, ctrl);
    return visitAsync_(key, ctrl, visitor, path2);
  }
  if (typeof ctrl !== "symbol") {
    if (isCollection(node)) {
      path2 = Object.freeze(path2.concat(node));
      for (let i2 = 0; i2 < node.items.length; ++i2) {
        const ci = await visitAsync_(i2, node.items[i2], visitor, path2);
        if (typeof ci === "number")
          i2 = ci - 1;
        else if (ci === BREAK)
          return BREAK;
        else if (ci === REMOVE) {
          node.items.splice(i2, 1);
          i2 -= 1;
        }
      }
    } else if (isPair(node)) {
      path2 = Object.freeze(path2.concat(node));
      const ck = await visitAsync_("key", node.key, visitor, path2);
      if (ck === BREAK)
        return BREAK;
      else if (ck === REMOVE)
        node.key = null;
      const cv = await visitAsync_("value", node.value, visitor, path2);
      if (cv === BREAK)
        return BREAK;
      else if (cv === REMOVE)
        node.value = null;
    }
  }
  return ctrl;
}
function initVisitor(visitor) {
  if (typeof visitor === "object" && (visitor.Collection || visitor.Node || visitor.Value)) {
    return Object.assign({
      Alias: visitor.Node,
      Map: visitor.Node,
      Scalar: visitor.Node,
      Seq: visitor.Node
    }, visitor.Value && {
      Map: visitor.Value,
      Scalar: visitor.Value,
      Seq: visitor.Value
    }, visitor.Collection && {
      Map: visitor.Collection,
      Seq: visitor.Collection
    }, visitor);
  }
  return visitor;
}
function callVisitor(key, node, visitor, path2) {
  if (typeof visitor === "function")
    return visitor(key, node, path2);
  if (isMap(node))
    return visitor.Map?.(key, node, path2);
  if (isSeq(node))
    return visitor.Seq?.(key, node, path2);
  if (isPair(node))
    return visitor.Pair?.(key, node, path2);
  if (isScalar(node))
    return visitor.Scalar?.(key, node, path2);
  if (isAlias(node))
    return visitor.Alias?.(key, node, path2);
  return void 0;
}
function replaceNode(key, path2, node) {
  const parent = path2[path2.length - 1];
  if (isCollection(parent)) {
    parent.items[key] = node;
  } else if (isPair(parent)) {
    if (key === "key")
      parent.key = node;
    else
      parent.value = node;
  } else if (isDocument(parent)) {
    parent.contents = node;
  } else {
    const pt = isAlias(parent) ? "alias" : "scalar";
    throw new Error(`Cannot replace node with ${pt} parent`);
  }
}
var BREAK, SKIP, REMOVE;
var init_visit = __esm({
  "node_modules/yaml/browser/dist/visit.js"() {
    init_identity();
    BREAK = /* @__PURE__ */ Symbol("break visit");
    SKIP = /* @__PURE__ */ Symbol("skip children");
    REMOVE = /* @__PURE__ */ Symbol("remove node");
    visit.BREAK = BREAK;
    visit.SKIP = SKIP;
    visit.REMOVE = REMOVE;
    visitAsync.BREAK = BREAK;
    visitAsync.SKIP = SKIP;
    visitAsync.REMOVE = REMOVE;
  }
});

// node_modules/yaml/browser/dist/doc/directives.js
var escapeChars, escapeTagName, Directives;
var init_directives = __esm({
  "node_modules/yaml/browser/dist/doc/directives.js"() {
    init_identity();
    init_visit();
    escapeChars = {
      "!": "%21",
      ",": "%2C",
      "[": "%5B",
      "]": "%5D",
      "{": "%7B",
      "}": "%7D"
    };
    escapeTagName = (tn) => tn.replace(/[!,[\]{}]/g, (ch) => escapeChars[ch]);
    Directives = class _Directives {
      constructor(yaml, tags) {
        this.docStart = null;
        this.docEnd = false;
        this.yaml = Object.assign({}, _Directives.defaultYaml, yaml);
        this.tags = Object.assign({}, _Directives.defaultTags, tags);
      }
      clone() {
        const copy = new _Directives(this.yaml, this.tags);
        copy.docStart = this.docStart;
        return copy;
      }
      /**
       * During parsing, get a Directives instance for the current document and
       * update the stream state according to the current version's spec.
       */
      atDocument() {
        const res = new _Directives(this.yaml, this.tags);
        switch (this.yaml.version) {
          case "1.1":
            this.atNextDocument = true;
            break;
          case "1.2":
            this.atNextDocument = false;
            this.yaml = {
              explicit: _Directives.defaultYaml.explicit,
              version: "1.2"
            };
            this.tags = Object.assign({}, _Directives.defaultTags);
            break;
        }
        return res;
      }
      /**
       * @param onError - May be called even if the action was successful
       * @returns `true` on success
       */
      add(line, onError) {
        if (this.atNextDocument) {
          this.yaml = { explicit: _Directives.defaultYaml.explicit, version: "1.1" };
          this.tags = Object.assign({}, _Directives.defaultTags);
          this.atNextDocument = false;
        }
        const parts = line.trim().split(/[ \t]+/);
        const name = parts.shift();
        switch (name) {
          case "%TAG": {
            if (parts.length !== 2) {
              onError(0, "%TAG directive should contain exactly two parts");
              if (parts.length < 2)
                return false;
            }
            const [handle, prefix] = parts;
            this.tags[handle] = prefix;
            return true;
          }
          case "%YAML": {
            this.yaml.explicit = true;
            if (parts.length !== 1) {
              onError(0, "%YAML directive should contain exactly one part");
              return false;
            }
            const [version2] = parts;
            if (version2 === "1.1" || version2 === "1.2") {
              this.yaml.version = version2;
              return true;
            } else {
              const isValid = /^\d+\.\d+$/.test(version2);
              onError(6, `Unsupported YAML version ${version2}`, isValid);
              return false;
            }
          }
          default:
            onError(0, `Unknown directive ${name}`, true);
            return false;
        }
      }
      /**
       * Resolves a tag, matching handles to those defined in %TAG directives.
       *
       * @returns Resolved tag, which may also be the non-specific tag `'!'` or a
       *   `'!local'` tag, or `null` if unresolvable.
       */
      tagName(source, onError) {
        if (source === "!")
          return "!";
        if (source[0] !== "!") {
          onError(`Not a valid tag: ${source}`);
          return null;
        }
        if (source[1] === "<") {
          const verbatim = source.slice(2, -1);
          if (verbatim === "!" || verbatim === "!!") {
            onError(`Verbatim tags aren't resolved, so ${source} is invalid.`);
            return null;
          }
          if (source[source.length - 1] !== ">")
            onError("Verbatim tags must end with a >");
          return verbatim;
        }
        const [, handle, suffix] = source.match(/^(.*!)([^!]*)$/s);
        if (!suffix)
          onError(`The ${source} tag has no suffix`);
        const prefix = this.tags[handle];
        if (prefix) {
          try {
            return prefix + decodeURIComponent(suffix);
          } catch (error) {
            onError(String(error));
            return null;
          }
        }
        if (handle === "!")
          return source;
        onError(`Could not resolve tag: ${source}`);
        return null;
      }
      /**
       * Given a fully resolved tag, returns its printable string form,
       * taking into account current tag prefixes and defaults.
       */
      tagString(tag) {
        for (const [handle, prefix] of Object.entries(this.tags)) {
          if (tag.startsWith(prefix))
            return handle + escapeTagName(tag.substring(prefix.length));
        }
        return tag[0] === "!" ? tag : `!<${tag}>`;
      }
      toString(doc) {
        const lines = this.yaml.explicit ? [`%YAML ${this.yaml.version || "1.2"}`] : [];
        const tagEntries = Object.entries(this.tags);
        let tagNames;
        if (doc && tagEntries.length > 0 && isNode(doc.contents)) {
          const tags = {};
          visit(doc.contents, (_key, node) => {
            if (isNode(node) && node.tag)
              tags[node.tag] = true;
          });
          tagNames = Object.keys(tags);
        } else
          tagNames = [];
        for (const [handle, prefix] of tagEntries) {
          if (handle === "!!" && prefix === "tag:yaml.org,2002:")
            continue;
          if (!doc || tagNames.some((tn) => tn.startsWith(prefix)))
            lines.push(`%TAG ${handle} ${prefix}`);
        }
        return lines.join("\n");
      }
    };
    Directives.defaultYaml = { explicit: false, version: "1.2" };
    Directives.defaultTags = { "!!": "tag:yaml.org,2002:" };
  }
});

// node_modules/yaml/browser/dist/doc/anchors.js
function anchorIsValid(anchor) {
  if (/[\x00-\x19\s,[\]{}]/.test(anchor)) {
    const sa = JSON.stringify(anchor);
    const msg = `Anchor must not contain whitespace or control characters: ${sa}`;
    throw new Error(msg);
  }
  return true;
}
function anchorNames(root) {
  const anchors = /* @__PURE__ */ new Set();
  visit(root, {
    Value(_key, node) {
      if (node.anchor)
        anchors.add(node.anchor);
    }
  });
  return anchors;
}
function findNewAnchor(prefix, exclude) {
  for (let i2 = 1; true; ++i2) {
    const name = `${prefix}${i2}`;
    if (!exclude.has(name))
      return name;
  }
}
function createNodeAnchors(doc, prefix) {
  const aliasObjects = [];
  const sourceObjects = /* @__PURE__ */ new Map();
  let prevAnchors = null;
  return {
    onAnchor: (source) => {
      aliasObjects.push(source);
      prevAnchors ?? (prevAnchors = anchorNames(doc));
      const anchor = findNewAnchor(prefix, prevAnchors);
      prevAnchors.add(anchor);
      return anchor;
    },
    /**
     * With circular references, the source node is only resolved after all
     * of its child nodes are. This is why anchors are set only after all of
     * the nodes have been created.
     */
    setAnchors: () => {
      for (const source of aliasObjects) {
        const ref2 = sourceObjects.get(source);
        if (typeof ref2 === "object" && ref2.anchor && (isScalar(ref2.node) || isCollection(ref2.node))) {
          ref2.node.anchor = ref2.anchor;
        } else {
          const error = new Error("Failed to resolve repeated object (this should not happen)");
          error.source = source;
          throw error;
        }
      }
    },
    sourceObjects
  };
}
var init_anchors = __esm({
  "node_modules/yaml/browser/dist/doc/anchors.js"() {
    init_identity();
    init_visit();
  }
});

// node_modules/yaml/browser/dist/doc/applyReviver.js
function applyReviver(reviver, obj, key, val) {
  if (val && typeof val === "object") {
    if (Array.isArray(val)) {
      for (let i2 = 0, len = val.length; i2 < len; ++i2) {
        const v0 = val[i2];
        const v1 = applyReviver(reviver, val, String(i2), v0);
        if (v1 === void 0)
          delete val[i2];
        else if (v1 !== v0)
          val[i2] = v1;
      }
    } else if (val instanceof Map) {
      for (const k of Array.from(val.keys())) {
        const v0 = val.get(k);
        const v1 = applyReviver(reviver, val, k, v0);
        if (v1 === void 0)
          val.delete(k);
        else if (v1 !== v0)
          val.set(k, v1);
      }
    } else if (val instanceof Set) {
      for (const v0 of Array.from(val)) {
        const v1 = applyReviver(reviver, val, v0, v0);
        if (v1 === void 0)
          val.delete(v0);
        else if (v1 !== v0) {
          val.delete(v0);
          val.add(v1);
        }
      }
    } else {
      for (const [k, v0] of Object.entries(val)) {
        const v1 = applyReviver(reviver, val, k, v0);
        if (v1 === void 0)
          delete val[k];
        else if (v1 !== v0)
          val[k] = v1;
      }
    }
  }
  return reviver.call(obj, key, val);
}
var init_applyReviver = __esm({
  "node_modules/yaml/browser/dist/doc/applyReviver.js"() {
  }
});

// node_modules/yaml/browser/dist/nodes/toJS.js
function toJS(value, arg, ctx) {
  if (Array.isArray(value))
    return value.map((v, i2) => toJS(v, String(i2), ctx));
  if (value && typeof value.toJSON === "function") {
    if (!ctx || !hasAnchor(value))
      return value.toJSON(arg, ctx);
    const data2 = { aliasCount: 0, count: 1, res: void 0 };
    ctx.anchors.set(value, data2);
    ctx.onCreate = (res2) => {
      data2.res = res2;
      delete ctx.onCreate;
    };
    const res = value.toJSON(arg, ctx);
    if (ctx.onCreate)
      ctx.onCreate(res);
    return res;
  }
  if (typeof value === "bigint" && !ctx?.keep)
    return Number(value);
  return value;
}
var init_toJS = __esm({
  "node_modules/yaml/browser/dist/nodes/toJS.js"() {
    init_identity();
  }
});

// node_modules/yaml/browser/dist/nodes/Node.js
var NodeBase;
var init_Node = __esm({
  "node_modules/yaml/browser/dist/nodes/Node.js"() {
    init_applyReviver();
    init_identity();
    init_toJS();
    NodeBase = class {
      constructor(type) {
        Object.defineProperty(this, NODE_TYPE, { value: type });
      }
      /** Create a copy of this node.  */
      clone() {
        const copy = Object.create(Object.getPrototypeOf(this), Object.getOwnPropertyDescriptors(this));
        if (this.range)
          copy.range = this.range.slice();
        return copy;
      }
      /** A plain JavaScript representation of this node. */
      toJS(doc, { mapAsMap, maxAliasCount, onAnchor, reviver } = {}) {
        if (!isDocument(doc))
          throw new TypeError("A document argument is required");
        const ctx = {
          anchors: /* @__PURE__ */ new Map(),
          doc,
          keep: true,
          mapAsMap: mapAsMap === true,
          mapKeyWarned: false,
          maxAliasCount: typeof maxAliasCount === "number" ? maxAliasCount : 100
        };
        const res = toJS(this, "", ctx);
        if (typeof onAnchor === "function")
          for (const { count, res: res2 } of ctx.anchors.values())
            onAnchor(res2, count);
        return typeof reviver === "function" ? applyReviver(reviver, { "": res }, "", res) : res;
      }
    };
  }
});

// node_modules/yaml/browser/dist/nodes/Alias.js
function getAliasCount(doc, node, anchors) {
  if (isAlias(node)) {
    const source = node.resolve(doc);
    const anchor = anchors && source && anchors.get(source);
    return anchor ? anchor.count * anchor.aliasCount : 0;
  } else if (isCollection(node)) {
    let count = 0;
    for (const item of node.items) {
      const c = getAliasCount(doc, item, anchors);
      if (c > count)
        count = c;
    }
    return count;
  } else if (isPair(node)) {
    const kc = getAliasCount(doc, node.key, anchors);
    const vc = getAliasCount(doc, node.value, anchors);
    return Math.max(kc, vc);
  }
  return 1;
}
var Alias;
var init_Alias = __esm({
  "node_modules/yaml/browser/dist/nodes/Alias.js"() {
    init_anchors();
    init_visit();
    init_identity();
    init_Node();
    init_toJS();
    Alias = class extends NodeBase {
      constructor(source) {
        super(ALIAS);
        this.source = source;
        Object.defineProperty(this, "tag", {
          set() {
            throw new Error("Alias nodes cannot have tags");
          }
        });
      }
      /**
       * Resolve the value of this alias within `doc`, finding the last
       * instance of the `source` anchor before this node.
       */
      resolve(doc, ctx) {
        if (ctx?.maxAliasCount === 0)
          throw new ReferenceError("Alias resolution is disabled");
        let nodes;
        if (ctx?.aliasResolveCache) {
          nodes = ctx.aliasResolveCache;
        } else {
          nodes = [];
          visit(doc, {
            Node: (_key, node) => {
              if (isAlias(node) || hasAnchor(node))
                nodes.push(node);
            }
          });
          if (ctx)
            ctx.aliasResolveCache = nodes;
        }
        let found = void 0;
        for (const node of nodes) {
          if (node === this)
            break;
          if (node.anchor === this.source)
            found = node;
        }
        if (found && ctx) {
          const { anchors, doc: doc2, maxAliasCount } = ctx;
          let data2 = anchors.get(found);
          if (!data2) {
            toJS(found, null, ctx);
            data2 = anchors.get(found);
          }
          if (data2?.res === void 0) {
            const msg = "This should not happen: Alias anchor was not resolved?";
            throw new ReferenceError(msg);
          }
          if (maxAliasCount >= 0) {
            data2.count += 1;
            if (data2.aliasCount === 0)
              data2.aliasCount = getAliasCount(doc2, found, anchors);
            if (data2.count * data2.aliasCount > maxAliasCount) {
              const msg = "Excessive alias count indicates a resource exhaustion attack";
              throw new ReferenceError(msg);
            }
          }
        }
        return found;
      }
      toJSON(_arg, ctx) {
        if (!ctx)
          return { source: this.source };
        const source = this.resolve(ctx.doc, ctx);
        if (!source) {
          const msg = `Unresolved alias (the anchor must be set before the alias): ${this.source}`;
          throw new ReferenceError(msg);
        }
        return ctx.anchors.get(source).res;
      }
      toString(ctx, _onComment, _onChompKeep) {
        const src = `*${this.source}`;
        if (ctx) {
          anchorIsValid(this.source);
          if (ctx.options.verifyAliasOrder && !ctx.anchors.has(this.source)) {
            const msg = `Unresolved alias (the anchor must be set before the alias): ${this.source}`;
            throw new Error(msg);
          }
          if (ctx.implicitKey)
            return `${src} `;
        }
        return src;
      }
    };
  }
});

// node_modules/yaml/browser/dist/nodes/Scalar.js
var isScalarValue, Scalar;
var init_Scalar = __esm({
  "node_modules/yaml/browser/dist/nodes/Scalar.js"() {
    init_identity();
    init_Node();
    init_toJS();
    isScalarValue = (value) => !value || typeof value !== "function" && typeof value !== "object";
    Scalar = class extends NodeBase {
      constructor(value) {
        super(SCALAR);
        this.value = value;
      }
      toJSON(arg, ctx) {
        return ctx?.keep ? this.value : toJS(this.value, arg, ctx);
      }
      toString() {
        return String(this.value);
      }
    };
    Scalar.BLOCK_FOLDED = "BLOCK_FOLDED";
    Scalar.BLOCK_LITERAL = "BLOCK_LITERAL";
    Scalar.PLAIN = "PLAIN";
    Scalar.QUOTE_DOUBLE = "QUOTE_DOUBLE";
    Scalar.QUOTE_SINGLE = "QUOTE_SINGLE";
  }
});

// node_modules/yaml/browser/dist/doc/createNode.js
function findTagObject(value, tagName, tags) {
  if (tagName) {
    const match = tags.filter((t) => t.tag === tagName);
    const tagObj = match.find((t) => !t.format) ?? match[0];
    if (!tagObj)
      throw new Error(`Tag ${tagName} not found`);
    return tagObj;
  }
  return tags.find((t) => t.identify?.(value) && !t.format);
}
function createNode(value, tagName, ctx) {
  if (isDocument(value))
    value = value.contents;
  if (isNode(value))
    return value;
  if (isPair(value)) {
    const map2 = ctx.schema[MAP].createNode?.(ctx.schema, null, ctx);
    map2.items.push(value);
    return map2;
  }
  if (value instanceof String || value instanceof Number || value instanceof Boolean || typeof BigInt !== "undefined" && value instanceof BigInt) {
    value = value.valueOf();
  }
  const { aliasDuplicateObjects, onAnchor, onTagObj, schema: schema4, sourceObjects } = ctx;
  let ref2 = void 0;
  if (aliasDuplicateObjects && value && typeof value === "object") {
    ref2 = sourceObjects.get(value);
    if (ref2) {
      ref2.anchor ?? (ref2.anchor = onAnchor(value));
      return new Alias(ref2.anchor);
    } else {
      ref2 = { anchor: null, node: null };
      sourceObjects.set(value, ref2);
    }
  }
  if (tagName?.startsWith("!!"))
    tagName = defaultTagPrefix + tagName.slice(2);
  let tagObj = findTagObject(value, tagName, schema4.tags);
  if (!tagObj) {
    if (value && typeof value.toJSON === "function") {
      value = value.toJSON();
    }
    if (!value || typeof value !== "object") {
      const node2 = new Scalar(value);
      if (ref2)
        ref2.node = node2;
      return node2;
    }
    tagObj = value instanceof Map ? schema4[MAP] : Symbol.iterator in Object(value) ? schema4[SEQ] : schema4[MAP];
  }
  if (onTagObj) {
    onTagObj(tagObj);
    delete ctx.onTagObj;
  }
  const node = tagObj?.createNode ? tagObj.createNode(ctx.schema, value, ctx) : typeof tagObj?.nodeClass?.from === "function" ? tagObj.nodeClass.from(ctx.schema, value, ctx) : new Scalar(value);
  if (tagName)
    node.tag = tagName;
  else if (!tagObj.default)
    node.tag = tagObj.tag;
  if (ref2)
    ref2.node = node;
  return node;
}
var defaultTagPrefix;
var init_createNode = __esm({
  "node_modules/yaml/browser/dist/doc/createNode.js"() {
    init_Alias();
    init_identity();
    init_Scalar();
    defaultTagPrefix = "tag:yaml.org,2002:";
  }
});

// node_modules/yaml/browser/dist/nodes/Collection.js
function collectionFromPath(schema4, path2, value) {
  let v = value;
  for (let i2 = path2.length - 1; i2 >= 0; --i2) {
    const k = path2[i2];
    if (typeof k === "number" && Number.isInteger(k) && k >= 0) {
      const a = [];
      a[k] = v;
      v = a;
    } else {
      v = /* @__PURE__ */ new Map([[k, v]]);
    }
  }
  return createNode(v, void 0, {
    aliasDuplicateObjects: false,
    keepUndefined: false,
    onAnchor: () => {
      throw new Error("This should not happen, please report a bug.");
    },
    schema: schema4,
    sourceObjects: /* @__PURE__ */ new Map()
  });
}
var isEmptyPath, Collection;
var init_Collection = __esm({
  "node_modules/yaml/browser/dist/nodes/Collection.js"() {
    init_createNode();
    init_identity();
    init_Node();
    isEmptyPath = (path2) => path2 == null || typeof path2 === "object" && !!path2[Symbol.iterator]().next().done;
    Collection = class extends NodeBase {
      constructor(type, schema4) {
        super(type);
        Object.defineProperty(this, "schema", {
          value: schema4,
          configurable: true,
          enumerable: false,
          writable: true
        });
      }
      /**
       * Create a copy of this collection.
       *
       * @param schema - If defined, overwrites the original's schema
       */
      clone(schema4) {
        const copy = Object.create(Object.getPrototypeOf(this), Object.getOwnPropertyDescriptors(this));
        if (schema4)
          copy.schema = schema4;
        copy.items = copy.items.map((it) => isNode(it) || isPair(it) ? it.clone(schema4) : it);
        if (this.range)
          copy.range = this.range.slice();
        return copy;
      }
      /**
       * Adds a value to the collection. For `!!map` and `!!omap` the value must
       * be a Pair instance or a `{ key, value }` object, which may not have a key
       * that already exists in the map.
       */
      addIn(path2, value) {
        if (isEmptyPath(path2))
          this.add(value);
        else {
          const [key, ...rest] = path2;
          const node = this.get(key, true);
          if (isCollection(node))
            node.addIn(rest, value);
          else if (node === void 0 && this.schema)
            this.set(key, collectionFromPath(this.schema, rest, value));
          else
            throw new Error(`Expected YAML collection at ${key}. Remaining path: ${rest}`);
        }
      }
      /**
       * Removes a value from the collection.
       * @returns `true` if the item was found and removed.
       */
      deleteIn(path2) {
        const [key, ...rest] = path2;
        if (rest.length === 0)
          return this.delete(key);
        const node = this.get(key, true);
        if (isCollection(node))
          return node.deleteIn(rest);
        else
          throw new Error(`Expected YAML collection at ${key}. Remaining path: ${rest}`);
      }
      /**
       * Returns item at `key`, or `undefined` if not found. By default unwraps
       * scalar values from their surrounding node; to disable set `keepScalar` to
       * `true` (collections are always returned intact).
       */
      getIn(path2, keepScalar) {
        const [key, ...rest] = path2;
        const node = this.get(key, true);
        if (rest.length === 0)
          return !keepScalar && isScalar(node) ? node.value : node;
        else
          return isCollection(node) ? node.getIn(rest, keepScalar) : void 0;
      }
      hasAllNullValues(allowScalar) {
        return this.items.every((node) => {
          if (!isPair(node))
            return false;
          const n = node.value;
          return n == null || allowScalar && isScalar(n) && n.value == null && !n.commentBefore && !n.comment && !n.tag;
        });
      }
      /**
       * Checks if the collection includes a value with the key `key`.
       */
      hasIn(path2) {
        const [key, ...rest] = path2;
        if (rest.length === 0)
          return this.has(key);
        const node = this.get(key, true);
        return isCollection(node) ? node.hasIn(rest) : false;
      }
      /**
       * Sets a value in this collection. For `!!set`, `value` needs to be a
       * boolean to add/remove the item from the set.
       */
      setIn(path2, value) {
        const [key, ...rest] = path2;
        if (rest.length === 0) {
          this.set(key, value);
        } else {
          const node = this.get(key, true);
          if (isCollection(node))
            node.setIn(rest, value);
          else if (node === void 0 && this.schema)
            this.set(key, collectionFromPath(this.schema, rest, value));
          else
            throw new Error(`Expected YAML collection at ${key}. Remaining path: ${rest}`);
        }
      }
    };
  }
});

// node_modules/yaml/browser/dist/stringify/stringifyComment.js
function indentComment(comment, indent) {
  if (/^\n+$/.test(comment))
    return comment.substring(1);
  return indent ? comment.replace(/^(?! *$)/gm, indent) : comment;
}
var stringifyComment, lineComment;
var init_stringifyComment = __esm({
  "node_modules/yaml/browser/dist/stringify/stringifyComment.js"() {
    stringifyComment = (str) => str.replace(/^(?!$)(?: $)?/gm, "#");
    lineComment = (str, indent, comment) => str.endsWith("\n") ? indentComment(comment, indent) : comment.includes("\n") ? "\n" + indentComment(comment, indent) : (str.endsWith(" ") ? "" : " ") + comment;
  }
});

// node_modules/yaml/browser/dist/stringify/foldFlowLines.js
function foldFlowLines(text4, indent, mode = "flow", { indentAtStart, lineWidth = 80, minContentWidth = 20, onFold, onOverflow } = {}) {
  if (!lineWidth || lineWidth < 0)
    return text4;
  if (lineWidth < minContentWidth)
    minContentWidth = 0;
  const endStep = Math.max(1 + minContentWidth, 1 + lineWidth - indent.length);
  if (text4.length <= endStep)
    return text4;
  const folds = [];
  const escapedFolds = {};
  let end = lineWidth - indent.length;
  if (typeof indentAtStart === "number") {
    if (indentAtStart > lineWidth - Math.max(2, minContentWidth))
      folds.push(0);
    else
      end = lineWidth - indentAtStart;
  }
  let split = void 0;
  let prev = void 0;
  let overflow = false;
  let i2 = -1;
  let escStart = -1;
  let escEnd = -1;
  if (mode === FOLD_BLOCK) {
    i2 = consumeMoreIndentedLines(text4, i2, indent.length);
    if (i2 !== -1)
      end = i2 + endStep;
  }
  for (let ch; ch = text4[i2 += 1]; ) {
    if (mode === FOLD_QUOTED && ch === "\\") {
      escStart = i2;
      switch (text4[i2 + 1]) {
        case "x":
          i2 += 3;
          break;
        case "u":
          i2 += 5;
          break;
        case "U":
          i2 += 9;
          break;
        default:
          i2 += 1;
      }
      escEnd = i2;
    }
    if (ch === "\n") {
      if (mode === FOLD_BLOCK)
        i2 = consumeMoreIndentedLines(text4, i2, indent.length);
      end = i2 + indent.length + endStep;
      split = void 0;
    } else {
      if (ch === " " && prev && prev !== " " && prev !== "\n" && prev !== "	") {
        const next = text4[i2 + 1];
        if (next && next !== " " && next !== "\n" && next !== "	")
          split = i2;
      }
      if (i2 >= end) {
        if (split) {
          folds.push(split);
          end = split + endStep;
          split = void 0;
        } else if (mode === FOLD_QUOTED) {
          while (prev === " " || prev === "	") {
            prev = ch;
            ch = text4[i2 += 1];
            overflow = true;
          }
          const j = i2 > escEnd + 1 ? i2 - 2 : escStart - 1;
          if (escapedFolds[j])
            return text4;
          folds.push(j);
          escapedFolds[j] = true;
          end = j + endStep;
          split = void 0;
        } else {
          overflow = true;
        }
      }
    }
    prev = ch;
  }
  if (overflow && onOverflow)
    onOverflow();
  if (folds.length === 0)
    return text4;
  if (onFold)
    onFold();
  let res = text4.slice(0, folds[0]);
  for (let i3 = 0; i3 < folds.length; ++i3) {
    const fold = folds[i3];
    const end2 = folds[i3 + 1] || text4.length;
    if (fold === 0)
      res = `
${indent}${text4.slice(0, end2)}`;
    else {
      if (mode === FOLD_QUOTED && escapedFolds[fold])
        res += `${text4[fold]}\\`;
      res += `
${indent}${text4.slice(fold + 1, end2)}`;
    }
  }
  return res;
}
function consumeMoreIndentedLines(text4, i2, indent) {
  let end = i2;
  let start = i2 + 1;
  let ch = text4[start];
  while (ch === " " || ch === "	") {
    if (i2 < start + indent) {
      ch = text4[++i2];
    } else {
      do {
        ch = text4[++i2];
      } while (ch && ch !== "\n");
      end = i2;
      start = i2 + 1;
      ch = text4[start];
    }
  }
  return end;
}
var FOLD_FLOW, FOLD_BLOCK, FOLD_QUOTED;
var init_foldFlowLines = __esm({
  "node_modules/yaml/browser/dist/stringify/foldFlowLines.js"() {
    FOLD_FLOW = "flow";
    FOLD_BLOCK = "block";
    FOLD_QUOTED = "quoted";
  }
});

// node_modules/yaml/browser/dist/stringify/stringifyString.js
function lineLengthOverLimit(str, lineWidth, indentLength) {
  if (!lineWidth || lineWidth < 0)
    return false;
  const limit = lineWidth - indentLength;
  const strLen = str.length;
  if (strLen <= limit)
    return false;
  for (let i2 = 0, start = 0; i2 < strLen; ++i2) {
    if (str[i2] === "\n") {
      if (i2 - start > limit)
        return true;
      start = i2 + 1;
      if (strLen - start <= limit)
        return false;
    }
  }
  return true;
}
function doubleQuotedString(value, ctx) {
  const json = JSON.stringify(value);
  if (ctx.options.doubleQuotedAsJSON)
    return json;
  const { implicitKey } = ctx;
  const minMultiLineLength = ctx.options.doubleQuotedMinMultiLineLength;
  const indent = ctx.indent || (containsDocumentMarker(value) ? "  " : "");
  let str = "";
  let start = 0;
  for (let i2 = 0, ch = json[i2]; ch; ch = json[++i2]) {
    if (ch === " " && json[i2 + 1] === "\\" && json[i2 + 2] === "n") {
      str += json.slice(start, i2) + "\\ ";
      i2 += 1;
      start = i2;
      ch = "\\";
    }
    if (ch === "\\")
      switch (json[i2 + 1]) {
        case "u":
          {
            str += json.slice(start, i2);
            const code = json.substr(i2 + 2, 4);
            switch (code) {
              case "0000":
                str += "\\0";
                break;
              case "0007":
                str += "\\a";
                break;
              case "000b":
                str += "\\v";
                break;
              case "001b":
                str += "\\e";
                break;
              case "0085":
                str += "\\N";
                break;
              case "00a0":
                str += "\\_";
                break;
              case "2028":
                str += "\\L";
                break;
              case "2029":
                str += "\\P";
                break;
              default:
                if (code.substr(0, 2) === "00")
                  str += "\\x" + code.substr(2);
                else
                  str += json.substr(i2, 6);
            }
            i2 += 5;
            start = i2 + 1;
          }
          break;
        case "n":
          if (implicitKey || json[i2 + 2] === '"' || json.length < minMultiLineLength) {
            i2 += 1;
          } else {
            str += json.slice(start, i2) + "\n\n";
            while (json[i2 + 2] === "\\" && json[i2 + 3] === "n" && json[i2 + 4] !== '"') {
              str += "\n";
              i2 += 2;
            }
            str += indent;
            if (json[i2 + 2] === " ")
              str += "\\";
            i2 += 1;
            start = i2 + 1;
          }
          break;
        default:
          i2 += 1;
      }
  }
  str = start ? str + json.slice(start) : json;
  return implicitKey ? str : foldFlowLines(str, indent, FOLD_QUOTED, getFoldOptions(ctx, false));
}
function singleQuotedString(value, ctx) {
  if (ctx.options.singleQuote === false || ctx.implicitKey && value.includes("\n") || /[ \t]\n|\n[ \t]/.test(value))
    return doubleQuotedString(value, ctx);
  const indent = ctx.indent || (containsDocumentMarker(value) ? "  " : "");
  const res = "'" + value.replace(/'/g, "''").replace(/\n+/g, `$&
${indent}`) + "'";
  return ctx.implicitKey ? res : foldFlowLines(res, indent, FOLD_FLOW, getFoldOptions(ctx, false));
}
function quotedString(value, ctx) {
  const { singleQuote } = ctx.options;
  let qs;
  if (singleQuote === false)
    qs = doubleQuotedString;
  else {
    const hasDouble = value.includes('"');
    const hasSingle = value.includes("'");
    if (hasDouble && !hasSingle)
      qs = singleQuotedString;
    else if (hasSingle && !hasDouble)
      qs = doubleQuotedString;
    else
      qs = singleQuote ? singleQuotedString : doubleQuotedString;
  }
  return qs(value, ctx);
}
function blockString({ comment, type, value }, ctx, onComment, onChompKeep) {
  const { blockQuote, commentString, lineWidth } = ctx.options;
  if (!blockQuote || /\n[\t ]+$/.test(value)) {
    return quotedString(value, ctx);
  }
  const indent = ctx.indent || (ctx.forceBlockIndent || containsDocumentMarker(value) ? "  " : "");
  const literal2 = blockQuote === "literal" ? true : blockQuote === "folded" || type === Scalar.BLOCK_FOLDED ? false : type === Scalar.BLOCK_LITERAL ? true : !lineLengthOverLimit(value, lineWidth, indent.length);
  if (!value)
    return literal2 ? "|\n" : ">\n";
  let chomp;
  let endStart;
  for (endStart = value.length; endStart > 0; --endStart) {
    const ch = value[endStart - 1];
    if (ch !== "\n" && ch !== "	" && ch !== " ")
      break;
  }
  let end = value.substring(endStart);
  const endNlPos = end.indexOf("\n");
  if (endNlPos === -1) {
    chomp = "-";
  } else if (value === end || endNlPos !== end.length - 1) {
    chomp = "+";
    if (onChompKeep)
      onChompKeep();
  } else {
    chomp = "";
  }
  if (end) {
    value = value.slice(0, -end.length);
    if (end[end.length - 1] === "\n")
      end = end.slice(0, -1);
    end = end.replace(blockEndNewlines, `$&${indent}`);
  }
  let startWithSpace = false;
  let startEnd;
  let startNlPos = -1;
  for (startEnd = 0; startEnd < value.length; ++startEnd) {
    const ch = value[startEnd];
    if (ch === " ")
      startWithSpace = true;
    else if (ch === "\n")
      startNlPos = startEnd;
    else
      break;
  }
  let start = value.substring(0, startNlPos < startEnd ? startNlPos + 1 : startEnd);
  if (start) {
    value = value.substring(start.length);
    start = start.replace(/\n+/g, `$&${indent}`);
  }
  const indentSize = indent ? "2" : "1";
  let header = (startWithSpace ? indentSize : "") + chomp;
  if (comment) {
    header += " " + commentString(comment.replace(/ ?[\r\n]+/g, " "));
    if (onComment)
      onComment();
  }
  if (!literal2) {
    const foldedValue = value.replace(/\n+/g, "\n$&").replace(/(?:^|\n)([\t ].*)(?:([\n\t ]*)\n(?![\n\t ]))?/g, "$1$2").replace(/\n+/g, `$&${indent}`);
    let literalFallback = false;
    const foldOptions = getFoldOptions(ctx, true);
    if (blockQuote !== "folded" && type !== Scalar.BLOCK_FOLDED) {
      foldOptions.onOverflow = () => {
        literalFallback = true;
      };
    }
    const body = foldFlowLines(`${start}${foldedValue}${end}`, indent, FOLD_BLOCK, foldOptions);
    if (!literalFallback)
      return `>${header}
${indent}${body}`;
  }
  value = value.replace(/\n+/g, `$&${indent}`);
  return `|${header}
${indent}${start}${value}${end}`;
}
function plainString(item, ctx, onComment, onChompKeep) {
  const { type, value } = item;
  const { actualString, implicitKey, indent, indentStep, inFlow } = ctx;
  if (implicitKey && value.includes("\n") || inFlow && /[[\]{},]/.test(value)) {
    return quotedString(value, ctx);
  }
  if (/^[\n\t ,[\]{}#&*!|>'"%@`]|^[?-]$|^[?-][ \t]|[\n:][ \t]|[ \t]\n|[\n\t ]#|[\n\t :]$/.test(value)) {
    return implicitKey || inFlow || !value.includes("\n") ? quotedString(value, ctx) : blockString(item, ctx, onComment, onChompKeep);
  }
  if (!implicitKey && !inFlow && type !== Scalar.PLAIN && value.includes("\n")) {
    return blockString(item, ctx, onComment, onChompKeep);
  }
  if (containsDocumentMarker(value)) {
    if (indent === "") {
      ctx.forceBlockIndent = true;
      return blockString(item, ctx, onComment, onChompKeep);
    } else if (implicitKey && indent === indentStep) {
      return quotedString(value, ctx);
    }
  }
  const str = value.replace(/\n+/g, `$&
${indent}`);
  if (actualString) {
    const test = (tag) => tag.default && tag.tag !== "tag:yaml.org,2002:str" && tag.test?.test(str);
    const { compat, tags } = ctx.doc.schema;
    if (tags.some(test) || compat?.some(test))
      return quotedString(value, ctx);
  }
  return implicitKey ? str : foldFlowLines(str, indent, FOLD_FLOW, getFoldOptions(ctx, false));
}
function stringifyString(item, ctx, onComment, onChompKeep) {
  const { implicitKey, inFlow } = ctx;
  const ss = typeof item.value === "string" ? item : Object.assign({}, item, { value: String(item.value) });
  let { type } = item;
  if (type !== Scalar.QUOTE_DOUBLE) {
    if (/[\x00-\x08\x0b-\x1f\x7f-\x9f\u{D800}-\u{DFFF}]/u.test(ss.value))
      type = Scalar.QUOTE_DOUBLE;
  }
  const _stringify = (_type) => {
    switch (_type) {
      case Scalar.BLOCK_FOLDED:
      case Scalar.BLOCK_LITERAL:
        return implicitKey || inFlow ? quotedString(ss.value, ctx) : blockString(ss, ctx, onComment, onChompKeep);
      case Scalar.QUOTE_DOUBLE:
        return doubleQuotedString(ss.value, ctx);
      case Scalar.QUOTE_SINGLE:
        return singleQuotedString(ss.value, ctx);
      case Scalar.PLAIN:
        return plainString(ss, ctx, onComment, onChompKeep);
      default:
        return null;
    }
  };
  let res = _stringify(type);
  if (res === null) {
    const { defaultKeyType, defaultStringType } = ctx.options;
    const t = implicitKey && defaultKeyType || defaultStringType;
    res = _stringify(t);
    if (res === null)
      throw new Error(`Unsupported default string type ${t}`);
  }
  return res;
}
var getFoldOptions, containsDocumentMarker, blockEndNewlines;
var init_stringifyString = __esm({
  "node_modules/yaml/browser/dist/stringify/stringifyString.js"() {
    init_Scalar();
    init_foldFlowLines();
    getFoldOptions = (ctx, isBlock2) => ({
      indentAtStart: isBlock2 ? ctx.indent.length : ctx.indentAtStart,
      lineWidth: ctx.options.lineWidth,
      minContentWidth: ctx.options.minContentWidth
    });
    containsDocumentMarker = (str) => /^(%|---|\.\.\.)/m.test(str);
    try {
      blockEndNewlines = new RegExp("(^|(?<!\n))\n+(?!\n|$)", "g");
    } catch {
      blockEndNewlines = /\n+(?!\n|$)/g;
    }
  }
});

// node_modules/yaml/browser/dist/stringify/stringify.js
function createStringifyContext(doc, options) {
  const opt = Object.assign({
    blockQuote: true,
    commentString: stringifyComment,
    defaultKeyType: null,
    defaultStringType: "PLAIN",
    directives: null,
    doubleQuotedAsJSON: false,
    doubleQuotedMinMultiLineLength: 40,
    falseStr: "false",
    flowCollectionPadding: true,
    indentSeq: true,
    lineWidth: 80,
    minContentWidth: 20,
    nullStr: "null",
    simpleKeys: false,
    singleQuote: null,
    trailingComma: false,
    trueStr: "true",
    verifyAliasOrder: true
  }, doc.schema.toStringOptions, options);
  let inFlow;
  switch (opt.collectionStyle) {
    case "block":
      inFlow = false;
      break;
    case "flow":
      inFlow = true;
      break;
    default:
      inFlow = null;
  }
  return {
    anchors: /* @__PURE__ */ new Set(),
    doc,
    flowCollectionPadding: opt.flowCollectionPadding ? " " : "",
    indent: "",
    indentStep: typeof opt.indent === "number" ? " ".repeat(opt.indent) : "  ",
    inFlow,
    options: opt
  };
}
function getTagObject(tags, item) {
  if (item.tag) {
    const match = tags.filter((t) => t.tag === item.tag);
    if (match.length > 0)
      return match.find((t) => t.format === item.format) ?? match[0];
  }
  let tagObj = void 0;
  let obj;
  if (isScalar(item)) {
    obj = item.value;
    let match = tags.filter((t) => t.identify?.(obj));
    if (match.length > 1) {
      const testMatch = match.filter((t) => t.test);
      if (testMatch.length > 0)
        match = testMatch;
    }
    tagObj = match.find((t) => t.format === item.format) ?? match.find((t) => !t.format);
  } else {
    obj = item;
    tagObj = tags.find((t) => t.nodeClass && obj instanceof t.nodeClass);
  }
  if (!tagObj) {
    const name = obj?.constructor?.name ?? (obj === null ? "null" : typeof obj);
    throw new Error(`Tag not resolved for ${name} value`);
  }
  return tagObj;
}
function stringifyProps(node, tagObj, { anchors, doc }) {
  if (!doc.directives)
    return "";
  const props = [];
  const anchor = (isScalar(node) || isCollection(node)) && node.anchor;
  if (anchor && anchorIsValid(anchor)) {
    anchors.add(anchor);
    props.push(`&${anchor}`);
  }
  const tag = node.tag ?? (tagObj.default ? null : tagObj.tag);
  if (tag)
    props.push(doc.directives.tagString(tag));
  return props.join(" ");
}
function stringify(item, ctx, onComment, onChompKeep) {
  if (isPair(item))
    return item.toString(ctx, onComment, onChompKeep);
  if (isAlias(item)) {
    if (ctx.doc.directives)
      return item.toString(ctx);
    if (ctx.resolvedAliases?.has(item)) {
      throw new TypeError(`Cannot stringify circular structure without alias nodes`);
    } else {
      if (ctx.resolvedAliases)
        ctx.resolvedAliases.add(item);
      else
        ctx.resolvedAliases = /* @__PURE__ */ new Set([item]);
      item = item.resolve(ctx.doc);
    }
  }
  let tagObj = void 0;
  const node = isNode(item) ? item : ctx.doc.createNode(item, { onTagObj: (o) => tagObj = o });
  tagObj ?? (tagObj = getTagObject(ctx.doc.schema.tags, node));
  const props = stringifyProps(node, tagObj, ctx);
  if (props.length > 0)
    ctx.indentAtStart = (ctx.indentAtStart ?? 0) + props.length + 1;
  const str = typeof tagObj.stringify === "function" ? tagObj.stringify(node, ctx, onComment, onChompKeep) : isScalar(node) ? stringifyString(node, ctx, onComment, onChompKeep) : node.toString(ctx, onComment, onChompKeep);
  if (!props)
    return str;
  return isScalar(node) || str[0] === "{" || str[0] === "[" ? `${props} ${str}` : `${props}
${ctx.indent}${str}`;
}
var init_stringify = __esm({
  "node_modules/yaml/browser/dist/stringify/stringify.js"() {
    init_anchors();
    init_identity();
    init_stringifyComment();
    init_stringifyString();
  }
});

// node_modules/yaml/browser/dist/stringify/stringifyPair.js
function stringifyPair({ key, value }, ctx, onComment, onChompKeep) {
  const { allNullValues, doc, indent, indentStep, options: { commentString, indentSeq, simpleKeys } } = ctx;
  let keyComment = isNode(key) && key.comment || null;
  if (simpleKeys) {
    if (keyComment) {
      throw new Error("With simple keys, key nodes cannot have comments");
    }
    if (isCollection(key) || !isNode(key) && typeof key === "object") {
      const msg = "With simple keys, collection cannot be used as a key value";
      throw new Error(msg);
    }
  }
  let explicitKey = !simpleKeys && (!key || keyComment && value == null && !ctx.inFlow || isCollection(key) || (isScalar(key) ? key.type === Scalar.BLOCK_FOLDED || key.type === Scalar.BLOCK_LITERAL : typeof key === "object"));
  ctx = Object.assign({}, ctx, {
    allNullValues: false,
    implicitKey: !explicitKey && (simpleKeys || !allNullValues),
    indent: indent + indentStep
  });
  let keyCommentDone = false;
  let chompKeep = false;
  let str = stringify(key, ctx, () => keyCommentDone = true, () => chompKeep = true);
  if (!explicitKey && !ctx.inFlow && str.length > 1024) {
    if (simpleKeys)
      throw new Error("With simple keys, single line scalar must not span more than 1024 characters");
    explicitKey = true;
  }
  if (ctx.inFlow) {
    if (allNullValues || value == null) {
      if (keyCommentDone && onComment)
        onComment();
      return str === "" ? "?" : explicitKey ? `? ${str}` : str;
    }
  } else if (allNullValues && !simpleKeys || value == null && explicitKey) {
    str = `? ${str}`;
    if (keyComment && !keyCommentDone) {
      str += lineComment(str, ctx.indent, commentString(keyComment));
    } else if (chompKeep && onChompKeep)
      onChompKeep();
    return str;
  }
  if (keyCommentDone)
    keyComment = null;
  if (explicitKey) {
    if (keyComment)
      str += lineComment(str, ctx.indent, commentString(keyComment));
    str = `? ${str}
${indent}:`;
  } else {
    str = `${str}:`;
    if (keyComment)
      str += lineComment(str, ctx.indent, commentString(keyComment));
  }
  let vsb, vcb, valueComment;
  if (isNode(value)) {
    vsb = !!value.spaceBefore;
    vcb = value.commentBefore;
    valueComment = value.comment;
  } else {
    vsb = false;
    vcb = null;
    valueComment = null;
    if (value && typeof value === "object")
      value = doc.createNode(value);
  }
  ctx.implicitKey = false;
  if (!explicitKey && !keyComment && isScalar(value))
    ctx.indentAtStart = str.length + 1;
  chompKeep = false;
  if (!indentSeq && indentStep.length >= 2 && !ctx.inFlow && !explicitKey && isSeq(value) && !value.flow && !value.tag && !value.anchor) {
    ctx.indent = ctx.indent.substring(2);
  }
  let valueCommentDone = false;
  const valueStr = stringify(value, ctx, () => valueCommentDone = true, () => chompKeep = true);
  let ws = " ";
  if (keyComment || vsb || vcb) {
    ws = vsb ? "\n" : "";
    if (vcb) {
      const cs = commentString(vcb);
      ws += `
${indentComment(cs, ctx.indent)}`;
    }
    if (valueStr === "" && !ctx.inFlow) {
      if (ws === "\n" && valueComment)
        ws = "\n\n";
    } else {
      ws += `
${ctx.indent}`;
    }
  } else if (!explicitKey && isCollection(value)) {
    const vs0 = valueStr[0];
    const nl0 = valueStr.indexOf("\n");
    const hasNewline = nl0 !== -1;
    const flow = ctx.inFlow ?? value.flow ?? value.items.length === 0;
    if (hasNewline || !flow) {
      let hasPropsLine = false;
      if (hasNewline && (vs0 === "&" || vs0 === "!")) {
        let sp0 = valueStr.indexOf(" ");
        if (vs0 === "&" && sp0 !== -1 && sp0 < nl0 && valueStr[sp0 + 1] === "!") {
          sp0 = valueStr.indexOf(" ", sp0 + 1);
        }
        if (sp0 === -1 || nl0 < sp0)
          hasPropsLine = true;
      }
      if (!hasPropsLine)
        ws = `
${ctx.indent}`;
    }
  } else if (valueStr === "" || valueStr[0] === "\n") {
    ws = "";
  }
  str += ws + valueStr;
  if (ctx.inFlow) {
    if (valueCommentDone && onComment)
      onComment();
  } else if (valueComment && !valueCommentDone) {
    str += lineComment(str, ctx.indent, commentString(valueComment));
  } else if (chompKeep && onChompKeep) {
    onChompKeep();
  }
  return str;
}
var init_stringifyPair = __esm({
  "node_modules/yaml/browser/dist/stringify/stringifyPair.js"() {
    init_identity();
    init_Scalar();
    init_stringify();
    init_stringifyComment();
  }
});

// node_modules/yaml/browser/dist/log.js
function warn(logLevel, warning) {
  if (logLevel === "debug" || logLevel === "warn") {
    console.warn(warning);
  }
}
var init_log = __esm({
  "node_modules/yaml/browser/dist/log.js"() {
  }
});

// node_modules/yaml/browser/dist/schema/yaml-1.1/merge.js
function addMergeToJSMap(ctx, map2, value) {
  const source = resolveAliasValue(ctx, value);
  if (isSeq(source))
    for (const it of source.items)
      mergeValue(ctx, map2, it);
  else if (Array.isArray(source))
    for (const it of source)
      mergeValue(ctx, map2, it);
  else
    mergeValue(ctx, map2, source);
}
function mergeValue(ctx, map2, value) {
  const source = resolveAliasValue(ctx, value);
  if (!isMap(source))
    throw new Error("Merge sources must be maps or map aliases");
  const srcMap = source.toJSON(null, ctx, Map);
  for (const [key, value2] of srcMap) {
    if (map2 instanceof Map) {
      if (!map2.has(key))
        map2.set(key, value2);
    } else if (map2 instanceof Set) {
      map2.add(key);
    } else if (!Object.prototype.hasOwnProperty.call(map2, key)) {
      Object.defineProperty(map2, key, {
        value: value2,
        writable: true,
        enumerable: true,
        configurable: true
      });
    }
  }
  return map2;
}
function resolveAliasValue(ctx, value) {
  return ctx && isAlias(value) ? value.resolve(ctx.doc, ctx) : value;
}
var MERGE_KEY, merge, isMergeKey;
var init_merge = __esm({
  "node_modules/yaml/browser/dist/schema/yaml-1.1/merge.js"() {
    init_identity();
    init_Scalar();
    MERGE_KEY = "<<";
    merge = {
      identify: (value) => value === MERGE_KEY || typeof value === "symbol" && value.description === MERGE_KEY,
      default: "key",
      tag: "tag:yaml.org,2002:merge",
      test: /^<<$/,
      resolve: () => Object.assign(new Scalar(Symbol(MERGE_KEY)), {
        addToJSMap: addMergeToJSMap
      }),
      stringify: () => MERGE_KEY
    };
    isMergeKey = (ctx, key) => (merge.identify(key) || isScalar(key) && (!key.type || key.type === Scalar.PLAIN) && merge.identify(key.value)) && ctx?.doc.schema.tags.some((tag) => tag.tag === merge.tag && tag.default);
  }
});

// node_modules/yaml/browser/dist/nodes/addPairToJSMap.js
function addPairToJSMap(ctx, map2, { key, value }) {
  if (isNode(key) && key.addToJSMap)
    key.addToJSMap(ctx, map2, value);
  else if (isMergeKey(ctx, key))
    addMergeToJSMap(ctx, map2, value);
  else {
    const jsKey = toJS(key, "", ctx);
    if (map2 instanceof Map) {
      map2.set(jsKey, toJS(value, jsKey, ctx));
    } else if (map2 instanceof Set) {
      map2.add(jsKey);
    } else {
      const stringKey = stringifyKey(key, jsKey, ctx);
      const jsValue = toJS(value, stringKey, ctx);
      if (stringKey in map2)
        Object.defineProperty(map2, stringKey, {
          value: jsValue,
          writable: true,
          enumerable: true,
          configurable: true
        });
      else
        map2[stringKey] = jsValue;
    }
  }
  return map2;
}
function stringifyKey(key, jsKey, ctx) {
  if (jsKey === null)
    return "";
  if (typeof jsKey !== "object")
    return String(jsKey);
  if (isNode(key) && ctx?.doc) {
    const strCtx = createStringifyContext(ctx.doc, {});
    strCtx.anchors = /* @__PURE__ */ new Set();
    for (const node of ctx.anchors.keys())
      strCtx.anchors.add(node.anchor);
    strCtx.inFlow = true;
    strCtx.inStringifyKey = true;
    const strKey = key.toString(strCtx);
    if (!ctx.mapKeyWarned) {
      let jsonStr = JSON.stringify(strKey);
      if (jsonStr.length > 40)
        jsonStr = jsonStr.substring(0, 36) + '..."';
      warn(ctx.doc.options.logLevel, `Keys with collection values will be stringified due to JS Object restrictions: ${jsonStr}. Set mapAsMap: true to use object keys.`);
      ctx.mapKeyWarned = true;
    }
    return strKey;
  }
  return JSON.stringify(jsKey);
}
var init_addPairToJSMap = __esm({
  "node_modules/yaml/browser/dist/nodes/addPairToJSMap.js"() {
    init_log();
    init_merge();
    init_stringify();
    init_identity();
    init_toJS();
  }
});

// node_modules/yaml/browser/dist/nodes/Pair.js
function createPair(key, value, ctx) {
  const k = createNode(key, void 0, ctx);
  const v = createNode(value, void 0, ctx);
  return new Pair(k, v);
}
var Pair;
var init_Pair = __esm({
  "node_modules/yaml/browser/dist/nodes/Pair.js"() {
    init_createNode();
    init_stringifyPair();
    init_addPairToJSMap();
    init_identity();
    Pair = class _Pair {
      constructor(key, value = null) {
        Object.defineProperty(this, NODE_TYPE, { value: PAIR });
        this.key = key;
        this.value = value;
      }
      clone(schema4) {
        let { key, value } = this;
        if (isNode(key))
          key = key.clone(schema4);
        if (isNode(value))
          value = value.clone(schema4);
        return new _Pair(key, value);
      }
      toJSON(_, ctx) {
        const pair = ctx?.mapAsMap ? /* @__PURE__ */ new Map() : {};
        return addPairToJSMap(ctx, pair, this);
      }
      toString(ctx, onComment, onChompKeep) {
        return ctx?.doc ? stringifyPair(this, ctx, onComment, onChompKeep) : JSON.stringify(this);
      }
    };
  }
});

// node_modules/yaml/browser/dist/stringify/stringifyCollection.js
function stringifyCollection(collection, ctx, options) {
  const flow = ctx.inFlow ?? collection.flow;
  const stringify4 = flow ? stringifyFlowCollection : stringifyBlockCollection;
  return stringify4(collection, ctx, options);
}
function stringifyBlockCollection({ comment, items }, ctx, { blockItemPrefix, flowChars, itemIndent, onChompKeep, onComment }) {
  const { indent, options: { commentString } } = ctx;
  const itemCtx = Object.assign({}, ctx, { indent: itemIndent, type: null });
  let chompKeep = false;
  const lines = [];
  for (let i2 = 0; i2 < items.length; ++i2) {
    const item = items[i2];
    let comment2 = null;
    if (isNode(item)) {
      if (!chompKeep && item.spaceBefore)
        lines.push("");
      addCommentBefore(ctx, lines, item.commentBefore, chompKeep);
      if (item.comment)
        comment2 = item.comment;
    } else if (isPair(item)) {
      const ik = isNode(item.key) ? item.key : null;
      if (ik) {
        if (!chompKeep && ik.spaceBefore)
          lines.push("");
        addCommentBefore(ctx, lines, ik.commentBefore, chompKeep);
      }
    }
    chompKeep = false;
    let str2 = stringify(item, itemCtx, () => comment2 = null, () => chompKeep = true);
    if (comment2)
      str2 += lineComment(str2, itemIndent, commentString(comment2));
    if (chompKeep && comment2)
      chompKeep = false;
    lines.push(blockItemPrefix + str2);
  }
  let str;
  if (lines.length === 0) {
    str = flowChars.start + flowChars.end;
  } else {
    str = lines[0];
    for (let i2 = 1; i2 < lines.length; ++i2) {
      const line = lines[i2];
      str += line ? `
${indent}${line}` : "\n";
    }
  }
  if (comment) {
    str += "\n" + indentComment(commentString(comment), indent);
    if (onComment)
      onComment();
  } else if (chompKeep && onChompKeep)
    onChompKeep();
  return str;
}
function stringifyFlowCollection({ items }, ctx, { flowChars, itemIndent }) {
  const { indent, indentStep, flowCollectionPadding: fcPadding, options: { commentString } } = ctx;
  itemIndent += indentStep;
  const itemCtx = Object.assign({}, ctx, {
    indent: itemIndent,
    inFlow: true,
    type: null
  });
  let reqNewline = false;
  let linesAtValue = 0;
  const lines = [];
  for (let i2 = 0; i2 < items.length; ++i2) {
    const item = items[i2];
    let comment = null;
    if (isNode(item)) {
      if (item.spaceBefore)
        lines.push("");
      addCommentBefore(ctx, lines, item.commentBefore, false);
      if (item.comment)
        comment = item.comment;
    } else if (isPair(item)) {
      const ik = isNode(item.key) ? item.key : null;
      if (ik) {
        if (ik.spaceBefore)
          lines.push("");
        addCommentBefore(ctx, lines, ik.commentBefore, false);
        if (ik.comment)
          reqNewline = true;
      }
      const iv = isNode(item.value) ? item.value : null;
      if (iv) {
        if (iv.comment)
          comment = iv.comment;
        if (iv.commentBefore)
          reqNewline = true;
      } else if (item.value == null && ik?.comment) {
        comment = ik.comment;
      }
    }
    if (comment)
      reqNewline = true;
    let str = stringify(item, itemCtx, () => comment = null);
    reqNewline || (reqNewline = lines.length > linesAtValue || str.includes("\n"));
    if (i2 < items.length - 1) {
      str += ",";
    } else if (ctx.options.trailingComma) {
      if (ctx.options.lineWidth > 0) {
        reqNewline || (reqNewline = lines.reduce((sum, line) => sum + line.length + 2, 2) + (str.length + 2) > ctx.options.lineWidth);
      }
      if (reqNewline) {
        str += ",";
      }
    }
    if (comment)
      str += lineComment(str, itemIndent, commentString(comment));
    lines.push(str);
    linesAtValue = lines.length;
  }
  const { start, end } = flowChars;
  if (lines.length === 0) {
    return start + end;
  } else {
    if (!reqNewline) {
      const len = lines.reduce((sum, line) => sum + line.length + 2, 2);
      reqNewline = ctx.options.lineWidth > 0 && len > ctx.options.lineWidth;
    }
    if (reqNewline) {
      let str = start;
      for (const line of lines)
        str += line ? `
${indentStep}${indent}${line}` : "\n";
      return `${str}
${indent}${end}`;
    } else {
      return `${start}${fcPadding}${lines.join(" ")}${fcPadding}${end}`;
    }
  }
}
function addCommentBefore({ indent, options: { commentString } }, lines, comment, chompKeep) {
  if (comment && chompKeep)
    comment = comment.replace(/^\n+/, "");
  if (comment) {
    const ic = indentComment(commentString(comment), indent);
    lines.push(ic.trimStart());
  }
}
var init_stringifyCollection = __esm({
  "node_modules/yaml/browser/dist/stringify/stringifyCollection.js"() {
    init_identity();
    init_stringify();
    init_stringifyComment();
  }
});

// node_modules/yaml/browser/dist/nodes/YAMLMap.js
function findPair(items, key) {
  const k = isScalar(key) ? key.value : key;
  for (const it of items) {
    if (isPair(it)) {
      if (it.key === key || it.key === k)
        return it;
      if (isScalar(it.key) && it.key.value === k)
        return it;
    }
  }
  return void 0;
}
var YAMLMap;
var init_YAMLMap = __esm({
  "node_modules/yaml/browser/dist/nodes/YAMLMap.js"() {
    init_stringifyCollection();
    init_addPairToJSMap();
    init_Collection();
    init_identity();
    init_Pair();
    init_Scalar();
    YAMLMap = class extends Collection {
      static get tagName() {
        return "tag:yaml.org,2002:map";
      }
      constructor(schema4) {
        super(MAP, schema4);
        this.items = [];
      }
      /**
       * A generic collection parsing method that can be extended
       * to other node classes that inherit from YAMLMap
       */
      static from(schema4, obj, ctx) {
        const { keepUndefined, replacer } = ctx;
        const map2 = new this(schema4);
        const add = (key, value) => {
          if (typeof replacer === "function")
            value = replacer.call(obj, key, value);
          else if (Array.isArray(replacer) && !replacer.includes(key))
            return;
          if (value !== void 0 || keepUndefined)
            map2.items.push(createPair(key, value, ctx));
        };
        if (obj instanceof Map) {
          for (const [key, value] of obj)
            add(key, value);
        } else if (obj && typeof obj === "object") {
          for (const key of Object.keys(obj))
            add(key, obj[key]);
        }
        if (typeof schema4.sortMapEntries === "function") {
          map2.items.sort(schema4.sortMapEntries);
        }
        return map2;
      }
      /**
       * Adds a value to the collection.
       *
       * @param overwrite - If not set `true`, using a key that is already in the
       *   collection will throw. Otherwise, overwrites the previous value.
       */
      add(pair, overwrite) {
        let _pair;
        if (isPair(pair))
          _pair = pair;
        else if (!pair || typeof pair !== "object" || !("key" in pair)) {
          _pair = new Pair(pair, pair?.value);
        } else
          _pair = new Pair(pair.key, pair.value);
        const prev = findPair(this.items, _pair.key);
        const sortEntries = this.schema?.sortMapEntries;
        if (prev) {
          if (!overwrite)
            throw new Error(`Key ${_pair.key} already set`);
          if (isScalar(prev.value) && isScalarValue(_pair.value))
            prev.value.value = _pair.value;
          else
            prev.value = _pair.value;
        } else if (sortEntries) {
          const i2 = this.items.findIndex((item) => sortEntries(_pair, item) < 0);
          if (i2 === -1)
            this.items.push(_pair);
          else
            this.items.splice(i2, 0, _pair);
        } else {
          this.items.push(_pair);
        }
      }
      delete(key) {
        const it = findPair(this.items, key);
        if (!it)
          return false;
        const del = this.items.splice(this.items.indexOf(it), 1);
        return del.length > 0;
      }
      get(key, keepScalar) {
        const it = findPair(this.items, key);
        const node = it?.value;
        return (!keepScalar && isScalar(node) ? node.value : node) ?? void 0;
      }
      has(key) {
        return !!findPair(this.items, key);
      }
      set(key, value) {
        this.add(new Pair(key, value), true);
      }
      /**
       * @param ctx - Conversion context, originally set in Document#toJS()
       * @param {Class} Type - If set, forces the returned collection type
       * @returns Instance of Type, Map, or Object
       */
      toJSON(_, ctx, Type) {
        const map2 = Type ? new Type() : ctx?.mapAsMap ? /* @__PURE__ */ new Map() : {};
        if (ctx?.onCreate)
          ctx.onCreate(map2);
        for (const item of this.items)
          addPairToJSMap(ctx, map2, item);
        return map2;
      }
      toString(ctx, onComment, onChompKeep) {
        if (!ctx)
          return JSON.stringify(this);
        for (const item of this.items) {
          if (!isPair(item))
            throw new Error(`Map items must all be pairs; found ${JSON.stringify(item)} instead`);
        }
        if (!ctx.allNullValues && this.hasAllNullValues(false))
          ctx = Object.assign({}, ctx, { allNullValues: true });
        return stringifyCollection(this, ctx, {
          blockItemPrefix: "",
          flowChars: { start: "{", end: "}" },
          itemIndent: ctx.indent || "",
          onChompKeep,
          onComment
        });
      }
    };
  }
});

// node_modules/yaml/browser/dist/schema/common/map.js
var map;
var init_map = __esm({
  "node_modules/yaml/browser/dist/schema/common/map.js"() {
    init_identity();
    init_YAMLMap();
    map = {
      collection: "map",
      default: true,
      nodeClass: YAMLMap,
      tag: "tag:yaml.org,2002:map",
      resolve(map2, onError) {
        if (!isMap(map2))
          onError("Expected a mapping for this tag");
        return map2;
      },
      createNode: (schema4, obj, ctx) => YAMLMap.from(schema4, obj, ctx)
    };
  }
});

// node_modules/yaml/browser/dist/nodes/YAMLSeq.js
function asItemIndex(key) {
  let idx = isScalar(key) ? key.value : key;
  if (idx && typeof idx === "string")
    idx = Number(idx);
  return typeof idx === "number" && Number.isInteger(idx) && idx >= 0 ? idx : null;
}
var YAMLSeq;
var init_YAMLSeq = __esm({
  "node_modules/yaml/browser/dist/nodes/YAMLSeq.js"() {
    init_createNode();
    init_stringifyCollection();
    init_Collection();
    init_identity();
    init_Scalar();
    init_toJS();
    YAMLSeq = class extends Collection {
      static get tagName() {
        return "tag:yaml.org,2002:seq";
      }
      constructor(schema4) {
        super(SEQ, schema4);
        this.items = [];
      }
      add(value) {
        this.items.push(value);
      }
      /**
       * Removes a value from the collection.
       *
       * `key` must contain a representation of an integer for this to succeed.
       * It may be wrapped in a `Scalar`.
       *
       * @returns `true` if the item was found and removed.
       */
      delete(key) {
        const idx = asItemIndex(key);
        if (typeof idx !== "number")
          return false;
        const del = this.items.splice(idx, 1);
        return del.length > 0;
      }
      get(key, keepScalar) {
        const idx = asItemIndex(key);
        if (typeof idx !== "number")
          return void 0;
        const it = this.items[idx];
        return !keepScalar && isScalar(it) ? it.value : it;
      }
      /**
       * Checks if the collection includes a value with the key `key`.
       *
       * `key` must contain a representation of an integer for this to succeed.
       * It may be wrapped in a `Scalar`.
       */
      has(key) {
        const idx = asItemIndex(key);
        return typeof idx === "number" && idx < this.items.length;
      }
      /**
       * Sets a value in this collection. For `!!set`, `value` needs to be a
       * boolean to add/remove the item from the set.
       *
       * If `key` does not contain a representation of an integer, this will throw.
       * It may be wrapped in a `Scalar`.
       */
      set(key, value) {
        const idx = asItemIndex(key);
        if (typeof idx !== "number")
          throw new Error(`Expected a valid index, not ${key}.`);
        const prev = this.items[idx];
        if (isScalar(prev) && isScalarValue(value))
          prev.value = value;
        else
          this.items[idx] = value;
      }
      toJSON(_, ctx) {
        const seq2 = [];
        if (ctx?.onCreate)
          ctx.onCreate(seq2);
        let i2 = 0;
        for (const item of this.items)
          seq2.push(toJS(item, String(i2++), ctx));
        return seq2;
      }
      toString(ctx, onComment, onChompKeep) {
        if (!ctx)
          return JSON.stringify(this);
        return stringifyCollection(this, ctx, {
          blockItemPrefix: "- ",
          flowChars: { start: "[", end: "]" },
          itemIndent: (ctx.indent || "") + "  ",
          onChompKeep,
          onComment
        });
      }
      static from(schema4, obj, ctx) {
        const { replacer } = ctx;
        const seq2 = new this(schema4);
        if (obj && Symbol.iterator in Object(obj)) {
          let i2 = 0;
          for (let it of obj) {
            if (typeof replacer === "function") {
              const key = obj instanceof Set ? it : String(i2++);
              it = replacer.call(obj, key, it);
            }
            seq2.items.push(createNode(it, void 0, ctx));
          }
        }
        return seq2;
      }
    };
  }
});

// node_modules/yaml/browser/dist/schema/common/seq.js
var seq;
var init_seq = __esm({
  "node_modules/yaml/browser/dist/schema/common/seq.js"() {
    init_identity();
    init_YAMLSeq();
    seq = {
      collection: "seq",
      default: true,
      nodeClass: YAMLSeq,
      tag: "tag:yaml.org,2002:seq",
      resolve(seq2, onError) {
        if (!isSeq(seq2))
          onError("Expected a sequence for this tag");
        return seq2;
      },
      createNode: (schema4, obj, ctx) => YAMLSeq.from(schema4, obj, ctx)
    };
  }
});

// node_modules/yaml/browser/dist/schema/common/string.js
var string;
var init_string = __esm({
  "node_modules/yaml/browser/dist/schema/common/string.js"() {
    init_stringifyString();
    string = {
      identify: (value) => typeof value === "string",
      default: true,
      tag: "tag:yaml.org,2002:str",
      resolve: (str) => str,
      stringify(item, ctx, onComment, onChompKeep) {
        ctx = Object.assign({ actualString: true }, ctx);
        return stringifyString(item, ctx, onComment, onChompKeep);
      }
    };
  }
});

// node_modules/yaml/browser/dist/schema/common/null.js
var nullTag;
var init_null = __esm({
  "node_modules/yaml/browser/dist/schema/common/null.js"() {
    init_Scalar();
    nullTag = {
      identify: (value) => value == null,
      createNode: () => new Scalar(null),
      default: true,
      tag: "tag:yaml.org,2002:null",
      test: /^(?:~|[Nn]ull|NULL)?$/,
      resolve: () => new Scalar(null),
      stringify: ({ source }, ctx) => typeof source === "string" && nullTag.test.test(source) ? source : ctx.options.nullStr
    };
  }
});

// node_modules/yaml/browser/dist/schema/core/bool.js
var boolTag;
var init_bool = __esm({
  "node_modules/yaml/browser/dist/schema/core/bool.js"() {
    init_Scalar();
    boolTag = {
      identify: (value) => typeof value === "boolean",
      default: true,
      tag: "tag:yaml.org,2002:bool",
      test: /^(?:[Tt]rue|TRUE|[Ff]alse|FALSE)$/,
      resolve: (str) => new Scalar(str[0] === "t" || str[0] === "T"),
      stringify({ source, value }, ctx) {
        if (source && boolTag.test.test(source)) {
          const sv = source[0] === "t" || source[0] === "T";
          if (value === sv)
            return source;
        }
        return value ? ctx.options.trueStr : ctx.options.falseStr;
      }
    };
  }
});

// node_modules/yaml/browser/dist/stringify/stringifyNumber.js
function stringifyNumber({ format, minFractionDigits, tag, value }) {
  if (typeof value === "bigint")
    return String(value);
  const num = typeof value === "number" ? value : Number(value);
  if (!isFinite(num))
    return isNaN(num) ? ".nan" : num < 0 ? "-.inf" : ".inf";
  let n = Object.is(value, -0) ? "-0" : JSON.stringify(value);
  if (!format && minFractionDigits && (!tag || tag === "tag:yaml.org,2002:float") && /^-?\d/.test(n) && !n.includes("e")) {
    let i2 = n.indexOf(".");
    if (i2 < 0) {
      i2 = n.length;
      n += ".";
    }
    let d = minFractionDigits - (n.length - i2 - 1);
    while (d-- > 0)
      n += "0";
  }
  return n;
}
var init_stringifyNumber = __esm({
  "node_modules/yaml/browser/dist/stringify/stringifyNumber.js"() {
  }
});

// node_modules/yaml/browser/dist/schema/core/float.js
var floatNaN, floatExp, float;
var init_float = __esm({
  "node_modules/yaml/browser/dist/schema/core/float.js"() {
    init_Scalar();
    init_stringifyNumber();
    floatNaN = {
      identify: (value) => typeof value === "number",
      default: true,
      tag: "tag:yaml.org,2002:float",
      test: /^(?:[-+]?\.(?:inf|Inf|INF)|\.nan|\.NaN|\.NAN)$/,
      resolve: (str) => str.slice(-3).toLowerCase() === "nan" ? NaN : str[0] === "-" ? Number.NEGATIVE_INFINITY : Number.POSITIVE_INFINITY,
      stringify: stringifyNumber
    };
    floatExp = {
      identify: (value) => typeof value === "number",
      default: true,
      tag: "tag:yaml.org,2002:float",
      format: "EXP",
      test: /^[-+]?(?:\.[0-9]+|[0-9]+(?:\.[0-9]*)?)[eE][-+]?[0-9]+$/,
      resolve: (str) => parseFloat(str),
      stringify(node) {
        const num = Number(node.value);
        return isFinite(num) ? num.toExponential() : stringifyNumber(node);
      }
    };
    float = {
      identify: (value) => typeof value === "number",
      default: true,
      tag: "tag:yaml.org,2002:float",
      test: /^[-+]?(?:\.[0-9]+|[0-9]+\.[0-9]*)$/,
      resolve(str) {
        const node = new Scalar(parseFloat(str));
        const dot = str.indexOf(".");
        if (dot !== -1 && str[str.length - 1] === "0")
          node.minFractionDigits = str.length - dot - 1;
        return node;
      },
      stringify: stringifyNumber
    };
  }
});

// node_modules/yaml/browser/dist/schema/core/int.js
function intStringify(node, radix, prefix) {
  const { value } = node;
  if (intIdentify(value) && value >= 0)
    return prefix + value.toString(radix);
  return stringifyNumber(node);
}
var intIdentify, intResolve, intOct, int, intHex;
var init_int = __esm({
  "node_modules/yaml/browser/dist/schema/core/int.js"() {
    init_stringifyNumber();
    intIdentify = (value) => typeof value === "bigint" || Number.isInteger(value);
    intResolve = (str, offset2, radix, { intAsBigInt }) => intAsBigInt ? BigInt(str) : parseInt(str.substring(offset2), radix);
    intOct = {
      identify: (value) => intIdentify(value) && value >= 0,
      default: true,
      tag: "tag:yaml.org,2002:int",
      format: "OCT",
      test: /^0o[0-7]+$/,
      resolve: (str, _onError, opt) => intResolve(str, 2, 8, opt),
      stringify: (node) => intStringify(node, 8, "0o")
    };
    int = {
      identify: intIdentify,
      default: true,
      tag: "tag:yaml.org,2002:int",
      test: /^[-+]?[0-9]+$/,
      resolve: (str, _onError, opt) => intResolve(str, 0, 10, opt),
      stringify: stringifyNumber
    };
    intHex = {
      identify: (value) => intIdentify(value) && value >= 0,
      default: true,
      tag: "tag:yaml.org,2002:int",
      format: "HEX",
      test: /^0x[0-9a-fA-F]+$/,
      resolve: (str, _onError, opt) => intResolve(str, 2, 16, opt),
      stringify: (node) => intStringify(node, 16, "0x")
    };
  }
});

// node_modules/yaml/browser/dist/schema/core/schema.js
var schema;
var init_schema = __esm({
  "node_modules/yaml/browser/dist/schema/core/schema.js"() {
    init_map();
    init_null();
    init_seq();
    init_string();
    init_bool();
    init_float();
    init_int();
    schema = [
      map,
      seq,
      string,
      nullTag,
      boolTag,
      intOct,
      int,
      intHex,
      floatNaN,
      floatExp,
      float
    ];
  }
});

// node_modules/yaml/browser/dist/schema/json/schema.js
function intIdentify2(value) {
  return typeof value === "bigint" || Number.isInteger(value);
}
var stringifyJSON, jsonScalars, jsonError, schema2;
var init_schema2 = __esm({
  "node_modules/yaml/browser/dist/schema/json/schema.js"() {
    init_Scalar();
    init_map();
    init_seq();
    stringifyJSON = ({ value }) => JSON.stringify(value);
    jsonScalars = [
      {
        identify: (value) => typeof value === "string",
        default: true,
        tag: "tag:yaml.org,2002:str",
        resolve: (str) => str,
        stringify: stringifyJSON
      },
      {
        identify: (value) => value == null,
        createNode: () => new Scalar(null),
        default: true,
        tag: "tag:yaml.org,2002:null",
        test: /^null$/,
        resolve: () => null,
        stringify: stringifyJSON
      },
      {
        identify: (value) => typeof value === "boolean",
        default: true,
        tag: "tag:yaml.org,2002:bool",
        test: /^true$|^false$/,
        resolve: (str) => str === "true",
        stringify: stringifyJSON
      },
      {
        identify: intIdentify2,
        default: true,
        tag: "tag:yaml.org,2002:int",
        test: /^-?(?:0|[1-9][0-9]*)$/,
        resolve: (str, _onError, { intAsBigInt }) => intAsBigInt ? BigInt(str) : parseInt(str, 10),
        stringify: ({ value }) => intIdentify2(value) ? value.toString() : JSON.stringify(value)
      },
      {
        identify: (value) => typeof value === "number",
        default: true,
        tag: "tag:yaml.org,2002:float",
        test: /^-?(?:0|[1-9][0-9]*)(?:\.[0-9]*)?(?:[eE][-+]?[0-9]+)?$/,
        resolve: (str) => parseFloat(str),
        stringify: stringifyJSON
      }
    ];
    jsonError = {
      default: true,
      tag: "",
      test: /^/,
      resolve(str, onError) {
        onError(`Unresolved plain scalar ${JSON.stringify(str)}`);
        return str;
      }
    };
    schema2 = [map, seq].concat(jsonScalars, jsonError);
  }
});

// node_modules/yaml/browser/dist/schema/yaml-1.1/binary.js
var binary;
var init_binary = __esm({
  "node_modules/yaml/browser/dist/schema/yaml-1.1/binary.js"() {
    init_Scalar();
    init_stringifyString();
    binary = {
      identify: (value) => value instanceof Uint8Array,
      // Buffer inherits from Uint8Array
      default: false,
      tag: "tag:yaml.org,2002:binary",
      /**
       * Returns a Buffer in node and an Uint8Array in browsers
       *
       * To use the resulting buffer as an image, you'll want to do something like:
       *
       *   const blob = new Blob([buffer], { type: 'image/jpeg' })
       *   document.querySelector('#photo').src = URL.createObjectURL(blob)
       */
      resolve(src, onError) {
        if (typeof atob === "function") {
          const str = atob(src.replace(/[\n\r]/g, ""));
          const buffer = new Uint8Array(str.length);
          for (let i2 = 0; i2 < str.length; ++i2)
            buffer[i2] = str.charCodeAt(i2);
          return buffer;
        } else {
          onError("This environment does not support reading binary tags; either Buffer or atob is required");
          return src;
        }
      },
      stringify({ comment, type, value }, ctx, onComment, onChompKeep) {
        if (!value)
          return "";
        const buf = value;
        let str;
        if (typeof btoa === "function") {
          let s = "";
          for (let i2 = 0; i2 < buf.length; ++i2)
            s += String.fromCharCode(buf[i2]);
          str = btoa(s);
        } else {
          throw new Error("This environment does not support writing binary tags; either Buffer or btoa is required");
        }
        type ?? (type = Scalar.BLOCK_LITERAL);
        if (type !== Scalar.QUOTE_DOUBLE) {
          const lineWidth = Math.max(ctx.options.lineWidth - ctx.indent.length, ctx.options.minContentWidth);
          const n = Math.ceil(str.length / lineWidth);
          const lines = new Array(n);
          for (let i2 = 0, o = 0; i2 < n; ++i2, o += lineWidth) {
            lines[i2] = str.substr(o, lineWidth);
          }
          str = lines.join(type === Scalar.BLOCK_LITERAL ? "\n" : " ");
        }
        return stringifyString({ comment, type, value: str }, ctx, onComment, onChompKeep);
      }
    };
  }
});

// node_modules/yaml/browser/dist/schema/yaml-1.1/pairs.js
function resolvePairs(seq2, onError) {
  if (isSeq(seq2)) {
    for (let i2 = 0; i2 < seq2.items.length; ++i2) {
      let item = seq2.items[i2];
      if (isPair(item))
        continue;
      else if (isMap(item)) {
        if (item.items.length > 1)
          onError("Each pair must have its own sequence indicator");
        const pair = item.items[0] || new Pair(new Scalar(null));
        if (item.commentBefore)
          pair.key.commentBefore = pair.key.commentBefore ? `${item.commentBefore}
${pair.key.commentBefore}` : item.commentBefore;
        if (item.comment) {
          const cn = pair.value ?? pair.key;
          cn.comment = cn.comment ? `${item.comment}
${cn.comment}` : item.comment;
        }
        item = pair;
      }
      seq2.items[i2] = isPair(item) ? item : new Pair(item);
    }
  } else
    onError("Expected a sequence for this tag");
  return seq2;
}
function createPairs(schema4, iterable, ctx) {
  const { replacer } = ctx;
  const pairs2 = new YAMLSeq(schema4);
  pairs2.tag = "tag:yaml.org,2002:pairs";
  let i2 = 0;
  if (iterable && Symbol.iterator in Object(iterable))
    for (let it of iterable) {
      if (typeof replacer === "function")
        it = replacer.call(iterable, String(i2++), it);
      let key, value;
      if (Array.isArray(it)) {
        if (it.length === 2) {
          key = it[0];
          value = it[1];
        } else
          throw new TypeError(`Expected [key, value] tuple: ${it}`);
      } else if (it && it instanceof Object) {
        const keys = Object.keys(it);
        if (keys.length === 1) {
          key = keys[0];
          value = it[key];
        } else {
          throw new TypeError(`Expected tuple with one key, not ${keys.length} keys`);
        }
      } else {
        key = it;
      }
      pairs2.items.push(createPair(key, value, ctx));
    }
  return pairs2;
}
var pairs;
var init_pairs = __esm({
  "node_modules/yaml/browser/dist/schema/yaml-1.1/pairs.js"() {
    init_identity();
    init_Pair();
    init_Scalar();
    init_YAMLSeq();
    pairs = {
      collection: "seq",
      default: false,
      tag: "tag:yaml.org,2002:pairs",
      resolve: resolvePairs,
      createNode: createPairs
    };
  }
});

// node_modules/yaml/browser/dist/schema/yaml-1.1/omap.js
var YAMLOMap, omap;
var init_omap = __esm({
  "node_modules/yaml/browser/dist/schema/yaml-1.1/omap.js"() {
    init_identity();
    init_toJS();
    init_YAMLMap();
    init_YAMLSeq();
    init_pairs();
    YAMLOMap = class _YAMLOMap extends YAMLSeq {
      constructor() {
        super();
        this.add = YAMLMap.prototype.add.bind(this);
        this.delete = YAMLMap.prototype.delete.bind(this);
        this.get = YAMLMap.prototype.get.bind(this);
        this.has = YAMLMap.prototype.has.bind(this);
        this.set = YAMLMap.prototype.set.bind(this);
        this.tag = _YAMLOMap.tag;
      }
      /**
       * If `ctx` is given, the return type is actually `Map<unknown, unknown>`,
       * but TypeScript won't allow widening the signature of a child method.
       */
      toJSON(_, ctx) {
        if (!ctx)
          return super.toJSON(_);
        const map2 = /* @__PURE__ */ new Map();
        if (ctx?.onCreate)
          ctx.onCreate(map2);
        for (const pair of this.items) {
          let key, value;
          if (isPair(pair)) {
            key = toJS(pair.key, "", ctx);
            value = toJS(pair.value, key, ctx);
          } else {
            key = toJS(pair, "", ctx);
          }
          if (map2.has(key))
            throw new Error("Ordered maps must not include duplicate keys");
          map2.set(key, value);
        }
        return map2;
      }
      static from(schema4, iterable, ctx) {
        const pairs2 = createPairs(schema4, iterable, ctx);
        const omap2 = new this();
        omap2.items = pairs2.items;
        return omap2;
      }
    };
    YAMLOMap.tag = "tag:yaml.org,2002:omap";
    omap = {
      collection: "seq",
      identify: (value) => value instanceof Map,
      nodeClass: YAMLOMap,
      default: false,
      tag: "tag:yaml.org,2002:omap",
      resolve(seq2, onError) {
        const pairs2 = resolvePairs(seq2, onError);
        const seenKeys = [];
        for (const { key } of pairs2.items) {
          if (isScalar(key)) {
            if (seenKeys.includes(key.value)) {
              onError(`Ordered maps must not include duplicate keys: ${key.value}`);
            } else {
              seenKeys.push(key.value);
            }
          }
        }
        return Object.assign(new YAMLOMap(), pairs2);
      },
      createNode: (schema4, iterable, ctx) => YAMLOMap.from(schema4, iterable, ctx)
    };
  }
});

// node_modules/yaml/browser/dist/schema/yaml-1.1/bool.js
function boolStringify({ value, source }, ctx) {
  const boolObj = value ? trueTag : falseTag;
  if (source && boolObj.test.test(source))
    return source;
  return value ? ctx.options.trueStr : ctx.options.falseStr;
}
var trueTag, falseTag;
var init_bool2 = __esm({
  "node_modules/yaml/browser/dist/schema/yaml-1.1/bool.js"() {
    init_Scalar();
    trueTag = {
      identify: (value) => value === true,
      default: true,
      tag: "tag:yaml.org,2002:bool",
      test: /^(?:Y|y|[Yy]es|YES|[Tt]rue|TRUE|[Oo]n|ON)$/,
      resolve: () => new Scalar(true),
      stringify: boolStringify
    };
    falseTag = {
      identify: (value) => value === false,
      default: true,
      tag: "tag:yaml.org,2002:bool",
      test: /^(?:N|n|[Nn]o|NO|[Ff]alse|FALSE|[Oo]ff|OFF)$/,
      resolve: () => new Scalar(false),
      stringify: boolStringify
    };
  }
});

// node_modules/yaml/browser/dist/schema/yaml-1.1/float.js
var floatNaN2, floatExp2, float2;
var init_float2 = __esm({
  "node_modules/yaml/browser/dist/schema/yaml-1.1/float.js"() {
    init_Scalar();
    init_stringifyNumber();
    floatNaN2 = {
      identify: (value) => typeof value === "number",
      default: true,
      tag: "tag:yaml.org,2002:float",
      test: /^(?:[-+]?\.(?:inf|Inf|INF)|\.nan|\.NaN|\.NAN)$/,
      resolve: (str) => str.slice(-3).toLowerCase() === "nan" ? NaN : str[0] === "-" ? Number.NEGATIVE_INFINITY : Number.POSITIVE_INFINITY,
      stringify: stringifyNumber
    };
    floatExp2 = {
      identify: (value) => typeof value === "number",
      default: true,
      tag: "tag:yaml.org,2002:float",
      format: "EXP",
      test: /^[-+]?(?:[0-9][0-9_]*)?(?:\.[0-9_]*)?[eE][-+]?[0-9]+$/,
      resolve: (str) => parseFloat(str.replace(/_/g, "")),
      stringify(node) {
        const num = Number(node.value);
        return isFinite(num) ? num.toExponential() : stringifyNumber(node);
      }
    };
    float2 = {
      identify: (value) => typeof value === "number",
      default: true,
      tag: "tag:yaml.org,2002:float",
      test: /^[-+]?(?:[0-9][0-9_]*)?\.[0-9_]*$/,
      resolve(str) {
        const node = new Scalar(parseFloat(str.replace(/_/g, "")));
        const dot = str.indexOf(".");
        if (dot !== -1) {
          const f = str.substring(dot + 1).replace(/_/g, "");
          if (f[f.length - 1] === "0")
            node.minFractionDigits = f.length;
        }
        return node;
      },
      stringify: stringifyNumber
    };
  }
});

// node_modules/yaml/browser/dist/schema/yaml-1.1/int.js
function intResolve2(str, offset2, radix, { intAsBigInt }) {
  const sign = str[0];
  if (sign === "-" || sign === "+")
    offset2 += 1;
  str = str.substring(offset2).replace(/_/g, "");
  if (intAsBigInt) {
    switch (radix) {
      case 2:
        str = `0b${str}`;
        break;
      case 8:
        str = `0o${str}`;
        break;
      case 16:
        str = `0x${str}`;
        break;
    }
    const n2 = BigInt(str);
    return sign === "-" ? BigInt(-1) * n2 : n2;
  }
  const n = parseInt(str, radix);
  return sign === "-" ? -1 * n : n;
}
function intStringify2(node, radix, prefix) {
  const { value } = node;
  if (intIdentify3(value)) {
    const str = value.toString(radix);
    return value < 0 ? "-" + prefix + str.substr(1) : prefix + str;
  }
  return stringifyNumber(node);
}
var intIdentify3, intBin, intOct2, int2, intHex2;
var init_int2 = __esm({
  "node_modules/yaml/browser/dist/schema/yaml-1.1/int.js"() {
    init_stringifyNumber();
    intIdentify3 = (value) => typeof value === "bigint" || Number.isInteger(value);
    intBin = {
      identify: intIdentify3,
      default: true,
      tag: "tag:yaml.org,2002:int",
      format: "BIN",
      test: /^[-+]?0b[0-1_]+$/,
      resolve: (str, _onError, opt) => intResolve2(str, 2, 2, opt),
      stringify: (node) => intStringify2(node, 2, "0b")
    };
    intOct2 = {
      identify: intIdentify3,
      default: true,
      tag: "tag:yaml.org,2002:int",
      format: "OCT",
      test: /^[-+]?0[0-7_]+$/,
      resolve: (str, _onError, opt) => intResolve2(str, 1, 8, opt),
      stringify: (node) => intStringify2(node, 8, "0")
    };
    int2 = {
      identify: intIdentify3,
      default: true,
      tag: "tag:yaml.org,2002:int",
      test: /^[-+]?[0-9][0-9_]*$/,
      resolve: (str, _onError, opt) => intResolve2(str, 0, 10, opt),
      stringify: stringifyNumber
    };
    intHex2 = {
      identify: intIdentify3,
      default: true,
      tag: "tag:yaml.org,2002:int",
      format: "HEX",
      test: /^[-+]?0x[0-9a-fA-F_]+$/,
      resolve: (str, _onError, opt) => intResolve2(str, 2, 16, opt),
      stringify: (node) => intStringify2(node, 16, "0x")
    };
  }
});

// node_modules/yaml/browser/dist/schema/yaml-1.1/set.js
var YAMLSet, set;
var init_set = __esm({
  "node_modules/yaml/browser/dist/schema/yaml-1.1/set.js"() {
    init_identity();
    init_Pair();
    init_YAMLMap();
    YAMLSet = class _YAMLSet extends YAMLMap {
      constructor(schema4) {
        super(schema4);
        this.tag = _YAMLSet.tag;
      }
      add(key) {
        let pair;
        if (isPair(key))
          pair = key;
        else if (key && typeof key === "object" && "key" in key && "value" in key && key.value === null)
          pair = new Pair(key.key, null);
        else
          pair = new Pair(key, null);
        const prev = findPair(this.items, pair.key);
        if (!prev)
          this.items.push(pair);
      }
      /**
       * If `keepPair` is `true`, returns the Pair matching `key`.
       * Otherwise, returns the value of that Pair's key.
       */
      get(key, keepPair) {
        const pair = findPair(this.items, key);
        return !keepPair && isPair(pair) ? isScalar(pair.key) ? pair.key.value : pair.key : pair;
      }
      set(key, value) {
        if (typeof value !== "boolean")
          throw new Error(`Expected boolean value for set(key, value) in a YAML set, not ${typeof value}`);
        const prev = findPair(this.items, key);
        if (prev && !value) {
          this.items.splice(this.items.indexOf(prev), 1);
        } else if (!prev && value) {
          this.items.push(new Pair(key));
        }
      }
      toJSON(_, ctx) {
        return super.toJSON(_, ctx, Set);
      }
      toString(ctx, onComment, onChompKeep) {
        if (!ctx)
          return JSON.stringify(this);
        if (this.hasAllNullValues(true))
          return super.toString(Object.assign({}, ctx, { allNullValues: true }), onComment, onChompKeep);
        else
          throw new Error("Set items must all have null values");
      }
      static from(schema4, iterable, ctx) {
        const { replacer } = ctx;
        const set3 = new this(schema4);
        if (iterable && Symbol.iterator in Object(iterable))
          for (let value of iterable) {
            if (typeof replacer === "function")
              value = replacer.call(iterable, value, value);
            set3.items.push(createPair(value, null, ctx));
          }
        return set3;
      }
    };
    YAMLSet.tag = "tag:yaml.org,2002:set";
    set = {
      collection: "map",
      identify: (value) => value instanceof Set,
      nodeClass: YAMLSet,
      default: false,
      tag: "tag:yaml.org,2002:set",
      createNode: (schema4, iterable, ctx) => YAMLSet.from(schema4, iterable, ctx),
      resolve(map2, onError) {
        if (isMap(map2)) {
          if (map2.hasAllNullValues(true))
            return Object.assign(new YAMLSet(), map2);
          else
            onError("Set items must all have null values");
        } else
          onError("Expected a mapping for this tag");
        return map2;
      }
    };
  }
});

// node_modules/yaml/browser/dist/schema/yaml-1.1/timestamp.js
function parseSexagesimal(str, asBigInt) {
  const sign = str[0];
  const parts = sign === "-" || sign === "+" ? str.substring(1) : str;
  const num = (n) => asBigInt ? BigInt(n) : Number(n);
  const res = parts.replace(/_/g, "").split(":").reduce((res2, p) => res2 * num(60) + num(p), num(0));
  return sign === "-" ? num(-1) * res : res;
}
function stringifySexagesimal(node) {
  let { value } = node;
  let num = (n) => n;
  if (typeof value === "bigint")
    num = (n) => BigInt(n);
  else if (isNaN(value) || !isFinite(value))
    return stringifyNumber(node);
  let sign = "";
  if (value < 0) {
    sign = "-";
    value *= num(-1);
  }
  const _60 = num(60);
  const parts = [value % _60];
  if (value < 60) {
    parts.unshift(0);
  } else {
    value = (value - parts[0]) / _60;
    parts.unshift(value % _60);
    if (value >= 60) {
      value = (value - parts[0]) / _60;
      parts.unshift(value);
    }
  }
  return sign + parts.map((n) => String(n).padStart(2, "0")).join(":").replace(/000000\d*$/, "");
}
var intTime, floatTime, timestamp;
var init_timestamp = __esm({
  "node_modules/yaml/browser/dist/schema/yaml-1.1/timestamp.js"() {
    init_stringifyNumber();
    intTime = {
      identify: (value) => typeof value === "bigint" || Number.isInteger(value),
      default: true,
      tag: "tag:yaml.org,2002:int",
      format: "TIME",
      test: /^[-+]?[0-9][0-9_]*(?::[0-5]?[0-9])+$/,
      resolve: (str, _onError, { intAsBigInt }) => parseSexagesimal(str, intAsBigInt),
      stringify: stringifySexagesimal
    };
    floatTime = {
      identify: (value) => typeof value === "number",
      default: true,
      tag: "tag:yaml.org,2002:float",
      format: "TIME",
      test: /^[-+]?[0-9][0-9_]*(?::[0-5]?[0-9])+\.[0-9_]*$/,
      resolve: (str) => parseSexagesimal(str, false),
      stringify: stringifySexagesimal
    };
    timestamp = {
      identify: (value) => value instanceof Date,
      default: true,
      tag: "tag:yaml.org,2002:timestamp",
      // If the time zone is omitted, the timestamp is assumed to be specified in UTC. The time part
      // may be omitted altogether, resulting in a date format. In such a case, the time part is
      // assumed to be 00:00:00Z (start of day, UTC).
      test: RegExp("^([0-9]{4})-([0-9]{1,2})-([0-9]{1,2})(?:(?:t|T|[ \\t]+)([0-9]{1,2}):([0-9]{1,2}):([0-9]{1,2}(\\.[0-9]+)?)(?:[ \\t]*(Z|[-+][012]?[0-9](?::[0-9]{2})?))?)?$"),
      resolve(str) {
        const match = str.match(timestamp.test);
        if (!match)
          throw new Error("!!timestamp expects a date, starting with yyyy-mm-dd");
        const [, year, month, day, hour, minute, second] = match.map(Number);
        const millisec = match[7] ? Number((match[7] + "00").substr(1, 3)) : 0;
        let date2 = Date.UTC(year, month - 1, day, hour || 0, minute || 0, second || 0, millisec);
        const tz = match[8];
        if (tz && tz !== "Z") {
          let d = parseSexagesimal(tz, false);
          if (Math.abs(d) < 30)
            d *= 60;
          date2 -= 6e4 * d;
        }
        return new Date(date2);
      },
      stringify: ({ value }) => value?.toISOString().replace(/(T00:00:00)?\.000Z$/, "") ?? ""
    };
  }
});

// node_modules/yaml/browser/dist/schema/yaml-1.1/schema.js
var schema3;
var init_schema3 = __esm({
  "node_modules/yaml/browser/dist/schema/yaml-1.1/schema.js"() {
    init_map();
    init_null();
    init_seq();
    init_string();
    init_binary();
    init_bool2();
    init_float2();
    init_int2();
    init_merge();
    init_omap();
    init_pairs();
    init_set();
    init_timestamp();
    schema3 = [
      map,
      seq,
      string,
      nullTag,
      trueTag,
      falseTag,
      intBin,
      intOct2,
      int2,
      intHex2,
      floatNaN2,
      floatExp2,
      float2,
      binary,
      merge,
      omap,
      pairs,
      set,
      intTime,
      floatTime,
      timestamp
    ];
  }
});

// node_modules/yaml/browser/dist/schema/tags.js
function getTags(customTags, schemaName, addMergeTag) {
  const schemaTags = schemas.get(schemaName);
  if (schemaTags && !customTags) {
    return addMergeTag && !schemaTags.includes(merge) ? schemaTags.concat(merge) : schemaTags.slice();
  }
  let tags = schemaTags;
  if (!tags) {
    if (Array.isArray(customTags))
      tags = [];
    else {
      const keys = Array.from(schemas.keys()).filter((key) => key !== "yaml11").map((key) => JSON.stringify(key)).join(", ");
      throw new Error(`Unknown schema "${schemaName}"; use one of ${keys} or define customTags array`);
    }
  }
  if (Array.isArray(customTags)) {
    for (const tag of customTags)
      tags = tags.concat(tag);
  } else if (typeof customTags === "function") {
    tags = customTags(tags.slice());
  }
  if (addMergeTag)
    tags = tags.concat(merge);
  return tags.reduce((tags2, tag) => {
    const tagObj = typeof tag === "string" ? tagsByName[tag] : tag;
    if (!tagObj) {
      const tagName = JSON.stringify(tag);
      const keys = Object.keys(tagsByName).map((key) => JSON.stringify(key)).join(", ");
      throw new Error(`Unknown custom tag ${tagName}; use one of ${keys}`);
    }
    if (!tags2.includes(tagObj))
      tags2.push(tagObj);
    return tags2;
  }, []);
}
var schemas, tagsByName, coreKnownTags;
var init_tags = __esm({
  "node_modules/yaml/browser/dist/schema/tags.js"() {
    init_map();
    init_null();
    init_seq();
    init_string();
    init_bool();
    init_float();
    init_int();
    init_schema();
    init_schema2();
    init_binary();
    init_merge();
    init_omap();
    init_pairs();
    init_schema3();
    init_set();
    init_timestamp();
    schemas = /* @__PURE__ */ new Map([
      ["core", schema],
      ["failsafe", [map, seq, string]],
      ["json", schema2],
      ["yaml11", schema3],
      ["yaml-1.1", schema3]
    ]);
    tagsByName = {
      binary,
      bool: boolTag,
      float,
      floatExp,
      floatNaN,
      floatTime,
      int,
      intHex,
      intOct,
      intTime,
      map,
      merge,
      null: nullTag,
      omap,
      pairs,
      seq,
      set,
      timestamp
    };
    coreKnownTags = {
      "tag:yaml.org,2002:binary": binary,
      "tag:yaml.org,2002:merge": merge,
      "tag:yaml.org,2002:omap": omap,
      "tag:yaml.org,2002:pairs": pairs,
      "tag:yaml.org,2002:set": set,
      "tag:yaml.org,2002:timestamp": timestamp
    };
  }
});

// node_modules/yaml/browser/dist/schema/Schema.js
var sortMapEntriesByKey, Schema;
var init_Schema = __esm({
  "node_modules/yaml/browser/dist/schema/Schema.js"() {
    init_identity();
    init_map();
    init_seq();
    init_string();
    init_tags();
    sortMapEntriesByKey = (a, b) => a.key < b.key ? -1 : a.key > b.key ? 1 : 0;
    Schema = class _Schema {
      constructor({ compat, customTags, merge: merge4, resolveKnownTags, schema: schema4, sortMapEntries, toStringDefaults }) {
        this.compat = Array.isArray(compat) ? getTags(compat, "compat") : compat ? getTags(null, compat) : null;
        this.name = typeof schema4 === "string" && schema4 || "core";
        this.knownTags = resolveKnownTags ? coreKnownTags : {};
        this.tags = getTags(customTags, this.name, merge4);
        this.toStringOptions = toStringDefaults ?? null;
        Object.defineProperty(this, MAP, { value: map });
        Object.defineProperty(this, SCALAR, { value: string });
        Object.defineProperty(this, SEQ, { value: seq });
        this.sortMapEntries = typeof sortMapEntries === "function" ? sortMapEntries : sortMapEntries === true ? sortMapEntriesByKey : null;
      }
      clone() {
        const copy = Object.create(_Schema.prototype, Object.getOwnPropertyDescriptors(this));
        copy.tags = this.tags.slice();
        return copy;
      }
    };
  }
});

// node_modules/yaml/browser/dist/stringify/stringifyDocument.js
function stringifyDocument(doc, options) {
  const lines = [];
  let hasDirectives = options.directives === true;
  if (options.directives !== false && doc.directives) {
    const dir = doc.directives.toString(doc);
    if (dir) {
      lines.push(dir);
      hasDirectives = true;
    } else if (doc.directives.docStart)
      hasDirectives = true;
  }
  if (hasDirectives)
    lines.push("---");
  const ctx = createStringifyContext(doc, options);
  const { commentString } = ctx.options;
  if (doc.commentBefore) {
    if (lines.length !== 1)
      lines.unshift("");
    const cs = commentString(doc.commentBefore);
    lines.unshift(indentComment(cs, ""));
  }
  let chompKeep = false;
  let contentComment = null;
  if (doc.contents) {
    if (isNode(doc.contents)) {
      if (doc.contents.spaceBefore && hasDirectives)
        lines.push("");
      if (doc.contents.commentBefore) {
        const cs = commentString(doc.contents.commentBefore);
        lines.push(indentComment(cs, ""));
      }
      ctx.forceBlockIndent = !!doc.comment;
      contentComment = doc.contents.comment;
    }
    const onChompKeep = contentComment ? void 0 : () => chompKeep = true;
    let body = stringify(doc.contents, ctx, () => contentComment = null, onChompKeep);
    if (contentComment)
      body += lineComment(body, "", commentString(contentComment));
    if ((body[0] === "|" || body[0] === ">") && lines[lines.length - 1] === "---") {
      lines[lines.length - 1] = `--- ${body}`;
    } else
      lines.push(body);
  } else {
    lines.push(stringify(doc.contents, ctx));
  }
  if (doc.directives?.docEnd) {
    if (doc.comment) {
      const cs = commentString(doc.comment);
      if (cs.includes("\n")) {
        lines.push("...");
        lines.push(indentComment(cs, ""));
      } else {
        lines.push(`... ${cs}`);
      }
    } else {
      lines.push("...");
    }
  } else {
    let dc = doc.comment;
    if (dc && chompKeep)
      dc = dc.replace(/^\n+/, "");
    if (dc) {
      if ((!chompKeep || contentComment) && lines[lines.length - 1] !== "")
        lines.push("");
      lines.push(indentComment(commentString(dc), ""));
    }
  }
  return lines.join("\n") + "\n";
}
var init_stringifyDocument = __esm({
  "node_modules/yaml/browser/dist/stringify/stringifyDocument.js"() {
    init_identity();
    init_stringify();
    init_stringifyComment();
  }
});

// node_modules/yaml/browser/dist/doc/Document.js
function assertCollection(contents) {
  if (isCollection(contents))
    return true;
  throw new Error("Expected a YAML collection as document contents");
}
var Document;
var init_Document = __esm({
  "node_modules/yaml/browser/dist/doc/Document.js"() {
    init_Alias();
    init_Collection();
    init_identity();
    init_Pair();
    init_toJS();
    init_Schema();
    init_stringifyDocument();
    init_anchors();
    init_applyReviver();
    init_createNode();
    init_directives();
    Document = class _Document {
      constructor(value, replacer, options) {
        this.commentBefore = null;
        this.comment = null;
        this.errors = [];
        this.warnings = [];
        Object.defineProperty(this, NODE_TYPE, { value: DOC });
        let _replacer = null;
        if (typeof replacer === "function" || Array.isArray(replacer)) {
          _replacer = replacer;
        } else if (options === void 0 && replacer) {
          options = replacer;
          replacer = void 0;
        }
        const opt = Object.assign({
          intAsBigInt: false,
          keepSourceTokens: false,
          logLevel: "warn",
          prettyErrors: true,
          strict: true,
          stringKeys: false,
          uniqueKeys: true,
          version: "1.2"
        }, options);
        this.options = opt;
        let { version: version2 } = opt;
        if (options?._directives) {
          this.directives = options._directives.atDocument();
          if (this.directives.yaml.explicit)
            version2 = this.directives.yaml.version;
        } else
          this.directives = new Directives({ version: version2 });
        this.setSchema(version2, options);
        this.contents = value === void 0 ? null : this.createNode(value, _replacer, options);
      }
      /**
       * Create a deep copy of this Document and its contents.
       *
       * Custom Node values that inherit from `Object` still refer to their original instances.
       */
      clone() {
        const copy = Object.create(_Document.prototype, {
          [NODE_TYPE]: { value: DOC }
        });
        copy.commentBefore = this.commentBefore;
        copy.comment = this.comment;
        copy.errors = this.errors.slice();
        copy.warnings = this.warnings.slice();
        copy.options = Object.assign({}, this.options);
        if (this.directives)
          copy.directives = this.directives.clone();
        copy.schema = this.schema.clone();
        copy.contents = isNode(this.contents) ? this.contents.clone(copy.schema) : this.contents;
        if (this.range)
          copy.range = this.range.slice();
        return copy;
      }
      /** Adds a value to the document. */
      add(value) {
        if (assertCollection(this.contents))
          this.contents.add(value);
      }
      /** Adds a value to the document. */
      addIn(path2, value) {
        if (assertCollection(this.contents))
          this.contents.addIn(path2, value);
      }
      /**
       * Create a new `Alias` node, ensuring that the target `node` has the required anchor.
       *
       * If `node` already has an anchor, `name` is ignored.
       * Otherwise, the `node.anchor` value will be set to `name`,
       * or if an anchor with that name is already present in the document,
       * `name` will be used as a prefix for a new unique anchor.
       * If `name` is undefined, the generated anchor will use 'a' as a prefix.
       */
      createAlias(node, name) {
        if (!node.anchor) {
          const prev = anchorNames(this);
          node.anchor = // eslint-disable-next-line @typescript-eslint/prefer-nullish-coalescing
          !name || prev.has(name) ? findNewAnchor(name || "a", prev) : name;
        }
        return new Alias(node.anchor);
      }
      createNode(value, replacer, options) {
        let _replacer = void 0;
        if (typeof replacer === "function") {
          value = replacer.call({ "": value }, "", value);
          _replacer = replacer;
        } else if (Array.isArray(replacer)) {
          const keyToStr = (v) => typeof v === "number" || v instanceof String || v instanceof Number;
          const asStr = replacer.filter(keyToStr).map(String);
          if (asStr.length > 0)
            replacer = replacer.concat(asStr);
          _replacer = replacer;
        } else if (options === void 0 && replacer) {
          options = replacer;
          replacer = void 0;
        }
        const { aliasDuplicateObjects, anchorPrefix, flow, keepUndefined, onTagObj, tag } = options ?? {};
        const { onAnchor, setAnchors, sourceObjects } = createNodeAnchors(
          this,
          // eslint-disable-next-line @typescript-eslint/prefer-nullish-coalescing
          anchorPrefix || "a"
        );
        const ctx = {
          aliasDuplicateObjects: aliasDuplicateObjects ?? true,
          keepUndefined: keepUndefined ?? false,
          onAnchor,
          onTagObj,
          replacer: _replacer,
          schema: this.schema,
          sourceObjects
        };
        const node = createNode(value, tag, ctx);
        if (flow && isCollection(node))
          node.flow = true;
        setAnchors();
        return node;
      }
      /**
       * Convert a key and a value into a `Pair` using the current schema,
       * recursively wrapping all values as `Scalar` or `Collection` nodes.
       */
      createPair(key, value, options = {}) {
        const k = this.createNode(key, null, options);
        const v = this.createNode(value, null, options);
        return new Pair(k, v);
      }
      /**
       * Removes a value from the document.
       * @returns `true` if the item was found and removed.
       */
      delete(key) {
        return assertCollection(this.contents) ? this.contents.delete(key) : false;
      }
      /**
       * Removes a value from the document.
       * @returns `true` if the item was found and removed.
       */
      deleteIn(path2) {
        if (isEmptyPath(path2)) {
          if (this.contents == null)
            return false;
          this.contents = null;
          return true;
        }
        return assertCollection(this.contents) ? this.contents.deleteIn(path2) : false;
      }
      /**
       * Returns item at `key`, or `undefined` if not found. By default unwraps
       * scalar values from their surrounding node; to disable set `keepScalar` to
       * `true` (collections are always returned intact).
       */
      get(key, keepScalar) {
        return isCollection(this.contents) ? this.contents.get(key, keepScalar) : void 0;
      }
      /**
       * Returns item at `path`, or `undefined` if not found. By default unwraps
       * scalar values from their surrounding node; to disable set `keepScalar` to
       * `true` (collections are always returned intact).
       */
      getIn(path2, keepScalar) {
        if (isEmptyPath(path2))
          return !keepScalar && isScalar(this.contents) ? this.contents.value : this.contents;
        return isCollection(this.contents) ? this.contents.getIn(path2, keepScalar) : void 0;
      }
      /**
       * Checks if the document includes a value with the key `key`.
       */
      has(key) {
        return isCollection(this.contents) ? this.contents.has(key) : false;
      }
      /**
       * Checks if the document includes a value at `path`.
       */
      hasIn(path2) {
        if (isEmptyPath(path2))
          return this.contents !== void 0;
        return isCollection(this.contents) ? this.contents.hasIn(path2) : false;
      }
      /**
       * Sets a value in this document. For `!!set`, `value` needs to be a
       * boolean to add/remove the item from the set.
       */
      set(key, value) {
        if (this.contents == null) {
          this.contents = collectionFromPath(this.schema, [key], value);
        } else if (assertCollection(this.contents)) {
          this.contents.set(key, value);
        }
      }
      /**
       * Sets a value in this document. For `!!set`, `value` needs to be a
       * boolean to add/remove the item from the set.
       */
      setIn(path2, value) {
        if (isEmptyPath(path2)) {
          this.contents = value;
        } else if (this.contents == null) {
          this.contents = collectionFromPath(this.schema, Array.from(path2), value);
        } else if (assertCollection(this.contents)) {
          this.contents.setIn(path2, value);
        }
      }
      /**
       * Change the YAML version and schema used by the document.
       * A `null` version disables support for directives, explicit tags, anchors, and aliases.
       * It also requires the `schema` option to be given as a `Schema` instance value.
       *
       * Overrides all previously set schema options.
       */
      setSchema(version2, options = {}) {
        if (typeof version2 === "number")
          version2 = String(version2);
        let opt;
        switch (version2) {
          case "1.1":
            if (this.directives)
              this.directives.yaml.version = "1.1";
            else
              this.directives = new Directives({ version: "1.1" });
            opt = { resolveKnownTags: false, schema: "yaml-1.1" };
            break;
          case "1.2":
          case "next":
            if (this.directives)
              this.directives.yaml.version = version2;
            else
              this.directives = new Directives({ version: version2 });
            opt = { resolveKnownTags: true, schema: "core" };
            break;
          case null:
            if (this.directives)
              delete this.directives;
            opt = null;
            break;
          default: {
            const sv = JSON.stringify(version2);
            throw new Error(`Expected '1.1', '1.2' or null as first argument, but found: ${sv}`);
          }
        }
        if (options.schema instanceof Object)
          this.schema = options.schema;
        else if (opt)
          this.schema = new Schema(Object.assign(opt, options));
        else
          throw new Error(`With a null YAML version, the { schema: Schema } option is required`);
      }
      // json & jsonArg are only used from toJSON()
      toJS({ json, jsonArg, mapAsMap, maxAliasCount, onAnchor, reviver } = {}) {
        const ctx = {
          anchors: /* @__PURE__ */ new Map(),
          doc: this,
          keep: !json,
          mapAsMap: mapAsMap === true,
          mapKeyWarned: false,
          maxAliasCount: typeof maxAliasCount === "number" ? maxAliasCount : 100
        };
        const res = toJS(this.contents, jsonArg ?? "", ctx);
        if (typeof onAnchor === "function")
          for (const { count, res: res2 } of ctx.anchors.values())
            onAnchor(res2, count);
        return typeof reviver === "function" ? applyReviver(reviver, { "": res }, "", res) : res;
      }
      /**
       * A JSON representation of the document `contents`.
       *
       * @param jsonArg Used by `JSON.stringify` to indicate the array index or
       *   property name.
       */
      toJSON(jsonArg, onAnchor) {
        return this.toJS({ json: true, jsonArg, mapAsMap: false, onAnchor });
      }
      /** A YAML representation of the document. */
      toString(options = {}) {
        if (this.errors.length > 0)
          throw new Error("Document with errors cannot be stringified");
        if ("indent" in options && (!Number.isInteger(options.indent) || Number(options.indent) <= 0)) {
          const s = JSON.stringify(options.indent);
          throw new Error(`"indent" option must be a positive integer, not ${s}`);
        }
        return stringifyDocument(this, options);
      }
    };
  }
});

// node_modules/yaml/browser/dist/errors.js
var YAMLError, YAMLParseError, YAMLWarning, prettifyError;
var init_errors = __esm({
  "node_modules/yaml/browser/dist/errors.js"() {
    YAMLError = class extends Error {
      constructor(name, pos, code, message) {
        super();
        this.name = name;
        this.code = code;
        this.message = message;
        this.pos = pos;
      }
    };
    YAMLParseError = class extends YAMLError {
      constructor(pos, code, message) {
        super("YAMLParseError", pos, code, message);
      }
    };
    YAMLWarning = class extends YAMLError {
      constructor(pos, code, message) {
        super("YAMLWarning", pos, code, message);
      }
    };
    prettifyError = (src, lc) => (error) => {
      if (error.pos[0] === -1)
        return;
      error.linePos = error.pos.map((pos) => lc.linePos(pos));
      const { line, col } = error.linePos[0];
      error.message += ` at line ${line}, column ${col}`;
      let ci = col - 1;
      let lineStr = src.substring(lc.lineStarts[line - 1], lc.lineStarts[line]).replace(/[\n\r]+$/, "");
      if (ci >= 60 && lineStr.length > 80) {
        const trimStart = Math.min(ci - 39, lineStr.length - 79);
        lineStr = "…" + lineStr.substring(trimStart);
        ci -= trimStart - 1;
      }
      if (lineStr.length > 80)
        lineStr = lineStr.substring(0, 79) + "…";
      if (line > 1 && /^ *$/.test(lineStr.substring(0, ci))) {
        let prev = src.substring(lc.lineStarts[line - 2], lc.lineStarts[line - 1]);
        if (prev.length > 80)
          prev = prev.substring(0, 79) + "…\n";
        lineStr = prev + lineStr;
      }
      if (/[^ ]/.test(lineStr)) {
        let count = 1;
        const end = error.linePos[1];
        if (end?.line === line && end.col > col) {
          count = Math.max(1, Math.min(end.col - col, 80 - ci));
        }
        const pointer = " ".repeat(ci) + "^".repeat(count);
        error.message += `:

${lineStr}
${pointer}
`;
      }
    };
  }
});

// node_modules/yaml/browser/dist/compose/resolve-props.js
function resolveProps(tokens, { flow, indicator, next, offset: offset2, onError, parentIndent, startOnNewline }) {
  let spaceBefore = false;
  let atNewline = startOnNewline;
  let hasSpace = startOnNewline;
  let comment = "";
  let commentSep = "";
  let hasNewline = false;
  let reqSpace = false;
  let tab = null;
  let anchor = null;
  let tag = null;
  let newlineAfterProp = null;
  let comma = null;
  let found = null;
  let start = null;
  for (const token of tokens) {
    if (reqSpace) {
      if (token.type !== "space" && token.type !== "newline" && token.type !== "comma")
        onError(token.offset, "MISSING_CHAR", "Tags and anchors must be separated from the next token by white space");
      reqSpace = false;
    }
    if (tab) {
      if (atNewline && token.type !== "comment" && token.type !== "newline") {
        onError(tab, "TAB_AS_INDENT", "Tabs are not allowed as indentation");
      }
      tab = null;
    }
    switch (token.type) {
      case "space":
        if (!flow && (indicator !== "doc-start" || next?.type !== "flow-collection") && token.source.includes("	")) {
          tab = token;
        }
        hasSpace = true;
        break;
      case "comment": {
        if (!hasSpace)
          onError(token, "MISSING_CHAR", "Comments must be separated from other tokens by white space characters");
        const cb = token.source.substring(1) || " ";
        if (!comment)
          comment = cb;
        else
          comment += commentSep + cb;
        commentSep = "";
        atNewline = false;
        break;
      }
      case "newline":
        if (atNewline) {
          if (comment)
            comment += token.source;
          else if (!found || indicator !== "seq-item-ind")
            spaceBefore = true;
        } else
          commentSep += token.source;
        atNewline = true;
        hasNewline = true;
        if (anchor || tag)
          newlineAfterProp = token;
        hasSpace = true;
        break;
      case "anchor":
        if (anchor)
          onError(token, "MULTIPLE_ANCHORS", "A node can have at most one anchor");
        if (token.source.endsWith(":"))
          onError(token.offset + token.source.length - 1, "BAD_ALIAS", "Anchor ending in : is ambiguous", true);
        anchor = token;
        start ?? (start = token.offset);
        atNewline = false;
        hasSpace = false;
        reqSpace = true;
        break;
      case "tag": {
        if (tag)
          onError(token, "MULTIPLE_TAGS", "A node can have at most one tag");
        tag = token;
        start ?? (start = token.offset);
        atNewline = false;
        hasSpace = false;
        reqSpace = true;
        break;
      }
      case indicator:
        if (anchor || tag)
          onError(token, "BAD_PROP_ORDER", `Anchors and tags must be after the ${token.source} indicator`);
        if (found)
          onError(token, "UNEXPECTED_TOKEN", `Unexpected ${token.source} in ${flow ?? "collection"}`);
        found = token;
        atNewline = indicator === "seq-item-ind" || indicator === "explicit-key-ind";
        hasSpace = false;
        break;
      case "comma":
        if (flow) {
          if (comma)
            onError(token, "UNEXPECTED_TOKEN", `Unexpected , in ${flow}`);
          comma = token;
          atNewline = false;
          hasSpace = false;
          break;
        }
      // else fallthrough
      default:
        onError(token, "UNEXPECTED_TOKEN", `Unexpected ${token.type} token`);
        atNewline = false;
        hasSpace = false;
    }
  }
  const last = tokens[tokens.length - 1];
  const end = last ? last.offset + last.source.length : offset2;
  if (reqSpace && next && next.type !== "space" && next.type !== "newline" && next.type !== "comma" && (next.type !== "scalar" || next.source !== "")) {
    onError(next.offset, "MISSING_CHAR", "Tags and anchors must be separated from the next token by white space");
  }
  if (tab && (atNewline && tab.indent <= parentIndent || next?.type === "block-map" || next?.type === "block-seq"))
    onError(tab, "TAB_AS_INDENT", "Tabs are not allowed as indentation");
  return {
    comma,
    found,
    spaceBefore,
    comment,
    hasNewline,
    anchor,
    tag,
    newlineAfterProp,
    end,
    start: start ?? end
  };
}
var init_resolve_props = __esm({
  "node_modules/yaml/browser/dist/compose/resolve-props.js"() {
  }
});

// node_modules/yaml/browser/dist/compose/util-contains-newline.js
function containsNewline(key) {
  if (!key)
    return null;
  switch (key.type) {
    case "alias":
    case "scalar":
    case "double-quoted-scalar":
    case "single-quoted-scalar":
      if (key.source.includes("\n"))
        return true;
      if (key.end) {
        for (const st of key.end)
          if (st.type === "newline")
            return true;
      }
      return false;
    case "flow-collection":
      for (const it of key.items) {
        for (const st of it.start)
          if (st.type === "newline")
            return true;
        if (it.sep) {
          for (const st of it.sep)
            if (st.type === "newline")
              return true;
        }
        if (containsNewline(it.key) || containsNewline(it.value))
          return true;
      }
      return false;
    default:
      return true;
  }
}
var init_util_contains_newline = __esm({
  "node_modules/yaml/browser/dist/compose/util-contains-newline.js"() {
  }
});

// node_modules/yaml/browser/dist/compose/util-flow-indent-check.js
function flowIndentCheck(indent, fc, onError) {
  if (fc?.type === "flow-collection") {
    const end = fc.end[0];
    if (end.indent === indent && (end.source === "]" || end.source === "}") && containsNewline(fc)) {
      const msg = "Flow end indicator should be more indented than parent";
      onError(end, "BAD_INDENT", msg, true);
    }
  }
}
var init_util_flow_indent_check = __esm({
  "node_modules/yaml/browser/dist/compose/util-flow-indent-check.js"() {
    init_util_contains_newline();
  }
});

// node_modules/yaml/browser/dist/compose/util-map-includes.js
function mapIncludes(ctx, items, search) {
  const { uniqueKeys } = ctx.options;
  if (uniqueKeys === false)
    return false;
  const isEqual = typeof uniqueKeys === "function" ? uniqueKeys : (a, b) => a === b || isScalar(a) && isScalar(b) && a.value === b.value;
  return items.some((pair) => isEqual(pair.key, search));
}
var init_util_map_includes = __esm({
  "node_modules/yaml/browser/dist/compose/util-map-includes.js"() {
    init_identity();
  }
});

// node_modules/yaml/browser/dist/compose/resolve-block-map.js
function resolveBlockMap({ composeNode: composeNode2, composeEmptyNode: composeEmptyNode2 }, ctx, bm, onError, tag) {
  const NodeClass = tag?.nodeClass ?? YAMLMap;
  const map2 = new NodeClass(ctx.schema);
  if (ctx.atRoot)
    ctx.atRoot = false;
  let offset2 = bm.offset;
  let commentEnd = null;
  for (const collItem of bm.items) {
    const { start, key, sep: sep4, value } = collItem;
    const keyProps = resolveProps(start, {
      indicator: "explicit-key-ind",
      next: key ?? sep4?.[0],
      offset: offset2,
      onError,
      parentIndent: bm.indent,
      startOnNewline: true
    });
    const implicitKey = !keyProps.found;
    if (implicitKey) {
      if (key) {
        if (key.type === "block-seq")
          onError(offset2, "BLOCK_AS_IMPLICIT_KEY", "A block sequence may not be used as an implicit map key");
        else if ("indent" in key && key.indent !== bm.indent)
          onError(offset2, "BAD_INDENT", startColMsg);
      }
      if (!keyProps.anchor && !keyProps.tag && !sep4) {
        commentEnd = keyProps.end;
        if (keyProps.comment) {
          if (map2.comment)
            map2.comment += "\n" + keyProps.comment;
          else
            map2.comment = keyProps.comment;
        }
        continue;
      }
      if (keyProps.newlineAfterProp || containsNewline(key)) {
        onError(key ?? start[start.length - 1], "MULTILINE_IMPLICIT_KEY", "Implicit keys need to be on a single line");
      }
    } else if (keyProps.found?.indent !== bm.indent) {
      onError(offset2, "BAD_INDENT", startColMsg);
    }
    ctx.atKey = true;
    const keyStart = keyProps.end;
    const keyNode = key ? composeNode2(ctx, key, keyProps, onError) : composeEmptyNode2(ctx, keyStart, start, null, keyProps, onError);
    if (ctx.schema.compat)
      flowIndentCheck(bm.indent, key, onError);
    ctx.atKey = false;
    if (mapIncludes(ctx, map2.items, keyNode))
      onError(keyStart, "DUPLICATE_KEY", "Map keys must be unique");
    const valueProps = resolveProps(sep4 ?? [], {
      indicator: "map-value-ind",
      next: value,
      offset: keyNode.range[2],
      onError,
      parentIndent: bm.indent,
      startOnNewline: !key || key.type === "block-scalar"
    });
    offset2 = valueProps.end;
    if (valueProps.found) {
      if (implicitKey) {
        if (value?.type === "block-map" && !valueProps.hasNewline)
          onError(offset2, "BLOCK_AS_IMPLICIT_KEY", "Nested mappings are not allowed in compact mappings");
        if (ctx.options.strict && keyProps.start < valueProps.found.offset - 1024)
          onError(keyNode.range, "KEY_OVER_1024_CHARS", "The : indicator must be at most 1024 chars after the start of an implicit block mapping key");
      }
      const valueNode = value ? composeNode2(ctx, value, valueProps, onError) : composeEmptyNode2(ctx, offset2, sep4, null, valueProps, onError);
      if (ctx.schema.compat)
        flowIndentCheck(bm.indent, value, onError);
      offset2 = valueNode.range[2];
      const pair = new Pair(keyNode, valueNode);
      if (ctx.options.keepSourceTokens)
        pair.srcToken = collItem;
      map2.items.push(pair);
    } else {
      if (implicitKey)
        onError(keyNode.range, "MISSING_CHAR", "Implicit map keys need to be followed by map values");
      if (valueProps.comment) {
        if (keyNode.comment)
          keyNode.comment += "\n" + valueProps.comment;
        else
          keyNode.comment = valueProps.comment;
      }
      const pair = new Pair(keyNode);
      if (ctx.options.keepSourceTokens)
        pair.srcToken = collItem;
      map2.items.push(pair);
    }
  }
  if (commentEnd && commentEnd < offset2)
    onError(commentEnd, "IMPOSSIBLE", "Map comment with trailing content");
  map2.range = [bm.offset, offset2, commentEnd ?? offset2];
  return map2;
}
var startColMsg;
var init_resolve_block_map = __esm({
  "node_modules/yaml/browser/dist/compose/resolve-block-map.js"() {
    init_Pair();
    init_YAMLMap();
    init_resolve_props();
    init_util_contains_newline();
    init_util_flow_indent_check();
    init_util_map_includes();
    startColMsg = "All mapping items must start at the same column";
  }
});

// node_modules/yaml/browser/dist/compose/resolve-block-seq.js
function resolveBlockSeq({ composeNode: composeNode2, composeEmptyNode: composeEmptyNode2 }, ctx, bs, onError, tag) {
  const NodeClass = tag?.nodeClass ?? YAMLSeq;
  const seq2 = new NodeClass(ctx.schema);
  if (ctx.atRoot)
    ctx.atRoot = false;
  if (ctx.atKey)
    ctx.atKey = false;
  let offset2 = bs.offset;
  let commentEnd = null;
  for (const { start, value } of bs.items) {
    const props = resolveProps(start, {
      indicator: "seq-item-ind",
      next: value,
      offset: offset2,
      onError,
      parentIndent: bs.indent,
      startOnNewline: true
    });
    if (!props.found) {
      if (props.anchor || props.tag || value) {
        if (value?.type === "block-seq")
          onError(props.end, "BAD_INDENT", "All sequence items must start at the same column");
        else
          onError(offset2, "MISSING_CHAR", "Sequence item without - indicator");
      } else {
        commentEnd = props.end;
        if (props.comment)
          seq2.comment = props.comment;
        continue;
      }
    }
    const node = value ? composeNode2(ctx, value, props, onError) : composeEmptyNode2(ctx, props.end, start, null, props, onError);
    if (ctx.schema.compat)
      flowIndentCheck(bs.indent, value, onError);
    offset2 = node.range[2];
    seq2.items.push(node);
  }
  seq2.range = [bs.offset, offset2, commentEnd ?? offset2];
  return seq2;
}
var init_resolve_block_seq = __esm({
  "node_modules/yaml/browser/dist/compose/resolve-block-seq.js"() {
    init_YAMLSeq();
    init_resolve_props();
    init_util_flow_indent_check();
  }
});

// node_modules/yaml/browser/dist/compose/resolve-end.js
function resolveEnd(end, offset2, reqSpace, onError) {
  let comment = "";
  if (end) {
    let hasSpace = false;
    let sep4 = "";
    for (const token of end) {
      const { source, type } = token;
      switch (type) {
        case "space":
          hasSpace = true;
          break;
        case "comment": {
          if (reqSpace && !hasSpace)
            onError(token, "MISSING_CHAR", "Comments must be separated from other tokens by white space characters");
          const cb = source.substring(1) || " ";
          if (!comment)
            comment = cb;
          else
            comment += sep4 + cb;
          sep4 = "";
          break;
        }
        case "newline":
          if (comment)
            sep4 += source;
          hasSpace = true;
          break;
        default:
          onError(token, "UNEXPECTED_TOKEN", `Unexpected ${type} at node end`);
      }
      offset2 += source.length;
    }
  }
  return { comment, offset: offset2 };
}
var init_resolve_end = __esm({
  "node_modules/yaml/browser/dist/compose/resolve-end.js"() {
  }
});

// node_modules/yaml/browser/dist/compose/resolve-flow-collection.js
function resolveFlowCollection({ composeNode: composeNode2, composeEmptyNode: composeEmptyNode2 }, ctx, fc, onError, tag) {
  const isMap2 = fc.start.source === "{";
  const fcName = isMap2 ? "flow map" : "flow sequence";
  const NodeClass = tag?.nodeClass ?? (isMap2 ? YAMLMap : YAMLSeq);
  const coll = new NodeClass(ctx.schema);
  coll.flow = true;
  const atRoot = ctx.atRoot;
  if (atRoot)
    ctx.atRoot = false;
  if (ctx.atKey)
    ctx.atKey = false;
  let offset2 = fc.offset + fc.start.source.length;
  for (let i2 = 0; i2 < fc.items.length; ++i2) {
    const collItem = fc.items[i2];
    const { start, key, sep: sep4, value } = collItem;
    const props = resolveProps(start, {
      flow: fcName,
      indicator: "explicit-key-ind",
      next: key ?? sep4?.[0],
      offset: offset2,
      onError,
      parentIndent: fc.indent,
      startOnNewline: false
    });
    if (!props.found) {
      if (!props.anchor && !props.tag && !sep4 && !value) {
        if (i2 === 0 && props.comma)
          onError(props.comma, "UNEXPECTED_TOKEN", `Unexpected , in ${fcName}`);
        else if (i2 < fc.items.length - 1)
          onError(props.start, "UNEXPECTED_TOKEN", `Unexpected empty item in ${fcName}`);
        if (props.comment) {
          if (coll.comment)
            coll.comment += "\n" + props.comment;
          else
            coll.comment = props.comment;
        }
        offset2 = props.end;
        continue;
      }
      if (!isMap2 && ctx.options.strict && containsNewline(key))
        onError(
          key,
          // checked by containsNewline()
          "MULTILINE_IMPLICIT_KEY",
          "Implicit keys of flow sequence pairs need to be on a single line"
        );
    }
    if (i2 === 0) {
      if (props.comma)
        onError(props.comma, "UNEXPECTED_TOKEN", `Unexpected , in ${fcName}`);
    } else {
      if (!props.comma)
        onError(props.start, "MISSING_CHAR", `Missing , between ${fcName} items`);
      if (props.comment) {
        let prevItemComment = "";
        loop: for (const st of start) {
          switch (st.type) {
            case "comma":
            case "space":
              break;
            case "comment":
              prevItemComment = st.source.substring(1);
              break loop;
            default:
              break loop;
          }
        }
        if (prevItemComment) {
          let prev = coll.items[coll.items.length - 1];
          if (isPair(prev))
            prev = prev.value ?? prev.key;
          if (prev.comment)
            prev.comment += "\n" + prevItemComment;
          else
            prev.comment = prevItemComment;
          props.comment = props.comment.substring(prevItemComment.length + 1);
        }
      }
    }
    if (!isMap2 && !sep4 && !props.found) {
      const valueNode = value ? composeNode2(ctx, value, props, onError) : composeEmptyNode2(ctx, props.end, sep4, null, props, onError);
      coll.items.push(valueNode);
      offset2 = valueNode.range[2];
      if (isBlock(value))
        onError(valueNode.range, "BLOCK_IN_FLOW", blockMsg);
    } else {
      ctx.atKey = true;
      const keyStart = props.end;
      const keyNode = key ? composeNode2(ctx, key, props, onError) : composeEmptyNode2(ctx, keyStart, start, null, props, onError);
      if (isBlock(key))
        onError(keyNode.range, "BLOCK_IN_FLOW", blockMsg);
      ctx.atKey = false;
      const valueProps = resolveProps(sep4 ?? [], {
        flow: fcName,
        indicator: "map-value-ind",
        next: value,
        offset: keyNode.range[2],
        onError,
        parentIndent: fc.indent,
        startOnNewline: false
      });
      if (valueProps.found) {
        if (!isMap2 && !props.found && ctx.options.strict) {
          if (sep4)
            for (const st of sep4) {
              if (st === valueProps.found)
                break;
              if (st.type === "newline") {
                onError(st, "MULTILINE_IMPLICIT_KEY", "Implicit keys of flow sequence pairs need to be on a single line");
                break;
              }
            }
          if (props.start < valueProps.found.offset - 1024)
            onError(valueProps.found, "KEY_OVER_1024_CHARS", "The : indicator must be at most 1024 chars after the start of an implicit flow sequence key");
        }
      } else if (value) {
        if ("source" in value && value.source?.[0] === ":")
          onError(value, "MISSING_CHAR", `Missing space after : in ${fcName}`);
        else
          onError(valueProps.start, "MISSING_CHAR", `Missing , or : between ${fcName} items`);
      }
      const valueNode = value ? composeNode2(ctx, value, valueProps, onError) : valueProps.found ? composeEmptyNode2(ctx, valueProps.end, sep4, null, valueProps, onError) : null;
      if (valueNode) {
        if (isBlock(value))
          onError(valueNode.range, "BLOCK_IN_FLOW", blockMsg);
      } else if (valueProps.comment) {
        if (keyNode.comment)
          keyNode.comment += "\n" + valueProps.comment;
        else
          keyNode.comment = valueProps.comment;
      }
      const pair = new Pair(keyNode, valueNode);
      if (ctx.options.keepSourceTokens)
        pair.srcToken = collItem;
      if (isMap2) {
        const map2 = coll;
        if (mapIncludes(ctx, map2.items, keyNode))
          onError(keyStart, "DUPLICATE_KEY", "Map keys must be unique");
        map2.items.push(pair);
      } else {
        const map2 = new YAMLMap(ctx.schema);
        map2.flow = true;
        map2.items.push(pair);
        const endRange = (valueNode ?? keyNode).range;
        map2.range = [keyNode.range[0], endRange[1], endRange[2]];
        coll.items.push(map2);
      }
      offset2 = valueNode ? valueNode.range[2] : valueProps.end;
    }
  }
  const expectedEnd = isMap2 ? "}" : "]";
  const [ce, ...ee] = fc.end;
  let cePos = offset2;
  if (ce?.source === expectedEnd)
    cePos = ce.offset + ce.source.length;
  else {
    const name = fcName[0].toUpperCase() + fcName.substring(1);
    const msg = atRoot ? `${name} must end with a ${expectedEnd}` : `${name} in block collection must be sufficiently indented and end with a ${expectedEnd}`;
    onError(offset2, atRoot ? "MISSING_CHAR" : "BAD_INDENT", msg);
    if (ce && ce.source.length !== 1)
      ee.unshift(ce);
  }
  if (ee.length > 0) {
    const end = resolveEnd(ee, cePos, ctx.options.strict, onError);
    if (end.comment) {
      if (coll.comment)
        coll.comment += "\n" + end.comment;
      else
        coll.comment = end.comment;
    }
    coll.range = [fc.offset, cePos, end.offset];
  } else {
    coll.range = [fc.offset, cePos, cePos];
  }
  return coll;
}
var blockMsg, isBlock;
var init_resolve_flow_collection = __esm({
  "node_modules/yaml/browser/dist/compose/resolve-flow-collection.js"() {
    init_identity();
    init_Pair();
    init_YAMLMap();
    init_YAMLSeq();
    init_resolve_end();
    init_resolve_props();
    init_util_contains_newline();
    init_util_map_includes();
    blockMsg = "Block collections are not allowed within flow collections";
    isBlock = (token) => token && (token.type === "block-map" || token.type === "block-seq");
  }
});

// node_modules/yaml/browser/dist/compose/compose-collection.js
function resolveCollection(CN2, ctx, token, onError, tagName, tag) {
  const coll = token.type === "block-map" ? resolveBlockMap(CN2, ctx, token, onError, tag) : token.type === "block-seq" ? resolveBlockSeq(CN2, ctx, token, onError, tag) : resolveFlowCollection(CN2, ctx, token, onError, tag);
  const Coll = coll.constructor;
  if (tagName === "!" || tagName === Coll.tagName) {
    coll.tag = Coll.tagName;
    return coll;
  }
  if (tagName)
    coll.tag = tagName;
  return coll;
}
function composeCollection(CN2, ctx, token, props, onError) {
  const tagToken = props.tag;
  const tagName = !tagToken ? null : ctx.directives.tagName(tagToken.source, (msg) => onError(tagToken, "TAG_RESOLVE_FAILED", msg));
  if (token.type === "block-seq") {
    const { anchor, newlineAfterProp: nl } = props;
    const lastProp = anchor && tagToken ? anchor.offset > tagToken.offset ? anchor : tagToken : anchor ?? tagToken;
    if (lastProp && (!nl || nl.offset < lastProp.offset)) {
      const message = "Missing newline after block sequence props";
      onError(lastProp, "MISSING_CHAR", message);
    }
  }
  const expType = token.type === "block-map" ? "map" : token.type === "block-seq" ? "seq" : token.start.source === "{" ? "map" : "seq";
  if (!tagToken || !tagName || tagName === "!" || tagName === YAMLMap.tagName && expType === "map" || tagName === YAMLSeq.tagName && expType === "seq") {
    return resolveCollection(CN2, ctx, token, onError, tagName);
  }
  let tag = ctx.schema.tags.find((t) => t.tag === tagName && t.collection === expType);
  if (!tag) {
    const kt = ctx.schema.knownTags[tagName];
    if (kt?.collection === expType) {
      ctx.schema.tags.push(Object.assign({}, kt, { default: false }));
      tag = kt;
    } else {
      if (kt) {
        onError(tagToken, "BAD_COLLECTION_TYPE", `${kt.tag} used for ${expType} collection, but expects ${kt.collection ?? "scalar"}`, true);
      } else {
        onError(tagToken, "TAG_RESOLVE_FAILED", `Unresolved tag: ${tagName}`, true);
      }
      return resolveCollection(CN2, ctx, token, onError, tagName);
    }
  }
  const coll = resolveCollection(CN2, ctx, token, onError, tagName, tag);
  const res = tag.resolve?.(coll, (msg) => onError(tagToken, "TAG_RESOLVE_FAILED", msg), ctx.options) ?? coll;
  const node = isNode(res) ? res : new Scalar(res);
  node.range = coll.range;
  node.tag = tagName;
  if (tag?.format)
    node.format = tag.format;
  return node;
}
var init_compose_collection = __esm({
  "node_modules/yaml/browser/dist/compose/compose-collection.js"() {
    init_identity();
    init_Scalar();
    init_YAMLMap();
    init_YAMLSeq();
    init_resolve_block_map();
    init_resolve_block_seq();
    init_resolve_flow_collection();
  }
});

// node_modules/yaml/browser/dist/compose/resolve-block-scalar.js
function resolveBlockScalar(ctx, scalar, onError) {
  const start = scalar.offset;
  const header = parseBlockScalarHeader(scalar, ctx.options.strict, onError);
  if (!header)
    return { value: "", type: null, comment: "", range: [start, start, start] };
  const type = header.mode === ">" ? Scalar.BLOCK_FOLDED : Scalar.BLOCK_LITERAL;
  const lines = scalar.source ? splitLines(scalar.source) : [];
  let chompStart = lines.length;
  for (let i2 = lines.length - 1; i2 >= 0; --i2) {
    const content = lines[i2][1];
    if (content === "" || content === "\r")
      chompStart = i2;
    else
      break;
  }
  if (chompStart === 0) {
    const value2 = header.chomp === "+" && lines.length > 0 ? "\n".repeat(Math.max(1, lines.length - 1)) : "";
    let end2 = start + header.length;
    if (scalar.source)
      end2 += scalar.source.length;
    return { value: value2, type, comment: header.comment, range: [start, end2, end2] };
  }
  let trimIndent = scalar.indent + header.indent;
  let offset2 = scalar.offset + header.length;
  let contentStart = 0;
  for (let i2 = 0; i2 < chompStart; ++i2) {
    const [indent, content] = lines[i2];
    if (content === "" || content === "\r") {
      if (header.indent === 0 && indent.length > trimIndent)
        trimIndent = indent.length;
    } else {
      if (indent.length < trimIndent) {
        const message = "Block scalars with more-indented leading empty lines must use an explicit indentation indicator";
        onError(offset2 + indent.length, "MISSING_CHAR", message);
      }
      if (header.indent === 0)
        trimIndent = indent.length;
      contentStart = i2;
      if (trimIndent === 0 && !ctx.atRoot) {
        const message = "Block scalar values in collections must be indented";
        onError(offset2, "BAD_INDENT", message);
      }
      break;
    }
    offset2 += indent.length + content.length + 1;
  }
  for (let i2 = lines.length - 1; i2 >= chompStart; --i2) {
    if (lines[i2][0].length > trimIndent)
      chompStart = i2 + 1;
  }
  let value = "";
  let sep4 = "";
  let prevMoreIndented = false;
  for (let i2 = 0; i2 < contentStart; ++i2)
    value += lines[i2][0].slice(trimIndent) + "\n";
  for (let i2 = contentStart; i2 < chompStart; ++i2) {
    let [indent, content] = lines[i2];
    offset2 += indent.length + content.length + 1;
    const crlf = content[content.length - 1] === "\r";
    if (crlf)
      content = content.slice(0, -1);
    if (content && indent.length < trimIndent) {
      const src = header.indent ? "explicit indentation indicator" : "first line";
      const message = `Block scalar lines must not be less indented than their ${src}`;
      onError(offset2 - content.length - (crlf ? 2 : 1), "BAD_INDENT", message);
      indent = "";
    }
    if (type === Scalar.BLOCK_LITERAL) {
      value += sep4 + indent.slice(trimIndent) + content;
      sep4 = "\n";
    } else if (indent.length > trimIndent || content[0] === "	") {
      if (sep4 === " ")
        sep4 = "\n";
      else if (!prevMoreIndented && sep4 === "\n")
        sep4 = "\n\n";
      value += sep4 + indent.slice(trimIndent) + content;
      sep4 = "\n";
      prevMoreIndented = true;
    } else if (content === "") {
      if (sep4 === "\n")
        value += "\n";
      else
        sep4 = "\n";
    } else {
      value += sep4 + content;
      sep4 = " ";
      prevMoreIndented = false;
    }
  }
  switch (header.chomp) {
    case "-":
      break;
    case "+":
      for (let i2 = chompStart; i2 < lines.length; ++i2)
        value += "\n" + lines[i2][0].slice(trimIndent);
      if (value[value.length - 1] !== "\n")
        value += "\n";
      break;
    default:
      value += "\n";
  }
  const end = start + header.length + scalar.source.length;
  return { value, type, comment: header.comment, range: [start, end, end] };
}
function parseBlockScalarHeader({ offset: offset2, props }, strict, onError) {
  if (props[0].type !== "block-scalar-header") {
    onError(props[0], "IMPOSSIBLE", "Block scalar header not found");
    return null;
  }
  const { source } = props[0];
  const mode = source[0];
  let indent = 0;
  let chomp = "";
  let error = -1;
  for (let i2 = 1; i2 < source.length; ++i2) {
    const ch = source[i2];
    if (!chomp && (ch === "-" || ch === "+"))
      chomp = ch;
    else {
      const n = Number(ch);
      if (!indent && n)
        indent = n;
      else if (error === -1)
        error = offset2 + i2;
    }
  }
  if (error !== -1)
    onError(error, "UNEXPECTED_TOKEN", `Block scalar header includes extra characters: ${source}`);
  let hasSpace = false;
  let comment = "";
  let length = source.length;
  for (let i2 = 1; i2 < props.length; ++i2) {
    const token = props[i2];
    switch (token.type) {
      case "space":
        hasSpace = true;
      // fallthrough
      case "newline":
        length += token.source.length;
        break;
      case "comment":
        if (strict && !hasSpace) {
          const message = "Comments must be separated from other tokens by white space characters";
          onError(token, "MISSING_CHAR", message);
        }
        length += token.source.length;
        comment = token.source.substring(1);
        break;
      case "error":
        onError(token, "UNEXPECTED_TOKEN", token.message);
        length += token.source.length;
        break;
      /* istanbul ignore next should not happen */
      default: {
        const message = `Unexpected token in block scalar header: ${token.type}`;
        onError(token, "UNEXPECTED_TOKEN", message);
        const ts = token.source;
        if (ts && typeof ts === "string")
          length += ts.length;
      }
    }
  }
  return { mode, indent, chomp, comment, length };
}
function splitLines(source) {
  const split = source.split(/\n( *)/);
  const first2 = split[0];
  const m = first2.match(/^( *)/);
  const line0 = m?.[1] ? [m[1], first2.slice(m[1].length)] : ["", first2];
  const lines = [line0];
  for (let i2 = 1; i2 < split.length; i2 += 2)
    lines.push([split[i2], split[i2 + 1]]);
  return lines;
}
var init_resolve_block_scalar = __esm({
  "node_modules/yaml/browser/dist/compose/resolve-block-scalar.js"() {
    init_Scalar();
  }
});

// node_modules/yaml/browser/dist/compose/resolve-flow-scalar.js
function resolveFlowScalar(scalar, strict, onError) {
  const { offset: offset2, type, source, end } = scalar;
  let _type;
  let value;
  const _onError = (rel, code, msg) => onError(offset2 + rel, code, msg);
  switch (type) {
    case "scalar":
      _type = Scalar.PLAIN;
      value = plainValue(source, _onError);
      break;
    case "single-quoted-scalar":
      _type = Scalar.QUOTE_SINGLE;
      value = singleQuotedValue(source, _onError);
      break;
    case "double-quoted-scalar":
      _type = Scalar.QUOTE_DOUBLE;
      value = doubleQuotedValue(source, _onError);
      break;
    /* istanbul ignore next should not happen */
    default:
      onError(scalar, "UNEXPECTED_TOKEN", `Expected a flow scalar value, but found: ${type}`);
      return {
        value: "",
        type: null,
        comment: "",
        range: [offset2, offset2 + source.length, offset2 + source.length]
      };
  }
  const valueEnd = offset2 + source.length;
  const re = resolveEnd(end, valueEnd, strict, onError);
  return {
    value,
    type: _type,
    comment: re.comment,
    range: [offset2, valueEnd, re.offset]
  };
}
function plainValue(source, onError) {
  let badChar = "";
  switch (source[0]) {
    /* istanbul ignore next should not happen */
    case "	":
      badChar = "a tab character";
      break;
    case ",":
      badChar = "flow indicator character ,";
      break;
    case "%":
      badChar = "directive indicator character %";
      break;
    case "|":
    case ">": {
      badChar = `block scalar indicator ${source[0]}`;
      break;
    }
    case "@":
    case "`": {
      badChar = `reserved character ${source[0]}`;
      break;
    }
  }
  if (badChar)
    onError(0, "BAD_SCALAR_START", `Plain value cannot start with ${badChar}`);
  return unfoldLines(source);
}
function singleQuotedValue(source, onError) {
  if (source[source.length - 1] !== "'" || source.length === 1)
    onError(source.length, "MISSING_CHAR", "Missing closing 'quote");
  return unfoldLines(source.slice(1, -1)).replace(/''/g, "'");
}
function unfoldLines(source) {
  const line = /(.*?)\r?\n/sy;
  let match = line.exec(source);
  if (!match)
    return source;
  let trimEnd, trimBoth;
  try {
    trimEnd = new RegExp("(?<![ 	])[ 	]+$");
    trimBoth = new RegExp("^[ 	]+|(?<![ 	])[ 	]+$", "g");
  } catch {
    trimEnd = /[ \t]+$/;
    trimBoth = /^[ \t]+|[ \t]+$/g;
  }
  let res = match[1].replace(trimEnd, "");
  let sep4 = " ";
  let pos = line.lastIndex;
  while (match = line.exec(source)) {
    const lm = match[1].replace(trimBoth, "");
    if (lm === "") {
      if (sep4 === "\n")
        res += sep4;
      else
        sep4 = "\n";
    } else {
      res += sep4 + lm;
      sep4 = " ";
    }
    pos = line.lastIndex;
  }
  const last = /[ \t]*(.*)/sy;
  last.lastIndex = pos;
  match = last.exec(source);
  return res + sep4 + (match?.[1] ?? "");
}
function doubleQuotedValue(source, onError) {
  let res = "";
  for (let i2 = 1; i2 < source.length - 1; ++i2) {
    const ch = source[i2];
    if (ch === "\r" && source[i2 + 1] === "\n")
      continue;
    if (ch === "\n") {
      const { fold, offset: offset2 } = foldNewline(source, i2);
      res += fold;
      i2 = offset2;
    } else if (ch === "\\") {
      let next = source[++i2];
      const cc = escapeCodes[next];
      if (cc)
        res += cc;
      else if (next === "\n") {
        next = source[i2 + 1];
        while (next === " " || next === "	")
          next = source[++i2 + 1];
      } else if (next === "\r" && source[i2 + 1] === "\n") {
        next = source[++i2 + 1];
        while (next === " " || next === "	")
          next = source[++i2 + 1];
      } else if (next === "x" || next === "u" || next === "U") {
        const length = next === "x" ? 2 : next === "u" ? 4 : 8;
        res += parseCharCode(source, i2 + 1, length, onError);
        i2 += length;
      } else {
        const raw = source.substr(i2 - 1, 2);
        onError(i2 - 1, "BAD_DQ_ESCAPE", `Invalid escape sequence ${raw}`);
        res += raw;
      }
    } else if (ch === " " || ch === "	") {
      const wsStart = i2;
      let next = source[i2 + 1];
      while (next === " " || next === "	")
        next = source[++i2 + 1];
      if (next !== "\n" && !(next === "\r" && source[i2 + 2] === "\n"))
        res += i2 > wsStart ? source.slice(wsStart, i2 + 1) : ch;
    } else {
      res += ch;
    }
  }
  if (source[source.length - 1] !== '"' || source.length === 1)
    onError(source.length, "MISSING_CHAR", 'Missing closing "quote');
  return res;
}
function foldNewline(source, offset2) {
  let fold = "";
  let ch = source[offset2 + 1];
  while (ch === " " || ch === "	" || ch === "\n" || ch === "\r") {
    if (ch === "\r" && source[offset2 + 2] !== "\n")
      break;
    if (ch === "\n")
      fold += "\n";
    offset2 += 1;
    ch = source[offset2 + 1];
  }
  if (!fold)
    fold = " ";
  return { fold, offset: offset2 };
}
function parseCharCode(source, offset2, length, onError) {
  const cc = source.substr(offset2, length);
  const ok = cc.length === length && /^[0-9a-fA-F]+$/.test(cc);
  const code = ok ? parseInt(cc, 16) : NaN;
  try {
    return String.fromCodePoint(code);
  } catch {
    const raw = source.substr(offset2 - 2, length + 2);
    onError(offset2 - 2, "BAD_DQ_ESCAPE", `Invalid escape sequence ${raw}`);
    return raw;
  }
}
var escapeCodes;
var init_resolve_flow_scalar = __esm({
  "node_modules/yaml/browser/dist/compose/resolve-flow-scalar.js"() {
    init_Scalar();
    init_resolve_end();
    escapeCodes = {
      "0": "\0",
      // null character
      a: "\x07",
      // bell character
      b: "\b",
      // backspace
      e: "\x1B",
      // escape character
      f: "\f",
      // form feed
      n: "\n",
      // line feed
      r: "\r",
      // carriage return
      t: "	",
      // horizontal tab
      v: "\v",
      // vertical tab
      N: "",
      // Unicode next line
      _: " ",
      // Unicode non-breaking space
      L: "\u2028",
      // Unicode line separator
      P: "\u2029",
      // Unicode paragraph separator
      " ": " ",
      '"': '"',
      "/": "/",
      "\\": "\\",
      "	": "	"
    };
  }
});

// node_modules/yaml/browser/dist/compose/compose-scalar.js
function composeScalar(ctx, token, tagToken, onError) {
  const { value, type, comment, range } = token.type === "block-scalar" ? resolveBlockScalar(ctx, token, onError) : resolveFlowScalar(token, ctx.options.strict, onError);
  const tagName = tagToken ? ctx.directives.tagName(tagToken.source, (msg) => onError(tagToken, "TAG_RESOLVE_FAILED", msg)) : null;
  let tag;
  if (ctx.options.stringKeys && ctx.atKey) {
    tag = ctx.schema[SCALAR];
  } else if (tagName)
    tag = findScalarTagByName(ctx.schema, value, tagName, tagToken, onError);
  else if (token.type === "scalar")
    tag = findScalarTagByTest(ctx, value, token, onError);
  else
    tag = ctx.schema[SCALAR];
  let scalar;
  try {
    const res = tag.resolve(value, (msg) => onError(tagToken ?? token, "TAG_RESOLVE_FAILED", msg), ctx.options);
    scalar = isScalar(res) ? res : new Scalar(res);
  } catch (error) {
    const msg = error instanceof Error ? error.message : String(error);
    onError(tagToken ?? token, "TAG_RESOLVE_FAILED", msg);
    scalar = new Scalar(value);
  }
  scalar.range = range;
  scalar.source = value;
  if (type)
    scalar.type = type;
  if (tagName)
    scalar.tag = tagName;
  if (tag.format)
    scalar.format = tag.format;
  if (comment)
    scalar.comment = comment;
  return scalar;
}
function findScalarTagByName(schema4, value, tagName, tagToken, onError) {
  if (tagName === "!")
    return schema4[SCALAR];
  const matchWithTest = [];
  for (const tag of schema4.tags) {
    if (!tag.collection && tag.tag === tagName) {
      if (tag.default && tag.test)
        matchWithTest.push(tag);
      else
        return tag;
    }
  }
  for (const tag of matchWithTest)
    if (tag.test?.test(value))
      return tag;
  const kt = schema4.knownTags[tagName];
  if (kt && !kt.collection) {
    schema4.tags.push(Object.assign({}, kt, { default: false, test: void 0 }));
    return kt;
  }
  onError(tagToken, "TAG_RESOLVE_FAILED", `Unresolved tag: ${tagName}`, tagName !== "tag:yaml.org,2002:str");
  return schema4[SCALAR];
}
function findScalarTagByTest({ atKey, directives, schema: schema4 }, value, token, onError) {
  const tag = schema4.tags.find((tag2) => (tag2.default === true || atKey && tag2.default === "key") && tag2.test?.test(value)) || schema4[SCALAR];
  if (schema4.compat) {
    const compat = schema4.compat.find((tag2) => tag2.default && tag2.test?.test(value)) ?? schema4[SCALAR];
    if (tag.tag !== compat.tag) {
      const ts = directives.tagString(tag.tag);
      const cs = directives.tagString(compat.tag);
      const msg = `Value may be parsed as either ${ts} or ${cs}`;
      onError(token, "TAG_RESOLVE_FAILED", msg, true);
    }
  }
  return tag;
}
var init_compose_scalar = __esm({
  "node_modules/yaml/browser/dist/compose/compose-scalar.js"() {
    init_identity();
    init_Scalar();
    init_resolve_block_scalar();
    init_resolve_flow_scalar();
  }
});

// node_modules/yaml/browser/dist/compose/util-empty-scalar-position.js
function emptyScalarPosition(offset2, before, pos) {
  if (before) {
    pos ?? (pos = before.length);
    for (let i2 = pos - 1; i2 >= 0; --i2) {
      let st = before[i2];
      switch (st.type) {
        case "space":
        case "comment":
        case "newline":
          offset2 -= st.source.length;
          continue;
      }
      st = before[++i2];
      while (st?.type === "space") {
        offset2 += st.source.length;
        st = before[++i2];
      }
      break;
    }
  }
  return offset2;
}
var init_util_empty_scalar_position = __esm({
  "node_modules/yaml/browser/dist/compose/util-empty-scalar-position.js"() {
  }
});

// node_modules/yaml/browser/dist/compose/compose-node.js
function composeNode(ctx, token, props, onError) {
  const atKey = ctx.atKey;
  const { spaceBefore, comment, anchor, tag } = props;
  let node;
  let isSrcToken = true;
  switch (token.type) {
    case "alias":
      node = composeAlias(ctx, token, onError);
      if (anchor || tag)
        onError(token, "ALIAS_PROPS", "An alias node must not specify any properties");
      break;
    case "scalar":
    case "single-quoted-scalar":
    case "double-quoted-scalar":
    case "block-scalar":
      node = composeScalar(ctx, token, tag, onError);
      if (anchor)
        node.anchor = anchor.source.substring(1);
      break;
    case "block-map":
    case "block-seq":
    case "flow-collection":
      try {
        node = composeCollection(CN, ctx, token, props, onError);
        if (anchor)
          node.anchor = anchor.source.substring(1);
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        onError(token, "RESOURCE_EXHAUSTION", message);
      }
      break;
    default: {
      const message = token.type === "error" ? token.message : `Unsupported token (type: ${token.type})`;
      onError(token, "UNEXPECTED_TOKEN", message);
      isSrcToken = false;
    }
  }
  node ?? (node = composeEmptyNode(ctx, token.offset, void 0, null, props, onError));
  if (anchor && node.anchor === "")
    onError(anchor, "BAD_ALIAS", "Anchor cannot be an empty string");
  if (atKey && ctx.options.stringKeys && (!isScalar(node) || typeof node.value !== "string" || node.tag && node.tag !== "tag:yaml.org,2002:str")) {
    const msg = "With stringKeys, all keys must be strings";
    onError(tag ?? token, "NON_STRING_KEY", msg);
  }
  if (spaceBefore)
    node.spaceBefore = true;
  if (comment) {
    if (token.type === "scalar" && token.source === "")
      node.comment = comment;
    else
      node.commentBefore = comment;
  }
  if (ctx.options.keepSourceTokens && isSrcToken)
    node.srcToken = token;
  return node;
}
function composeEmptyNode(ctx, offset2, before, pos, { spaceBefore, comment, anchor, tag, end }, onError) {
  const token = {
    type: "scalar",
    offset: emptyScalarPosition(offset2, before, pos),
    indent: -1,
    source: ""
  };
  const node = composeScalar(ctx, token, tag, onError);
  if (anchor) {
    node.anchor = anchor.source.substring(1);
    if (node.anchor === "")
      onError(anchor, "BAD_ALIAS", "Anchor cannot be an empty string");
  }
  if (spaceBefore)
    node.spaceBefore = true;
  if (comment) {
    node.comment = comment;
    node.range[2] = end;
  }
  return node;
}
function composeAlias({ options }, { offset: offset2, source, end }, onError) {
  const alias = new Alias(source.substring(1));
  if (alias.source === "")
    onError(offset2, "BAD_ALIAS", "Alias cannot be an empty string");
  if (alias.source.endsWith(":"))
    onError(offset2 + source.length - 1, "BAD_ALIAS", "Alias ending in : is ambiguous", true);
  const valueEnd = offset2 + source.length;
  const re = resolveEnd(end, valueEnd, options.strict, onError);
  alias.range = [offset2, valueEnd, re.offset];
  if (re.comment)
    alias.comment = re.comment;
  return alias;
}
var CN;
var init_compose_node = __esm({
  "node_modules/yaml/browser/dist/compose/compose-node.js"() {
    init_Alias();
    init_identity();
    init_compose_collection();
    init_compose_scalar();
    init_resolve_end();
    init_util_empty_scalar_position();
    CN = { composeNode, composeEmptyNode };
  }
});

// node_modules/yaml/browser/dist/compose/compose-doc.js
function composeDoc(options, directives, { offset: offset2, start, value, end }, onError) {
  const opts = Object.assign({ _directives: directives }, options);
  const doc = new Document(void 0, opts);
  const ctx = {
    atKey: false,
    atRoot: true,
    directives: doc.directives,
    options: doc.options,
    schema: doc.schema
  };
  const props = resolveProps(start, {
    indicator: "doc-start",
    next: value ?? end?.[0],
    offset: offset2,
    onError,
    parentIndent: 0,
    startOnNewline: true
  });
  if (props.found) {
    doc.directives.docStart = true;
    if (value && (value.type === "block-map" || value.type === "block-seq") && !props.hasNewline)
      onError(props.end, "MISSING_CHAR", "Block collection cannot start on same line with directives-end marker");
  }
  doc.contents = value ? composeNode(ctx, value, props, onError) : composeEmptyNode(ctx, props.end, start, null, props, onError);
  const contentEnd = doc.contents.range[2];
  const re = resolveEnd(end, contentEnd, false, onError);
  if (re.comment)
    doc.comment = re.comment;
  doc.range = [offset2, contentEnd, re.offset];
  return doc;
}
var init_compose_doc = __esm({
  "node_modules/yaml/browser/dist/compose/compose-doc.js"() {
    init_Document();
    init_compose_node();
    init_resolve_end();
    init_resolve_props();
  }
});

// node_modules/yaml/browser/dist/compose/composer.js
function getErrorPos(src) {
  if (typeof src === "number")
    return [src, src + 1];
  if (Array.isArray(src))
    return src.length === 2 ? src : [src[0], src[1]];
  const { offset: offset2, source } = src;
  return [offset2, offset2 + (typeof source === "string" ? source.length : 1)];
}
function parsePrelude(prelude) {
  let comment = "";
  let atComment = false;
  let afterEmptyLine = false;
  for (let i2 = 0; i2 < prelude.length; ++i2) {
    const source = prelude[i2];
    switch (source[0]) {
      case "#":
        comment += (comment === "" ? "" : afterEmptyLine ? "\n\n" : "\n") + (source.substring(1) || " ");
        atComment = true;
        afterEmptyLine = false;
        break;
      case "%":
        if (prelude[i2 + 1]?.[0] !== "#")
          i2 += 1;
        atComment = false;
        break;
      default:
        if (!atComment)
          afterEmptyLine = true;
        atComment = false;
    }
  }
  return { comment, afterEmptyLine };
}
var Composer;
var init_composer = __esm({
  "node_modules/yaml/browser/dist/compose/composer.js"() {
    init_directives();
    init_Document();
    init_errors();
    init_identity();
    init_compose_doc();
    init_resolve_end();
    Composer = class {
      constructor(options = {}) {
        this.doc = null;
        this.atDirectives = false;
        this.prelude = [];
        this.errors = [];
        this.warnings = [];
        this.onError = (source, code, message, warning) => {
          const pos = getErrorPos(source);
          if (warning)
            this.warnings.push(new YAMLWarning(pos, code, message));
          else
            this.errors.push(new YAMLParseError(pos, code, message));
        };
        this.directives = new Directives({ version: options.version || "1.2" });
        this.options = options;
      }
      decorate(doc, afterDoc) {
        const { comment, afterEmptyLine } = parsePrelude(this.prelude);
        if (comment) {
          const dc = doc.contents;
          if (afterDoc) {
            doc.comment = doc.comment ? `${doc.comment}
${comment}` : comment;
          } else if (afterEmptyLine || doc.directives.docStart || !dc) {
            doc.commentBefore = comment;
          } else if (isCollection(dc) && !dc.flow && dc.items.length > 0) {
            let it = dc.items[0];
            if (isPair(it))
              it = it.key;
            const cb = it.commentBefore;
            it.commentBefore = cb ? `${comment}
${cb}` : comment;
          } else {
            const cb = dc.commentBefore;
            dc.commentBefore = cb ? `${comment}
${cb}` : comment;
          }
        }
        if (afterDoc) {
          for (let i2 = 0; i2 < this.errors.length; ++i2)
            doc.errors.push(this.errors[i2]);
          for (let i2 = 0; i2 < this.warnings.length; ++i2)
            doc.warnings.push(this.warnings[i2]);
        } else {
          doc.errors = this.errors;
          doc.warnings = this.warnings;
        }
        this.prelude = [];
        this.errors = [];
        this.warnings = [];
      }
      /**
       * Current stream status information.
       *
       * Mostly useful at the end of input for an empty stream.
       */
      streamInfo() {
        return {
          comment: parsePrelude(this.prelude).comment,
          directives: this.directives,
          errors: this.errors,
          warnings: this.warnings
        };
      }
      /**
       * Compose tokens into documents.
       *
       * @param forceDoc - If the stream contains no document, still emit a final document including any comments and directives that would be applied to a subsequent document.
       * @param endOffset - Should be set if `forceDoc` is also set, to set the document range end and to indicate errors correctly.
       */
      *compose(tokens, forceDoc = false, endOffset = -1) {
        for (const token of tokens)
          yield* this.next(token);
        yield* this.end(forceDoc, endOffset);
      }
      /** Advance the composer by one CST token. */
      *next(token) {
        switch (token.type) {
          case "directive":
            this.directives.add(token.source, (offset2, message, warning) => {
              const pos = getErrorPos(token);
              pos[0] += offset2;
              this.onError(pos, "BAD_DIRECTIVE", message, warning);
            });
            this.prelude.push(token.source);
            this.atDirectives = true;
            break;
          case "document": {
            const doc = composeDoc(this.options, this.directives, token, this.onError);
            if (this.atDirectives && !doc.directives.docStart)
              this.onError(token, "MISSING_CHAR", "Missing directives-end/doc-start indicator line");
            this.decorate(doc, false);
            if (this.doc)
              yield this.doc;
            this.doc = doc;
            this.atDirectives = false;
            break;
          }
          case "byte-order-mark":
          case "space":
            break;
          case "comment":
          case "newline":
            this.prelude.push(token.source);
            break;
          case "error": {
            const msg = token.source ? `${token.message}: ${JSON.stringify(token.source)}` : token.message;
            const error = new YAMLParseError(getErrorPos(token), "UNEXPECTED_TOKEN", msg);
            if (this.atDirectives || !this.doc)
              this.errors.push(error);
            else
              this.doc.errors.push(error);
            break;
          }
          case "doc-end": {
            if (!this.doc) {
              const msg = "Unexpected doc-end without preceding document";
              this.errors.push(new YAMLParseError(getErrorPos(token), "UNEXPECTED_TOKEN", msg));
              break;
            }
            this.doc.directives.docEnd = true;
            const end = resolveEnd(token.end, token.offset + token.source.length, this.doc.options.strict, this.onError);
            this.decorate(this.doc, true);
            if (end.comment) {
              const dc = this.doc.comment;
              this.doc.comment = dc ? `${dc}
${end.comment}` : end.comment;
            }
            this.doc.range[2] = end.offset;
            break;
          }
          default:
            this.errors.push(new YAMLParseError(getErrorPos(token), "UNEXPECTED_TOKEN", `Unsupported token ${token.type}`));
        }
      }
      /**
       * Call at end of input to yield any remaining document.
       *
       * @param forceDoc - If the stream contains no document, still emit a final document including any comments and directives that would be applied to a subsequent document.
       * @param endOffset - Should be set if `forceDoc` is also set, to set the document range end and to indicate errors correctly.
       */
      *end(forceDoc = false, endOffset = -1) {
        if (this.doc) {
          this.decorate(this.doc, true);
          yield this.doc;
          this.doc = null;
        } else if (forceDoc) {
          const opts = Object.assign({ _directives: this.directives }, this.options);
          const doc = new Document(void 0, opts);
          if (this.atDirectives)
            this.onError(endOffset, "MISSING_CHAR", "Missing directives-end indicator line");
          doc.range = [0, endOffset, endOffset];
          this.decorate(doc, false);
          yield doc;
        }
      }
    };
  }
});

// node_modules/yaml/browser/dist/parse/cst-scalar.js
var init_cst_scalar = __esm({
  "node_modules/yaml/browser/dist/parse/cst-scalar.js"() {
    init_resolve_block_scalar();
    init_resolve_flow_scalar();
    init_errors();
    init_stringifyString();
  }
});

// node_modules/yaml/browser/dist/parse/cst-stringify.js
var init_cst_stringify = __esm({
  "node_modules/yaml/browser/dist/parse/cst-stringify.js"() {
  }
});

// node_modules/yaml/browser/dist/parse/cst-visit.js
function visit2(cst, visitor) {
  if ("type" in cst && cst.type === "document")
    cst = { start: cst.start, value: cst.value };
  _visit(Object.freeze([]), cst, visitor);
}
function _visit(path2, item, visitor) {
  let ctrl = visitor(item, path2);
  if (typeof ctrl === "symbol")
    return ctrl;
  for (const field of ["key", "value"]) {
    const token = item[field];
    if (token && "items" in token) {
      for (let i2 = 0; i2 < token.items.length; ++i2) {
        const ci = _visit(Object.freeze(path2.concat([[field, i2]])), token.items[i2], visitor);
        if (typeof ci === "number")
          i2 = ci - 1;
        else if (ci === BREAK2)
          return BREAK2;
        else if (ci === REMOVE2) {
          token.items.splice(i2, 1);
          i2 -= 1;
        }
      }
      if (typeof ctrl === "function" && field === "key")
        ctrl = ctrl(item, path2);
    }
  }
  return typeof ctrl === "function" ? ctrl(item, path2) : ctrl;
}
var BREAK2, SKIP2, REMOVE2;
var init_cst_visit = __esm({
  "node_modules/yaml/browser/dist/parse/cst-visit.js"() {
    BREAK2 = /* @__PURE__ */ Symbol("break visit");
    SKIP2 = /* @__PURE__ */ Symbol("skip children");
    REMOVE2 = /* @__PURE__ */ Symbol("remove item");
    visit2.BREAK = BREAK2;
    visit2.SKIP = SKIP2;
    visit2.REMOVE = REMOVE2;
    visit2.itemAtPath = (cst, path2) => {
      let item = cst;
      for (const [field, index] of path2) {
        const tok = item?.[field];
        if (tok && "items" in tok) {
          item = tok.items[index];
        } else
          return void 0;
      }
      return item;
    };
    visit2.parentCollection = (cst, path2) => {
      const parent = visit2.itemAtPath(cst, path2.slice(0, -1));
      const field = path2[path2.length - 1][0];
      const coll = parent?.[field];
      if (coll && "items" in coll)
        return coll;
      throw new Error("Parent collection not found");
    };
  }
});

// node_modules/yaml/browser/dist/parse/cst.js
function tokenType(source) {
  switch (source) {
    case BOM:
      return "byte-order-mark";
    case DOCUMENT:
      return "doc-mode";
    case FLOW_END:
      return "flow-error-end";
    case SCALAR2:
      return "scalar";
    case "---":
      return "doc-start";
    case "...":
      return "doc-end";
    case "":
    case "\n":
    case "\r\n":
      return "newline";
    case "-":
      return "seq-item-ind";
    case "?":
      return "explicit-key-ind";
    case ":":
      return "map-value-ind";
    case "{":
      return "flow-map-start";
    case "}":
      return "flow-map-end";
    case "[":
      return "flow-seq-start";
    case "]":
      return "flow-seq-end";
    case ",":
      return "comma";
  }
  switch (source[0]) {
    case " ":
    case "	":
      return "space";
    case "#":
      return "comment";
    case "%":
      return "directive-line";
    case "*":
      return "alias";
    case "&":
      return "anchor";
    case "!":
      return "tag";
    case "'":
      return "single-quoted-scalar";
    case '"':
      return "double-quoted-scalar";
    case "|":
    case ">":
      return "block-scalar-header";
  }
  return null;
}
var BOM, DOCUMENT, FLOW_END, SCALAR2;
var init_cst = __esm({
  "node_modules/yaml/browser/dist/parse/cst.js"() {
    init_cst_scalar();
    init_cst_stringify();
    init_cst_visit();
    BOM = "\uFEFF";
    DOCUMENT = "";
    FLOW_END = "";
    SCALAR2 = "";
  }
});

// node_modules/yaml/browser/dist/parse/lexer.js
function isEmpty(ch) {
  switch (ch) {
    case void 0:
    case " ":
    case "\n":
    case "\r":
    case "	":
      return true;
    default:
      return false;
  }
}
var hexDigits, tagChars, flowIndicatorChars, invalidAnchorChars, isNotAnchorChar, Lexer;
var init_lexer = __esm({
  "node_modules/yaml/browser/dist/parse/lexer.js"() {
    init_cst();
    hexDigits = new Set("0123456789ABCDEFabcdef");
    tagChars = new Set("0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz-#;/?:@&=+$_.!~*'()");
    flowIndicatorChars = new Set(",[]{}");
    invalidAnchorChars = new Set(" ,[]{}\n\r	");
    isNotAnchorChar = (ch) => !ch || invalidAnchorChars.has(ch);
    Lexer = class {
      constructor() {
        this.atEnd = false;
        this.blockScalarIndent = -1;
        this.blockScalarKeep = false;
        this.buffer = "";
        this.flowKey = false;
        this.flowLevel = 0;
        this.indentNext = 0;
        this.indentValue = 0;
        this.lineEndPos = null;
        this.next = null;
        this.pos = 0;
      }
      /**
       * Generate YAML tokens from the `source` string. If `incomplete`,
       * a part of the last line may be left as a buffer for the next call.
       *
       * @returns A generator of lexical tokens
       */
      *lex(source, incomplete = false) {
        if (source) {
          if (typeof source !== "string")
            throw TypeError("source is not a string");
          this.buffer = this.buffer ? this.buffer + source : source;
          this.lineEndPos = null;
        }
        this.atEnd = !incomplete;
        let next = this.next ?? "stream";
        while (next && (incomplete || this.hasChars(1)))
          next = yield* this.parseNext(next);
      }
      atLineEnd() {
        let i2 = this.pos;
        let ch = this.buffer[i2];
        while (ch === " " || ch === "	")
          ch = this.buffer[++i2];
        if (!ch || ch === "#" || ch === "\n")
          return true;
        if (ch === "\r")
          return this.buffer[i2 + 1] === "\n";
        return false;
      }
      charAt(n) {
        return this.buffer[this.pos + n];
      }
      continueScalar(offset2) {
        let ch = this.buffer[offset2];
        if (this.indentNext > 0) {
          let indent = 0;
          while (ch === " ")
            ch = this.buffer[++indent + offset2];
          if (ch === "\r") {
            const next = this.buffer[indent + offset2 + 1];
            if (next === "\n" || !next && !this.atEnd)
              return offset2 + indent + 1;
          }
          return ch === "\n" || indent >= this.indentNext || !ch && !this.atEnd ? offset2 + indent : -1;
        }
        if (ch === "-" || ch === ".") {
          const dt = this.buffer.substr(offset2, 3);
          if ((dt === "---" || dt === "...") && isEmpty(this.buffer[offset2 + 3]))
            return -1;
        }
        return offset2;
      }
      getLine() {
        let end = this.lineEndPos;
        if (typeof end !== "number" || end !== -1 && end < this.pos) {
          end = this.buffer.indexOf("\n", this.pos);
          this.lineEndPos = end;
        }
        if (end === -1)
          return this.atEnd ? this.buffer.substring(this.pos) : null;
        if (this.buffer[end - 1] === "\r")
          end -= 1;
        return this.buffer.substring(this.pos, end);
      }
      hasChars(n) {
        return this.pos + n <= this.buffer.length;
      }
      setNext(state) {
        this.buffer = this.buffer.substring(this.pos);
        this.pos = 0;
        this.lineEndPos = null;
        this.next = state;
        return null;
      }
      peek(n) {
        return this.buffer.substr(this.pos, n);
      }
      *parseNext(next) {
        switch (next) {
          case "stream":
            return yield* this.parseStream();
          case "line-start":
            return yield* this.parseLineStart();
          case "block-start":
            return yield* this.parseBlockStart();
          case "doc":
            return yield* this.parseDocument();
          case "flow":
            return yield* this.parseFlowCollection();
          case "quoted-scalar":
            return yield* this.parseQuotedScalar();
          case "block-scalar":
            return yield* this.parseBlockScalar();
          case "plain-scalar":
            return yield* this.parsePlainScalar();
        }
      }
      *parseStream() {
        let line = this.getLine();
        if (line === null)
          return this.setNext("stream");
        if (line[0] === BOM) {
          yield* this.pushCount(1);
          line = line.substring(1);
        }
        if (line[0] === "%") {
          let dirEnd = line.length;
          let cs = line.indexOf("#");
          while (cs !== -1) {
            const ch = line[cs - 1];
            if (ch === " " || ch === "	") {
              dirEnd = cs - 1;
              break;
            } else {
              cs = line.indexOf("#", cs + 1);
            }
          }
          while (true) {
            const ch = line[dirEnd - 1];
            if (ch === " " || ch === "	")
              dirEnd -= 1;
            else
              break;
          }
          const n = (yield* this.pushCount(dirEnd)) + (yield* this.pushSpaces(true));
          yield* this.pushCount(line.length - n);
          this.pushNewline();
          return "stream";
        }
        if (this.atLineEnd()) {
          const sp = yield* this.pushSpaces(true);
          yield* this.pushCount(line.length - sp);
          yield* this.pushNewline();
          return "stream";
        }
        yield DOCUMENT;
        return yield* this.parseLineStart();
      }
      *parseLineStart() {
        const ch = this.charAt(0);
        if (!ch && !this.atEnd)
          return this.setNext("line-start");
        if (ch === "-" || ch === ".") {
          if (!this.atEnd && !this.hasChars(4))
            return this.setNext("line-start");
          const s = this.peek(3);
          if ((s === "---" || s === "...") && isEmpty(this.charAt(3))) {
            yield* this.pushCount(3);
            this.indentValue = 0;
            this.indentNext = 0;
            return s === "---" ? "doc" : "stream";
          }
        }
        this.indentValue = yield* this.pushSpaces(false);
        if (this.indentNext > this.indentValue && !isEmpty(this.charAt(1)))
          this.indentNext = this.indentValue;
        return yield* this.parseBlockStart();
      }
      *parseBlockStart() {
        const [ch0, ch1] = this.peek(2);
        if (!ch1 && !this.atEnd)
          return this.setNext("block-start");
        if ((ch0 === "-" || ch0 === "?" || ch0 === ":") && isEmpty(ch1)) {
          const n = (yield* this.pushCount(1)) + (yield* this.pushSpaces(true));
          this.indentNext = this.indentValue + 1;
          this.indentValue += n;
          return "block-start";
        }
        return "doc";
      }
      *parseDocument() {
        yield* this.pushSpaces(true);
        const line = this.getLine();
        if (line === null)
          return this.setNext("doc");
        let n = yield* this.pushIndicators();
        switch (line[n]) {
          case "#":
            yield* this.pushCount(line.length - n);
          // fallthrough
          case void 0:
            yield* this.pushNewline();
            return yield* this.parseLineStart();
          case "{":
          case "[":
            yield* this.pushCount(1);
            this.flowKey = false;
            this.flowLevel = 1;
            return "flow";
          case "}":
          case "]":
            yield* this.pushCount(1);
            return "doc";
          case "*":
            yield* this.pushUntil(isNotAnchorChar);
            return "doc";
          case '"':
          case "'":
            return yield* this.parseQuotedScalar();
          case "|":
          case ">":
            n += yield* this.parseBlockScalarHeader();
            n += yield* this.pushSpaces(true);
            yield* this.pushCount(line.length - n);
            yield* this.pushNewline();
            return yield* this.parseBlockScalar();
          default:
            return yield* this.parsePlainScalar();
        }
      }
      *parseFlowCollection() {
        let nl, sp;
        let indent = -1;
        do {
          nl = yield* this.pushNewline();
          if (nl > 0) {
            sp = yield* this.pushSpaces(false);
            this.indentValue = indent = sp;
          } else {
            sp = 0;
          }
          sp += yield* this.pushSpaces(true);
        } while (nl + sp > 0);
        const line = this.getLine();
        if (line === null)
          return this.setNext("flow");
        if (indent !== -1 && indent < this.indentNext && line[0] !== "#" || indent === 0 && (line.startsWith("---") || line.startsWith("...")) && isEmpty(line[3])) {
          const atFlowEndMarker = indent === this.indentNext - 1 && this.flowLevel === 1 && (line[0] === "]" || line[0] === "}");
          if (!atFlowEndMarker) {
            this.flowLevel = 0;
            yield FLOW_END;
            return yield* this.parseLineStart();
          }
        }
        let n = 0;
        while (line[n] === ",") {
          n += yield* this.pushCount(1);
          n += yield* this.pushSpaces(true);
          this.flowKey = false;
        }
        n += yield* this.pushIndicators();
        switch (line[n]) {
          case void 0:
            return "flow";
          case "#":
            yield* this.pushCount(line.length - n);
            return "flow";
          case "{":
          case "[":
            yield* this.pushCount(1);
            this.flowKey = false;
            this.flowLevel += 1;
            return "flow";
          case "}":
          case "]":
            yield* this.pushCount(1);
            this.flowKey = true;
            this.flowLevel -= 1;
            return this.flowLevel ? "flow" : "doc";
          case "*":
            yield* this.pushUntil(isNotAnchorChar);
            return "flow";
          case '"':
          case "'":
            this.flowKey = true;
            return yield* this.parseQuotedScalar();
          case ":": {
            const next = this.charAt(1);
            if (this.flowKey || isEmpty(next) || next === ",") {
              this.flowKey = false;
              yield* this.pushCount(1);
              yield* this.pushSpaces(true);
              return "flow";
            }
          }
          // fallthrough
          default:
            this.flowKey = false;
            return yield* this.parsePlainScalar();
        }
      }
      *parseQuotedScalar() {
        const quote = this.charAt(0);
        let end = this.buffer.indexOf(quote, this.pos + 1);
        if (quote === "'") {
          while (end !== -1 && this.buffer[end + 1] === "'")
            end = this.buffer.indexOf("'", end + 2);
        } else {
          while (end !== -1) {
            let n = 0;
            while (this.buffer[end - 1 - n] === "\\")
              n += 1;
            if (n % 2 === 0)
              break;
            end = this.buffer.indexOf('"', end + 1);
          }
        }
        const qb = this.buffer.substring(0, end);
        let nl = qb.indexOf("\n", this.pos);
        if (nl !== -1) {
          while (nl !== -1) {
            const cs = this.continueScalar(nl + 1);
            if (cs === -1)
              break;
            nl = qb.indexOf("\n", cs);
          }
          if (nl !== -1) {
            end = nl - (qb[nl - 1] === "\r" ? 2 : 1);
          }
        }
        if (end === -1) {
          if (!this.atEnd)
            return this.setNext("quoted-scalar");
          end = this.buffer.length;
        }
        yield* this.pushToIndex(end + 1, false);
        return this.flowLevel ? "flow" : "doc";
      }
      *parseBlockScalarHeader() {
        this.blockScalarIndent = -1;
        this.blockScalarKeep = false;
        let i2 = this.pos;
        while (true) {
          const ch = this.buffer[++i2];
          if (ch === "+")
            this.blockScalarKeep = true;
          else if (ch > "0" && ch <= "9")
            this.blockScalarIndent = Number(ch) - 1;
          else if (ch !== "-")
            break;
        }
        return yield* this.pushUntil((ch) => isEmpty(ch) || ch === "#");
      }
      *parseBlockScalar() {
        let nl = this.pos - 1;
        let indent = 0;
        let ch;
        loop: for (let i3 = this.pos; ch = this.buffer[i3]; ++i3) {
          switch (ch) {
            case " ":
              indent += 1;
              break;
            case "\n":
              nl = i3;
              indent = 0;
              break;
            case "\r": {
              const next = this.buffer[i3 + 1];
              if (!next && !this.atEnd)
                return this.setNext("block-scalar");
              if (next === "\n")
                break;
            }
            // fallthrough
            default:
              break loop;
          }
        }
        if (!ch && !this.atEnd)
          return this.setNext("block-scalar");
        if (indent >= this.indentNext) {
          if (this.blockScalarIndent === -1)
            this.indentNext = indent;
          else {
            this.indentNext = this.blockScalarIndent + (this.indentNext === 0 ? 1 : this.indentNext);
          }
          do {
            const cs = this.continueScalar(nl + 1);
            if (cs === -1)
              break;
            nl = this.buffer.indexOf("\n", cs);
          } while (nl !== -1);
          if (nl === -1) {
            if (!this.atEnd)
              return this.setNext("block-scalar");
            nl = this.buffer.length;
          }
        }
        let i2 = nl + 1;
        ch = this.buffer[i2];
        while (ch === " ")
          ch = this.buffer[++i2];
        if (ch === "	") {
          while (ch === "	" || ch === " " || ch === "\r" || ch === "\n")
            ch = this.buffer[++i2];
          nl = i2 - 1;
        } else if (!this.blockScalarKeep) {
          do {
            let i3 = nl - 1;
            let ch2 = this.buffer[i3];
            if (ch2 === "\r")
              ch2 = this.buffer[--i3];
            const lastChar = i3;
            while (ch2 === " ")
              ch2 = this.buffer[--i3];
            if (ch2 === "\n" && i3 >= this.pos && i3 + 1 + indent > lastChar)
              nl = i3;
            else
              break;
          } while (true);
        }
        yield SCALAR2;
        yield* this.pushToIndex(nl + 1, true);
        return yield* this.parseLineStart();
      }
      *parsePlainScalar() {
        const inFlow = this.flowLevel > 0;
        let end = this.pos - 1;
        let i2 = this.pos - 1;
        let ch;
        while (ch = this.buffer[++i2]) {
          if (ch === ":") {
            const next = this.buffer[i2 + 1];
            if (isEmpty(next) || inFlow && flowIndicatorChars.has(next))
              break;
            end = i2;
          } else if (isEmpty(ch)) {
            let next = this.buffer[i2 + 1];
            if (ch === "\r") {
              if (next === "\n") {
                i2 += 1;
                ch = "\n";
                next = this.buffer[i2 + 1];
              } else
                end = i2;
            }
            if (next === "#" || inFlow && flowIndicatorChars.has(next))
              break;
            if (ch === "\n") {
              const cs = this.continueScalar(i2 + 1);
              if (cs === -1)
                break;
              i2 = Math.max(i2, cs - 2);
            }
          } else {
            if (inFlow && flowIndicatorChars.has(ch))
              break;
            end = i2;
          }
        }
        if (!ch && !this.atEnd)
          return this.setNext("plain-scalar");
        yield SCALAR2;
        yield* this.pushToIndex(end + 1, true);
        return inFlow ? "flow" : "doc";
      }
      *pushCount(n) {
        if (n > 0) {
          yield this.buffer.substr(this.pos, n);
          this.pos += n;
          return n;
        }
        return 0;
      }
      *pushToIndex(i2, allowEmpty) {
        const s = this.buffer.slice(this.pos, i2);
        if (s) {
          yield s;
          this.pos += s.length;
          return s.length;
        } else if (allowEmpty)
          yield "";
        return 0;
      }
      *pushIndicators() {
        let n = 0;
        loop: while (true) {
          switch (this.charAt(0)) {
            case "!":
              n += yield* this.pushTag();
              n += yield* this.pushSpaces(true);
              continue loop;
            case "&":
              n += yield* this.pushUntil(isNotAnchorChar);
              n += yield* this.pushSpaces(true);
              continue loop;
            case "-":
            // this is an error
            case "?":
            // this is an error outside flow collections
            case ":": {
              const inFlow = this.flowLevel > 0;
              const ch1 = this.charAt(1);
              if (isEmpty(ch1) || inFlow && flowIndicatorChars.has(ch1)) {
                if (!inFlow)
                  this.indentNext = this.indentValue + 1;
                else if (this.flowKey)
                  this.flowKey = false;
                n += yield* this.pushCount(1);
                n += yield* this.pushSpaces(true);
                continue loop;
              }
            }
          }
          break loop;
        }
        return n;
      }
      *pushTag() {
        if (this.charAt(1) === "<") {
          let i2 = this.pos + 2;
          let ch = this.buffer[i2];
          while (!isEmpty(ch) && ch !== ">")
            ch = this.buffer[++i2];
          return yield* this.pushToIndex(ch === ">" ? i2 + 1 : i2, false);
        } else {
          let i2 = this.pos + 1;
          let ch = this.buffer[i2];
          while (ch) {
            if (tagChars.has(ch))
              ch = this.buffer[++i2];
            else if (ch === "%" && hexDigits.has(this.buffer[i2 + 1]) && hexDigits.has(this.buffer[i2 + 2])) {
              ch = this.buffer[i2 += 3];
            } else
              break;
          }
          return yield* this.pushToIndex(i2, false);
        }
      }
      *pushNewline() {
        const ch = this.buffer[this.pos];
        if (ch === "\n")
          return yield* this.pushCount(1);
        else if (ch === "\r" && this.charAt(1) === "\n")
          return yield* this.pushCount(2);
        else
          return 0;
      }
      *pushSpaces(allowTabs) {
        let i2 = this.pos - 1;
        let ch;
        do {
          ch = this.buffer[++i2];
        } while (ch === " " || allowTabs && ch === "	");
        const n = i2 - this.pos;
        if (n > 0) {
          yield this.buffer.substr(this.pos, n);
          this.pos = i2;
        }
        return n;
      }
      *pushUntil(test) {
        let i2 = this.pos;
        let ch = this.buffer[i2];
        while (!test(ch))
          ch = this.buffer[++i2];
        return yield* this.pushToIndex(i2, false);
      }
    };
  }
});

// node_modules/yaml/browser/dist/parse/line-counter.js
var LineCounter;
var init_line_counter = __esm({
  "node_modules/yaml/browser/dist/parse/line-counter.js"() {
    LineCounter = class {
      constructor() {
        this.lineStarts = [];
        this.addNewLine = (offset2) => this.lineStarts.push(offset2);
        this.linePos = (offset2) => {
          let low = 0;
          let high = this.lineStarts.length;
          while (low < high) {
            const mid = low + high >> 1;
            if (this.lineStarts[mid] < offset2)
              low = mid + 1;
            else
              high = mid;
          }
          if (this.lineStarts[low] === offset2)
            return { line: low + 1, col: 1 };
          if (low === 0)
            return { line: 0, col: offset2 };
          const start = this.lineStarts[low - 1];
          return { line: low, col: offset2 - start + 1 };
        };
      }
    };
  }
});

// node_modules/yaml/browser/dist/parse/parser.js
function includesToken(list2, type) {
  for (let i2 = 0; i2 < list2.length; ++i2)
    if (list2[i2].type === type)
      return true;
  return false;
}
function findNonEmptyIndex(list2) {
  for (let i2 = 0; i2 < list2.length; ++i2) {
    switch (list2[i2].type) {
      case "space":
      case "comment":
      case "newline":
        break;
      default:
        return i2;
    }
  }
  return -1;
}
function isFlowToken(token) {
  switch (token?.type) {
    case "alias":
    case "scalar":
    case "single-quoted-scalar":
    case "double-quoted-scalar":
    case "flow-collection":
      return true;
    default:
      return false;
  }
}
function getPrevProps(parent) {
  switch (parent.type) {
    case "document":
      return parent.start;
    case "block-map": {
      const it = parent.items[parent.items.length - 1];
      return it.sep ?? it.start;
    }
    case "block-seq":
      return parent.items[parent.items.length - 1].start;
    /* istanbul ignore next should not happen */
    default:
      return [];
  }
}
function getFirstKeyStartProps(prev) {
  if (prev.length === 0)
    return [];
  let i2 = prev.length;
  loop: while (--i2 >= 0) {
    switch (prev[i2].type) {
      case "doc-start":
      case "explicit-key-ind":
      case "map-value-ind":
      case "seq-item-ind":
      case "newline":
        break loop;
    }
  }
  while (prev[++i2]?.type === "space") {
  }
  return prev.splice(i2, prev.length);
}
function arrayPushArray(target, source) {
  if (source.length < 1e5)
    Array.prototype.push.apply(target, source);
  else
    for (let i2 = 0; i2 < source.length; ++i2)
      target.push(source[i2]);
}
function fixFlowSeqItems(fc) {
  if (fc.start.type === "flow-seq-start") {
    for (const it of fc.items) {
      if (it.sep && !it.value && !includesToken(it.start, "explicit-key-ind") && !includesToken(it.sep, "map-value-ind")) {
        if (it.key)
          it.value = it.key;
        delete it.key;
        if (isFlowToken(it.value)) {
          if (it.value.end)
            arrayPushArray(it.value.end, it.sep);
          else
            it.value.end = it.sep;
        } else
          arrayPushArray(it.start, it.sep);
        delete it.sep;
      }
    }
  }
}
var Parser;
var init_parser = __esm({
  "node_modules/yaml/browser/dist/parse/parser.js"() {
    init_cst();
    init_lexer();
    Parser = class {
      /**
       * @param onNewLine - If defined, called separately with the start position of
       *   each new line (in `parse()`, including the start of input).
       */
      constructor(onNewLine) {
        this.atNewLine = true;
        this.atScalar = false;
        this.indent = 0;
        this.offset = 0;
        this.onKeyLine = false;
        this.stack = [];
        this.source = "";
        this.type = "";
        this.lexer = new Lexer();
        this.onNewLine = onNewLine;
      }
      /**
       * Parse `source` as a YAML stream.
       * If `incomplete`, a part of the last line may be left as a buffer for the next call.
       *
       * Errors are not thrown, but yielded as `{ type: 'error', message }` tokens.
       *
       * @returns A generator of tokens representing each directive, document, and other structure.
       */
      *parse(source, incomplete = false) {
        if (this.onNewLine && this.offset === 0)
          this.onNewLine(0);
        for (const lexeme of this.lexer.lex(source, incomplete))
          yield* this.next(lexeme);
        if (!incomplete)
          yield* this.end();
      }
      /**
       * Advance the parser by the `source` of one lexical token.
       */
      *next(source) {
        this.source = source;
        if (this.atScalar) {
          this.atScalar = false;
          yield* this.step();
          this.offset += source.length;
          return;
        }
        const type = tokenType(source);
        if (!type) {
          const message = `Not a YAML token: ${source}`;
          yield* this.pop({ type: "error", offset: this.offset, message, source });
          this.offset += source.length;
        } else if (type === "scalar") {
          this.atNewLine = false;
          this.atScalar = true;
          this.type = "scalar";
        } else {
          this.type = type;
          yield* this.step();
          switch (type) {
            case "newline":
              this.atNewLine = true;
              this.indent = 0;
              if (this.onNewLine)
                this.onNewLine(this.offset + source.length);
              break;
            case "space":
              if (this.atNewLine && source[0] === " ")
                this.indent += source.length;
              break;
            case "explicit-key-ind":
            case "map-value-ind":
            case "seq-item-ind":
              if (this.atNewLine)
                this.indent += source.length;
              break;
            case "doc-mode":
            case "flow-error-end":
              return;
            default:
              this.atNewLine = false;
          }
          this.offset += source.length;
        }
      }
      /** Call at end of input to push out any remaining constructions */
      *end() {
        while (this.stack.length > 0)
          yield* this.pop();
      }
      get sourceToken() {
        const st = {
          type: this.type,
          offset: this.offset,
          indent: this.indent,
          source: this.source
        };
        return st;
      }
      *step() {
        const top = this.peek(1);
        if (this.type === "doc-end" && top?.type !== "doc-end") {
          while (this.stack.length > 0)
            yield* this.pop();
          this.stack.push({
            type: "doc-end",
            offset: this.offset,
            source: this.source
          });
          return;
        }
        if (!top)
          return yield* this.stream();
        switch (top.type) {
          case "document":
            return yield* this.document(top);
          case "alias":
          case "scalar":
          case "single-quoted-scalar":
          case "double-quoted-scalar":
            return yield* this.scalar(top);
          case "block-scalar":
            return yield* this.blockScalar(top);
          case "block-map":
            return yield* this.blockMap(top);
          case "block-seq":
            return yield* this.blockSequence(top);
          case "flow-collection":
            return yield* this.flowCollection(top);
          case "doc-end":
            return yield* this.documentEnd(top);
        }
        yield* this.pop();
      }
      peek(n) {
        return this.stack[this.stack.length - n];
      }
      *pop(error) {
        const token = error ?? this.stack.pop();
        if (!token) {
          const message = "Tried to pop an empty stack";
          yield { type: "error", offset: this.offset, source: "", message };
        } else if (this.stack.length === 0) {
          yield token;
        } else {
          const top = this.peek(1);
          if (token.type === "block-scalar") {
            token.indent = "indent" in top ? top.indent : 0;
          } else if (token.type === "flow-collection" && top.type === "document") {
            token.indent = 0;
          }
          if (token.type === "flow-collection")
            fixFlowSeqItems(token);
          switch (top.type) {
            case "document":
              top.value = token;
              break;
            case "block-scalar":
              top.props.push(token);
              break;
            case "block-map": {
              const it = top.items[top.items.length - 1];
              if (it.value) {
                top.items.push({ start: [], key: token, sep: [] });
                this.onKeyLine = true;
                return;
              } else if (it.sep) {
                it.value = token;
              } else {
                Object.assign(it, { key: token, sep: [] });
                this.onKeyLine = !it.explicitKey;
                return;
              }
              break;
            }
            case "block-seq": {
              const it = top.items[top.items.length - 1];
              if (it.value)
                top.items.push({ start: [], value: token });
              else
                it.value = token;
              break;
            }
            case "flow-collection": {
              const it = top.items[top.items.length - 1];
              if (!it || it.value)
                top.items.push({ start: [], key: token, sep: [] });
              else if (it.sep)
                it.value = token;
              else
                Object.assign(it, { key: token, sep: [] });
              return;
            }
            /* istanbul ignore next should not happen */
            default:
              yield* this.pop();
              yield* this.pop(token);
          }
          if ((top.type === "document" || top.type === "block-map" || top.type === "block-seq") && (token.type === "block-map" || token.type === "block-seq")) {
            const last = token.items[token.items.length - 1];
            if (last && !last.sep && !last.value && last.start.length > 0 && findNonEmptyIndex(last.start) === -1 && (token.indent === 0 || last.start.every((st) => st.type !== "comment" || st.indent < token.indent))) {
              if (top.type === "document")
                top.end = last.start;
              else
                top.items.push({ start: last.start });
              token.items.splice(-1, 1);
            }
          }
        }
      }
      *stream() {
        switch (this.type) {
          case "directive-line":
            yield { type: "directive", offset: this.offset, source: this.source };
            return;
          case "byte-order-mark":
          case "space":
          case "comment":
          case "newline":
            yield this.sourceToken;
            return;
          case "doc-mode":
          case "doc-start": {
            const doc = {
              type: "document",
              offset: this.offset,
              start: []
            };
            if (this.type === "doc-start")
              doc.start.push(this.sourceToken);
            this.stack.push(doc);
            return;
          }
        }
        yield {
          type: "error",
          offset: this.offset,
          message: `Unexpected ${this.type} token in YAML stream`,
          source: this.source
        };
      }
      *document(doc) {
        if (doc.value)
          return yield* this.lineEnd(doc);
        switch (this.type) {
          case "doc-start": {
            if (findNonEmptyIndex(doc.start) !== -1) {
              yield* this.pop();
              yield* this.step();
            } else
              doc.start.push(this.sourceToken);
            return;
          }
          case "anchor":
          case "tag":
          case "space":
          case "comment":
          case "newline":
            doc.start.push(this.sourceToken);
            return;
        }
        const bv = this.startBlockValue(doc);
        if (bv)
          this.stack.push(bv);
        else {
          yield {
            type: "error",
            offset: this.offset,
            message: `Unexpected ${this.type} token in YAML document`,
            source: this.source
          };
        }
      }
      *scalar(scalar) {
        if (this.type === "map-value-ind") {
          const prev = getPrevProps(this.peek(2));
          const start = getFirstKeyStartProps(prev);
          let sep4;
          if (scalar.end) {
            sep4 = scalar.end;
            sep4.push(this.sourceToken);
            delete scalar.end;
          } else
            sep4 = [this.sourceToken];
          const map2 = {
            type: "block-map",
            offset: scalar.offset,
            indent: scalar.indent,
            items: [{ start, key: scalar, sep: sep4 }]
          };
          this.onKeyLine = true;
          this.stack[this.stack.length - 1] = map2;
        } else
          yield* this.lineEnd(scalar);
      }
      *blockScalar(scalar) {
        switch (this.type) {
          case "space":
          case "comment":
          case "newline":
            scalar.props.push(this.sourceToken);
            return;
          case "scalar":
            scalar.source = this.source;
            this.atNewLine = true;
            this.indent = 0;
            if (this.onNewLine) {
              let nl = this.source.indexOf("\n") + 1;
              while (nl !== 0) {
                this.onNewLine(this.offset + nl);
                nl = this.source.indexOf("\n", nl) + 1;
              }
            }
            yield* this.pop();
            break;
          /* istanbul ignore next should not happen */
          default:
            yield* this.pop();
            yield* this.step();
        }
      }
      *blockMap(map2) {
        const it = map2.items[map2.items.length - 1];
        switch (this.type) {
          case "newline":
            this.onKeyLine = false;
            if (it.value) {
              const end = "end" in it.value ? it.value.end : void 0;
              const last = Array.isArray(end) ? end[end.length - 1] : void 0;
              if (last?.type === "comment")
                end?.push(this.sourceToken);
              else
                map2.items.push({ start: [this.sourceToken] });
            } else if (it.sep) {
              it.sep.push(this.sourceToken);
            } else {
              it.start.push(this.sourceToken);
            }
            return;
          case "space":
          case "comment":
            if (it.value) {
              map2.items.push({ start: [this.sourceToken] });
            } else if (it.sep) {
              it.sep.push(this.sourceToken);
            } else {
              if (this.atIndentedComment(it.start, map2.indent)) {
                const prev = map2.items[map2.items.length - 2];
                const end = prev?.value?.end;
                if (Array.isArray(end)) {
                  arrayPushArray(end, it.start);
                  end.push(this.sourceToken);
                  map2.items.pop();
                  return;
                }
              }
              it.start.push(this.sourceToken);
            }
            return;
        }
        if (this.indent >= map2.indent) {
          const atMapIndent = !this.onKeyLine && this.indent === map2.indent;
          const atNextItem = atMapIndent && (it.sep || it.explicitKey) && this.type !== "seq-item-ind";
          let start = [];
          if (atNextItem && it.sep && !it.value) {
            const nl = [];
            for (let i2 = 0; i2 < it.sep.length; ++i2) {
              const st = it.sep[i2];
              switch (st.type) {
                case "newline":
                  nl.push(i2);
                  break;
                case "space":
                  break;
                case "comment":
                  if (st.indent > map2.indent)
                    nl.length = 0;
                  break;
                default:
                  nl.length = 0;
              }
            }
            if (nl.length >= 2)
              start = it.sep.splice(nl[1]);
          }
          switch (this.type) {
            case "anchor":
            case "tag":
              if (atNextItem || it.value) {
                start.push(this.sourceToken);
                map2.items.push({ start });
                this.onKeyLine = true;
              } else if (it.sep) {
                it.sep.push(this.sourceToken);
              } else {
                it.start.push(this.sourceToken);
              }
              return;
            case "explicit-key-ind":
              if (!it.sep && !it.explicitKey) {
                it.start.push(this.sourceToken);
                it.explicitKey = true;
              } else if (atNextItem || it.value) {
                start.push(this.sourceToken);
                map2.items.push({ start, explicitKey: true });
              } else {
                this.stack.push({
                  type: "block-map",
                  offset: this.offset,
                  indent: this.indent,
                  items: [{ start: [this.sourceToken], explicitKey: true }]
                });
              }
              this.onKeyLine = true;
              return;
            case "map-value-ind":
              if (it.explicitKey) {
                if (!it.sep) {
                  if (includesToken(it.start, "newline")) {
                    Object.assign(it, { key: null, sep: [this.sourceToken] });
                  } else {
                    const start2 = getFirstKeyStartProps(it.start);
                    this.stack.push({
                      type: "block-map",
                      offset: this.offset,
                      indent: this.indent,
                      items: [{ start: start2, key: null, sep: [this.sourceToken] }]
                    });
                  }
                } else if (it.value) {
                  map2.items.push({ start: [], key: null, sep: [this.sourceToken] });
                } else if (includesToken(it.sep, "map-value-ind")) {
                  this.stack.push({
                    type: "block-map",
                    offset: this.offset,
                    indent: this.indent,
                    items: [{ start, key: null, sep: [this.sourceToken] }]
                  });
                } else if (isFlowToken(it.key) && !includesToken(it.sep, "newline")) {
                  const start2 = getFirstKeyStartProps(it.start);
                  const key = it.key;
                  const sep4 = it.sep;
                  sep4.push(this.sourceToken);
                  delete it.key;
                  delete it.sep;
                  this.stack.push({
                    type: "block-map",
                    offset: this.offset,
                    indent: this.indent,
                    items: [{ start: start2, key, sep: sep4 }]
                  });
                } else if (start.length > 0) {
                  it.sep = it.sep.concat(start, this.sourceToken);
                } else {
                  it.sep.push(this.sourceToken);
                }
              } else {
                if (!it.sep) {
                  Object.assign(it, { key: null, sep: [this.sourceToken] });
                } else if (it.value || atNextItem) {
                  map2.items.push({ start, key: null, sep: [this.sourceToken] });
                } else if (includesToken(it.sep, "map-value-ind")) {
                  this.stack.push({
                    type: "block-map",
                    offset: this.offset,
                    indent: this.indent,
                    items: [{ start: [], key: null, sep: [this.sourceToken] }]
                  });
                } else {
                  it.sep.push(this.sourceToken);
                }
              }
              this.onKeyLine = true;
              return;
            case "alias":
            case "scalar":
            case "single-quoted-scalar":
            case "double-quoted-scalar": {
              const fs = this.flowScalar(this.type);
              if (atNextItem || it.value) {
                map2.items.push({ start, key: fs, sep: [] });
                this.onKeyLine = true;
              } else if (it.sep) {
                this.stack.push(fs);
              } else {
                Object.assign(it, { key: fs, sep: [] });
                this.onKeyLine = true;
              }
              return;
            }
            default: {
              const bv = this.startBlockValue(map2);
              if (bv) {
                if (bv.type === "block-seq") {
                  if (!it.explicitKey && it.sep && !includesToken(it.sep, "newline")) {
                    yield* this.pop({
                      type: "error",
                      offset: this.offset,
                      message: "Unexpected block-seq-ind on same line with key",
                      source: this.source
                    });
                    return;
                  }
                } else if (atMapIndent) {
                  map2.items.push({ start });
                }
                this.stack.push(bv);
                return;
              }
            }
          }
        }
        yield* this.pop();
        yield* this.step();
      }
      *blockSequence(seq2) {
        const it = seq2.items[seq2.items.length - 1];
        switch (this.type) {
          case "newline":
            if (it.value) {
              const end = "end" in it.value ? it.value.end : void 0;
              const last = Array.isArray(end) ? end[end.length - 1] : void 0;
              if (last?.type === "comment")
                end?.push(this.sourceToken);
              else
                seq2.items.push({ start: [this.sourceToken] });
            } else
              it.start.push(this.sourceToken);
            return;
          case "space":
          case "comment":
            if (it.value)
              seq2.items.push({ start: [this.sourceToken] });
            else {
              if (this.atIndentedComment(it.start, seq2.indent)) {
                const prev = seq2.items[seq2.items.length - 2];
                const end = prev?.value?.end;
                if (Array.isArray(end)) {
                  arrayPushArray(end, it.start);
                  end.push(this.sourceToken);
                  seq2.items.pop();
                  return;
                }
              }
              it.start.push(this.sourceToken);
            }
            return;
          case "anchor":
          case "tag":
            if (it.value || this.indent <= seq2.indent)
              break;
            it.start.push(this.sourceToken);
            return;
          case "seq-item-ind":
            if (this.indent !== seq2.indent)
              break;
            if (it.value || includesToken(it.start, "seq-item-ind"))
              seq2.items.push({ start: [this.sourceToken] });
            else
              it.start.push(this.sourceToken);
            return;
        }
        if (this.indent > seq2.indent) {
          const bv = this.startBlockValue(seq2);
          if (bv) {
            this.stack.push(bv);
            return;
          }
        }
        yield* this.pop();
        yield* this.step();
      }
      *flowCollection(fc) {
        const it = fc.items[fc.items.length - 1];
        if (this.type === "flow-error-end") {
          let top;
          do {
            yield* this.pop();
            top = this.peek(1);
          } while (top?.type === "flow-collection");
        } else if (fc.end.length === 0) {
          switch (this.type) {
            case "comma":
            case "explicit-key-ind":
              if (!it || it.sep)
                fc.items.push({ start: [this.sourceToken] });
              else
                it.start.push(this.sourceToken);
              return;
            case "map-value-ind":
              if (!it || it.value)
                fc.items.push({ start: [], key: null, sep: [this.sourceToken] });
              else if (it.sep)
                it.sep.push(this.sourceToken);
              else
                Object.assign(it, { key: null, sep: [this.sourceToken] });
              return;
            case "space":
            case "comment":
            case "newline":
            case "anchor":
            case "tag":
              if (!it || it.value)
                fc.items.push({ start: [this.sourceToken] });
              else if (it.sep)
                it.sep.push(this.sourceToken);
              else
                it.start.push(this.sourceToken);
              return;
            case "alias":
            case "scalar":
            case "single-quoted-scalar":
            case "double-quoted-scalar": {
              const fs = this.flowScalar(this.type);
              if (!it || it.value)
                fc.items.push({ start: [], key: fs, sep: [] });
              else if (it.sep)
                this.stack.push(fs);
              else
                Object.assign(it, { key: fs, sep: [] });
              return;
            }
            case "flow-map-end":
            case "flow-seq-end":
              fc.end.push(this.sourceToken);
              return;
          }
          const bv = this.startBlockValue(fc);
          if (bv)
            this.stack.push(bv);
          else {
            yield* this.pop();
            yield* this.step();
          }
        } else {
          const parent = this.peek(2);
          if (parent.type === "block-map" && (this.type === "map-value-ind" && parent.indent === fc.indent || this.type === "newline" && !parent.items[parent.items.length - 1].sep)) {
            yield* this.pop();
            yield* this.step();
          } else if (this.type === "map-value-ind" && parent.type !== "flow-collection") {
            const prev = getPrevProps(parent);
            const start = getFirstKeyStartProps(prev);
            fixFlowSeqItems(fc);
            const sep4 = fc.end.splice(1, fc.end.length);
            sep4.push(this.sourceToken);
            const map2 = {
              type: "block-map",
              offset: fc.offset,
              indent: fc.indent,
              items: [{ start, key: fc, sep: sep4 }]
            };
            this.onKeyLine = true;
            this.stack[this.stack.length - 1] = map2;
          } else {
            yield* this.lineEnd(fc);
          }
        }
      }
      flowScalar(type) {
        if (this.onNewLine) {
          let nl = this.source.indexOf("\n") + 1;
          while (nl !== 0) {
            this.onNewLine(this.offset + nl);
            nl = this.source.indexOf("\n", nl) + 1;
          }
        }
        return {
          type,
          offset: this.offset,
          indent: this.indent,
          source: this.source
        };
      }
      startBlockValue(parent) {
        switch (this.type) {
          case "alias":
          case "scalar":
          case "single-quoted-scalar":
          case "double-quoted-scalar":
            return this.flowScalar(this.type);
          case "block-scalar-header":
            return {
              type: "block-scalar",
              offset: this.offset,
              indent: this.indent,
              props: [this.sourceToken],
              source: ""
            };
          case "flow-map-start":
          case "flow-seq-start":
            return {
              type: "flow-collection",
              offset: this.offset,
              indent: this.indent,
              start: this.sourceToken,
              items: [],
              end: []
            };
          case "seq-item-ind":
            return {
              type: "block-seq",
              offset: this.offset,
              indent: this.indent,
              items: [{ start: [this.sourceToken] }]
            };
          case "explicit-key-ind": {
            this.onKeyLine = true;
            const prev = getPrevProps(parent);
            const start = getFirstKeyStartProps(prev);
            start.push(this.sourceToken);
            return {
              type: "block-map",
              offset: this.offset,
              indent: this.indent,
              items: [{ start, explicitKey: true }]
            };
          }
          case "map-value-ind": {
            this.onKeyLine = true;
            const prev = getPrevProps(parent);
            const start = getFirstKeyStartProps(prev);
            return {
              type: "block-map",
              offset: this.offset,
              indent: this.indent,
              items: [{ start, key: null, sep: [this.sourceToken] }]
            };
          }
        }
        return null;
      }
      atIndentedComment(start, indent) {
        if (this.type !== "comment")
          return false;
        if (this.indent <= indent)
          return false;
        return start.every((st) => st.type === "newline" || st.type === "space");
      }
      *documentEnd(docEnd) {
        if (this.type !== "doc-mode") {
          if (docEnd.end)
            docEnd.end.push(this.sourceToken);
          else
            docEnd.end = [this.sourceToken];
          if (this.type === "newline")
            yield* this.pop();
        }
      }
      *lineEnd(token) {
        switch (this.type) {
          case "comma":
          case "doc-start":
          case "doc-end":
          case "flow-seq-end":
          case "flow-map-end":
          case "map-value-ind":
            yield* this.pop();
            yield* this.step();
            break;
          case "newline":
            this.onKeyLine = false;
          // fallthrough
          case "space":
          case "comment":
          default:
            if (token.end)
              token.end.push(this.sourceToken);
            else
              token.end = [this.sourceToken];
            if (this.type === "newline")
              yield* this.pop();
        }
      }
    };
  }
});

// node_modules/yaml/browser/dist/public-api.js
function parseOptions(options) {
  const prettyErrors = options.prettyErrors !== false;
  const lineCounter = options.lineCounter || prettyErrors && new LineCounter() || null;
  return { lineCounter, prettyErrors };
}
function parseDocument(source, options = {}) {
  const { lineCounter, prettyErrors } = parseOptions(options);
  const parser = new Parser(lineCounter?.addNewLine);
  const composer = new Composer(options);
  let doc = null;
  for (const _doc of composer.compose(parser.parse(source), true, source.length)) {
    if (!doc)
      doc = _doc;
    else if (doc.options.logLevel !== "silent") {
      doc.errors.push(new YAMLParseError(_doc.range.slice(0, 2), "MULTIPLE_DOCS", "Source contains multiple documents; please use YAML.parseAllDocuments()"));
      break;
    }
  }
  if (prettyErrors && lineCounter) {
    doc.errors.forEach(prettifyError(source, lineCounter));
    doc.warnings.forEach(prettifyError(source, lineCounter));
  }
  return doc;
}
function parse(src, reviver, options) {
  let _reviver = void 0;
  if (typeof reviver === "function") {
    _reviver = reviver;
  } else if (options === void 0 && reviver && typeof reviver === "object") {
    options = reviver;
  }
  const doc = parseDocument(src, options);
  if (!doc)
    return null;
  doc.warnings.forEach((warning) => warn(doc.options.logLevel, warning));
  if (doc.errors.length > 0) {
    if (doc.options.logLevel !== "silent")
      throw doc.errors[0];
    else
      doc.errors = [];
  }
  return doc.toJS(Object.assign({ reviver: _reviver }, options));
}
function stringify3(value, replacer, options) {
  let _replacer = null;
  if (typeof replacer === "function" || Array.isArray(replacer)) {
    _replacer = replacer;
  } else if (options === void 0 && replacer) {
    options = replacer;
  }
  if (typeof options === "string")
    options = options.length;
  if (typeof options === "number") {
    const indent = Math.round(options);
    options = indent < 1 ? void 0 : indent > 8 ? { indent: 8 } : { indent };
  }
  if (value === void 0) {
    const { keepUndefined } = options ?? replacer ?? {};
    if (!keepUndefined)
      return void 0;
  }
  if (isDocument(value) && !_replacer)
    return value.toString(options);
  return new Document(value, _replacer, options).toString(options);
}
var init_public_api = __esm({
  "node_modules/yaml/browser/dist/public-api.js"() {
    init_composer();
    init_Document();
    init_errors();
    init_log();
    init_identity();
    init_line_counter();
    init_parser();
  }
});

// node_modules/yaml/browser/dist/index.js
var init_dist = __esm({
  "node_modules/yaml/browser/dist/index.js"() {
    init_composer();
    init_Document();
    init_Schema();
    init_errors();
    init_Alias();
    init_identity();
    init_Pair();
    init_Scalar();
    init_YAMLMap();
    init_YAMLSeq();
    init_cst();
    init_lexer();
    init_line_counter();
    init_parser();
    init_public_api();
    init_visit();
  }
});

// node_modules/yaml/browser/index.js
var init_browser = __esm({
  "node_modules/yaml/browser/index.js"() {
    init_dist();
    init_dist();
  }
});

// node_modules/yaml/browser/dist/util.js
var init_util = __esm({
  "node_modules/yaml/browser/dist/util.js"() {
    init_createNode();
    init_log();
    init_Pair();
    init_toJS();
    init_YAMLMap();
    init_map();
    init_seq();
    init_string();
    init_foldFlowLines();
    init_stringifyNumber();
    init_stringifyString();
  }
});

// src/dsh/upstream/include/src/journal.ts
function diffOptions(legacy, options) {
  const changes = {};
  for (const key of /* @__PURE__ */ new Set([...Object.keys(legacy), ...Object.keys(options)])) {
    if (key === "id") continue;
    if (deepEqual(legacy[key], options[key])) continue;
    changes[key] = options[key];
  }
  return changes;
}
function mergeRecords(older, newer) {
  if (!older) return newer;
  if (newer.kind === "remove") {
    return older.kind === "upsert" && older.created ? void 0 : newer;
  }
  if (older.kind === "remove") {
    return { ...newer, created: false };
  }
  const relocated = newer.parent !== void 0;
  return {
    kind: "upsert",
    created: older.created,
    parent: relocated ? newer.parent : older.parent,
    position: relocated ? newer.position : older.position,
    changes: { ...older.changes, ...newer.changes }
  };
}
function merge2(journal, id, record3) {
  const merged = mergeRecords(journal.get(id), record3);
  if (merged) {
    journal.set(id, merged);
  } else {
    journal.delete(id);
  }
}
function record(journal, change, parent) {
  const { id, options, legacy } = change;
  if (!options) {
    return merge2(journal, id, { kind: "remove" });
  }
  const position = change.group.data.indexOf(options);
  if (!legacy) {
    return merge2(journal, id, { kind: "upsert", created: true, parent, position, changes: omit(options, ["id"]) });
  }
  merge2(journal, id, {
    kind: "upsert",
    created: false,
    parent: change.from ? parent : void 0,
    position,
    changes: diffOptions(legacy, options)
  });
}
function flatten(data2, parent = null, result = /* @__PURE__ */ new Map()) {
  data2.forEach((options, position) => {
    if (options.id) result.set(options.id, { parent, position, options, list: data2 });
    if (options.group && Array.isArray(options.config)) {
      flatten(options.config, options.id ?? null, result);
    }
  });
  return result;
}
function applyChanges(options, changes, filter) {
  for (const [key, value] of Object.entries(changes)) {
    if (filter && !filter(key)) continue;
    if (value === void 0) {
      delete options[key];
    } else {
      options[key] = value;
    }
  }
}
function detach(data2, id) {
  const flat = flatten(data2).get(id);
  if (!flat) return;
  flat.list.splice(flat.list.indexOf(flat.options), 1);
  return flat.options;
}
function place(data2, options, parent, position) {
  let list2 = data2;
  if (parent !== null) {
    const group = flatten(data2).get(parent);
    if (!group?.options.group) return false;
    list2 = group.options.config ??= [];
  }
  list2.splice(Math.min(position, list2.length), 0, options);
  return true;
}
function applyJournal(data2, journal, filter = () => true, warn2 = () => {
}) {
  for (const [id, record3] of journal) {
    if (!filter(id, null)) continue;
    if (record3.kind === "remove") {
      detach(data2, id);
      continue;
    }
    const flat = flatten(data2).get(id);
    if (!flat) {
      const options = { id };
      applyChanges(options, record3.changes, (key) => filter(id, key));
      const parent = record3.parent ?? null;
      if (!place(data2, options, parent, record3.position)) {
        warn2("cannot place entry %C: group %C not found", id, parent);
      }
      continue;
    }
    applyChanges(flat.options, record3.changes, (key) => filter(id, key));
    if (record3.parent !== void 0 && flat.parent !== record3.parent) {
      detach(data2, id);
      if (!place(data2, flat.options, record3.parent, record3.position)) {
        warn2("cannot move entry %C: group %C not found", id, record3.parent);
        place(data2, flat.options, flat.parent, flat.position);
      }
    }
  }
  return data2;
}
function reconcile(journal, base, theirs, fileOwned) {
  const conflicts = [];
  for (const [id, record3] of journal) {
    if (!fileOwned(id, null)) continue;
    const b = base.get(id);
    const t = theirs.get(id);
    if (record3.kind === "remove") {
      if (!t) {
        journal.delete(id);
      } else if (!b || !deepEqual(t.options, b.options)) {
        conflicts.push({ id, reason: b ? "modified in file, removed at runtime" : "added in file, removed at runtime" });
        journal.delete(id);
      }
      continue;
    }
    if (!t) {
      if (b) {
        conflicts.push({ id, reason: "removed in file, modified at runtime" });
        journal.delete(id);
      }
      continue;
    }
    if (record3.created) record3.created = false;
    for (const key of Object.keys(record3.changes)) {
      if (!fileOwned(id, key)) continue;
      const bv = b?.options?.[key];
      const tv = t.options[key];
      if (deepEqual(bv, tv) || deepEqual(tv, record3.changes[key])) continue;
      conflicts.push({ id, reason: `key "${key}" modified both in file and at runtime` });
      delete record3.changes[key];
    }
    if (record3.parent !== void 0 && b && t.parent !== b.parent && t.parent !== record3.parent) {
      conflicts.push({ id, reason: "moved both in file and at runtime" });
      record3.parent = void 0;
    }
    const moved = record3.parent !== void 0 && record3.parent !== t.parent;
    if (!Object.keys(record3.changes).length && !moved) {
      journal.delete(id);
    }
  }
  return conflicts;
}
var init_journal = __esm({
  "src/dsh/upstream/include/src/journal.ts"() {
    "use strict";
    init_lib();
  }
});

// src/dsh/upstream/include/src/patch.ts
function randomId(used) {
  let id;
  do {
    id = Math.random().toString(16).slice(2, 10);
  } while (used(id));
  return id;
}
function ensureIds(entries, used) {
  for (const entry of entries) {
    if (!entry.id) entry.id = randomId(used);
    if (entry.group && Array.isArray(entry.config)) ensureIds(entry.config, used);
  }
}
function ensureInsertIds(patches, used) {
  for (const patch of patches ?? []) {
    if (patch.insert) ensureIds(patch.insert, used);
  }
}
function applyPatches(data2, patches, warn2 = () => {
}) {
  data2 = structuredClone(data2);
  const entries = /* @__PURE__ */ new Map();
  const owners = /* @__PURE__ */ new Map();
  const keys = /* @__PURE__ */ new Map();
  const mount = (list2, owner) => {
    for (const options of list2) {
      if (options.id) {
        entries.set(options.id, options);
        owners.set(options.id, owner);
        keys.delete(options.id);
      }
      if (options.group && Array.isArray(options.config)) mount(options.config, owner);
    }
  };
  const unmount = (list2) => {
    for (const options of list2) {
      if (options.id) {
        entries.delete(options.id);
        owners.delete(options.id);
        keys.delete(options.id);
      }
      if (options.group && Array.isArray(options.config)) unmount(options.config);
    }
  };
  mount(data2, FILE);
  patches?.forEach((patch, index) => {
    const { id, insert, name, ...overrides } = patch;
    const target = id ? entries.get(id) : void 0;
    if (insert) {
      if (id && !target) return warn2("patch insert: entry %C not found", id);
      if (target && !target.group) return warn2("patch insert: entry %C is not a group", id);
      const clone2 = structuredClone(insert);
      if (target) {
        if (!Array.isArray(target.config)) target.config = [];
        target.config.push(...clone2);
      } else {
        data2.push(...clone2);
      }
      mount(clone2, { type: "embedded", index, key: "insert" });
      return;
    }
    if (!id) return warn2("patch: id is required for non-insert patches");
    if (!target) return warn2("patch: entry %C not found", id);
    if (name && name !== target.name) {
      return warn2("patch: name mismatch for %C (expected %C, got %C), skipping", id, target.name, name);
    }
    if ("config" in overrides && target.group && Array.isArray(target.config)) {
      unmount(target.config);
    }
    const overridden = keys.get(id) ?? /* @__PURE__ */ new Map();
    keys.set(id, overridden);
    for (const [key, value] of Object.entries(overrides)) {
      target[key] = value;
      overridden.set(key, index);
    }
    if ("config" in overrides && target.group && Array.isArray(target.config)) {
      ensureIds(target.config, (id2) => entries.has(id2));
      target.config = structuredClone(target.config);
      mount(target.config, { type: "embedded", index, key: "config" });
    }
  });
  return { data: data2, index: new PatchIndex(owners, keys) };
}
function routeJournal(journal, data2, patches, warn2) {
  let { index } = applyPatches(data2, patches);
  let patched = false;
  const reindex = () => {
    index = applyPatches(data2, patches).index;
  };
  const container = (owner) => {
    if (owner.type === "file") return { list: data2, parent: null };
    const patch = patches[owner.index];
    return { list: patch[owner.key], parent: patch.id ?? null };
  };
  const children2 = (parent) => {
    const owner = index.key(parent, "config");
    if (owner.type === "file") return;
    if (owner.type === "patch") {
      const config = patches[owner.index].config;
      return Array.isArray(config) ? config : void 0;
    }
    const found = flatten(container(owner).list).get(parent);
    return found && (found.options.config ??= []);
  };
  const placeAt = (options, parent, position) => {
    const list2 = parent === null ? void 0 : children2(parent);
    if (list2) {
      list2.splice(Math.min(position, list2.length), 0, options);
      patched = true;
    } else if (!place(data2, options, parent, position)) {
      warn2("cannot place entry %C: group %C not found", options.id, parent);
    }
  };
  for (const [id, record3] of journal) {
    const owner = index.entry(id);
    const { list: list2, parent: base } = container(owner);
    const embedded = owner.type === "embedded";
    if (record3.kind === "remove") {
      detach(list2, id);
      patched ||= embedded;
      reindex();
      continue;
    }
    const current2 = flatten(list2).get(id);
    if (!current2) {
      const options = { id };
      applyChanges(options, record3.changes);
      placeAt(options, record3.parent ?? null, record3.position);
      reindex();
      continue;
    }
    if (record3.parent !== void 0 && (current2.parent ?? base) !== record3.parent) {
      detach(list2, id);
      patched ||= embedded;
      applyChanges(current2.options, record3.changes);
      placeAt(current2.options, record3.parent, record3.position);
      reindex();
      continue;
    }
    const patchChanges = {};
    applyChanges(current2.options, record3.changes, (key) => {
      const keyOwner = index.key(id, key);
      if (keyOwner.type !== "patch") return true;
      (patchChanges[keyOwner.index] ??= {})[key] = record3.changes[key];
      return false;
    });
    patched ||= embedded;
    for (const [i2, changes] of Object.entries(patchChanges)) {
      applyChanges(patches[i2], changes);
      patched = true;
    }
  }
  return patched;
}
var FILE, PatchIndex;
var init_patch = __esm({
  "src/dsh/upstream/include/src/patch.ts"() {
    "use strict";
    init_journal();
    FILE = { type: "file" };
    PatchIndex = class {
      constructor(owners, keys) {
        this.owners = owners;
        this.keys = keys;
      }
      owners;
      keys;
      /** Owner of the entry as a whole. */
      entry(id) {
        if (id === null) return FILE;
        return this.owners.get(id) ?? FILE;
      }
      /** Owner of one key of an entry. */
      key(id, key) {
        const index = this.keys.get(id)?.get(key);
        return index === void 0 ? this.entry(id) : { type: "patch", index };
      }
      fileOwned(id, key) {
        return (key === null ? this.entry(id) : this.key(id, key)).type === "file";
      }
    };
  }
});

// src/dsh/upstream/include/src/index.ts
import { basename, dirname, extname, join } from "node:path";
import { access, constants, readFile, rename, rm, writeFile } from "node:fs/promises";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath, pathToFileURL } from "node:url";
function parseEntryYaml(content) {
  const lines = new LineCounter();
  const document = parseDocument(content, { ...yamlOptions, lineCounter: lines });
  const [error] = [...document.errors, ...document.warnings, ...unresolvedAliases(document)];
  if (error) {
    error.linePos ??= [lines.linePos(error.pos[0]), lines.linePos(error.pos[1])];
    throw error;
  }
  return document.contents === null ? void 0 : document.toJS();
}
function parseSyntax(content) {
  const lines = new LineCounter();
  const document = parseDocument(content, { ...yamlOptions, prettyErrors: false, lineCounter: lines });
  return { document, lines };
}
function unresolvedAliases(document) {
  const anchors = /* @__PURE__ */ new Set();
  const unresolved = [];
  visit(document, (_, node) => {
    if (isAlias(node)) {
      if (!anchors.has(node.source)) unresolved.push(node);
    } else if (isNode(node) && node.anchor) {
      anchors.add(node.anchor);
    }
  });
  return unresolved.map((node) => {
    const [start, end] = node.range;
    const message = anchors.has(node.source) ? `Alias *${node.source} must follow its anchor` : `Unresolved alias: *${node.source}`;
    return new YAMLParseError([start, end], "BAD_ALIAS", message);
  });
}
function isENOENT(error) {
  return error?.code === "ENOENT";
}
function isTransientRenameError(error) {
  const code = error?.code;
  return code === "EACCES" || code === "EPERM" || code === "EBUSY";
}
function findEntry(entries, id) {
  for (const [index, options] of entries.entries()) {
    if (options.id === id) return [index];
    if (!options.group || !Array.isArray(options.config)) continue;
    const path2 = findEntry(options.config, id);
    if (path2) return [index, "config", ...path2];
  }
}
function findInvalidEntries(entries, prefix = []) {
  return entries.flatMap((options, index) => {
    if (!options || typeof options !== "object" || Array.isArray(options)) return [[...prefix, index]];
    if (!options.group || !Array.isArray(options.config)) return [];
    return findInvalidEntries(options.config, [...prefix, index, "config"]);
  });
}
function seek(document, path2) {
  let node = document.contents;
  let anchor = isNode(node) ? node.range : void 0;
  for (const key of path2) {
    if (isAlias(node)) node = node.resolve(document);
    if (isMap(node)) {
      const pair = node.items.find((pair2) => String(isScalar(pair2.key) ? pair2.key.value : pair2.key) === String(key));
      if (!pair) break;
      node = pair.value;
      if (isNode(pair.key)) anchor = pair.key.range;
    } else if (isSeq(node)) {
      const item = node.items[key];
      if (!isNode(item)) break;
      node = item;
      anchor = item.range;
    } else {
      break;
    }
  }
  return isScalar(node) ? node.range : anchor;
}
var driveLetter, JsExpr, yamlOptions, types, jsonPosition, ConfigFileError, StaleWriteError, RENAME_RETRIES, RENAME_BACKOFF, Include;
var init_src2 = __esm({
  "src/dsh/upstream/include/src/index.ts"() {
    "use strict";
    init_src();
    init_lib2();
    init_lib();
    init_browser();
    init_util();
    init_journal();
    init_patch();
    init_patch();
    driveLetter = /^[A-Za-z]:[\\/]/;
    JsExpr = {
      tag: "tag:yaml.org,2002:js",
      identify: isJsExpr,
      resolve: (source) => ({ __jsExpr: source }),
      // quoted like any other string
      stringify: (item, ctx, onComment, onChompKeep) => {
        const scalar = new Scalar(item.value.__jsExpr);
        return stringifyString(Object.assign(scalar, { type: item.type }), ctx, onComment, onChompKeep);
      }
    };
    yamlOptions = {
      schema: "core",
      customTags: [JsExpr]
    };
    types = {
      ".json": "application/json",
      ".yaml": "application/yaml",
      ".yml": "application/yaml"
    };
    jsonPosition = /\s+at position (\d+)(?: \(line \d+ column \d+\))?$/;
    ConfigFileError = class extends Error {
      constructor(stage, path2, cause, issues = []) {
        super([`failed to ${stage} config file ${path2}`, ...issues.map(({ message, location }) => {
          return `  - ${message} (at ${location.filename}:${location.line}:${location.column})`;
        })].join("\n"), { cause });
        this.stage = stage;
        this.issues = issues;
      }
      stage;
      issues;
      name = "ConfigFileError";
    };
    StaleWriteError = class extends Error {
      name = "StaleWriteError";
    };
    RENAME_RETRIES = 10;
    RENAME_BACKOFF = 20;
    Include = class extends EntryTree {
      constructor(ctx, config) {
        super(ctx);
        this.config = config;
        this.enableLogs = config.enableLogs ?? ctx.fiber.entry?.parent.tree.enableLogs ?? false;
        this.filename = fileURLToPath(process.platform === "win32" && driveLetter.test(this.config.path) ? pathToFileURL(this.config.path) : new URL(this.config.path, this.ctx.baseUrl));
        const ext = extname(this.filename);
        if (!types[ext]) {
          throw new Error(`extension "${ext}" not supported`);
        }
        this.type = types[ext];
        this.ctx.baseUrl = new URL(".", pathToFileURL(this.filename)).href;
        ensureInsertIds(config.patches, (id) => !!this.store[id]);
        ctx.on("internal/update", (config2, next) => {
          if (config2.path !== this.config.path) return next();
          this.config = config2;
          ensureInsertIds(config2.patches, (id) => !!this.store[id]);
          this._scheduleApply();
          return this._applyTask;
        });
      }
      config;
      static inject = ["loader"];
      // Child entries evaluate their expressions against their own injections.
      static [EntryGroup.key] = true;
      filename;
      type;
      /** The last file state we read or wrote. */
      cache;
      /** Tree-side changes that have not reached the file yet. */
      journal = /* @__PURE__ */ new Map();
      /** Where the entries of the applied tree come from. */
      index;
      /** Ids we assigned to entries the file leaves anonymous. */
      anonymous = /* @__PURE__ */ new Map();
      dirtyRead = false;
      dirtyWrite = false;
      _draining;
      /** Only the latest intended tree is ever applied; older ones are skipped. */
      _pendingTree;
      _applyTask;
      _disposed = false;
      _seq = 0;
      persistenceError;
      warn = (format, ...args) => {
        this.ctx[Context.root].logger?.("loader").warn(format, ...args);
      };
      async *[Service.init]() {
        try {
          await this._read();
        } catch (error) {
          const cause = error instanceof ConfigFileError && error.stage === "read" ? error.cause : void 0;
          if (!isENOENT(cause)) throw error;
          if (!this.config.initial) {
            throw new Error(`config file not found: ${this.filename}`);
          }
          const initial = structuredClone(this.config.initial);
          ensureIds(initial, (id) => !!this.store[id]);
          await this._writeText(this.dump(initial));
          await this._read();
        }
        yield () => this.stop();
        await this._applyTask;
      }
      async stop() {
        this._disposed = true;
        this._pendingTree = void 0;
        if (this.journal.size) {
          this.dirtyWrite = true;
          this._drain();
        }
        try {
          await this.flush();
        } finally {
          this.root.stop();
        }
      }
      /**
       * Resolves once every pending read and write has been processed and the
       * tree reflects the outcome. Retries pending writes and rejects while changes remain unsaved.
       */
      async flush() {
        if (this.journal.size && !this._draining) {
          this.dirtyWrite = true;
          this._drain();
        }
        while (this._draining || this._applyTask) {
          await this._draining;
          await this._applyTask;
        }
        if (this.journal.size) {
          throw this.persistenceError ?? new Error(`config file ${this.filename} has ${this.journal.size} unsaved change(s)`);
        }
        this.persistenceError = void 0;
      }
      /** Re-read the file and reconcile the tree with it. */
      refresh() {
        this.dirtyRead = true;
        this._drain();
        return this.flush();
      }
      /** Called synchronously by the loader once a tree-side change is in place. */
      commit(change) {
        this.context.emit("loader/config-update");
        const parent = change.group === this.root ? null : change.group.ctx.fiber.entry.options.id;
        record(this.journal, change, parent);
        this.dirtyWrite = true;
        this._drain();
      }
      _drain() {
        if (this._draining) return;
        this._draining = this._loop().finally(() => {
          this._draining = void 0;
        });
      }
      async _loop() {
        while (this.dirtyRead || this.dirtyWrite) {
          if (this.dirtyRead) {
            this.dirtyRead = false;
            try {
              await this._read();
            } catch (error) {
              this.persistenceError = error;
              this.ctx.logger.warn(error);
              if (this.dirtyRead) continue;
              return;
            }
          }
          if (this.dirtyWrite) {
            this.dirtyWrite = false;
            try {
              await this._write();
            } catch (error) {
              this.persistenceError = error;
              this.ctx.logger.error(error);
            }
          }
        }
      }
      async _read() {
        let content;
        try {
          content = await readFile(this.filename, "utf8");
        } catch (error) {
          throw new ConfigFileError("read", this.filename, error);
        }
        if (content === this.cache?.content) return;
        let data2;
        let syntax;
        if (this.type === "application/yaml") {
          syntax = parseSyntax(content);
          const { document, lines } = syntax;
          const errors = [...document.errors, ...document.warnings, ...unresolvedAliases(document)];
          if (errors.length) {
            const issues = errors.map((error) => ({ message: error.message, location: this._locate(lines, error.pos[0]) }));
            throw new ConfigFileError("parse", this.filename, void 0, issues);
          }
          data2 = document.toJS();
        } else {
          try {
            data2 = JSON.parse(content);
          } catch (error) {
            const match = error instanceof SyntaxError && error.message.match(jsonPosition);
            if (!match) throw new ConfigFileError("parse", this.filename, error);
            const message = error.message.slice(0, match.index);
            const location = this._locate(parseSyntax(content).lines, +match[1]);
            throw new ConfigFileError("parse", this.filename, void 0, [{ message, location }]);
          }
        }
        if (!Array.isArray(data2)) {
          const message = "config file must be a top-level array";
          const { document, lines } = syntax ?? parseSyntax(content);
          const range = document.contents?.range;
          if (!range) throw new ConfigFileError("validate", this.filename, new TypeError(message));
          throw new ConfigFileError("validate", this.filename, void 0, [{ message, location: this._locate(lines, range[0]) }]);
        }
        const invalid6 = findInvalidEntries(data2);
        if (invalid6.length) {
          const { document, lines } = syntax ?? parseSyntax(content);
          const issues = invalid6.map((path2) => {
            const range = seek(document, path2);
            return { message: "entry must be an object", location: this._locate(lines, range?.[0] ?? 0) };
          });
          throw new ConfigFileError("validate", this.filename, void 0, issues);
        }
        this._assignIds(data2);
        if (this.cache) {
          const { index } = applyPatches(data2, this.config.patches);
          const conflicts = reconcile(this.journal, flatten(this.cache.data), flatten(data2), (id, key) => index.fileOwned(id, key));
          for (const { id, reason } of conflicts) {
            this.ctx.logger.error("config conflict in %C: entry %C %s; file wins", this.filename, id, reason);
          }
        }
        this.cache = { content, data: data2, syntax };
        this._scheduleApply();
        if (this.journal.size) this.dirtyWrite = true;
      }
      async _write() {
        if (!this.cache || !this.journal.size) return;
        const current2 = await readFile(this.filename, "utf8").catch((error) => {
          if (isENOENT(error)) return void 0;
          throw error;
        });
        if (current2 === void 0) {
          this.ctx.logger.warn("config file %C is missing, %d pending change(s) kept in memory", this.filename, this.journal.size);
          return;
        }
        if (current2 !== this.cache.content) {
          this.dirtyRead = true;
          this.dirtyWrite = true;
          return;
        }
        const batch = this.journal;
        this.journal = /* @__PURE__ */ new Map();
        const restore = () => {
          for (const [id, record3] of this.journal) merge2(batch, id, record3);
          this.journal = batch;
        };
        const data2 = structuredClone(this.cache.data);
        const patches = structuredClone(this.config.patches ?? []);
        if (routeJournal(batch, data2, patches, this.warn)) {
          this.config = { ...this.config, patches };
          if (this.ctx.fiber.entry) {
            try {
              Promise.resolve(this.ctx.fiber.update(this.config)).catch((error) => {
                this.ctx.logger.error(error);
              });
            } catch (error) {
              this.ctx.logger.error(error);
            }
          } else {
            this.ctx.logger.warn("patches of %C changed at runtime but cannot be persisted", this.filename);
          }
        }
        if (deepEqual(data2, this.cache.data)) {
          this._scheduleApply();
          return;
        }
        const text4 = this.dump(data2);
        try {
          await access(this.filename, constants.W_OK);
        } catch {
          restore();
          this.ctx.logger.warn("config file %C is read-only, %d pending change(s) kept in memory", this.filename, this.journal.size);
          return;
        }
        try {
          await this._writeText(text4, this.cache.content);
        } catch (error) {
          restore();
          if (error instanceof StaleWriteError) {
            this.dirtyRead = true;
            this.dirtyWrite = true;
            return;
          }
          this.ctx.logger.warn("failed to write config file %C, %d pending change(s) kept in memory", this.filename, this.journal.size);
          throw error;
        }
        this.cache = { content: text4, data: data2 };
        this._scheduleApply();
      }
      /**
       * Write through a temp file and a rename, so that no reader ever sees a
       * truncated file. When `expected` is given, the rename (and every retry of
       * it) only goes ahead while the file still holds that content.
       */
      async _writeText(text4, expected) {
        const tmp = join(dirname(this.filename), `.${basename(this.filename)}.${process.pid}.${this._seq++}.tmp`);
        try {
          await writeFile(tmp, text4);
          for (let attempt = 0; ; attempt++) {
            if (expected !== void 0) {
              const current2 = await readFile(this.filename, "utf8").catch((error) => {
                if (isENOENT(error)) return void 0;
                throw error;
              });
              if (current2 !== expected) throw new StaleWriteError();
            }
            try {
              await rename(tmp, this.filename);
              return;
            } catch (error) {
              if (attempt >= RENAME_RETRIES || !isTransientRenameError(error)) throw error;
            }
            await sleep(RENAME_BACKOFF * (attempt + 1));
          }
        } catch (error) {
          await rm(tmp, { force: true }).catch(() => {
          });
          throw error;
        }
      }
      dump(data2) {
        return this.type === "application/yaml" ? stringify3(data2, { ...yamlOptions, singleQuote: true }) : JSON.stringify(data2, null, 2);
      }
      getLocation(id, path2) {
        if (!this.cache || !this.index) return;
        const record3 = this.journal.get(id);
        if (record3?.kind === "remove") return;
        if (path2.length && record3 && String(path2[0]) in record3.changes) return;
        const owner = path2.length ? this.index.key(id, String(path2[0])) : this.index.entry(id);
        if (owner.type === "patch") {
          return this.ctx.fiber.entry?.getLocation(["config", "patches", owner.index, ...path2]);
        } else if (owner.type === "embedded") {
          const prefix2 = findEntry(this.config.patches[owner.index][owner.key], id);
          if (!prefix2) return;
          return this.ctx.fiber.entry?.getLocation(["config", "patches", owner.index, owner.key, ...prefix2, ...path2]);
        }
        const prefix = findEntry(this.cache.data, id);
        if (!prefix) return;
        const { document, lines } = this.cache.syntax ??= parseSyntax(this.cache.content);
        const range = seek(document, [...prefix, ...path2]);
        if (range) return this._locate(lines, range[0]);
      }
      _locate(lines, offset2) {
        const { line, col } = lines.linePos(offset2);
        return { filename: this.filename, line, column: col };
      }
      /**
       * Entries the file leaves anonymous get an id here, before the loader sees
       * them. One that looks exactly like an entry we named on the previous read
       * keeps that id, unless it is already explicitly owned, so editing a
       * neighbor does not restart it; anything else gets a fresh id. Assigned
       * ids stay in memory until the next write.
       */
      _assignIds(data2) {
        const used = /* @__PURE__ */ new Set();
        const collect = (entries) => {
          for (const options of entries) {
            if (options.id) used.add(options.id);
            if (options.group && Array.isArray(options.config)) collect(options.config);
          }
        };
        collect(data2);
        for (const patch of this.config.patches ?? []) {
          if (patch.insert) collect(patch.insert);
        }
        const previous = this.anonymous;
        this.anonymous = /* @__PURE__ */ new Map();
        const assign = (entries, parent) => {
          for (const options of entries) {
            if (!options.id) {
              let id;
              for (const [candidate, info] of previous) {
                if (info.parent !== parent || used.has(candidate) || !deepEqual(info.options, options)) continue;
                id = candidate;
                previous.delete(candidate);
                break;
              }
              if (!id) {
                do {
                  id = Math.random().toString(16).slice(2, 10);
                } while (used.has(id) || this.store[id]);
              }
              used.add(id);
              this.anonymous.set(id, { parent, options: structuredClone(options) });
              const rest = { ...options };
              for (const key of Object.keys(options)) delete options[key];
              Object.assign(options, { id }, rest);
            }
            if (options.group && Array.isArray(options.config)) assign(options.config, options.id);
          }
        };
        assign(data2, null);
      }
      _scheduleApply() {
        if (this._disposed || !this.cache) return;
        const { data: data2, index } = applyPatches(this.cache.data, this.config.patches, this.warn);
        this.index = index;
        this._pendingTree = applyJournal(data2, this.journal, void 0, this.warn);
        this._applyTask ??= (async () => {
          try {
            while (this._pendingTree) {
              const tree = this._pendingTree;
              this._pendingTree = void 0;
              await this.root.update(tree);
            }
          } finally {
            this._applyTask = void 0;
          }
        })();
      }
    };
  }
});

// src/dsh/cordis-api.ts
function rootOf(ctx) {
  return ctx[Context.root];
}
function mountPlugin(ctx, plugin, config) {
  return ctx.registry.plugin(plugin, config);
}
function serviceLayer(ctx) {
  return ctx.reflect;
}
async function settleFiber(fiber) {
  if (typeof fiber.then === "function") await fiber;
  else await fiber.await();
}
function isDisposing(fiber) {
  return fiber.state === FiberState.DISPOSED || fiber.state === FiberState.UNLOADING;
}
var init_cordis_api = __esm({
  "src/dsh/cordis-api.ts"() {
    "use strict";
    init_lib2();
    init_fiber_state();
  }
});

// src/dsh/earlier-line.ts
function isolateTimerNames(isolate2) {
  const out = { ...isolate2 };
  for (const [name, label2] of Object.entries(isolate2)) {
    if (Object.hasOwn(TIMER_NAMES, name)) out[TIMER_NAMES[name]] ??= label2;
  }
  return out;
}
var TIMER_NAMES;
var init_earlier_line = __esm({
  "src/dsh/earlier-line.ts"() {
    "use strict";
    init_cordis_api();
    TIMER_NAMES = Object.freeze({ timer: "std:timer", "std:timer": "timer", "std.timer": "timer" });
  }
});

// src/json.ts
function isJson(value, depth = 0) {
  if (depth > 64) return false;
  if (value === null) return true;
  switch (typeof value) {
    case "boolean":
    case "string":
      return true;
    case "number":
      return Number.isFinite(value);
    case "object": {
      const array = Array.isArray(value);
      if (!array && Object.getPrototypeOf(value) !== Object.prototype && Object.getPrototypeOf(value) !== null) return false;
      const keys = Reflect.ownKeys(value);
      if (array && keys.length !== value.length + 1) return false;
      for (const key of keys) {
        if (array && key === "length") continue;
        if (typeof key !== "string") return false;
        if (array && (!/^(0|[1-9]\d*)$/u.test(key) || Number(key) >= value.length)) return false;
        const descriptor2 = Object.getOwnPropertyDescriptor(value, key);
        if (!descriptor2.enumerable || !("value" in descriptor2) || !isJson(descriptor2.value, depth + 1)) return false;
      }
      return true;
    }
    default:
      return false;
  }
}
var init_json = __esm({
  "src/json.ts"() {
    "use strict";
  }
});

// src/shims/owned.ts
var init_owned = __esm({
  "src/shims/owned.ts"() {
    "use strict";
  }
});

// src/shims/mcp.ts
function normalizeMcp(value) {
  if (!value || typeof value !== "object" || Array.isArray(value) || Object.keys(value).some((k) => k !== "serverName" && k !== "server")) throw new TypeError("MCP needs serverName and server");
  const { serverName, server } = value;
  if (typeof serverName !== "string" || !/^[A-Za-z0-9][A-Za-z0-9_-]{0,31}$/.test(serverName) || !server || Array.isArray(server) || typeof server !== "object" || !isJson(server)) throw new TypeError("MCP definition must be bounded plain JSON");
  for (const key of ["headers", "env"]) if (server[key] !== void 0 && (!server[key] || typeof server[key] !== "object" || Array.isArray(server[key]) || Object.keys(server[key]).length)) throw new TypeError("MCP credentials remain under Rust authentication authority");
  if (typeof server.url === "string") {
    const url = new URL(server.url);
    if (url.username || url.password || url.search || url.hash) throw new TypeError("MCP endpoint credentials and query data remain under Rust authority");
  }
  if (Buffer.byteLength(JSON.stringify(server)) > 64 * 1024) throw new RangeError("MCP definition exceeds 64 KiB");
  return Object.freeze({ serverName, server: structuredClone(server) });
}
var init_mcp = __esm({
  "src/shims/mcp.ts"() {
    "use strict";
    init_json();
    init_owned();
  }
});

// src/dsh/mcp.ts
function refuse(field, reason) {
  throw new Error(`MCP row uses unsupported ${field}; ${reason}`);
}
function seconds(timeout) {
  if (typeof timeout !== "number" || !Number.isInteger(timeout) || timeout < 1e3 || timeout > 864e5 || timeout % 1e3 !== 0) throw new Error("MCP timeout must be whole seconds within Core bounds");
  return timeout / 1e3;
}
function reviewedMcpModule() {
  return {
    name: "codewhale-reviewed-mcp",
    inject: ["mcp"],
    apply(ctx, config) {
      if (!config || Array.isArray(config) || Object.keys(config).some((k) => !["transport", "serverName", "command", "args", "env", "cwd", "url", "headers", "toolCallTimeoutMs", "failOnStartupError", ...Object.keys(CORE_OWNED)].includes(k))) throw new Error("MCP row uses unsupported configuration; Core owns reconnect and instruction bounds");
      for (const [field, check] of Object.entries(CORE_OWNED)) if (config[field] !== void 0) check(config[field]);
      if (typeof config.serverName !== "string") throw new Error("MCP serverName must be literal");
      const options = {};
      if (config.toolCallTimeoutMs !== void 0) options.execute_timeout = seconds(config.toolCallTimeoutMs);
      if (config.startupTimeoutMs !== void 0) options.connect_timeout = seconds(config.startupTimeoutMs);
      if (config.failOnStartupError !== void 0 && typeof config.failOnStartupError !== "boolean") throw new Error("MCP startup gate must be a boolean");
      if (config.failOnStartupError === true) options.required = true;
      let server;
      if (config.transport === "stdio") {
        const cwd = config.cwd ?? "";
        if (typeof cwd !== "string" || cwd !== "" && cwd !== "." && (!cwd || /[\\:\u0000-\u001f]/u.test(cwd) || cwd.split("/").some((p) => !p || p === "." || p === ".."))) throw new Error("MCP cwd must be a reviewed bundle-relative directory");
        server = { type: "stdio", command: config.command, args: config.args ?? [], env: config.env ?? {}, cwd: cwd === "" || cwd === "." ? "source" : `source/${cwd}` };
      } else if (config.transport === "streamable-http" || config.transport === "sse") server = { type: config.transport, url: config.url, headers: config.headers ?? {} };
      else throw new Error("MCP transport must be stdio, streamable-http or sse");
      if (Object.keys(options).length) server.extensions = { "net.codewhale": options };
      ctx.mcp.registerServer(normalizeMcp({ serverName: config.serverName, server }));
    }
  };
}
var RECONNECT, CORE_INSTRUCTION_BYTES, CORE_OWNED;
var init_mcp2 = __esm({
  "src/dsh/mcp.ts"() {
    "use strict";
    init_mcp();
    RECONNECT = { enabled: true, initialDelayMs: 500, maxDelayMs: 3e4, maxAttempts: 10 };
    CORE_INSTRUCTION_BYTES = 4096;
    CORE_OWNED = {
      startupTimeoutMs() {
      },
      closeTimeoutMs(value) {
        if (value !== 5e3) refuse("closeTimeoutMs", "Core owns the close deadline, so only the default 5000 is accepted");
      },
      expandTemplates(value) {
        if (value !== false) refuse("expandTemplates", "Core owns credentials; give the server literal values and sign in through Codewhale");
      },
      maxInstructionBytes(value) {
        if (!Number.isSafeInteger(value) || value < CORE_INSTRUCTION_BYTES) refuse("maxInstructionBytes", `Core limits server instructions to ${CORE_INSTRUCTION_BYTES} bytes and cannot lower that for one server`);
      },
      reconnect(value) {
        if (value === null || typeof value !== "object" || Array.isArray(value) || Object.entries(value).some(([key, entry]) => !Object.hasOwn(RECONNECT, key) || entry !== RECONNECT[key])) refuse("reconnect", "Core owns reconnection, so only the default policy is accepted");
      },
      toolLoading(value) {
        if (value !== "eager") refuse("toolLoading", "Core controls tool loading, so only 'eager' is accepted");
      },
      catalogDescriptionMaxLength(value) {
        if (!Number.isSafeInteger(value) || value < 4) refuse("catalogDescriptionMaxLength", "it must be an integer of at least 4");
      },
      oauth() {
        refuse("oauth", "sign in to the server through Codewhale");
      }
    };
  }
});

// src/shims/skills.ts
function normalizeSkillRoot(value) {
  if (typeof value !== "object" || value === null || Array.isArray(value) || Object.keys(value).some((key) => key !== "path")) throw new TypeError("skill root supports only path");
  const { path: path2 } = value;
  if (typeof path2 !== "string" || !path2 || Buffer.byteLength(path2, "utf8") > 512 || /[\\:\u0000-\u001f\u007f-\u009f]/u.test(path2) || path2.split("/").some((part) => !part || part === "." || part === "..")) {
    throw new TypeError("skill root path must be a bounded bundle-relative path with normal slash-separated components");
  }
  return Object.freeze({ path: path2 });
}
var init_skills = __esm({
  "src/shims/skills.ts"() {
    "use strict";
    init_owned();
  }
});

// src/dsh/skill-filesystem.ts
function reviewedSkillModule() {
  return { name: "codewhale-reviewed-skills", inject: ["skills"], apply(ctx, config) {
    if (!config || Array.isArray(config) || Object.keys(config).some((k) => !["providerName", "includeDefaultRoots", "customSkillDirs", "watch"].includes(k))) throw new Error("filesystem row requires reviewed roots; ambient roots and watcher controls are unsupported");
    if (config.includeDefaultRoots !== false || config.watch !== false) throw new Error("filesystem row must explicitly disable default roots and watchers");
    if (config.providerName !== void 0 && (typeof config.providerName !== "string" || !config.providerName || config.providerName.length > 64)) throw new Error("skill providerName must be bounded");
    if (!Array.isArray(config.customSkillDirs) || !config.customSkillDirs.length || config.customSkillDirs.length > 8) throw new Error("filesystem row needs 1–8 reviewed roots");
    const roots = config.customSkillDirs.map((path2) => normalizeSkillRoot({ path: path2 }));
    const seen = /* @__PURE__ */ new Set();
    for (const { path: path2 } of roots) {
      if (seen.has(path2)) throw new Error("duplicate filesystem root");
      seen.add(path2);
    }
    for (const { path: path2 } of roots) ctx.skills.registerRoot({ path: `source/${path2}` });
  } };
}
var init_skill_filesystem = __esm({
  "src/dsh/skill-filesystem.ts"() {
    "use strict";
    init_skills();
  }
});

// src/dsh/canonical-path.ts
import { realpathSync } from "node:fs";
import { posix, win32 } from "node:path";
function canonicalPath(path2, platform = process.platform) {
  if (platform !== "win32") return realpathSync(path2);
  try {
    return stripVerbatim(realpathSync.native(path2), platform);
  } catch (error) {
    const code = error && typeof error === "object" && "code" in error ? error.code : void 0;
    if (code === "EPERM" || code === "EACCES") {
      return stripVerbatim(win32.normalize(path2), platform);
    }
    throw error;
  }
}
function stripVerbatim(path2, platform = process.platform) {
  if (platform !== "win32") return path2;
  if (/^[\\/]{2}\?[\\/]UNC[\\/]/i.test(path2)) return `\\\\${path2.slice(8)}`;
  if (/^[\\/]{2}\?[\\/]/.test(path2)) return path2.slice(4);
  return path2;
}
function pathKey(path2, platform = process.platform) {
  if (platform !== "win32") return posix.normalize(path2);
  return win32.normalize(stripVerbatim(path2, platform)).toLowerCase();
}
function samePath(a, b, platform = process.platform) {
  return pathKey(a, platform) === pathKey(b, platform);
}
function insideKey(root, target, platform = process.platform) {
  const path2 = platform === "win32" ? win32 : posix;
  const inside = path2.relative(stripVerbatim(root, platform), stripVerbatim(target, platform));
  if (inside === ".." || inside.startsWith(`..${path2.sep}`) || path2.isAbsolute(inside)) return void 0;
  return platform === "win32" ? inside.split(win32.sep).join("/") : inside;
}
function isUnlinkedInside(root, key, target, platform = process.platform) {
  let canonicalRoot, canonicalTarget;
  try {
    canonicalRoot = canonicalPath(root, platform);
    canonicalTarget = canonicalPath(target, platform);
  } catch {
    return false;
  }
  return unlinkedKeyMatches(canonicalRoot, key, canonicalTarget, platform);
}
function unlinkedKeyMatches(canonicalRoot, key, canonicalTarget, platform = process.platform) {
  if (!key || key.split("/").some((part) => !part || part === "." || part === "..")) return false;
  const path2 = platform === "win32" ? win32 : posix;
  return samePath(path2.join(stripVerbatim(canonicalRoot, platform), ...key.split("/")), canonicalTarget, platform);
}
var init_canonical_path = __esm({
  "src/dsh/canonical-path.ts"() {
    "use strict";
  }
});

// src/dsh/upstream/hooks/hook-protocol/src/matcher.ts
function isMatchAll(matcher) {
  return matcher === void 0 || matcher === "" || matcher === "*";
}
function compileRegex(pattern2) {
  try {
    return new RegExp(pattern2);
  } catch (_syntaxError) {
    return void 0;
  }
}
function matcherDiagnostic(matcher, mode) {
  if (isMatchAll(matcher)) return void 0;
  const pattern2 = matcher;
  if (mode === "claude-code" && CLAUDE_LITERAL.test(pattern2)) return void 0;
  return compileRegex(pattern2) === void 0 ? `invalid ${mode} regex matcher ${JSON.stringify(pattern2)}` : void 0;
}
var CLAUDE_LITERAL;
var init_matcher = __esm({
  "src/dsh/upstream/hooks/hook-protocol/src/matcher.ts"() {
    "use strict";
    CLAUDE_LITERAL = /^[A-Za-z0-9_|]+$/;
  }
});

// src/dsh/upstream/hooks/hooks-claude-code/src/config.ts
function asObject(value) {
  return typeof value === "object" && value !== null && !Array.isArray(value) ? value : void 0;
}
function substituteCommand(command, vars) {
  let out = command;
  if (vars.pluginRoot !== void 0) out = out.split("${CLAUDE_PLUGIN_ROOT}").join(vars.pluginRoot);
  if (vars.projectDir !== void 0) out = out.split("${CLAUDE_PROJECT_DIR}").join(vars.projectDir);
  return out;
}
function parseClaudeCodeConfig(raw, vars = {}) {
  const config = {};
  const skipped = [];
  const root = asObject(raw);
  const hooksMap = root ? asObject(root.hooks) ?? root : void 0;
  if (!hooksMap) return { config, skipped };
  for (const event of CLAUDE_EVENTS) {
    const rawGroups = hooksMap[event];
    if (!Array.isArray(rawGroups)) continue;
    const groups = [];
    for (const rawGroup of rawGroups) {
      const group = asObject(rawGroup);
      if (!group || !Array.isArray(group.hooks)) continue;
      const commands = [];
      for (const rawHook of group.hooks) {
        const hook = asObject(rawHook);
        if (!hook) continue;
        const type = typeof hook.type === "string" ? hook.type : "command";
        if (type !== "command") {
          skipped.push({ event, type });
          continue;
        }
        if (typeof hook.command !== "string") continue;
        commands.push({
          command: substituteCommand(hook.command, vars),
          ...typeof hook.timeout === "number" ? { timeoutSec: hook.timeout } : {}
        });
      }
      if (commands.length === 0) continue;
      const matcher = event === "UserPromptSubmit" || event === "Stop" ? void 0 : typeof group.matcher === "string" ? group.matcher : void 0;
      const diagnostic = matcherDiagnostic(matcher, "claude-code");
      if (diagnostic !== void 0) throw new SyntaxError(`${diagnostic} on event ${JSON.stringify(event)}`);
      groups.push({
        ...matcher !== void 0 ? { matcher } : {},
        hooks: commands
      });
    }
    if (groups.length > 0) config[event] = groups;
  }
  return { config, skipped };
}
var CLAUDE_EVENTS;
var init_config = __esm({
  "src/dsh/upstream/hooks/hooks-claude-code/src/config.ts"() {
    "use strict";
    init_matcher();
    CLAUDE_EVENTS = [
      "SessionStart",
      "UserPromptSubmit",
      "PreToolUse",
      "PostToolUse",
      "Stop",
      "SubagentStart",
      "SubagentStop"
    ];
  }
});

// src/dsh/upstream/hooks/hooks-codex/src/config.ts
function asObject2(value) {
  return typeof value === "object" && value !== null && !Array.isArray(value) ? value : void 0;
}
function parseCodexConfig(raw) {
  const config = {};
  const skipped = [];
  const root = asObject2(raw);
  const hooksMap = root ? asObject2(root.hooks) ?? root : void 0;
  if (!hooksMap) return { config, skipped };
  for (const event of CODEX_EVENTS) {
    const rawGroups = hooksMap[event];
    if (!Array.isArray(rawGroups)) continue;
    const groups = [];
    for (const rawGroup of rawGroups) {
      const group = asObject2(rawGroup);
      if (!group || !Array.isArray(group.hooks)) continue;
      const commands = [];
      for (const rawHook of group.hooks) {
        const hook = asObject2(rawHook);
        if (!hook) continue;
        const type = typeof hook.type === "string" ? hook.type : "command";
        if (type !== "command") {
          skipped.push({ event, reason: `unsupported "${type}" hook` });
          continue;
        }
        if (hook.async === true) {
          skipped.push({ event, reason: "async hook" });
          continue;
        }
        if (typeof hook.command !== "string") continue;
        const timeout = typeof hook.timeout === "number" ? hook.timeout : typeof hook.timeoutSec === "number" ? hook.timeoutSec : void 0;
        commands.push({ command: hook.command, ...timeout !== void 0 ? { timeoutSec: timeout } : {} });
      }
      if (commands.length === 0) continue;
      const matcher = event === "UserPromptSubmit" || event === "Stop" ? void 0 : typeof group.matcher === "string" ? group.matcher : void 0;
      const diagnostic = matcherDiagnostic(matcher, "codex");
      if (diagnostic !== void 0) throw new SyntaxError(`${diagnostic} on event ${JSON.stringify(event)}`);
      groups.push({ ...matcher !== void 0 ? { matcher } : {}, hooks: commands });
    }
    if (groups.length > 0) config[event] = groups;
  }
  return { config, skipped };
}
var CODEX_EVENTS;
var init_config2 = __esm({
  "src/dsh/upstream/hooks/hooks-codex/src/config.ts"() {
    "use strict";
    init_matcher();
    CODEX_EVENTS = ["PreToolUse", "PostToolUse", "SessionStart", "UserPromptSubmit", "Stop"];
  }
});

// src/dsh/shell-hooks.ts
import { createHash } from "node:crypto";
import { readFileSync, lstatSync } from "node:fs";
import { resolve, relative, isAbsolute, sep } from "node:path";
function reviewedHookModule(dialect, root, files) {
  return { name: `hooks-${dialect}`, inject: ["shellHooks"], apply(ctx, config) {
    if (!config || typeof config.configPath !== "string") throw new Error("hook bridge needs its reviewed configPath");
    const path2 = resolve(root, config.configPath);
    const inside = relative(root, path2).split(sep).join("/");
    if (!inside || inside.startsWith("../") || isAbsolute(inside) || !files[inside] || !isUnlinkedInside(root, inside, path2) || !lstatSync(path2).isFile()) throw new Error("hook config is absent from the reviewed regular-file closure");
    const bytes = readFileSync(path2);
    if (bytes.length > 1024 * 1024 || createHash("sha256").update(bytes).digest("hex") !== files[inside]) throw new Error("hook config changed after review or exceeds 1 MiB");
    if (config.projectDir !== void 0) throw new Error("explicit projectDir is unsupported; each process uses its current core workspace");
    if (config.pluginRoot !== void 0 && config.pluginRoot !== "." && config.pluginRoot !== root) throw new Error("pluginRoot must be this reviewed bundle root");
    const raw = JSON.parse(bytes.toString("utf8"));
    const parsed = dialect === "claude-code" ? parseClaudeCodeConfig(raw, { pluginRoot: root }) : parseCodexConfig(raw);
    if (parsed.skipped.length) throw new Error("hook config contains unsupported non-command or asynchronous hooks");
    let count = 0;
    for (const [point, groups] of Object.entries(parsed.config)) {
      if (point === "Stop") ctx.logger.warn("Stop runs at the core TurnEnd observer; forced continuation is unsupported");
      for (const group of groups) for (const hook of group.hooks) {
        if (++count > 128) throw new Error("hook bridge exceeds 128 commands");
        const seconds2 = hook.timeoutSec ?? (config.defaultTimeoutMs ?? 6e5) / 1e3;
        if (!Number.isSafeInteger(seconds2) || seconds2 < 1 || seconds2 > 86400) throw new Error("hook timeout must be 1–86400 whole seconds");
        ctx.shellHooks.register({ dialect, point, ...group.matcher === void 0 ? {} : { matcher: group.matcher }, hook: { event: EVENTS[point], command: hook.command, timeout_secs: seconds2, background: false, continue_on_error: false, name: `${dialect}:${point}:${count}` } });
      }
    }
    if (count === 0) throw new Error("reviewed hook config has no supported command hooks");
  } };
}
var EVENTS;
var init_shell_hooks = __esm({
  "src/dsh/shell-hooks.ts"() {
    "use strict";
    init_canonical_path();
    init_canonical_path();
    init_config();
    init_config2();
    EVENTS = { SessionStart: "session_start", UserPromptSubmit: "message_submit", PreToolUse: "tool_call_before", PostToolUse: "tool_call_after", Stop: "turn_end", SubagentStart: "subagent_spawn", SubagentStop: "subagent_complete" };
  }
});

// src/runtime.ts
import * as nodeModule from "node:module";
var require2, RUNTIME;
var init_runtime = __esm({
  "src/runtime.ts"() {
    "use strict";
    require2 = nodeModule.createRequire(import.meta.url);
    RUNTIME = typeof process.versions.bun === "string" ? { name: "bun", version: process.versions.bun } : { name: "node", version: process.versions.node };
  }
});

// node_modules/acorn/dist/acorn.mjs
function isInAstralSet(code, set3) {
  var pos = 65536;
  for (var i2 = 0; i2 < set3.length; i2 += 2) {
    pos += set3[i2];
    if (pos > code) {
      return false;
    }
    pos += set3[i2 + 1];
    if (pos >= code) {
      return true;
    }
  }
  return false;
}
function isIdentifierStart(code, astral) {
  if (code < 65) {
    return code === 36;
  }
  if (code < 91) {
    return true;
  }
  if (code < 97) {
    return code === 95;
  }
  if (code < 123) {
    return true;
  }
  if (code <= 65535) {
    return code >= 170 && nonASCIIidentifierStart.test(String.fromCharCode(code));
  }
  if (astral === false) {
    return false;
  }
  return isInAstralSet(code, astralIdentifierStartCodes);
}
function isIdentifierChar(code, astral) {
  if (code < 48) {
    return code === 36;
  }
  if (code < 58) {
    return true;
  }
  if (code < 65) {
    return false;
  }
  if (code < 91) {
    return true;
  }
  if (code < 97) {
    return code === 95;
  }
  if (code < 123) {
    return true;
  }
  if (code <= 65535) {
    return code >= 170 && nonASCIIidentifier.test(String.fromCharCode(code));
  }
  if (astral === false) {
    return false;
  }
  return isInAstralSet(code, astralIdentifierStartCodes) || isInAstralSet(code, astralIdentifierCodes);
}
function binop(name, prec) {
  return new TokenType(name, { beforeExpr: true, binop: prec });
}
function kw(name, options) {
  if (options === void 0) options = {};
  options.keyword = name;
  return keywords[name] = new TokenType(name, options);
}
function isNewLine(code) {
  return code === 10 || code === 13 || code === 8232 || code === 8233;
}
function nextLineBreak(code, from2, end) {
  if (end === void 0) end = code.length;
  for (var i2 = from2; i2 < end; i2++) {
    var next = code.charCodeAt(i2);
    if (isNewLine(next)) {
      return i2 < end - 1 && next === 13 && code.charCodeAt(i2 + 1) === 10 ? i2 + 2 : i2 + 1;
    }
  }
  return -1;
}
function wordsRegexp(words) {
  return regexpCache[words] || (regexpCache[words] = new RegExp("^(?:" + words.replace(/ /g, "|") + ")$"));
}
function codePointToString(code) {
  if (code <= 65535) {
    return String.fromCharCode(code);
  }
  code -= 65536;
  return String.fromCharCode((code >> 10) + 55296, (code & 1023) + 56320);
}
function getLineInfo(input, offset2) {
  for (var line = 1, cur = 0; ; ) {
    var nextBreak = nextLineBreak(input, cur, offset2);
    if (nextBreak < 0) {
      return new Position(line, offset2 - cur);
    }
    ++line;
    cur = nextBreak;
  }
}
function getOptions(opts) {
  var options = {};
  for (var opt in defaultOptions) {
    options[opt] = opts && hasOwn(opts, opt) ? opts[opt] : defaultOptions[opt];
  }
  if (options.ecmaVersion === "latest") {
    options.ecmaVersion = 1e8;
  } else if (options.ecmaVersion == null) {
    if (!warnedAboutEcmaVersion && typeof console === "object" && console.warn) {
      warnedAboutEcmaVersion = true;
      console.warn("Since Acorn 8.0.0, options.ecmaVersion is required.\nDefaulting to 2020, but this will stop working in the future.");
    }
    options.ecmaVersion = 11;
  } else if (options.ecmaVersion >= 2015) {
    options.ecmaVersion -= 2009;
  }
  if (options.allowReserved == null) {
    options.allowReserved = options.ecmaVersion < 5;
  }
  if (!opts || opts.allowHashBang == null) {
    options.allowHashBang = options.ecmaVersion >= 14;
  }
  if (isArray(options.onToken)) {
    var tokens = options.onToken;
    options.onToken = function(token) {
      return tokens.push(token);
    };
  }
  if (isArray(options.onComment)) {
    options.onComment = pushComment(options, options.onComment);
  }
  if (options.sourceType === "commonjs" && options.allowAwaitOutsideFunction) {
    throw new Error("Cannot use allowAwaitOutsideFunction with sourceType: commonjs");
  }
  return options;
}
function pushComment(options, array) {
  return function(block, text4, start, end, startLoc, endLoc) {
    var comment = {
      type: block ? "Block" : "Line",
      value: text4,
      start,
      end
    };
    if (options.locations) {
      comment.loc = new SourceLocation(this, startLoc, endLoc);
    }
    if (options.ranges) {
      comment.range = [start, end];
    }
    array.push(comment);
  };
}
function functionFlags(async, generator) {
  return SCOPE_FUNCTION | (async ? SCOPE_ASYNC : 0) | (generator ? SCOPE_GENERATOR : 0);
}
function isPrivateNameConflicted(privateNameMap, element) {
  var name = element.key.name;
  var curr = privateNameMap[name];
  var next = "true";
  if (element.type === "MethodDefinition" && (element.kind === "get" || element.kind === "set")) {
    next = (element.static ? "s" : "i") + element.kind;
  }
  if (curr === "iget" && next === "iset" || curr === "iset" && next === "iget" || curr === "sget" && next === "sset" || curr === "sset" && next === "sget") {
    privateNameMap[name] = "true";
    return false;
  } else if (!curr) {
    privateNameMap[name] = next;
    return false;
  } else {
    return true;
  }
}
function checkKeyName(node, name) {
  var computed = node.computed;
  var key = node.key;
  return !computed && (key.type === "Identifier" && key.name === name || key.type === "Literal" && key.value === name);
}
function isLocalVariableAccess(node) {
  return node.type === "Identifier" || node.type === "ParenthesizedExpression" && isLocalVariableAccess(node.expression);
}
function isPrivateFieldAccess(node) {
  return node.type === "MemberExpression" && node.property.type === "PrivateIdentifier" || node.type === "ChainExpression" && isPrivateFieldAccess(node.expression) || node.type === "ParenthesizedExpression" && isPrivateFieldAccess(node.expression);
}
function finishNodeAt(node, type, pos, loc) {
  node.type = type;
  node.end = pos;
  if (this.options.locations) {
    node.loc.end = loc;
  }
  if (this.options.ranges) {
    node.range[1] = pos;
  }
  return node;
}
function buildUnicodeData(ecmaVersion2) {
  var d = data[ecmaVersion2] = {
    binary: wordsRegexp(unicodeBinaryProperties[ecmaVersion2] + " " + unicodeGeneralCategoryValues),
    binaryOfStrings: wordsRegexp(unicodeBinaryPropertiesOfStrings[ecmaVersion2]),
    nonBinary: {
      General_Category: wordsRegexp(unicodeGeneralCategoryValues),
      Script: wordsRegexp(unicodeScriptValues[ecmaVersion2])
    }
  };
  d.nonBinary.Script_Extensions = d.nonBinary.Script;
  d.nonBinary.gc = d.nonBinary.General_Category;
  d.nonBinary.sc = d.nonBinary.Script;
  d.nonBinary.scx = d.nonBinary.Script_Extensions;
}
function hasProp(obj) {
  for (var _ in obj) {
    return true;
  }
  return false;
}
function isRegularExpressionModifier(ch) {
  return ch === 105 || ch === 109 || ch === 115;
}
function isSyntaxCharacter(ch) {
  return ch === 36 || ch >= 40 && ch <= 43 || ch === 46 || ch === 63 || ch >= 91 && ch <= 94 || ch >= 123 && ch <= 125;
}
function isRegExpIdentifierStart(ch) {
  return isIdentifierStart(ch, true) || ch === 36 || ch === 95;
}
function isRegExpIdentifierPart(ch) {
  return isIdentifierChar(ch, true) || ch === 36 || ch === 95 || ch === 8204 || ch === 8205;
}
function isControlLetter(ch) {
  return ch >= 65 && ch <= 90 || ch >= 97 && ch <= 122;
}
function isValidUnicode(ch) {
  return ch >= 0 && ch <= 1114111;
}
function isCharacterClassEscape(ch) {
  return ch === 100 || ch === 68 || ch === 115 || ch === 83 || ch === 119 || ch === 87;
}
function isUnicodePropertyNameCharacter(ch) {
  return isControlLetter(ch) || ch === 95;
}
function isUnicodePropertyValueCharacter(ch) {
  return isUnicodePropertyNameCharacter(ch) || isDecimalDigit(ch);
}
function isClassSetReservedDoublePunctuatorCharacter(ch) {
  return ch === 33 || ch >= 35 && ch <= 38 || ch >= 42 && ch <= 44 || ch === 46 || ch >= 58 && ch <= 64 || ch === 94 || ch === 96 || ch === 126;
}
function isClassSetSyntaxCharacter(ch) {
  return ch === 40 || ch === 41 || ch === 45 || ch === 47 || ch >= 91 && ch <= 93 || ch >= 123 && ch <= 125;
}
function isClassSetReservedPunctuator(ch) {
  return ch === 33 || ch === 35 || ch === 37 || ch === 38 || ch === 44 || ch === 45 || ch >= 58 && ch <= 62 || ch === 64 || ch === 96 || ch === 126;
}
function isDecimalDigit(ch) {
  return ch >= 48 && ch <= 57;
}
function isHexDigit(ch) {
  return ch >= 48 && ch <= 57 || ch >= 65 && ch <= 70 || ch >= 97 && ch <= 102;
}
function hexToInt(ch) {
  if (ch >= 65 && ch <= 70) {
    return 10 + (ch - 65);
  }
  if (ch >= 97 && ch <= 102) {
    return 10 + (ch - 97);
  }
  return ch - 48;
}
function isOctalDigit(ch) {
  return ch >= 48 && ch <= 55;
}
function stringToNumber(str, isLegacyOctalNumericLiteral) {
  if (isLegacyOctalNumericLiteral) {
    return parseInt(str, 8);
  }
  return parseFloat(str.replace(/_/g, ""));
}
function stringToBigInt(str) {
  if (typeof BigInt !== "function") {
    return null;
  }
  return BigInt(str.replace(/_/g, ""));
}
var astralIdentifierCodes, astralIdentifierStartCodes, nonASCIIidentifierChars, nonASCIIidentifierStartChars, reservedWords, ecma5AndLessKeywords, keywords$1, keywordRelationalOperator, nonASCIIidentifierStart, nonASCIIidentifier, TokenType, beforeExpr, startsExpr, keywords, types$1, lineBreak, lineBreakG, nonASCIIwhitespace, skipWhiteSpace, ref, hasOwnProperty, toString, hasOwn, isArray, regexpCache, loneSurrogate, Position, SourceLocation, defaultOptions, warnedAboutEcmaVersion, SCOPE_TOP, SCOPE_FUNCTION, SCOPE_ASYNC, SCOPE_GENERATOR, SCOPE_ARROW, SCOPE_SIMPLE_CATCH, SCOPE_SUPER, SCOPE_DIRECT_SUPER, SCOPE_CLASS_STATIC_BLOCK, SCOPE_CLASS_FIELD_INIT, SCOPE_SWITCH, SCOPE_VAR, BIND_NONE, BIND_VAR, BIND_LEXICAL, BIND_FUNCTION, BIND_SIMPLE_CATCH, BIND_OUTSIDE, Parser2, prototypeAccessors, pp$9, literal, DestructuringErrors, pp$8, loopLabel, switchLabel, empty$1, FUNC_STATEMENT, FUNC_HANGING_STATEMENT, FUNC_NULLABLE_ID, pp$7, TokContext, types2, pp$6, pp$5, empty, pp$4, pp$3, Scope, Node, pp$2, scriptValuesAddedInUnicode, ecma9BinaryProperties, ecma10BinaryProperties, ecma11BinaryProperties, ecma12BinaryProperties, ecma13BinaryProperties, ecma14BinaryProperties, unicodeBinaryProperties, ecma14BinaryPropertiesOfStrings, unicodeBinaryPropertiesOfStrings, unicodeGeneralCategoryValues, ecma9ScriptValues, ecma10ScriptValues, ecma11ScriptValues, ecma12ScriptValues, ecma13ScriptValues, ecma14ScriptValues, unicodeScriptValues, data, ecmaVersion, i, list, pp$1, BranchID, RegExpValidationState, CharSetNone, CharSetOk, CharSetString, Token, pp, INVALID_TEMPLATE_ESCAPE_ERROR, version;
var init_acorn = __esm({
  "node_modules/acorn/dist/acorn.mjs"() {
    astralIdentifierCodes = [509, 0, 227, 0, 150, 4, 294, 9, 1368, 2, 2, 1, 6, 3, 41, 2, 5, 0, 166, 1, 574, 3, 9, 9, 7, 9, 32, 4, 318, 1, 78, 5, 71, 10, 50, 3, 123, 2, 54, 14, 32, 10, 3, 1, 11, 3, 46, 10, 8, 0, 46, 9, 7, 2, 37, 13, 2, 9, 6, 1, 45, 0, 13, 2, 49, 13, 9, 3, 2, 11, 83, 11, 7, 0, 3, 0, 158, 11, 6, 9, 7, 3, 56, 1, 2, 6, 3, 1, 3, 2, 10, 0, 11, 1, 3, 6, 4, 4, 68, 8, 2, 0, 3, 0, 2, 3, 2, 4, 2, 0, 15, 1, 83, 17, 10, 9, 5, 0, 82, 19, 13, 9, 214, 6, 3, 8, 28, 1, 83, 16, 16, 9, 82, 12, 9, 9, 7, 19, 58, 14, 5, 9, 243, 14, 166, 9, 71, 5, 2, 1, 3, 3, 2, 0, 2, 1, 13, 9, 120, 6, 3, 6, 4, 0, 29, 9, 41, 6, 2, 3, 9, 0, 10, 10, 47, 15, 199, 7, 137, 9, 54, 7, 2, 7, 17, 9, 57, 21, 2, 13, 123, 5, 4, 0, 2, 1, 2, 6, 2, 0, 9, 9, 49, 4, 2, 1, 2, 4, 9, 9, 55, 9, 266, 3, 10, 1, 2, 0, 49, 6, 4, 4, 14, 10, 5350, 0, 7, 14, 11465, 27, 2343, 9, 87, 9, 39, 4, 60, 6, 26, 9, 535, 9, 470, 0, 2, 54, 8, 3, 82, 0, 12, 1, 19628, 1, 4178, 9, 519, 45, 3, 22, 543, 4, 4, 5, 9, 7, 3, 6, 31, 3, 149, 2, 1418, 49, 513, 54, 5, 49, 9, 0, 15, 0, 23, 4, 2, 14, 1361, 6, 2, 16, 3, 6, 2, 1, 2, 4, 101, 0, 161, 6, 10, 9, 357, 0, 62, 13, 499, 13, 245, 1, 2, 9, 233, 0, 3, 0, 8, 1, 6, 0, 475, 6, 110, 6, 6, 9, 4759, 9, 787719, 239];
    astralIdentifierStartCodes = [0, 11, 2, 25, 2, 18, 2, 1, 2, 14, 3, 13, 35, 122, 70, 52, 268, 28, 4, 48, 48, 31, 14, 29, 6, 37, 11, 29, 3, 35, 5, 7, 2, 4, 43, 157, 19, 35, 5, 35, 5, 39, 9, 51, 13, 10, 2, 14, 2, 6, 2, 1, 2, 10, 2, 14, 2, 6, 2, 1, 4, 51, 13, 310, 10, 21, 11, 7, 25, 5, 2, 41, 2, 8, 70, 5, 3, 0, 2, 43, 2, 1, 4, 0, 3, 22, 11, 22, 10, 30, 66, 18, 2, 1, 11, 21, 11, 25, 7, 25, 39, 55, 7, 1, 65, 0, 16, 3, 2, 2, 2, 28, 43, 28, 4, 28, 36, 7, 2, 27, 28, 53, 11, 21, 11, 18, 14, 17, 111, 72, 56, 50, 14, 50, 14, 35, 39, 27, 10, 22, 251, 41, 7, 1, 17, 5, 57, 28, 11, 0, 9, 21, 43, 17, 47, 20, 28, 22, 13, 52, 58, 1, 3, 0, 14, 44, 33, 24, 27, 35, 30, 0, 3, 0, 9, 34, 4, 0, 13, 47, 15, 3, 22, 0, 2, 0, 36, 17, 2, 24, 20, 1, 64, 6, 2, 0, 2, 3, 2, 14, 2, 9, 8, 46, 39, 7, 3, 1, 3, 21, 2, 6, 2, 1, 2, 4, 4, 0, 19, 0, 13, 4, 31, 9, 2, 0, 3, 0, 2, 37, 2, 0, 26, 0, 2, 0, 45, 52, 19, 3, 21, 2, 31, 47, 21, 1, 2, 0, 185, 46, 42, 3, 37, 47, 21, 0, 60, 42, 14, 0, 72, 26, 38, 6, 186, 43, 117, 63, 32, 7, 3, 0, 3, 7, 2, 1, 2, 23, 16, 0, 2, 0, 95, 7, 3, 38, 17, 0, 2, 0, 29, 0, 11, 39, 8, 0, 22, 0, 12, 45, 20, 0, 19, 72, 200, 32, 32, 8, 2, 36, 18, 0, 50, 29, 113, 6, 2, 1, 2, 37, 22, 0, 26, 5, 2, 1, 2, 31, 15, 0, 24, 43, 261, 18, 16, 0, 2, 12, 2, 33, 125, 0, 80, 921, 103, 110, 18, 195, 2637, 96, 16, 1071, 18, 5, 26, 3994, 6, 582, 6842, 29, 1763, 568, 8, 30, 18, 78, 18, 29, 19, 47, 17, 3, 32, 20, 6, 18, 433, 44, 212, 63, 33, 24, 3, 24, 45, 74, 6, 0, 67, 12, 65, 1, 2, 0, 15, 4, 10, 7381, 42, 31, 98, 114, 8702, 3, 2, 6, 2, 1, 2, 290, 16, 0, 30, 2, 3, 0, 15, 3, 9, 395, 2309, 106, 6, 12, 4, 8, 8, 9, 5991, 84, 2, 70, 2, 1, 3, 0, 3, 1, 3, 3, 2, 11, 2, 0, 2, 6, 2, 64, 2, 3, 3, 7, 2, 6, 2, 27, 2, 3, 2, 4, 2, 0, 4, 6, 2, 339, 3, 24, 2, 24, 2, 30, 2, 24, 2, 30, 2, 24, 2, 30, 2, 24, 2, 30, 2, 24, 2, 7, 1845, 30, 7, 5, 262, 61, 147, 44, 11, 6, 17, 0, 322, 29, 19, 43, 485, 27, 229, 29, 3, 0, 208, 30, 2, 2, 2, 1, 2, 6, 3, 4, 10, 1, 225, 6, 2, 3, 2, 1, 2, 14, 2, 196, 60, 67, 8, 0, 1205, 3, 2, 26, 2, 1, 2, 0, 3, 0, 2, 9, 2, 3, 2, 0, 2, 0, 7, 0, 5, 0, 2, 0, 2, 0, 2, 2, 2, 1, 2, 0, 3, 0, 2, 0, 2, 0, 2, 0, 2, 0, 2, 1, 2, 0, 3, 3, 2, 6, 2, 3, 2, 3, 2, 0, 2, 9, 2, 16, 6, 2, 2, 4, 2, 16, 4421, 42719, 33, 4381, 3, 5773, 3, 7472, 16, 621, 2467, 541, 1507, 4938, 6, 8489];
    nonASCIIidentifierChars = "‌‍·̀-ͯ·҃-֑҇-ׇֽֿׁׂׅׄؐ-ًؚ-٩ٰۖ-ۜ۟-۪ۤۧۨ-ۭ۰-۹ܑܰ-݊ަ-ް߀-߉߫-߽߳ࠖ-࠙ࠛ-ࠣࠥ-ࠧࠩ-࡙࠭-࡛ࢗ-࢟࣊-ࣣ࣡-ःऺ-़ा-ॏ॑-ॗॢॣ०-९ঁ-ঃ়া-ৄেৈো-্ৗৢৣ০-৯৾ਁ-ਃ਼ਾ-ੂੇੈੋ-੍ੑ੦-ੱੵઁ-ઃ઼ા-ૅે-ૉો-્ૢૣ૦-૯ૺ-૿ଁ-ଃ଼ା-ୄେୈୋ-୍୕-ୗୢୣ୦-୯ஂா-ூெ-ைொ-்ௗ௦-௯ఀ-ఄ఼ా-ౄె-ైొ-్ౕౖౢౣ౦-౯ಁ-ಃ಼ಾ-ೄೆ-ೈೊ-್ೕೖೢೣ೦-೯ೳഀ-ഃ഻഼ാ-ൄെ-ൈൊ-്ൗൢൣ൦-൯ඁ-ඃ්ා-ුූෘ-ෟ෦-෯ෲෳัิ-ฺ็-๎๐-๙ັິ-ຼ່-໎໐-໙༘༙༠-༩༹༵༷༾༿ཱ-྄྆྇ྍ-ྗྙ-ྼ࿆ါ-ှ၀-၉ၖ-ၙၞ-ၠၢ-ၤၧ-ၭၱ-ၴႂ-ႍႏ-ႝ፝-፟፩-፱ᜒ-᜕ᜲ-᜴ᝒᝓᝲᝳ឴-៓៝០-៩᠋-᠍᠏-᠙ᢩᤠ-ᤫᤰ-᤻᥆-᥏᧐-᧚ᨗ-ᨛᩕ-ᩞ᩠-᩿᩼-᪉᪐-᪙᪰-᪽ᪿ-᫝᫠-᫫ᬀ-ᬄ᬴-᭄᭐-᭙᭫-᭳ᮀ-ᮂᮡ-ᮭ᮰-᮹᯦-᯳ᰤ-᰷᱀-᱉᱐-᱙᳐-᳔᳒-᳨᳭᳴᳷-᳹᷀-᷿‌‍‿⁀⁔⃐-⃥⃜⃡-⃰⳯-⵿⳱ⷠ-〪ⷿ-゙゚〯・꘠-꘩꙯ꙴ-꙽ꚞꚟ꛰꛱ꠂ꠆ꠋꠣ-ꠧ꠬ꢀꢁꢴ-ꣅ꣐-꣙꣠-꣱ꣿ-꤉ꤦ-꤭ꥇ-꥓ꦀ-ꦃ꦳-꧀꧐-꧙ꧥ꧰-꧹ꨩ-ꨶꩃꩌꩍ꩐-꩙ꩻ-ꩽꪰꪲ-ꪴꪷꪸꪾ꪿꫁ꫫ-ꫯꫵ꫶ꯣ-ꯪ꯬꯭꯰-꯹ﬞ︀-️︠-︯︳︴﹍-﹏０-９＿･";
    nonASCIIidentifierStartChars = "ªµºÀ-ÖØ-öø-ˁˆ-ˑˠ-ˤˬˮͰ-ʹͶͷͺ-ͽͿΆΈ-ΊΌΎ-ΡΣ-ϵϷ-ҁҊ-ԯԱ-Ֆՙՠ-ֈא-תׯ-ײؠ-يٮٯٱ-ۓەۥۦۮۯۺ-ۼۿܐܒ-ܯݍ-ޥޱߊ-ߪߴߵߺࠀ-ࠕࠚࠤࠨࡀ-ࡘࡠ-ࡪࡰ-ࢇࢉ-࢏ࢠ-ࣉऄ-हऽॐक़-ॡॱ-ঀঅ-ঌএঐও-নপ-রলশ-হঽৎড়ঢ়য়-ৡৰৱৼਅ-ਊਏਐਓ-ਨਪ-ਰਲਲ਼ਵਸ਼ਸਹਖ਼-ੜਫ਼ੲ-ੴઅ-ઍએ-ઑઓ-નપ-રલળવ-હઽૐૠૡૹଅ-ଌଏଐଓ-ନପ-ରଲଳଵ-ହଽଡ଼ଢ଼ୟ-ୡୱஃஅ-ஊஎ-ஐஒ-கஙசஜஞடணதந-பம-ஹௐఅ-ఌఎ-ఐఒ-నప-హఽౘ-ౚ౜ౝౠౡಀಅ-ಌಎ-ಐಒ-ನಪ-ಳವ-ಹಽ೜-ೞೠೡೱೲഄ-ഌഎ-ഐഒ-ഺഽൎൔ-ൖൟ-ൡൺ-ൿඅ-ඖක-නඳ-රලව-ෆก-ะาำเ-ๆກຂຄຆ-ຊຌ-ຣລວ-ະາຳຽເ-ໄໆໜ-ໟༀཀ-ཇཉ-ཬྈ-ྌက-ဪဿၐ-ၕၚ-ၝၡၥၦၮ-ၰၵ-ႁႎႠ-ჅჇჍა-ჺჼ-ቈቊ-ቍቐ-ቖቘቚ-ቝበ-ኈኊ-ኍነ-ኰኲ-ኵኸ-ኾዀዂ-ዅወ-ዖዘ-ጐጒ-ጕጘ-ፚᎀ-ᎏᎠ-Ᏽᏸ-ᏽᐁ-ᙬᙯ-ᙿᚁ-ᚚᚠ-ᛪᛮ-ᛸᜀ-ᜑᜟ-ᜱᝀ-ᝑᝠ-ᝬᝮ-ᝰក-ឳៗៜᠠ-ᡸᢀ-ᢨᢪᢰ-ᣵᤀ-ᤞᥐ-ᥭᥰ-ᥴᦀ-ᦫᦰ-ᧉᨀ-ᨖᨠ-ᩔᪧᬅ-ᬳᭅ-ᭌᮃ-ᮠᮮᮯᮺ-ᯥᰀ-ᰣᱍ-ᱏᱚ-ᱽᲀ-ᲊᲐ-ᲺᲽ-Ჿᳩ-ᳬᳮ-ᳳᳵᳶᳺᴀ-ᶿḀ-ἕἘ-Ἕἠ-ὅὈ-Ὅὐ-ὗὙὛὝὟ-ώᾀ-ᾴᾶ-ᾼιῂ-ῄῆ-ῌῐ-ΐῖ-Ίῠ-Ῥῲ-ῴῶ-ῼⁱⁿₐ-ₜℂℇℊ-ℓℕ℘-ℝℤΩℨK-ℹℼ-ℿⅅ-ⅉⅎⅠ-ↈⰀ-ⳤⳫ-ⳮⳲⳳⴀ-ⴥⴧⴭⴰ-ⵧⵯⶀ-ⶖⶠ-ⶦⶨ-ⶮⶰ-ⶶⶸ-ⶾⷀ-ⷆⷈ-ⷎⷐ-ⷖⷘ-ⷞ々-〇〡-〩〱-〵〸-〼ぁ-ゖ゛-ゟァ-ヺー-ヿㄅ-ㄯㄱ-ㆎㆠ-ㆿㇰ-ㇿ㐀-䶿一-ꒌꓐ-ꓽꔀ-ꘌꘐ-ꘟꘪꘫꙀ-ꙮꙿ-ꚝꚠ-ꛯꜗ-ꜟꜢ-ꞈꞋ-Ƛ꟱-ꠁꠃ-ꠅꠇ-ꠊꠌ-ꠢꡀ-ꡳꢂ-ꢳꣲ-ꣷꣻꣽꣾꤊ-ꤥꤰ-ꥆꥠ-ꥼꦄ-ꦲꧏꧠ-ꧤꧦ-ꧯꧺ-ꧾꨀ-ꨨꩀ-ꩂꩄ-ꩋꩠ-ꩶꩺꩾ-ꪯꪱꪵꪶꪹ-ꪽꫀꫂꫛ-ꫝꫠ-ꫪꫲ-ꫴꬁ-ꬆꬉ-ꬎꬑ-ꬖꬠ-ꬦꬨ-ꬮꬰ-ꭚꭜ-ꭩꭰ-ꯢ가-힣ힰ-ퟆퟋ-ퟻ豈-舘並-龎ﬀ-ﬆﬓ-ﬗיִײַ-ﬨשׁ-זּטּ-לּמּנּסּףּפּצּ-ﮱﯓ-ﴽﵐ-ﶏﶒ-ﷇﷰ-ﷻﹰ-ﹴﹶ-ﻼＡ-Ｚａ-ｚｦ-ﾾￂ-ￇￊ-ￏￒ-ￗￚ-ￜ";
    reservedWords = {
      3: "abstract boolean byte char class double enum export extends final float goto implements import int interface long native package private protected public short static super synchronized throws transient volatile",
      5: "class enum extends super const export import",
      6: "enum",
      strict: "implements interface let package private protected public static yield",
      strictBind: "eval arguments"
    };
    ecma5AndLessKeywords = "break case catch continue debugger default do else finally for function if return switch throw try var while with null true false instanceof typeof void delete new in this";
    keywords$1 = {
      5: ecma5AndLessKeywords,
      "5module": ecma5AndLessKeywords + " export import",
      6: ecma5AndLessKeywords + " const class extends export import super"
    };
    keywordRelationalOperator = /^in(stanceof)?$/;
    nonASCIIidentifierStart = new RegExp("[" + nonASCIIidentifierStartChars + "]");
    nonASCIIidentifier = new RegExp("[" + nonASCIIidentifierStartChars + nonASCIIidentifierChars + "]");
    TokenType = function TokenType2(label2, conf) {
      if (conf === void 0) conf = {};
      this.label = label2;
      this.keyword = conf.keyword;
      this.beforeExpr = !!conf.beforeExpr;
      this.startsExpr = !!conf.startsExpr;
      this.isLoop = !!conf.isLoop;
      this.isAssign = !!conf.isAssign;
      this.prefix = !!conf.prefix;
      this.postfix = !!conf.postfix;
      this.binop = conf.binop || null;
      this.updateContext = null;
    };
    beforeExpr = { beforeExpr: true };
    startsExpr = { startsExpr: true };
    keywords = {};
    types$1 = {
      num: new TokenType("num", startsExpr),
      regexp: new TokenType("regexp", startsExpr),
      string: new TokenType("string", startsExpr),
      name: new TokenType("name", startsExpr),
      privateId: new TokenType("privateId", startsExpr),
      eof: new TokenType("eof"),
      // Punctuation token types.
      bracketL: new TokenType("[", { beforeExpr: true, startsExpr: true }),
      bracketR: new TokenType("]"),
      braceL: new TokenType("{", { beforeExpr: true, startsExpr: true }),
      braceR: new TokenType("}"),
      parenL: new TokenType("(", { beforeExpr: true, startsExpr: true }),
      parenR: new TokenType(")"),
      comma: new TokenType(",", beforeExpr),
      semi: new TokenType(";", beforeExpr),
      colon: new TokenType(":", beforeExpr),
      dot: new TokenType("."),
      question: new TokenType("?", beforeExpr),
      questionDot: new TokenType("?."),
      arrow: new TokenType("=>", beforeExpr),
      template: new TokenType("template"),
      invalidTemplate: new TokenType("invalidTemplate"),
      ellipsis: new TokenType("...", beforeExpr),
      backQuote: new TokenType("`", startsExpr),
      dollarBraceL: new TokenType("${", { beforeExpr: true, startsExpr: true }),
      // Operators. These carry several kinds of properties to help the
      // parser use them properly (the presence of these properties is
      // what categorizes them as operators).
      //
      // `binop`, when present, specifies that this operator is a binary
      // operator, and will refer to its precedence.
      //
      // `prefix` and `postfix` mark the operator as a prefix or postfix
      // unary operator.
      //
      // `isAssign` marks all of `=`, `+=`, `-=` etcetera, which act as
      // binary operators with a very low precedence, that should result
      // in AssignmentExpression nodes.
      eq: new TokenType("=", { beforeExpr: true, isAssign: true }),
      assign: new TokenType("_=", { beforeExpr: true, isAssign: true }),
      incDec: new TokenType("++/--", { prefix: true, postfix: true, startsExpr: true }),
      prefix: new TokenType("!/~", { beforeExpr: true, prefix: true, startsExpr: true }),
      logicalOR: binop("||", 1),
      logicalAND: binop("&&", 2),
      bitwiseOR: binop("|", 3),
      bitwiseXOR: binop("^", 4),
      bitwiseAND: binop("&", 5),
      equality: binop("==/!=/===/!==", 6),
      relational: binop("</>/<=/>=", 7),
      bitShift: binop("<</>>/>>>", 8),
      plusMin: new TokenType("+/-", { beforeExpr: true, binop: 9, prefix: true, startsExpr: true }),
      modulo: binop("%", 10),
      star: binop("*", 10),
      slash: binop("/", 10),
      starstar: new TokenType("**", { beforeExpr: true }),
      coalesce: binop("??", 1),
      // Keyword token types.
      _break: kw("break"),
      _case: kw("case", beforeExpr),
      _catch: kw("catch"),
      _continue: kw("continue"),
      _debugger: kw("debugger"),
      _default: kw("default", beforeExpr),
      _do: kw("do", { isLoop: true, beforeExpr: true }),
      _else: kw("else", beforeExpr),
      _finally: kw("finally"),
      _for: kw("for", { isLoop: true }),
      _function: kw("function", startsExpr),
      _if: kw("if"),
      _return: kw("return", beforeExpr),
      _switch: kw("switch"),
      _throw: kw("throw", beforeExpr),
      _try: kw("try"),
      _var: kw("var"),
      _const: kw("const"),
      _while: kw("while", { isLoop: true }),
      _with: kw("with"),
      _new: kw("new", { beforeExpr: true, startsExpr: true }),
      _this: kw("this", startsExpr),
      _super: kw("super", startsExpr),
      _class: kw("class", startsExpr),
      _extends: kw("extends", beforeExpr),
      _export: kw("export"),
      _import: kw("import", startsExpr),
      _null: kw("null", startsExpr),
      _true: kw("true", startsExpr),
      _false: kw("false", startsExpr),
      _in: kw("in", { beforeExpr: true, binop: 7 }),
      _instanceof: kw("instanceof", { beforeExpr: true, binop: 7 }),
      _typeof: kw("typeof", { beforeExpr: true, prefix: true, startsExpr: true }),
      _void: kw("void", { beforeExpr: true, prefix: true, startsExpr: true }),
      _delete: kw("delete", { beforeExpr: true, prefix: true, startsExpr: true })
    };
    lineBreak = /\r\n?|\n|\u2028|\u2029/;
    lineBreakG = new RegExp(lineBreak.source, "g");
    nonASCIIwhitespace = /[\u1680\u2000-\u200a\u202f\u205f\u3000\ufeff]/;
    skipWhiteSpace = /(?:\s|\/\/.*|\/\*[^]*?\*\/)*/g;
    ref = Object.prototype;
    hasOwnProperty = ref.hasOwnProperty;
    toString = ref.toString;
    hasOwn = Object.hasOwn || (function(obj, propName) {
      return hasOwnProperty.call(obj, propName);
    });
    isArray = Array.isArray || (function(obj) {
      return toString.call(obj) === "[object Array]";
    });
    regexpCache = /* @__PURE__ */ Object.create(null);
    loneSurrogate = /(?:[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?:[^\uD800-\uDBFF]|^)[\uDC00-\uDFFF])/;
    Position = function Position2(line, col) {
      this.line = line;
      this.column = col;
    };
    Position.prototype.offset = function offset(n) {
      return new Position(this.line, this.column + n);
    };
    SourceLocation = function SourceLocation2(p, start, end) {
      this.start = start;
      this.end = end;
      if (p.sourceFile !== null) {
        this.source = p.sourceFile;
      }
    };
    defaultOptions = {
      // `ecmaVersion` indicates the ECMAScript version to parse. Must be
      // either 3, 5, 6 (or 2015), 7 (2016), 8 (2017), 9 (2018), 10
      // (2019), 11 (2020), 12 (2021), 13 (2022), 14 (2023), or `"latest"`
      // (the latest version the library supports). This influences
      // support for strict mode, the set of reserved words, and support
      // for new syntax features.
      ecmaVersion: null,
      // `sourceType` indicates the mode the code should be parsed in.
      // Can be either `"script"`, `"module"` or `"commonjs"`. This influences global
      // strict mode and parsing of `import` and `export` declarations.
      sourceType: "script",
      // When set to true, enable strict parsing mode even if `sourceType`
      // is `"script"`.
      strict: false,
      // `onInsertedSemicolon` can be a callback that will be called when
      // a semicolon is automatically inserted. It will be passed the
      // position of the inserted semicolon as an offset, and if
      // `locations` is enabled, it is given the location as a `{line,
      // column}` object as second argument.
      onInsertedSemicolon: null,
      // `onTrailingComma` is similar to `onInsertedSemicolon`, but for
      // trailing commas.
      onTrailingComma: null,
      // By default, reserved words are only enforced if ecmaVersion >= 5.
      // Set `allowReserved` to a boolean value to explicitly turn this on
      // an off. When this option has the value "never", reserved words
      // and keywords can also not be used as property names.
      allowReserved: null,
      // When enabled, a return at the top level is not considered an
      // error.
      allowReturnOutsideFunction: false,
      // When enabled, import/export statements are not constrained to
      // appearing at the top of the program, and an import.meta expression
      // in a script isn't considered an error.
      allowImportExportEverywhere: false,
      // By default, await identifiers are allowed to appear at the top-level scope only if ecmaVersion >= 2022.
      // When enabled, await identifiers are allowed to appear at the top-level scope,
      // but they are still not allowed in non-async functions.
      allowAwaitOutsideFunction: null,
      // When enabled, super identifiers are not constrained to
      // appearing in methods and do not raise an error when they appear elsewhere.
      allowSuperOutsideMethod: null,
      // When enabled, hashbang directive in the beginning of file is
      // allowed and treated as a line comment. Enabled by default when
      // `ecmaVersion` >= 2023.
      allowHashBang: false,
      // By default, the parser will verify that private properties are
      // only used in places where they are valid and have been declared.
      // Set this to false to turn such checks off.
      checkPrivateFields: true,
      // When `locations` is on, `loc` properties holding objects with
      // `start` and `end` properties in `{line, column}` form (with
      // line being 1-based and column 0-based) will be attached to the
      // nodes.
      locations: false,
      // Pass an optional `{line, column}` object to use for the start of
      // the parse. This is mostly useful when using `parseExpressionAt`
      // with `locations: true`, to prevent the parser from having to
      // determine the line position at the start position.
      startLocation: null,
      // A function can be passed as `onToken` option, which will
      // cause Acorn to call that function with object in the same
      // format as tokens returned from `tokenizer().getToken()`. Note
      // that you are not allowed to call the parser from the
      // callback—that will corrupt its internal state.
      onToken: null,
      // A function can be passed as `onComment` option, which will
      // cause Acorn to call that function with `(block, text, start,
      // end)` parameters whenever a comment is skipped. `block` is a
      // boolean indicating whether this is a block (`/* */`) comment,
      // `text` is the content of the comment, and `start` and `end` are
      // character offsets that denote the start and end of the comment.
      // When the `locations` option is on, two more parameters are
      // passed, the full `{line, column}` locations of the start and
      // end of the comments. Note that you are not allowed to call the
      // parser from the callback—that will corrupt its internal state.
      // When this option has an array as value, objects representing the
      // comments are pushed to it.
      onComment: null,
      // Nodes have their start and end characters offsets recorded in
      // `start` and `end` properties (directly on the node, rather than
      // the `loc` object, which holds line/column data. To also add a
      // [semi-standardized][range] `range` property holding a `[start,
      // end]` array with the same numbers, set the `ranges` option to
      // `true`.
      //
      // [range]: https://bugzilla.mozilla.org/show_bug.cgi?id=745678
      ranges: false,
      // It is possible to parse multiple files into a single AST by
      // passing the tree produced by parsing the first file as
      // `program` option in subsequent parses. This will add the
      // toplevel forms of the parsed file to the `Program` (top) node
      // of an existing parse tree.
      program: null,
      // When `locations` is on, you can pass this to record the source
      // file in every node's `loc` object.
      sourceFile: null,
      // This value, if given, is stored in every node, whether
      // `locations` is on or off.
      directSourceFile: null,
      // When enabled, parenthesized expressions are represented by
      // (non-standard) ParenthesizedExpression nodes
      preserveParens: false
    };
    warnedAboutEcmaVersion = false;
    SCOPE_TOP = 1;
    SCOPE_FUNCTION = 2;
    SCOPE_ASYNC = 4;
    SCOPE_GENERATOR = 8;
    SCOPE_ARROW = 16;
    SCOPE_SIMPLE_CATCH = 32;
    SCOPE_SUPER = 64;
    SCOPE_DIRECT_SUPER = 128;
    SCOPE_CLASS_STATIC_BLOCK = 256;
    SCOPE_CLASS_FIELD_INIT = 512;
    SCOPE_SWITCH = 1024;
    SCOPE_VAR = SCOPE_TOP | SCOPE_FUNCTION | SCOPE_CLASS_STATIC_BLOCK;
    BIND_NONE = 0;
    BIND_VAR = 1;
    BIND_LEXICAL = 2;
    BIND_FUNCTION = 3;
    BIND_SIMPLE_CATCH = 4;
    BIND_OUTSIDE = 5;
    Parser2 = function Parser3(options, input, startPos) {
      this.options = options = getOptions(options);
      this.sourceFile = options.sourceFile;
      this.keywords = wordsRegexp(keywords$1[options.ecmaVersion >= 6 ? 6 : options.sourceType === "module" ? "5module" : 5]);
      var reserved = "";
      if (options.allowReserved !== true) {
        reserved = reservedWords[options.ecmaVersion >= 6 ? 6 : options.ecmaVersion === 5 ? 5 : 3];
        if (options.sourceType === "module") {
          reserved += " await";
        }
      }
      this.reservedWords = wordsRegexp(reserved);
      var reservedStrict = (reserved ? reserved + " " : "") + reservedWords.strict;
      this.reservedWordsStrict = wordsRegexp(reservedStrict);
      this.reservedWordsStrictBind = wordsRegexp(reservedStrict + " " + reservedWords.strictBind);
      this.input = String(input);
      this.containsEsc = false;
      this.pos = startPos || 0;
      this.curLine = 1;
      if (options.startLocation) {
        this.lineStart = this.pos - options.startLocation.column;
        this.curLine = options.startLocation.line;
      } else if (startPos) {
        this.lineStart = this.input.lastIndexOf("\n", startPos - 1) + 1;
        if (this.options.locations) {
          this.curLine = this.input.slice(0, this.lineStart).split(lineBreak).length;
        }
      } else {
        this.lineStart = 0;
      }
      this.type = types$1.eof;
      this.value = null;
      this.start = this.end = this.pos;
      this.startLoc = this.endLoc = this.curPosition();
      this.lastTokEndLoc = this.lastTokStartLoc = null;
      this.lastTokStart = this.lastTokEnd = this.pos;
      this.context = this.initialContext();
      this.exprAllowed = true;
      this.inModule = options.sourceType === "module";
      this.strict = this.inModule || options.strict === true || this.strictDirective(this.pos);
      this.potentialArrowAt = -1;
      this.potentialArrowInForAwait = false;
      this.yieldPos = this.awaitPos = this.awaitIdentPos = 0;
      this.labels = [];
      this.undefinedExports = /* @__PURE__ */ Object.create(null);
      if (this.pos === 0 && options.allowHashBang && this.input.slice(0, 2) === "#!") {
        this.skipLineComment(2);
      }
      this.scopeStack = [];
      this.enterScope(
        this.options.sourceType === "commonjs" ? SCOPE_FUNCTION : SCOPE_TOP
      );
      this.regexpState = null;
      this.privateNameStack = [];
    };
    prototypeAccessors = { inFunction: { configurable: true }, inGenerator: { configurable: true }, inAsync: { configurable: true }, canAwait: { configurable: true }, allowReturn: { configurable: true }, allowSuper: { configurable: true }, allowDirectSuper: { configurable: true }, treatFunctionsAsVar: { configurable: true }, allowNewDotTarget: { configurable: true }, allowUsing: { configurable: true }, inClassStaticBlock: { configurable: true } };
    Parser2.prototype.parse = function parse2() {
      var this$1$1 = this;
      var node = this.options.program || this.startNode();
      this.nextToken();
      return this.catchStackOverflow(function() {
        return this$1$1.parseTopLevel(node);
      });
    };
    prototypeAccessors.inFunction.get = function() {
      return (this.currentVarScope().flags & SCOPE_FUNCTION) > 0;
    };
    prototypeAccessors.inGenerator.get = function() {
      return (this.currentVarScope().flags & SCOPE_GENERATOR) > 0;
    };
    prototypeAccessors.inAsync.get = function() {
      return (this.currentVarScope().flags & SCOPE_ASYNC) > 0;
    };
    prototypeAccessors.canAwait.get = function() {
      for (var i2 = this.scopeStack.length - 1; i2 >= 0; i2--) {
        var ref2 = this.scopeStack[i2];
        var flags = ref2.flags;
        if (flags & (SCOPE_CLASS_STATIC_BLOCK | SCOPE_CLASS_FIELD_INIT)) {
          return false;
        }
        if (flags & SCOPE_FUNCTION) {
          return (flags & SCOPE_ASYNC) > 0;
        }
      }
      return this.inModule && this.options.ecmaVersion >= 13 || this.options.allowAwaitOutsideFunction;
    };
    prototypeAccessors.allowReturn.get = function() {
      if (this.inFunction) {
        return true;
      }
      if (this.options.allowReturnOutsideFunction && this.currentVarScope().flags & SCOPE_TOP) {
        return true;
      }
      return false;
    };
    prototypeAccessors.allowSuper.get = function() {
      var ref2 = this.currentThisScope();
      var flags = ref2.flags;
      return (flags & SCOPE_SUPER) > 0 || this.options.allowSuperOutsideMethod;
    };
    prototypeAccessors.allowDirectSuper.get = function() {
      return (this.currentThisScope().flags & SCOPE_DIRECT_SUPER) > 0;
    };
    prototypeAccessors.treatFunctionsAsVar.get = function() {
      return this.treatFunctionsAsVarInScope(this.currentScope());
    };
    prototypeAccessors.allowNewDotTarget.get = function() {
      for (var i2 = this.scopeStack.length - 1; i2 >= 0; i2--) {
        var ref2 = this.scopeStack[i2];
        var flags = ref2.flags;
        if (flags & (SCOPE_CLASS_STATIC_BLOCK | SCOPE_CLASS_FIELD_INIT) || flags & SCOPE_FUNCTION && !(flags & SCOPE_ARROW)) {
          return true;
        }
      }
      return false;
    };
    prototypeAccessors.allowUsing.get = function() {
      var ref2 = this.currentScope();
      var flags = ref2.flags;
      if (flags & SCOPE_SWITCH) {
        return false;
      }
      if (!this.inModule && flags & SCOPE_TOP) {
        return false;
      }
      return true;
    };
    prototypeAccessors.inClassStaticBlock.get = function() {
      return (this.currentVarScope().flags & SCOPE_CLASS_STATIC_BLOCK) > 0;
    };
    Parser2.extend = function extend() {
      var plugins = [], len = arguments.length;
      while (len--) plugins[len] = arguments[len];
      var cls = this;
      for (var i2 = 0; i2 < plugins.length; i2++) {
        cls = plugins[i2](cls);
      }
      return cls;
    };
    Parser2.parse = function parse3(input, options) {
      return new this(options, input).parse();
    };
    Parser2.parseExpressionAt = function parseExpressionAt(input, pos, options) {
      var parser = new this(options, input, pos);
      parser.nextToken();
      return parser.parseExpression();
    };
    Parser2.tokenizer = function tokenizer(input, options) {
      return new this(options, input);
    };
    Object.defineProperties(Parser2.prototype, prototypeAccessors);
    pp$9 = Parser2.prototype;
    literal = /^(?:'((?:\\[^]|[^'\\])*?)'|"((?:\\[^]|[^"\\])*?)")/;
    pp$9.strictDirective = function(start) {
      if (this.options.ecmaVersion < 5) {
        return false;
      }
      for (; ; ) {
        skipWhiteSpace.lastIndex = start;
        start += skipWhiteSpace.exec(this.input)[0].length;
        var match = literal.exec(this.input.slice(start));
        if (!match) {
          return false;
        }
        if ((match[1] || match[2]) === "use strict") {
          skipWhiteSpace.lastIndex = start + match[0].length;
          var spaceAfter = skipWhiteSpace.exec(this.input), end = spaceAfter.index + spaceAfter[0].length;
          var next = this.input.charAt(end);
          return next === ";" || next === "}" || lineBreak.test(spaceAfter[0]) && !(/[(`.[+\-/*%<>=,?^&]/.test(next) || next === "!" && this.input.charAt(end + 1) === "=");
        }
        start += match[0].length;
        skipWhiteSpace.lastIndex = start;
        start += skipWhiteSpace.exec(this.input)[0].length;
        if (this.input[start] === ";") {
          start++;
        }
      }
    };
    pp$9.eat = function(type) {
      if (this.type === type) {
        this.next();
        return true;
      } else {
        return false;
      }
    };
    pp$9.isContextual = function(name) {
      return this.type === types$1.name && this.value === name && !this.containsEsc;
    };
    pp$9.eatContextual = function(name) {
      if (!this.isContextual(name)) {
        return false;
      }
      this.next();
      return true;
    };
    pp$9.catchStackOverflow = function(f) {
      try {
        return f();
      } catch (e) {
        if (e instanceof Error && (/\bstack\b.*\b(exceeded|overflow)\b/i.test(e.message) || /\btoo much recursion\b/i.test(e.message))) {
          this.raise(this.start, "Not enough stack space to parse input");
        } else {
          throw e;
        }
      }
    };
    pp$9.expectContextual = function(name) {
      if (!this.eatContextual(name)) {
        this.unexpected();
      }
    };
    pp$9.canInsertSemicolon = function() {
      return this.type === types$1.eof || this.type === types$1.braceR || lineBreak.test(this.input.slice(this.lastTokEnd, this.start));
    };
    pp$9.insertSemicolon = function() {
      if (this.canInsertSemicolon()) {
        if (this.options.onInsertedSemicolon) {
          this.options.onInsertedSemicolon(this.lastTokEnd, this.lastTokEndLoc);
        }
        return true;
      }
    };
    pp$9.semicolon = function() {
      if (!this.eat(types$1.semi) && !this.insertSemicolon()) {
        this.unexpected();
      }
    };
    pp$9.afterTrailingComma = function(tokType, notNext) {
      if (this.type === tokType) {
        if (this.options.onTrailingComma) {
          this.options.onTrailingComma(this.lastTokStart, this.lastTokStartLoc);
        }
        if (!notNext) {
          this.next();
        }
        return true;
      }
    };
    pp$9.expect = function(type) {
      this.eat(type) || this.unexpected();
    };
    pp$9.unexpected = function(pos) {
      this.raise(pos != null ? pos : this.start, "Unexpected token");
    };
    DestructuringErrors = function DestructuringErrors2() {
      this.shorthandAssign = this.trailingComma = this.parenthesizedAssign = this.parenthesizedBind = this.doubleProto = -1;
    };
    pp$9.checkPatternErrors = function(refDestructuringErrors, isAssign) {
      if (!refDestructuringErrors) {
        return;
      }
      if (refDestructuringErrors.trailingComma > -1) {
        this.raiseRecoverable(refDestructuringErrors.trailingComma, "Comma is not permitted after the rest element");
      }
      var parens = isAssign ? refDestructuringErrors.parenthesizedAssign : refDestructuringErrors.parenthesizedBind;
      if (parens > -1) {
        this.raiseRecoverable(parens, isAssign ? "Assigning to rvalue" : "Parenthesized pattern");
      }
    };
    pp$9.checkExpressionErrors = function(refDestructuringErrors, andThrow) {
      if (!refDestructuringErrors) {
        return false;
      }
      var shorthandAssign = refDestructuringErrors.shorthandAssign;
      var doubleProto = refDestructuringErrors.doubleProto;
      if (!andThrow) {
        return shorthandAssign >= 0 || doubleProto >= 0;
      }
      if (shorthandAssign >= 0) {
        this.raise(shorthandAssign, "Shorthand property assignments are valid only in destructuring patterns");
      }
      if (doubleProto >= 0) {
        this.raiseRecoverable(doubleProto, "Redefinition of __proto__ property");
      }
    };
    pp$9.checkYieldAwaitInDefaultParams = function() {
      if (this.yieldPos && (!this.awaitPos || this.yieldPos < this.awaitPos)) {
        this.raise(this.yieldPos, "Yield expression cannot be a default value");
      }
      if (this.awaitPos) {
        this.raise(this.awaitPos, "Await expression cannot be a default value");
      }
    };
    pp$9.isSimpleAssignTarget = function(expr) {
      if (expr.type === "ParenthesizedExpression") {
        return this.isSimpleAssignTarget(expr.expression);
      }
      return expr.type === "Identifier" || expr.type === "MemberExpression";
    };
    pp$8 = Parser2.prototype;
    pp$8.parseTopLevel = function(node) {
      var exports$1 = /* @__PURE__ */ Object.create(null);
      if (!node.body) {
        node.body = [];
      }
      while (this.type !== types$1.eof) {
        var stmt = this.parseStatement(null, true, exports$1);
        node.body.push(stmt);
      }
      if (this.inModule) {
        for (var i2 = 0, list2 = Object.keys(this.undefinedExports); i2 < list2.length; i2 += 1) {
          var name = list2[i2];
          this.raiseRecoverable(this.undefinedExports[name].start, "Export '" + name + "' is not defined");
        }
      }
      this.adaptDirectivePrologue(node.body);
      this.next();
      node.sourceType = this.options.sourceType === "commonjs" ? "script" : this.options.sourceType;
      return this.finishNode(node, "Program");
    };
    loopLabel = { kind: "loop" };
    switchLabel = { kind: "switch" };
    pp$8.isLet = function(context) {
      if (this.options.ecmaVersion < 6 || !this.isContextual("let")) {
        return false;
      }
      skipWhiteSpace.lastIndex = this.pos;
      var skip = skipWhiteSpace.exec(this.input);
      var next = this.pos + skip[0].length, nextCh = this.fullCharCodeAt(next);
      if (nextCh === 91 || nextCh === 92) {
        return true;
      }
      if (context) {
        return false;
      }
      if (nextCh === 123) {
        return true;
      }
      if (isIdentifierStart(nextCh)) {
        var start = next;
        do {
          next += nextCh <= 65535 ? 1 : 2;
        } while (isIdentifierChar(nextCh = this.fullCharCodeAt(next)));
        if (nextCh === 92) {
          return true;
        }
        var ident = this.input.slice(start, next);
        if (!keywordRelationalOperator.test(ident)) {
          return true;
        }
      }
      return false;
    };
    pp$8.isAsyncFunction = function() {
      if (this.options.ecmaVersion < 8 || !this.isContextual("async")) {
        return false;
      }
      skipWhiteSpace.lastIndex = this.pos;
      var skip = skipWhiteSpace.exec(this.input);
      var next = this.pos + skip[0].length, after;
      return !lineBreak.test(this.input.slice(this.pos, next)) && this.input.slice(next, next + 8) === "function" && (next + 8 === this.input.length || !(isIdentifierChar(after = this.fullCharCodeAt(next + 8)) || after === 92));
    };
    pp$8.isUsingKeyword = function(isAwaitUsing, isFor) {
      if (this.options.ecmaVersion < 17 || !this.isContextual(isAwaitUsing ? "await" : "using")) {
        return false;
      }
      skipWhiteSpace.lastIndex = this.pos;
      var skip = skipWhiteSpace.exec(this.input);
      var next = this.pos + skip[0].length;
      if (lineBreak.test(this.input.slice(this.pos, next))) {
        return false;
      }
      if (isAwaitUsing) {
        var usingEndPos = next + 5, after;
        if (this.input.slice(next, usingEndPos) !== "using" || usingEndPos === this.input.length || isIdentifierChar(after = this.fullCharCodeAt(usingEndPos)) || after === 92) {
          return false;
        }
        skipWhiteSpace.lastIndex = usingEndPos;
        var skipAfterUsing = skipWhiteSpace.exec(this.input);
        next = usingEndPos + skipAfterUsing[0].length;
        if (skipAfterUsing && lineBreak.test(this.input.slice(usingEndPos, next))) {
          return false;
        }
      }
      var ch = this.fullCharCodeAt(next);
      if (!isIdentifierStart(ch) && ch !== 92) {
        return false;
      }
      var idStart = next;
      do {
        next += ch <= 65535 ? 1 : 2;
      } while (isIdentifierChar(ch = this.fullCharCodeAt(next)));
      if (ch === 92) {
        return true;
      }
      var id = this.input.slice(idStart, next);
      if (keywordRelationalOperator.test(id)) {
        return false;
      }
      if (isFor && !isAwaitUsing && id === "of") {
        skipWhiteSpace.lastIndex = next;
        var skipAfterOf = skipWhiteSpace.exec(this.input);
        next = next + skipAfterOf[0].length;
        if (this.input.charCodeAt(next) !== 61 || // Check for ==, === and => operators
        (ch = this.input.charCodeAt(next + 1)) === 61 || ch === 62) {
          return false;
        }
      }
      return true;
    };
    pp$8.isAwaitUsing = function(isFor) {
      return this.isUsingKeyword(true, isFor);
    };
    pp$8.isUsing = function(isFor) {
      return this.isUsingKeyword(false, isFor);
    };
    pp$8.parseStatement = function(context, topLevel, exports$1) {
      var starttype = this.type, node = this.startNode(), kind;
      if (this.isLet(context)) {
        starttype = types$1._var;
        kind = "let";
      }
      switch (starttype) {
        case types$1._break:
        case types$1._continue:
          return this.parseBreakContinueStatement(node, starttype.keyword);
        case types$1._debugger:
          return this.parseDebuggerStatement(node);
        case types$1._do:
          return this.parseDoStatement(node);
        case types$1._for:
          return this.parseForStatement(node);
        case types$1._function:
          if (context && (this.strict || context !== "if" && context !== "label") && this.options.ecmaVersion >= 6) {
            this.unexpected();
          }
          return this.parseFunctionStatement(node, false, !context);
        case types$1._class:
          if (context) {
            this.unexpected();
          }
          return this.parseClass(node, true);
        case types$1._if:
          return this.parseIfStatement(node);
        case types$1._return:
          return this.parseReturnStatement(node);
        case types$1._switch:
          return this.parseSwitchStatement(node);
        case types$1._throw:
          return this.parseThrowStatement(node);
        case types$1._try:
          return this.parseTryStatement(node);
        case types$1._const:
        case types$1._var:
          kind = kind || this.value;
          if (context && kind !== "var") {
            this.unexpected();
          }
          return this.parseVarStatement(node, kind);
        case types$1._while:
          return this.parseWhileStatement(node);
        case types$1._with:
          return this.parseWithStatement(node);
        case types$1.braceL:
          return this.parseBlock(true, node);
        case types$1.semi:
          return this.parseEmptyStatement(node);
        case types$1._export:
        case types$1._import:
          if (this.options.ecmaVersion > 10 && starttype === types$1._import) {
            skipWhiteSpace.lastIndex = this.pos;
            var skip = skipWhiteSpace.exec(this.input);
            var next = this.pos + skip[0].length, nextCh = this.input.charCodeAt(next);
            if (nextCh === 40 || nextCh === 46) {
              return this.parseExpressionStatement(node, this.parseExpression());
            }
          }
          if (!this.options.allowImportExportEverywhere) {
            if (!topLevel) {
              this.raise(this.start, "'import' and 'export' may only appear at the top level");
            }
            if (!this.inModule) {
              this.raise(this.start, "'import' and 'export' may appear only with 'sourceType: module'");
            }
          }
          return starttype === types$1._import ? this.parseImport(node) : this.parseExport(node, exports$1);
        // If the statement does not start with a statement keyword or a
        // brace, it's an ExpressionStatement or LabeledStatement. We
        // simply start parsing an expression, and afterwards, if the
        // next token is a colon and the expression was a simple
        // Identifier node, we switch to interpreting it as a label.
        default:
          if (this.isAsyncFunction()) {
            if (context) {
              this.unexpected();
            }
            this.next();
            return this.parseFunctionStatement(node, true, !context);
          }
          var usingKind = this.isAwaitUsing(false) ? "await using" : this.isUsing(false) ? "using" : null;
          if (usingKind) {
            if (!this.allowUsing) {
              this.raise(this.start, "Using declaration cannot appear in the top level when source type is `script` or in the bare case statement");
            }
            if (context) {
              this.raise(this.start, "Using declaration is not allowed in single-statement positions");
            }
            if (usingKind === "await using") {
              if (!this.canAwait) {
                this.raise(this.start, "Await using cannot appear outside of async function");
              }
              this.next();
            }
            this.next();
            this.parseVar(node, false, usingKind);
            this.semicolon();
            return this.finishNode(node, "VariableDeclaration");
          }
          var maybeName = this.value, expr = this.parseExpression();
          if (starttype === types$1.name && expr.type === "Identifier" && this.eat(types$1.colon)) {
            return this.parseLabeledStatement(node, maybeName, expr, context);
          } else {
            return this.parseExpressionStatement(node, expr);
          }
      }
    };
    pp$8.parseBreakContinueStatement = function(node, keyword) {
      var isBreak = keyword === "break";
      this.next();
      if (this.eat(types$1.semi) || this.insertSemicolon()) {
        node.label = null;
      } else if (this.type !== types$1.name) {
        this.unexpected();
      } else {
        node.label = this.parseIdent();
        this.semicolon();
      }
      var i2 = 0;
      for (; i2 < this.labels.length; ++i2) {
        var lab = this.labels[i2];
        if (node.label == null || lab.name === node.label.name) {
          if (lab.kind != null && (isBreak || lab.kind === "loop")) {
            break;
          }
          if (node.label && isBreak) {
            break;
          }
        }
      }
      if (i2 === this.labels.length) {
        this.raise(node.start, "Unsyntactic " + keyword);
      }
      return this.finishNode(node, isBreak ? "BreakStatement" : "ContinueStatement");
    };
    pp$8.parseDebuggerStatement = function(node) {
      this.next();
      this.semicolon();
      return this.finishNode(node, "DebuggerStatement");
    };
    pp$8.parseDoStatement = function(node) {
      this.next();
      this.labels.push(loopLabel);
      node.body = this.parseStatement("do");
      this.labels.pop();
      this.expect(types$1._while);
      node.test = this.parseParenExpression();
      if (this.options.ecmaVersion >= 6) {
        this.eat(types$1.semi);
      } else {
        this.semicolon();
      }
      return this.finishNode(node, "DoWhileStatement");
    };
    pp$8.parseForStatement = function(node) {
      this.next();
      var awaitAt = this.options.ecmaVersion >= 9 && this.canAwait && this.eatContextual("await") ? this.lastTokStart : -1;
      this.labels.push(loopLabel);
      this.enterScope(0);
      this.expect(types$1.parenL);
      if (this.type === types$1.semi) {
        if (awaitAt > -1) {
          this.unexpected(awaitAt);
        }
        return this.parseFor(node, null);
      }
      var isLet = this.isLet();
      if (this.type === types$1._var || this.type === types$1._const || isLet) {
        var init$1 = this.startNode(), kind = isLet ? "let" : this.value;
        this.next();
        this.parseVar(init$1, true, kind);
        this.finishNode(init$1, "VariableDeclaration");
        return this.parseForAfterInit(node, init$1, awaitAt);
      }
      var startsWithLet = this.isContextual("let"), isForOf = false;
      var usingKind = this.isUsing(true) ? "using" : this.isAwaitUsing(true) ? "await using" : null;
      if (usingKind) {
        var init$2 = this.startNode();
        this.next();
        if (usingKind === "await using") {
          if (!this.canAwait) {
            this.raise(this.start, "Await using cannot appear outside of async function");
          }
          this.next();
        }
        this.parseVar(init$2, true, usingKind);
        this.finishNode(init$2, "VariableDeclaration");
        return this.parseForAfterInit(node, init$2, awaitAt);
      }
      var containsEsc = this.containsEsc;
      var refDestructuringErrors = new DestructuringErrors();
      var initPos = this.start;
      var init = awaitAt > -1 ? this.parseExprSubscripts(refDestructuringErrors, "await") : this.parseExpression(true, refDestructuringErrors);
      if (this.type === types$1._in || (isForOf = this.options.ecmaVersion >= 6 && this.isContextual("of"))) {
        if (awaitAt > -1) {
          if (this.type === types$1._in) {
            this.unexpected(awaitAt);
          }
          node.await = true;
        } else if (isForOf && this.options.ecmaVersion >= 8) {
          if (init.start === initPos && !containsEsc && init.type === "Identifier" && init.name === "async") {
            this.unexpected();
          } else if (this.options.ecmaVersion >= 9) {
            node.await = false;
          }
        }
        if (startsWithLet && isForOf) {
          this.raise(init.start, "The left-hand side of a for-of loop may not start with 'let'.");
        }
        this.toAssignable(init, false, refDestructuringErrors);
        this.checkLValPattern(init);
        return this.parseForIn(node, init);
      } else {
        this.checkExpressionErrors(refDestructuringErrors, true);
      }
      if (awaitAt > -1) {
        this.unexpected(awaitAt);
      }
      return this.parseFor(node, init);
    };
    pp$8.parseForAfterInit = function(node, init, awaitAt) {
      if ((this.type === types$1._in || this.options.ecmaVersion >= 6 && this.isContextual("of")) && init.declarations.length === 1) {
        if (this.type === types$1._in) {
          if ((init.kind === "using" || init.kind === "await using") && !init.declarations[0].init) {
            this.raise(this.start, "Using declaration is not allowed in for-in loops");
          }
          if (this.options.ecmaVersion >= 9 && awaitAt > -1) {
            this.unexpected(awaitAt);
          }
        } else if (this.options.ecmaVersion >= 9) {
          node.await = awaitAt > -1;
        }
        return this.parseForIn(node, init);
      }
      if (awaitAt > -1) {
        this.unexpected(awaitAt);
      }
      return this.parseFor(node, init);
    };
    pp$8.parseFunctionStatement = function(node, isAsync, declarationPosition) {
      this.next();
      return this.parseFunction(node, FUNC_STATEMENT | (declarationPosition ? 0 : FUNC_HANGING_STATEMENT), false, isAsync);
    };
    pp$8.parseIfStatement = function(node) {
      this.next();
      node.test = this.parseParenExpression();
      node.consequent = this.parseStatement("if");
      node.alternate = this.eat(types$1._else) ? this.parseStatement("if") : null;
      return this.finishNode(node, "IfStatement");
    };
    pp$8.parseReturnStatement = function(node) {
      if (!this.allowReturn) {
        this.raise(this.start, "'return' outside of function");
      }
      this.next();
      if (this.eat(types$1.semi) || this.insertSemicolon()) {
        node.argument = null;
      } else {
        node.argument = this.parseExpression();
        this.semicolon();
      }
      return this.finishNode(node, "ReturnStatement");
    };
    pp$8.parseSwitchStatement = function(node) {
      this.next();
      node.discriminant = this.parseParenExpression();
      node.cases = [];
      this.expect(types$1.braceL);
      this.labels.push(switchLabel);
      this.enterScope(SCOPE_SWITCH);
      var cur;
      for (var sawDefault = false; this.type !== types$1.braceR; ) {
        if (this.type === types$1._case || this.type === types$1._default) {
          var isCase = this.type === types$1._case;
          if (cur) {
            this.finishNode(cur, "SwitchCase");
          }
          node.cases.push(cur = this.startNode());
          cur.consequent = [];
          this.next();
          if (isCase) {
            cur.test = this.parseExpression();
          } else {
            if (sawDefault) {
              this.raiseRecoverable(this.lastTokStart, "Multiple default clauses");
            }
            sawDefault = true;
            cur.test = null;
          }
          this.expect(types$1.colon);
        } else {
          if (!cur) {
            this.unexpected();
          }
          cur.consequent.push(this.parseStatement(null));
        }
      }
      this.exitScope();
      if (cur) {
        this.finishNode(cur, "SwitchCase");
      }
      this.next();
      this.labels.pop();
      return this.finishNode(node, "SwitchStatement");
    };
    pp$8.parseThrowStatement = function(node) {
      this.next();
      if (lineBreak.test(this.input.slice(this.lastTokEnd, this.start))) {
        this.raise(this.lastTokEnd, "Illegal newline after throw");
      }
      node.argument = this.parseExpression();
      this.semicolon();
      return this.finishNode(node, "ThrowStatement");
    };
    empty$1 = [];
    pp$8.parseCatchClauseParam = function() {
      var param = this.parseBindingAtom();
      var simple = param.type === "Identifier";
      this.enterScope(simple ? SCOPE_SIMPLE_CATCH : 0);
      this.checkLValPattern(param, simple ? BIND_SIMPLE_CATCH : BIND_LEXICAL);
      this.expect(types$1.parenR);
      return param;
    };
    pp$8.parseTryStatement = function(node) {
      this.next();
      node.block = this.parseBlock();
      node.handler = null;
      if (this.type === types$1._catch) {
        var clause = this.startNode();
        this.next();
        if (this.eat(types$1.parenL)) {
          clause.param = this.parseCatchClauseParam();
        } else {
          if (this.options.ecmaVersion < 10) {
            this.unexpected();
          }
          clause.param = null;
          this.enterScope(0);
        }
        clause.body = this.parseBlock(false);
        this.exitScope();
        node.handler = this.finishNode(clause, "CatchClause");
      }
      node.finalizer = this.eat(types$1._finally) ? this.parseBlock() : null;
      if (!node.handler && !node.finalizer) {
        this.raise(node.start, "Missing catch or finally clause");
      }
      return this.finishNode(node, "TryStatement");
    };
    pp$8.parseVarStatement = function(node, kind, allowMissingInitializer) {
      this.next();
      this.parseVar(node, false, kind, allowMissingInitializer);
      this.semicolon();
      return this.finishNode(node, "VariableDeclaration");
    };
    pp$8.parseWhileStatement = function(node) {
      this.next();
      node.test = this.parseParenExpression();
      this.labels.push(loopLabel);
      node.body = this.parseStatement("while");
      this.labels.pop();
      return this.finishNode(node, "WhileStatement");
    };
    pp$8.parseWithStatement = function(node) {
      if (this.strict) {
        this.raise(this.start, "'with' in strict mode");
      }
      this.next();
      node.object = this.parseParenExpression();
      node.body = this.parseStatement("with");
      return this.finishNode(node, "WithStatement");
    };
    pp$8.parseEmptyStatement = function(node) {
      this.next();
      return this.finishNode(node, "EmptyStatement");
    };
    pp$8.parseLabeledStatement = function(node, maybeName, expr, context) {
      for (var i$1 = 0, list2 = this.labels; i$1 < list2.length; i$1 += 1) {
        var label2 = list2[i$1];
        if (label2.name === maybeName) {
          this.raise(expr.start, "Label '" + maybeName + "' is already declared");
        }
      }
      var kind = this.type.isLoop ? "loop" : this.type === types$1._switch ? "switch" : null;
      for (var i2 = this.labels.length - 1; i2 >= 0; i2--) {
        var label$1 = this.labels[i2];
        if (label$1.statementStart === node.start) {
          label$1.statementStart = this.start;
          label$1.kind = kind;
        } else {
          break;
        }
      }
      this.labels.push({ name: maybeName, kind, statementStart: this.start });
      node.body = this.parseStatement(context ? context.indexOf("label") === -1 ? context + "label" : context : "label");
      this.labels.pop();
      node.label = expr;
      return this.finishNode(node, "LabeledStatement");
    };
    pp$8.parseExpressionStatement = function(node, expr) {
      node.expression = expr;
      this.semicolon();
      return this.finishNode(node, "ExpressionStatement");
    };
    pp$8.parseBlock = function(createNewLexicalScope, node, exitStrict) {
      if (createNewLexicalScope === void 0) createNewLexicalScope = true;
      if (node === void 0) node = this.startNode();
      node.body = [];
      this.expect(types$1.braceL);
      if (createNewLexicalScope) {
        this.enterScope(0);
      }
      while (this.type !== types$1.braceR) {
        var stmt = this.parseStatement(null);
        node.body.push(stmt);
      }
      if (exitStrict) {
        this.strict = false;
      }
      this.next();
      if (createNewLexicalScope) {
        this.exitScope();
      }
      return this.finishNode(node, "BlockStatement");
    };
    pp$8.parseFor = function(node, init) {
      node.init = init;
      this.expect(types$1.semi);
      node.test = this.type === types$1.semi ? null : this.parseExpression();
      this.expect(types$1.semi);
      node.update = this.type === types$1.parenR ? null : this.parseExpression();
      this.expect(types$1.parenR);
      node.body = this.parseStatement("for");
      this.exitScope();
      this.labels.pop();
      return this.finishNode(node, "ForStatement");
    };
    pp$8.parseForIn = function(node, init) {
      var isForIn = this.type === types$1._in;
      this.next();
      if (init.type === "VariableDeclaration" && init.declarations[0].init != null && (!isForIn || this.options.ecmaVersion < 8 || this.strict || init.kind !== "var" || init.declarations[0].id.type !== "Identifier")) {
        this.raise(
          init.start,
          (isForIn ? "for-in" : "for-of") + " loop variable declaration may not have an initializer"
        );
      }
      node.left = init;
      node.right = isForIn ? this.parseExpression() : this.parseMaybeAssign();
      this.expect(types$1.parenR);
      node.body = this.parseStatement("for");
      this.exitScope();
      this.labels.pop();
      return this.finishNode(node, isForIn ? "ForInStatement" : "ForOfStatement");
    };
    pp$8.parseVar = function(node, isFor, kind, allowMissingInitializer) {
      node.declarations = [];
      node.kind = kind;
      for (; ; ) {
        var decl = this.startNode();
        this.parseVarId(decl, kind);
        if (this.eat(types$1.eq)) {
          decl.init = this.parseMaybeAssign(isFor);
        } else if (!allowMissingInitializer && kind === "const" && !(this.type === types$1._in || this.options.ecmaVersion >= 6 && this.isContextual("of"))) {
          this.unexpected();
        } else if (!allowMissingInitializer && (kind === "using" || kind === "await using") && this.options.ecmaVersion >= 17 && this.type !== types$1._in && !this.isContextual("of")) {
          this.raise(this.lastTokEnd, "Missing initializer in " + kind + " declaration");
        } else if (!allowMissingInitializer && decl.id.type !== "Identifier" && !(isFor && (this.type === types$1._in || this.isContextual("of")))) {
          this.raise(this.lastTokEnd, "Complex binding patterns require an initialization value");
        } else {
          decl.init = null;
        }
        node.declarations.push(this.finishNode(decl, "VariableDeclarator"));
        if (!this.eat(types$1.comma)) {
          break;
        }
      }
      return node;
    };
    pp$8.parseVarId = function(decl, kind) {
      decl.id = kind === "using" || kind === "await using" ? this.parseIdent() : this.parseBindingAtom();
      this.checkLValPattern(decl.id, kind === "var" ? BIND_VAR : BIND_LEXICAL, false);
    };
    FUNC_STATEMENT = 1;
    FUNC_HANGING_STATEMENT = 2;
    FUNC_NULLABLE_ID = 4;
    pp$8.parseFunction = function(node, statement, allowExpressionBody, isAsync, forInit) {
      this.initFunction(node);
      if (this.options.ecmaVersion >= 9 || this.options.ecmaVersion >= 6 && !isAsync) {
        if (this.type === types$1.star && statement & FUNC_HANGING_STATEMENT) {
          this.unexpected();
        }
        node.generator = this.eat(types$1.star);
      }
      if (this.options.ecmaVersion >= 8) {
        node.async = !!isAsync;
      }
      if (statement & FUNC_STATEMENT) {
        node.id = statement & FUNC_NULLABLE_ID && this.type !== types$1.name ? null : this.parseIdent();
        if (node.id && !(statement & FUNC_HANGING_STATEMENT)) {
          this.checkLValSimple(node.id, this.strict || node.generator || node.async ? this.treatFunctionsAsVar ? BIND_VAR : BIND_LEXICAL : BIND_FUNCTION);
        }
      }
      var oldYieldPos = this.yieldPos, oldAwaitPos = this.awaitPos, oldAwaitIdentPos = this.awaitIdentPos;
      this.yieldPos = 0;
      this.awaitPos = 0;
      this.awaitIdentPos = 0;
      this.enterScope(functionFlags(node.async, node.generator));
      if (!(statement & FUNC_STATEMENT)) {
        node.id = this.type === types$1.name ? this.parseIdent() : null;
      }
      this.parseFunctionParams(node);
      this.parseFunctionBody(node, allowExpressionBody, false, forInit);
      this.yieldPos = oldYieldPos;
      this.awaitPos = oldAwaitPos;
      this.awaitIdentPos = oldAwaitIdentPos;
      return this.finishNode(node, statement & FUNC_STATEMENT ? "FunctionDeclaration" : "FunctionExpression");
    };
    pp$8.parseFunctionParams = function(node) {
      this.expect(types$1.parenL);
      node.params = this.parseBindingList(types$1.parenR, false, this.options.ecmaVersion >= 8);
      this.checkYieldAwaitInDefaultParams();
    };
    pp$8.parseClass = function(node, isStatement) {
      this.next();
      var oldStrict = this.strict;
      this.strict = true;
      this.parseClassId(node, isStatement);
      this.parseClassSuper(node);
      var privateNameMap = this.enterClassBody();
      var classBody = this.startNode();
      var hadConstructor = false;
      classBody.body = [];
      this.expect(types$1.braceL);
      while (this.type !== types$1.braceR) {
        var element = this.parseClassElement(node.superClass !== null);
        if (element) {
          classBody.body.push(element);
          if (element.type === "MethodDefinition" && element.kind === "constructor") {
            if (hadConstructor) {
              this.raiseRecoverable(element.start, "Duplicate constructor in the same class");
            }
            hadConstructor = true;
          } else if (element.key && element.key.type === "PrivateIdentifier" && isPrivateNameConflicted(privateNameMap, element)) {
            this.raiseRecoverable(element.key.start, "Identifier '#" + element.key.name + "' has already been declared");
          }
        }
      }
      this.strict = oldStrict;
      this.next();
      node.body = this.finishNode(classBody, "ClassBody");
      this.exitClassBody();
      return this.finishNode(node, isStatement ? "ClassDeclaration" : "ClassExpression");
    };
    pp$8.parseClassElement = function(constructorAllowsSuper) {
      if (this.eat(types$1.semi)) {
        return null;
      }
      var ecmaVersion2 = this.options.ecmaVersion;
      var node = this.startNode();
      var keyName = "";
      var isGenerator = false;
      var isAsync = false;
      var kind = "method";
      var isStatic = false;
      if (this.eatContextual("static")) {
        if (ecmaVersion2 >= 13 && this.eat(types$1.braceL)) {
          this.parseClassStaticBlock(node);
          return node;
        }
        if (this.isClassElementNameStart() || this.type === types$1.star) {
          isStatic = true;
        } else {
          keyName = "static";
        }
      }
      node.static = isStatic;
      if (!keyName && ecmaVersion2 >= 8 && this.eatContextual("async")) {
        if ((this.isClassElementNameStart() || this.type === types$1.star) && !this.canInsertSemicolon()) {
          isAsync = true;
        } else {
          keyName = "async";
        }
      }
      if (!keyName && (ecmaVersion2 >= 9 || !isAsync) && this.eat(types$1.star)) {
        isGenerator = true;
      }
      if (!keyName && !isAsync && !isGenerator) {
        var lastValue = this.value;
        if (this.eatContextual("get") || this.eatContextual("set")) {
          if (this.isClassElementNameStart()) {
            kind = lastValue;
          } else {
            keyName = lastValue;
          }
        }
      }
      if (keyName) {
        node.computed = false;
        node.key = this.startNodeAt(this.lastTokStart, this.lastTokStartLoc);
        node.key.name = keyName;
        this.finishNode(node.key, "Identifier");
      } else {
        this.parseClassElementName(node);
      }
      if (ecmaVersion2 < 13 || this.type === types$1.parenL || kind !== "method" || isGenerator || isAsync) {
        var isConstructor2 = !node.static && checkKeyName(node, "constructor");
        var allowsDirectSuper = isConstructor2 && constructorAllowsSuper;
        if (isConstructor2 && kind !== "method") {
          this.raise(node.key.start, "Constructor can't have get/set modifier");
        }
        node.kind = isConstructor2 ? "constructor" : kind;
        this.parseClassMethod(node, isGenerator, isAsync, allowsDirectSuper);
      } else {
        this.parseClassField(node);
      }
      return node;
    };
    pp$8.isClassElementNameStart = function() {
      return this.type === types$1.name || this.type === types$1.privateId || this.type === types$1.num || this.type === types$1.string || this.type === types$1.bracketL || this.type.keyword;
    };
    pp$8.parseClassElementName = function(element) {
      if (this.type === types$1.privateId) {
        if (this.value === "constructor") {
          this.raise(this.start, "Classes can't have an element named '#constructor'");
        }
        element.computed = false;
        element.key = this.parsePrivateIdent();
      } else {
        this.parsePropertyName(element);
      }
    };
    pp$8.parseClassMethod = function(method, isGenerator, isAsync, allowsDirectSuper) {
      var key = method.key;
      if (method.kind === "constructor") {
        if (isGenerator) {
          this.raise(key.start, "Constructor can't be a generator");
        }
        if (isAsync) {
          this.raise(key.start, "Constructor can't be an async method");
        }
      } else if (method.static && checkKeyName(method, "prototype")) {
        this.raise(key.start, "Classes may not have a static property named prototype");
      }
      var value = method.value = this.parseMethod(isGenerator, isAsync, allowsDirectSuper);
      if (method.kind === "get" && value.params.length !== 0) {
        this.raiseRecoverable(value.start, "getter should have no params");
      }
      if (method.kind === "set" && value.params.length !== 1) {
        this.raiseRecoverable(value.start, "setter should have exactly one param");
      }
      if (method.kind === "set" && value.params[0].type === "RestElement") {
        this.raiseRecoverable(value.params[0].start, "Setter cannot use rest params");
      }
      return this.finishNode(method, "MethodDefinition");
    };
    pp$8.parseClassField = function(field) {
      if (checkKeyName(field, "constructor")) {
        this.raise(field.key.start, "Classes can't have a field named 'constructor'");
      } else if (field.static && checkKeyName(field, "prototype")) {
        this.raise(field.key.start, "Classes can't have a static field named 'prototype'");
      }
      if (this.eat(types$1.eq)) {
        this.enterScope(SCOPE_CLASS_FIELD_INIT | SCOPE_SUPER);
        field.value = this.parseMaybeAssign();
        this.exitScope();
      } else {
        field.value = null;
      }
      this.semicolon();
      return this.finishNode(field, "PropertyDefinition");
    };
    pp$8.parseClassStaticBlock = function(node) {
      node.body = [];
      var oldLabels = this.labels;
      this.labels = [];
      this.enterScope(SCOPE_CLASS_STATIC_BLOCK | SCOPE_SUPER);
      while (this.type !== types$1.braceR) {
        var stmt = this.parseStatement(null);
        node.body.push(stmt);
      }
      this.next();
      this.exitScope();
      this.labels = oldLabels;
      return this.finishNode(node, "StaticBlock");
    };
    pp$8.parseClassId = function(node, isStatement) {
      if (this.type === types$1.name) {
        node.id = this.parseIdent();
        if (isStatement) {
          this.checkLValSimple(node.id, BIND_LEXICAL, false);
        }
      } else {
        if (isStatement === true) {
          this.unexpected();
        }
        node.id = null;
      }
    };
    pp$8.parseClassSuper = function(node) {
      node.superClass = this.eat(types$1._extends) ? this.parseExprSubscripts(null, false) : null;
    };
    pp$8.enterClassBody = function() {
      var element = { declared: /* @__PURE__ */ Object.create(null), used: [] };
      this.privateNameStack.push(element);
      return element.declared;
    };
    pp$8.exitClassBody = function() {
      var ref2 = this.privateNameStack.pop();
      var declared = ref2.declared;
      var used = ref2.used;
      if (!this.options.checkPrivateFields) {
        return;
      }
      var len = this.privateNameStack.length;
      var parent = len === 0 ? null : this.privateNameStack[len - 1];
      for (var i2 = 0; i2 < used.length; ++i2) {
        var id = used[i2];
        if (!hasOwn(declared, id.name)) {
          if (parent) {
            parent.used.push(id);
          } else {
            this.raiseRecoverable(id.start, "Private field '#" + id.name + "' must be declared in an enclosing class");
          }
        }
      }
    };
    pp$8.parseExportAllDeclaration = function(node, exports$1) {
      if (this.options.ecmaVersion >= 11) {
        if (this.eatContextual("as")) {
          node.exported = this.parseModuleExportName();
          this.checkExport(exports$1, node.exported, this.lastTokStart);
        } else {
          node.exported = null;
        }
      }
      this.expectContextual("from");
      if (this.type !== types$1.string) {
        this.unexpected();
      }
      node.source = this.parseExprAtom();
      if (this.options.ecmaVersion >= 16) {
        node.attributes = this.parseWithClause();
      }
      this.semicolon();
      return this.finishNode(node, "ExportAllDeclaration");
    };
    pp$8.parseExport = function(node, exports$1) {
      this.next();
      if (this.eat(types$1.star)) {
        return this.parseExportAllDeclaration(node, exports$1);
      }
      if (this.eat(types$1._default)) {
        this.checkExport(exports$1, "default", this.lastTokStart);
        node.declaration = this.parseExportDefaultDeclaration();
        return this.finishNode(node, "ExportDefaultDeclaration");
      }
      if (this.shouldParseExportStatement()) {
        node.declaration = this.parseExportDeclaration(node);
        if (node.declaration.type === "VariableDeclaration") {
          this.checkVariableExport(exports$1, node.declaration.declarations);
        } else {
          this.checkExport(exports$1, node.declaration.id, node.declaration.id.start);
        }
        node.specifiers = [];
        node.source = null;
        if (this.options.ecmaVersion >= 16) {
          node.attributes = [];
        }
      } else {
        node.declaration = null;
        node.specifiers = this.parseExportSpecifiers(exports$1);
        if (this.eatContextual("from")) {
          if (this.type !== types$1.string) {
            this.unexpected();
          }
          node.source = this.parseExprAtom();
          if (this.options.ecmaVersion >= 16) {
            node.attributes = this.parseWithClause();
          }
        } else {
          for (var i2 = 0, list2 = node.specifiers; i2 < list2.length; i2 += 1) {
            var spec = list2[i2];
            this.checkUnreserved(spec.local);
            this.checkLocalExport(spec.local);
            if (spec.local.type === "Literal") {
              this.raise(spec.local.start, "A string literal cannot be used as an exported binding without `from`.");
            }
          }
          node.source = null;
          if (this.options.ecmaVersion >= 16) {
            node.attributes = [];
          }
        }
        this.semicolon();
      }
      return this.finishNode(node, "ExportNamedDeclaration");
    };
    pp$8.parseExportDeclaration = function(node) {
      return this.parseStatement(null);
    };
    pp$8.parseExportDefaultDeclaration = function() {
      var isAsync;
      if (this.type === types$1._function || (isAsync = this.isAsyncFunction())) {
        var fNode = this.startNode();
        this.next();
        if (isAsync) {
          this.next();
        }
        return this.parseFunction(fNode, FUNC_STATEMENT | FUNC_NULLABLE_ID, false, isAsync);
      } else if (this.type === types$1._class) {
        var cNode = this.startNode();
        return this.parseClass(cNode, "nullableID");
      } else {
        var declaration = this.parseMaybeAssign();
        this.semicolon();
        return declaration;
      }
    };
    pp$8.checkExport = function(exports$1, name, pos) {
      if (!exports$1) {
        return;
      }
      if (typeof name !== "string") {
        name = name.type === "Identifier" ? name.name : name.value;
      }
      if (hasOwn(exports$1, name)) {
        this.raiseRecoverable(pos, "Duplicate export '" + name + "'");
      }
      exports$1[name] = true;
    };
    pp$8.checkPatternExport = function(exports$1, pat) {
      var type = pat.type;
      if (type === "Identifier") {
        this.checkExport(exports$1, pat, pat.start);
      } else if (type === "ObjectPattern") {
        for (var i2 = 0, list2 = pat.properties; i2 < list2.length; i2 += 1) {
          var prop = list2[i2];
          this.checkPatternExport(exports$1, prop);
        }
      } else if (type === "ArrayPattern") {
        for (var i$1 = 0, list$1 = pat.elements; i$1 < list$1.length; i$1 += 1) {
          var elt = list$1[i$1];
          if (elt) {
            this.checkPatternExport(exports$1, elt);
          }
        }
      } else if (type === "Property") {
        this.checkPatternExport(exports$1, pat.value);
      } else if (type === "AssignmentPattern") {
        this.checkPatternExport(exports$1, pat.left);
      } else if (type === "RestElement") {
        this.checkPatternExport(exports$1, pat.argument);
      }
    };
    pp$8.checkVariableExport = function(exports$1, decls) {
      if (!exports$1) {
        return;
      }
      for (var i2 = 0, list2 = decls; i2 < list2.length; i2 += 1) {
        var decl = list2[i2];
        this.checkPatternExport(exports$1, decl.id);
      }
    };
    pp$8.shouldParseExportStatement = function() {
      return this.type.keyword === "var" || this.type.keyword === "const" || this.type.keyword === "class" || this.type.keyword === "function" || this.isLet() || this.isAsyncFunction();
    };
    pp$8.parseExportSpecifier = function(exports$1) {
      var node = this.startNode();
      node.local = this.parseModuleExportName();
      node.exported = this.eatContextual("as") ? this.parseModuleExportName() : node.local;
      this.checkExport(
        exports$1,
        node.exported,
        node.exported.start
      );
      return this.finishNode(node, "ExportSpecifier");
    };
    pp$8.parseExportSpecifiers = function(exports$1) {
      var nodes = [], first2 = true;
      this.expect(types$1.braceL);
      while (!this.eat(types$1.braceR)) {
        if (!first2) {
          this.expect(types$1.comma);
          if (this.afterTrailingComma(types$1.braceR)) {
            break;
          }
        } else {
          first2 = false;
        }
        nodes.push(this.parseExportSpecifier(exports$1));
      }
      return nodes;
    };
    pp$8.parseImport = function(node) {
      this.next();
      if (this.type === types$1.string) {
        node.specifiers = empty$1;
        node.source = this.parseExprAtom();
      } else {
        node.specifiers = this.parseImportSpecifiers();
        this.expectContextual("from");
        node.source = this.type === types$1.string ? this.parseExprAtom() : this.unexpected();
      }
      if (this.options.ecmaVersion >= 16) {
        node.attributes = this.parseWithClause();
      }
      this.semicolon();
      return this.finishNode(node, "ImportDeclaration");
    };
    pp$8.parseImportSpecifier = function() {
      var node = this.startNode();
      node.imported = this.parseModuleExportName();
      if (this.eatContextual("as")) {
        node.local = this.parseIdent();
      } else {
        this.checkUnreserved(node.imported);
        node.local = node.imported;
      }
      this.checkLValSimple(node.local, BIND_LEXICAL);
      return this.finishNode(node, "ImportSpecifier");
    };
    pp$8.parseImportDefaultSpecifier = function() {
      var node = this.startNode();
      node.local = this.parseIdent();
      this.checkLValSimple(node.local, BIND_LEXICAL);
      return this.finishNode(node, "ImportDefaultSpecifier");
    };
    pp$8.parseImportNamespaceSpecifier = function() {
      var node = this.startNode();
      this.next();
      this.expectContextual("as");
      node.local = this.parseIdent();
      this.checkLValSimple(node.local, BIND_LEXICAL);
      return this.finishNode(node, "ImportNamespaceSpecifier");
    };
    pp$8.parseImportSpecifiers = function() {
      var nodes = [], first2 = true;
      if (this.type === types$1.name) {
        nodes.push(this.parseImportDefaultSpecifier());
        if (!this.eat(types$1.comma)) {
          return nodes;
        }
      }
      if (this.type === types$1.star) {
        nodes.push(this.parseImportNamespaceSpecifier());
        return nodes;
      }
      this.expect(types$1.braceL);
      while (!this.eat(types$1.braceR)) {
        if (!first2) {
          this.expect(types$1.comma);
          if (this.afterTrailingComma(types$1.braceR)) {
            break;
          }
        } else {
          first2 = false;
        }
        nodes.push(this.parseImportSpecifier());
      }
      return nodes;
    };
    pp$8.parseWithClause = function() {
      var nodes = [];
      if (!this.eat(types$1._with)) {
        return nodes;
      }
      this.expect(types$1.braceL);
      var attributeKeys = {};
      var first2 = true;
      while (!this.eat(types$1.braceR)) {
        if (!first2) {
          this.expect(types$1.comma);
          if (this.afterTrailingComma(types$1.braceR)) {
            break;
          }
        } else {
          first2 = false;
        }
        var attr = this.parseImportAttribute();
        var keyName = attr.key.type === "Identifier" ? attr.key.name : attr.key.value;
        if (hasOwn(attributeKeys, keyName)) {
          this.raiseRecoverable(attr.key.start, "Duplicate attribute key '" + keyName + "'");
        }
        attributeKeys[keyName] = true;
        nodes.push(attr);
      }
      return nodes;
    };
    pp$8.parseImportAttribute = function() {
      var node = this.startNode();
      node.key = this.type === types$1.string ? this.parseExprAtom() : this.parseIdent(this.options.allowReserved !== "never");
      this.expect(types$1.colon);
      if (this.type !== types$1.string) {
        this.unexpected();
      }
      node.value = this.parseExprAtom();
      return this.finishNode(node, "ImportAttribute");
    };
    pp$8.parseModuleExportName = function() {
      if (this.options.ecmaVersion >= 13 && this.type === types$1.string) {
        var stringLiteral = this.parseLiteral(this.value);
        if (loneSurrogate.test(stringLiteral.value)) {
          this.raise(stringLiteral.start, "An export name cannot include a lone surrogate.");
        }
        return stringLiteral;
      }
      return this.parseIdent(true);
    };
    pp$8.adaptDirectivePrologue = function(statements) {
      for (var i2 = 0; i2 < statements.length && this.isDirectiveCandidate(statements[i2]); ++i2) {
        statements[i2].directive = statements[i2].expression.raw.slice(1, -1);
      }
    };
    pp$8.isDirectiveCandidate = function(statement) {
      return this.options.ecmaVersion >= 5 && statement.type === "ExpressionStatement" && statement.expression.type === "Literal" && typeof statement.expression.value === "string" && // Reject parenthesized strings.
      (this.input[statement.start] === '"' || this.input[statement.start] === "'");
    };
    pp$7 = Parser2.prototype;
    pp$7.toAssignable = function(node, isBinding, refDestructuringErrors) {
      if (this.options.ecmaVersion >= 6 && node) {
        switch (node.type) {
          case "Identifier":
            if (this.inAsync && node.name === "await") {
              this.raise(node.start, "Cannot use 'await' as identifier inside an async function");
            }
            break;
          case "ObjectPattern":
          case "ArrayPattern":
          case "AssignmentPattern":
          case "RestElement":
            break;
          case "ObjectExpression":
            node.type = "ObjectPattern";
            if (refDestructuringErrors) {
              this.checkPatternErrors(refDestructuringErrors, true);
            }
            for (var i2 = 0, list2 = node.properties; i2 < list2.length; i2 += 1) {
              var prop = list2[i2];
              this.toAssignable(prop, isBinding);
              if (prop.type === "RestElement" && (prop.argument.type === "ArrayPattern" || prop.argument.type === "ObjectPattern")) {
                this.raise(prop.argument.start, "Unexpected token");
              }
            }
            break;
          case "Property":
            if (node.kind !== "init") {
              this.raise(node.key.start, "Object pattern can't contain getter or setter");
            }
            this.toAssignable(node.value, isBinding);
            break;
          case "ArrayExpression":
            node.type = "ArrayPattern";
            if (refDestructuringErrors) {
              this.checkPatternErrors(refDestructuringErrors, true);
            }
            this.toAssignableList(node.elements, isBinding);
            break;
          case "SpreadElement":
            node.type = "RestElement";
            this.toAssignable(node.argument, isBinding);
            if (node.argument.type === "AssignmentPattern") {
              this.raise(node.argument.start, "Rest elements cannot have a default value");
            }
            break;
          case "AssignmentExpression":
            if (node.operator !== "=") {
              this.raise(node.left.end, "Only '=' operator can be used for specifying default value.");
            }
            node.type = "AssignmentPattern";
            delete node.operator;
            this.toAssignable(node.left, isBinding);
            break;
          case "ParenthesizedExpression":
            this.toAssignable(node.expression, isBinding, refDestructuringErrors);
            break;
          case "ChainExpression":
            this.raiseRecoverable(node.start, "Optional chaining cannot appear in left-hand side");
            break;
          case "MemberExpression":
            if (!isBinding) {
              break;
            }
          default:
            this.raise(node.start, "Assigning to rvalue");
        }
      } else if (refDestructuringErrors) {
        this.checkPatternErrors(refDestructuringErrors, true);
      }
      return node;
    };
    pp$7.toAssignableList = function(exprList, isBinding) {
      var end = exprList.length;
      for (var i2 = 0; i2 < end; i2++) {
        var elt = exprList[i2];
        if (elt) {
          this.toAssignable(elt, isBinding);
        }
      }
      if (end) {
        var last = exprList[end - 1];
        if (this.options.ecmaVersion === 6 && isBinding && last && last.type === "RestElement" && last.argument.type !== "Identifier") {
          this.unexpected(last.argument.start);
        }
      }
      return exprList;
    };
    pp$7.parseSpread = function(refDestructuringErrors) {
      var node = this.startNode();
      this.next();
      node.argument = this.parseMaybeAssign(false, refDestructuringErrors);
      return this.finishNode(node, "SpreadElement");
    };
    pp$7.parseRestBinding = function() {
      var node = this.startNode();
      this.next();
      if (this.options.ecmaVersion === 6 && this.type !== types$1.name) {
        this.unexpected();
      }
      node.argument = this.parseBindingAtom();
      return this.finishNode(node, "RestElement");
    };
    pp$7.parseBindingAtom = function() {
      if (this.options.ecmaVersion >= 6) {
        switch (this.type) {
          case types$1.bracketL:
            var node = this.startNode();
            this.next();
            node.elements = this.parseBindingList(types$1.bracketR, true, true);
            return this.finishNode(node, "ArrayPattern");
          case types$1.braceL:
            return this.parseObj(true);
        }
      }
      return this.parseIdent();
    };
    pp$7.parseBindingList = function(close, allowEmpty, allowTrailingComma, allowModifiers) {
      var elts = [], first2 = true;
      while (!this.eat(close)) {
        if (first2) {
          first2 = false;
        } else {
          this.expect(types$1.comma);
        }
        if (allowEmpty && this.type === types$1.comma) {
          elts.push(null);
        } else if (allowTrailingComma && this.afterTrailingComma(close)) {
          break;
        } else if (this.type === types$1.ellipsis) {
          var rest = this.parseRestBinding();
          this.parseBindingListItem(rest);
          elts.push(rest);
          if (this.type === types$1.comma) {
            this.raiseRecoverable(this.start, "Comma is not permitted after the rest element");
          }
          this.expect(close);
          break;
        } else {
          elts.push(this.parseAssignableListItem(allowModifiers));
        }
      }
      return elts;
    };
    pp$7.parseAssignableListItem = function(allowModifiers) {
      var elem = this.parseMaybeDefault(this.start, this.startLoc);
      this.parseBindingListItem(elem);
      return elem;
    };
    pp$7.parseBindingListItem = function(param) {
      return param;
    };
    pp$7.parseMaybeDefault = function(startPos, startLoc, left) {
      left = left || this.parseBindingAtom();
      if (this.options.ecmaVersion < 6 || !this.eat(types$1.eq)) {
        return left;
      }
      var node = this.startNodeAt(startPos, startLoc);
      node.left = left;
      node.right = this.parseMaybeAssign();
      return this.finishNode(node, "AssignmentPattern");
    };
    pp$7.checkLValSimple = function(expr, bindingType, checkClashes) {
      if (bindingType === void 0) bindingType = BIND_NONE;
      var isBind = bindingType !== BIND_NONE;
      switch (expr.type) {
        case "Identifier":
          if (this.strict && this.reservedWordsStrictBind.test(expr.name)) {
            this.raiseRecoverable(expr.start, (isBind ? "Binding " : "Assigning to ") + expr.name + " in strict mode");
          }
          if (isBind) {
            if (bindingType === BIND_LEXICAL && expr.name === "let") {
              this.raiseRecoverable(expr.start, "let is disallowed as a lexically bound name");
            }
            if (checkClashes) {
              if (hasOwn(checkClashes, expr.name)) {
                this.raiseRecoverable(expr.start, "Argument name clash");
              }
              checkClashes[expr.name] = true;
            }
            if (bindingType !== BIND_OUTSIDE) {
              this.declareName(expr.name, bindingType, expr.start);
            }
          }
          break;
        case "ChainExpression":
          this.raiseRecoverable(expr.start, "Optional chaining cannot appear in left-hand side");
          break;
        case "MemberExpression":
          if (isBind) {
            this.raiseRecoverable(expr.start, "Binding member expression");
          }
          break;
        case "ParenthesizedExpression":
          if (isBind) {
            this.raiseRecoverable(expr.start, "Binding parenthesized expression");
          }
          return this.checkLValSimple(expr.expression, bindingType, checkClashes);
        default:
          this.raise(expr.start, (isBind ? "Binding" : "Assigning to") + " rvalue");
      }
    };
    pp$7.checkLValPattern = function(expr, bindingType, checkClashes) {
      if (bindingType === void 0) bindingType = BIND_NONE;
      switch (expr.type) {
        case "ObjectPattern":
          for (var i2 = 0, list2 = expr.properties; i2 < list2.length; i2 += 1) {
            var prop = list2[i2];
            this.checkLValInnerPattern(prop, bindingType, checkClashes);
          }
          break;
        case "ArrayPattern":
          for (var i$1 = 0, list$1 = expr.elements; i$1 < list$1.length; i$1 += 1) {
            var elem = list$1[i$1];
            if (elem) {
              this.checkLValInnerPattern(elem, bindingType, checkClashes);
            }
          }
          break;
        default:
          this.checkLValSimple(expr, bindingType, checkClashes);
      }
    };
    pp$7.checkLValInnerPattern = function(expr, bindingType, checkClashes) {
      if (bindingType === void 0) bindingType = BIND_NONE;
      switch (expr.type) {
        case "Property":
          this.checkLValInnerPattern(expr.value, bindingType, checkClashes);
          break;
        case "AssignmentPattern":
          this.checkLValPattern(expr.left, bindingType, checkClashes);
          break;
        case "RestElement":
          this.checkLValPattern(expr.argument, bindingType, checkClashes);
          break;
        default:
          this.checkLValPattern(expr, bindingType, checkClashes);
      }
    };
    TokContext = function TokContext2(token, isExpr, preserveSpace, override, generator) {
      this.token = token;
      this.isExpr = !!isExpr;
      this.preserveSpace = !!preserveSpace;
      this.override = override;
      this.generator = !!generator;
    };
    types2 = {
      b_stat: new TokContext("{", false),
      b_expr: new TokContext("{", true),
      b_tmpl: new TokContext("${", false),
      p_stat: new TokContext("(", false),
      p_expr: new TokContext("(", true),
      q_tmpl: new TokContext("`", true, true, function(p) {
        return p.tryReadTemplateToken();
      }),
      f_stat: new TokContext("function", false),
      f_expr: new TokContext("function", true),
      f_expr_gen: new TokContext("function", true, false, null, true),
      f_gen: new TokContext("function", false, false, null, true)
    };
    pp$6 = Parser2.prototype;
    pp$6.initialContext = function() {
      return [types2.b_stat];
    };
    pp$6.curContext = function() {
      return this.context[this.context.length - 1];
    };
    pp$6.braceIsBlock = function(prevType) {
      var parent = this.curContext();
      if (parent === types2.f_expr || parent === types2.f_stat) {
        return true;
      }
      if (prevType === types$1.colon && (parent === types2.b_stat || parent === types2.b_expr)) {
        return !parent.isExpr;
      }
      if (prevType === types$1._return || prevType === types$1.name && this.exprAllowed) {
        return lineBreak.test(this.input.slice(this.lastTokEnd, this.start));
      }
      if (prevType === types$1._else || prevType === types$1.semi || prevType === types$1.eof || prevType === types$1.parenR || prevType === types$1.arrow) {
        return true;
      }
      if (prevType === types$1.braceL) {
        return parent === types2.b_stat;
      }
      if (prevType === types$1._var || prevType === types$1._const || prevType === types$1.name) {
        return false;
      }
      return !this.exprAllowed;
    };
    pp$6.inGeneratorContext = function() {
      for (var i2 = this.context.length - 1; i2 >= 1; i2--) {
        var context = this.context[i2];
        if (context.token === "function") {
          return context.generator;
        }
      }
      return false;
    };
    pp$6.updateContext = function(prevType) {
      var update, type = this.type;
      if (type.keyword && prevType === types$1.dot) {
        this.exprAllowed = false;
      } else if (update = type.updateContext) {
        update.call(this, prevType);
      } else {
        this.exprAllowed = type.beforeExpr;
      }
    };
    pp$6.overrideContext = function(tokenCtx) {
      if (this.curContext() !== tokenCtx) {
        this.context[this.context.length - 1] = tokenCtx;
      }
    };
    types$1.parenR.updateContext = types$1.braceR.updateContext = function() {
      if (this.context.length === 1) {
        this.exprAllowed = true;
        return;
      }
      var out = this.context.pop();
      if (out === types2.b_stat && this.curContext().token === "function") {
        out = this.context.pop();
      }
      this.exprAllowed = !out.isExpr;
    };
    types$1.braceL.updateContext = function(prevType) {
      this.context.push(this.braceIsBlock(prevType) ? types2.b_stat : types2.b_expr);
      this.exprAllowed = true;
    };
    types$1.dollarBraceL.updateContext = function() {
      this.context.push(types2.b_tmpl);
      this.exprAllowed = true;
    };
    types$1.parenL.updateContext = function(prevType) {
      var statementParens = prevType === types$1._if || prevType === types$1._for || prevType === types$1._with || prevType === types$1._while;
      this.context.push(statementParens ? types2.p_stat : types2.p_expr);
      this.exprAllowed = true;
    };
    types$1.incDec.updateContext = function() {
    };
    types$1._function.updateContext = types$1._class.updateContext = function(prevType) {
      if (prevType.beforeExpr && prevType !== types$1._else && !(prevType === types$1.semi && this.curContext() !== types2.p_stat) && !(prevType === types$1._return && lineBreak.test(this.input.slice(this.lastTokEnd, this.start))) && !((prevType === types$1.colon || prevType === types$1.braceL) && this.curContext() === types2.b_stat)) {
        this.context.push(types2.f_expr);
      } else {
        this.context.push(types2.f_stat);
      }
      this.exprAllowed = false;
    };
    types$1.colon.updateContext = function() {
      if (this.curContext().token === "function") {
        this.context.pop();
      }
      this.exprAllowed = true;
    };
    types$1.backQuote.updateContext = function() {
      if (this.curContext() === types2.q_tmpl) {
        this.context.pop();
      } else {
        this.context.push(types2.q_tmpl);
      }
      this.exprAllowed = false;
    };
    types$1.star.updateContext = function(prevType) {
      if (prevType === types$1._function) {
        var index = this.context.length - 1;
        if (this.context[index] === types2.f_expr) {
          this.context[index] = types2.f_expr_gen;
        } else {
          this.context[index] = types2.f_gen;
        }
      }
      this.exprAllowed = true;
    };
    types$1.name.updateContext = function(prevType) {
      var allowed = false;
      if (this.options.ecmaVersion >= 6 && prevType !== types$1.dot) {
        if (this.value === "of" && !this.exprAllowed || this.value === "yield" && this.inGeneratorContext()) {
          allowed = true;
        }
      }
      this.exprAllowed = allowed;
    };
    pp$5 = Parser2.prototype;
    pp$5.checkPropClash = function(prop, propHash, refDestructuringErrors) {
      if (this.options.ecmaVersion >= 9 && prop.type === "SpreadElement") {
        return;
      }
      if (this.options.ecmaVersion >= 6 && (prop.computed || prop.method || prop.shorthand)) {
        return;
      }
      var key = prop.key;
      var name;
      switch (key.type) {
        case "Identifier":
          name = key.name;
          break;
        case "Literal":
          name = String(key.value);
          break;
        default:
          return;
      }
      var kind = prop.kind;
      if (this.options.ecmaVersion >= 6) {
        if (name === "__proto__" && kind === "init") {
          if (propHash.proto) {
            if (refDestructuringErrors) {
              if (refDestructuringErrors.doubleProto < 0) {
                refDestructuringErrors.doubleProto = key.start;
              }
            } else {
              this.raiseRecoverable(key.start, "Redefinition of __proto__ property");
            }
          }
          propHash.proto = true;
        }
        return;
      }
      name = "$" + name;
      var other = propHash[name];
      if (other) {
        var redefinition;
        if (kind === "init") {
          redefinition = this.strict && other.init || other.get || other.set;
        } else {
          redefinition = other.init || other[kind];
        }
        if (redefinition) {
          this.raiseRecoverable(key.start, "Redefinition of property");
        }
      } else {
        other = propHash[name] = {
          init: false,
          get: false,
          set: false
        };
      }
      other[kind] = true;
    };
    pp$5.parseExpression = function(forInit, refDestructuringErrors) {
      var this$1$1 = this;
      return this.catchStackOverflow(function() {
        var startPos = this$1$1.start, startLoc = this$1$1.startLoc;
        var expr = this$1$1.parseMaybeAssign(forInit, refDestructuringErrors);
        if (this$1$1.type === types$1.comma) {
          var node = this$1$1.startNodeAt(startPos, startLoc);
          node.expressions = [expr];
          while (this$1$1.eat(types$1.comma)) {
            node.expressions.push(this$1$1.parseMaybeAssign(forInit, refDestructuringErrors));
          }
          return this$1$1.finishNode(node, "SequenceExpression");
        }
        return expr;
      });
    };
    pp$5.parseMaybeAssign = function(forInit, refDestructuringErrors, afterLeftParse) {
      if (this.isContextual("yield")) {
        if (this.inGenerator) {
          return this.parseYield(forInit);
        } else {
          this.exprAllowed = false;
        }
      }
      var ownDestructuringErrors = false, oldParenAssign = -1, oldTrailingComma = -1, oldDoubleProto = -1;
      if (refDestructuringErrors) {
        oldParenAssign = refDestructuringErrors.parenthesizedAssign;
        oldTrailingComma = refDestructuringErrors.trailingComma;
        oldDoubleProto = refDestructuringErrors.doubleProto;
        refDestructuringErrors.parenthesizedAssign = refDestructuringErrors.trailingComma = -1;
      } else {
        refDestructuringErrors = new DestructuringErrors();
        ownDestructuringErrors = true;
      }
      var startPos = this.start, startLoc = this.startLoc;
      if (this.type === types$1.parenL || this.type === types$1.name) {
        this.potentialArrowAt = this.start;
        this.potentialArrowInForAwait = forInit === "await";
      }
      var left = this.parseMaybeConditional(forInit, refDestructuringErrors);
      if (afterLeftParse) {
        left = afterLeftParse.call(this, left, startPos, startLoc);
      }
      if (this.type.isAssign) {
        var node = this.startNodeAt(startPos, startLoc);
        node.operator = this.value;
        if (this.type === types$1.eq) {
          left = this.toAssignable(left, false, refDestructuringErrors);
        }
        if (!ownDestructuringErrors) {
          refDestructuringErrors.parenthesizedAssign = refDestructuringErrors.trailingComma = refDestructuringErrors.doubleProto = -1;
        }
        if (refDestructuringErrors.shorthandAssign >= left.start) {
          refDestructuringErrors.shorthandAssign = -1;
        }
        if (this.type === types$1.eq) {
          this.checkLValPattern(left);
        } else {
          this.checkLValSimple(left);
        }
        node.left = left;
        this.next();
        node.right = this.parseMaybeAssign(forInit);
        if (oldDoubleProto > -1) {
          refDestructuringErrors.doubleProto = oldDoubleProto;
        }
        return this.finishNode(node, "AssignmentExpression");
      } else {
        if (ownDestructuringErrors) {
          this.checkExpressionErrors(refDestructuringErrors, true);
        }
      }
      if (oldParenAssign > -1) {
        refDestructuringErrors.parenthesizedAssign = oldParenAssign;
      }
      if (oldTrailingComma > -1) {
        refDestructuringErrors.trailingComma = oldTrailingComma;
      }
      return left;
    };
    pp$5.parseMaybeConditional = function(forInit, refDestructuringErrors) {
      var startPos = this.start, startLoc = this.startLoc;
      var expr = this.parseExprOps(forInit, refDestructuringErrors);
      if (this.checkExpressionErrors(refDestructuringErrors)) {
        return expr;
      }
      if (!(expr.type === "ArrowFunctionExpression" && expr.start === startPos) && this.eat(types$1.question)) {
        var node = this.startNodeAt(startPos, startLoc);
        node.test = expr;
        node.consequent = this.parseMaybeAssign();
        this.expect(types$1.colon);
        node.alternate = this.parseMaybeAssign(forInit);
        return this.finishNode(node, "ConditionalExpression");
      }
      return expr;
    };
    pp$5.parseExprOps = function(forInit, refDestructuringErrors) {
      var startPos = this.start, startLoc = this.startLoc;
      var expr = this.parseMaybeUnary(refDestructuringErrors, false, false, forInit);
      if (this.checkExpressionErrors(refDestructuringErrors)) {
        return expr;
      }
      return expr.start === startPos && expr.type === "ArrowFunctionExpression" ? expr : this.parseExprOp(expr, startPos, startLoc, -1, forInit);
    };
    pp$5.parseExprOp = function(left, leftStartPos, leftStartLoc, minPrec, forInit) {
      var prec = this.type.binop;
      if (prec != null && (!forInit || this.type !== types$1._in)) {
        if (prec > minPrec) {
          var logical = this.type === types$1.logicalOR || this.type === types$1.logicalAND;
          var coalesce = this.type === types$1.coalesce;
          if (coalesce) {
            prec = types$1.logicalAND.binop;
          }
          var op = this.value;
          this.next();
          var startPos = this.start, startLoc = this.startLoc;
          var right = this.parseExprOp(this.parseMaybeUnary(null, false, false, forInit), startPos, startLoc, prec, forInit);
          var node = this.buildBinary(leftStartPos, leftStartLoc, left, right, op, logical || coalesce);
          if (logical && this.type === types$1.coalesce || coalesce && (this.type === types$1.logicalOR || this.type === types$1.logicalAND)) {
            this.raiseRecoverable(this.start, "Logical expressions and coalesce expressions cannot be mixed. Wrap either by parentheses");
          }
          return this.parseExprOp(node, leftStartPos, leftStartLoc, minPrec, forInit);
        }
      }
      return left;
    };
    pp$5.buildBinary = function(startPos, startLoc, left, right, op, logical) {
      if (right.type === "PrivateIdentifier") {
        this.raise(right.start, "Private identifier can only be left side of binary expression");
      }
      var node = this.startNodeAt(startPos, startLoc);
      node.left = left;
      node.operator = op;
      node.right = right;
      return this.finishNode(node, logical ? "LogicalExpression" : "BinaryExpression");
    };
    pp$5.parseMaybeUnary = function(refDestructuringErrors, sawUnary, incDec, forInit) {
      var startPos = this.start, startLoc = this.startLoc, expr;
      if (this.isContextual("await") && this.canAwait) {
        expr = this.parseAwait(forInit);
        sawUnary = true;
      } else if (this.type.prefix) {
        var node = this.startNode(), update = this.type === types$1.incDec;
        node.operator = this.value;
        node.prefix = true;
        this.next();
        node.argument = this.parseMaybeUnary(null, true, update, forInit);
        this.checkExpressionErrors(refDestructuringErrors, true);
        if (update) {
          this.checkLValSimple(node.argument);
        } else if (this.strict && node.operator === "delete" && isLocalVariableAccess(node.argument)) {
          this.raiseRecoverable(node.start, "Deleting local variable in strict mode");
        } else if (node.operator === "delete" && isPrivateFieldAccess(node.argument)) {
          this.raiseRecoverable(node.start, "Private fields can not be deleted");
        } else {
          sawUnary = true;
        }
        expr = this.finishNode(node, update ? "UpdateExpression" : "UnaryExpression");
      } else if (!sawUnary && this.type === types$1.privateId) {
        if ((forInit || this.privateNameStack.length === 0) && this.options.checkPrivateFields) {
          this.unexpected();
        }
        expr = this.parsePrivateIdent();
        if (this.type !== types$1._in) {
          this.unexpected();
        }
      } else {
        expr = this.parseExprSubscripts(refDestructuringErrors, forInit);
        if (this.checkExpressionErrors(refDestructuringErrors)) {
          return expr;
        }
        while (this.type.postfix && !this.canInsertSemicolon()) {
          var node$1 = this.startNodeAt(startPos, startLoc);
          node$1.operator = this.value;
          node$1.prefix = false;
          node$1.argument = expr;
          this.checkLValSimple(expr);
          this.next();
          expr = this.finishNode(node$1, "UpdateExpression");
        }
      }
      if (!incDec && !(expr.type === "ArrowFunctionExpression" && expr.start === startPos) && this.eat(types$1.starstar)) {
        if (sawUnary) {
          this.unexpected(this.lastTokStart);
        } else {
          return this.buildBinary(startPos, startLoc, expr, this.parseMaybeUnary(null, false, false, forInit), "**", false);
        }
      } else {
        return expr;
      }
    };
    pp$5.parseExprSubscripts = function(refDestructuringErrors, forInit) {
      var startPos = this.start, startLoc = this.startLoc;
      var expr = this.parseExprAtom(refDestructuringErrors, forInit);
      if (expr.type === "ArrowFunctionExpression" && this.input.slice(this.lastTokStart, this.lastTokEnd) !== ")") {
        return expr;
      }
      var result = this.parseSubscripts(expr, startPos, startLoc, false, forInit);
      if (refDestructuringErrors && result.type === "MemberExpression") {
        if (refDestructuringErrors.parenthesizedAssign >= result.start) {
          refDestructuringErrors.parenthesizedAssign = -1;
        }
        if (refDestructuringErrors.parenthesizedBind >= result.start) {
          refDestructuringErrors.parenthesizedBind = -1;
        }
        if (refDestructuringErrors.trailingComma >= result.start) {
          refDestructuringErrors.trailingComma = -1;
        }
      }
      return result;
    };
    pp$5.parseSubscripts = function(base, startPos, startLoc, noCalls, forInit) {
      var maybeAsyncArrow = this.options.ecmaVersion >= 8 && base.type === "Identifier" && base.name === "async" && this.lastTokEnd === base.end && !this.canInsertSemicolon() && base.end - base.start === 5 && this.potentialArrowAt === base.start;
      var optionalChained = false;
      while (true) {
        var element = this.parseSubscript(base, startPos, startLoc, noCalls, maybeAsyncArrow, optionalChained, forInit);
        if (element.optional) {
          optionalChained = true;
        }
        if (element === base || element.type === "ArrowFunctionExpression") {
          if (optionalChained) {
            var chainNode = this.startNodeAt(startPos, startLoc);
            chainNode.expression = element;
            element = this.finishNode(chainNode, "ChainExpression");
          }
          return element;
        }
        base = element;
      }
    };
    pp$5.shouldParseAsyncArrow = function() {
      return !this.canInsertSemicolon() && this.eat(types$1.arrow);
    };
    pp$5.parseSubscriptAsyncArrow = function(startPos, startLoc, exprList, forInit) {
      return this.parseArrowExpression(this.startNodeAt(startPos, startLoc), exprList, true, forInit);
    };
    pp$5.parseSubscript = function(base, startPos, startLoc, noCalls, maybeAsyncArrow, optionalChained, forInit) {
      var optionalSupported = this.options.ecmaVersion >= 11;
      var optional = optionalSupported && this.eat(types$1.questionDot);
      if (noCalls && optional) {
        this.raise(this.lastTokStart, "Optional chaining cannot appear in the callee of new expressions");
      }
      var computed = this.eat(types$1.bracketL);
      if (computed || optional && this.type !== types$1.parenL && this.type !== types$1.backQuote || this.eat(types$1.dot)) {
        var node = this.startNodeAt(startPos, startLoc);
        node.object = base;
        if (computed) {
          node.property = this.parseExpression();
          this.expect(types$1.bracketR);
        } else if (this.type === types$1.privateId && base.type !== "Super") {
          node.property = this.parsePrivateIdent();
        } else {
          node.property = this.parseIdent(this.options.allowReserved !== "never");
        }
        node.computed = !!computed;
        if (optionalSupported) {
          node.optional = optional;
        }
        base = this.finishNode(node, "MemberExpression");
      } else if (!noCalls && this.eat(types$1.parenL)) {
        var refDestructuringErrors = new DestructuringErrors(), oldYieldPos = this.yieldPos, oldAwaitPos = this.awaitPos, oldAwaitIdentPos = this.awaitIdentPos;
        this.yieldPos = 0;
        this.awaitPos = 0;
        this.awaitIdentPos = 0;
        var exprList = this.parseExprList(types$1.parenR, this.options.ecmaVersion >= 8, false, refDestructuringErrors);
        if (maybeAsyncArrow && !optional && this.shouldParseAsyncArrow()) {
          this.checkPatternErrors(refDestructuringErrors, false);
          this.checkYieldAwaitInDefaultParams();
          if (this.awaitIdentPos > 0) {
            this.raise(this.awaitIdentPos, "Cannot use 'await' as identifier inside an async function");
          }
          this.yieldPos = oldYieldPos;
          this.awaitPos = oldAwaitPos;
          this.awaitIdentPos = oldAwaitIdentPos;
          return this.parseSubscriptAsyncArrow(startPos, startLoc, exprList, forInit);
        }
        this.checkExpressionErrors(refDestructuringErrors, true);
        this.yieldPos = oldYieldPos || this.yieldPos;
        this.awaitPos = oldAwaitPos || this.awaitPos;
        this.awaitIdentPos = oldAwaitIdentPos || this.awaitIdentPos;
        var node$1 = this.startNodeAt(startPos, startLoc);
        node$1.callee = base;
        node$1.arguments = exprList;
        if (optionalSupported) {
          node$1.optional = optional;
        }
        base = this.finishNode(node$1, "CallExpression");
      } else if (this.type === types$1.backQuote) {
        if (optional || optionalChained) {
          this.raise(this.start, "Optional chaining cannot appear in the tag of tagged template expressions");
        }
        var node$2 = this.startNodeAt(startPos, startLoc);
        node$2.tag = base;
        node$2.quasi = this.parseTemplate({ isTagged: true });
        base = this.finishNode(node$2, "TaggedTemplateExpression");
      }
      return base;
    };
    pp$5.parseExprAtom = function(refDestructuringErrors, forInit, forNew) {
      if (this.type === types$1.slash) {
        this.readRegexp();
      }
      var node, canBeArrow = this.potentialArrowAt === this.start;
      switch (this.type) {
        case types$1._super:
          if (!this.allowSuper) {
            this.raise(this.start, "'super' keyword outside a method");
          }
          node = this.startNode();
          this.next();
          if (this.type === types$1.parenL && !this.allowDirectSuper) {
            this.raise(node.start, "super() call outside constructor of a subclass");
          }
          if (this.type !== types$1.dot && this.type !== types$1.bracketL && this.type !== types$1.parenL) {
            this.unexpected();
          }
          return this.finishNode(node, "Super");
        case types$1._this:
          node = this.startNode();
          this.next();
          return this.finishNode(node, "ThisExpression");
        case types$1.name:
          var startPos = this.start, startLoc = this.startLoc, containsEsc = this.containsEsc;
          var id = this.parseIdent(false);
          if (this.options.ecmaVersion >= 8 && !containsEsc && id.name === "async" && !this.canInsertSemicolon() && this.eat(types$1._function)) {
            this.overrideContext(types2.f_expr);
            return this.parseFunction(this.startNodeAt(startPos, startLoc), 0, false, true, forInit);
          }
          if (canBeArrow && !this.canInsertSemicolon()) {
            if (this.eat(types$1.arrow)) {
              return this.parseArrowExpression(this.startNodeAt(startPos, startLoc), [id], false, forInit);
            }
            if (this.options.ecmaVersion >= 8 && id.name === "async" && this.type === types$1.name && !containsEsc && (!this.potentialArrowInForAwait || this.value !== "of" || this.containsEsc)) {
              id = this.parseIdent(false);
              if (this.canInsertSemicolon() || !this.eat(types$1.arrow)) {
                this.unexpected();
              }
              return this.parseArrowExpression(this.startNodeAt(startPos, startLoc), [id], true, forInit);
            }
          }
          return id;
        case types$1.regexp:
          var value = this.value;
          node = this.parseLiteral(value.value);
          node.regex = { pattern: value.pattern, flags: value.flags };
          return node;
        case types$1.num:
        case types$1.string:
          return this.parseLiteral(this.value);
        case types$1._null:
        case types$1._true:
        case types$1._false:
          node = this.startNode();
          node.value = this.type === types$1._null ? null : this.type === types$1._true;
          node.raw = this.type.keyword;
          this.next();
          return this.finishNode(node, "Literal");
        case types$1.parenL:
          var start = this.start, expr = this.parseParenAndDistinguishExpression(canBeArrow, forInit);
          if (refDestructuringErrors) {
            if (refDestructuringErrors.parenthesizedAssign < 0 && !this.isSimpleAssignTarget(expr)) {
              refDestructuringErrors.parenthesizedAssign = start;
            }
            if (refDestructuringErrors.parenthesizedBind < 0) {
              refDestructuringErrors.parenthesizedBind = start;
            }
          }
          return expr;
        case types$1.bracketL:
          node = this.startNode();
          this.next();
          node.elements = this.parseExprList(types$1.bracketR, true, true, refDestructuringErrors);
          return this.finishNode(node, "ArrayExpression");
        case types$1.braceL:
          this.overrideContext(types2.b_expr);
          return this.parseObj(false, refDestructuringErrors);
        case types$1._function:
          node = this.startNode();
          this.next();
          return this.parseFunction(node, 0);
        case types$1._class:
          return this.parseClass(this.startNode(), false);
        case types$1._new:
          return this.parseNew();
        case types$1.backQuote:
          return this.parseTemplate();
        case types$1._import:
          if (this.options.ecmaVersion >= 11) {
            return this.parseExprImport(forNew);
          } else {
            return this.unexpected();
          }
        default:
          return this.parseExprAtomDefault();
      }
    };
    pp$5.parseExprAtomDefault = function() {
      this.unexpected();
    };
    pp$5.parseExprImport = function(forNew) {
      var node = this.startNode();
      if (this.containsEsc) {
        this.raiseRecoverable(this.start, "Escape sequence in keyword import");
      }
      this.next();
      if (this.type === types$1.parenL && !forNew) {
        return this.parseDynamicImport(node);
      } else if (this.type === types$1.dot) {
        var meta = this.startNodeAt(node.start, node.loc && node.loc.start);
        meta.name = "import";
        node.meta = this.finishNode(meta, "Identifier");
        return this.parseImportMeta(node);
      } else {
        this.unexpected();
      }
    };
    pp$5.parseDynamicImport = function(node) {
      this.next();
      node.source = this.parseMaybeAssign();
      if (this.options.ecmaVersion >= 16) {
        if (!this.eat(types$1.parenR)) {
          this.expect(types$1.comma);
          if (!this.afterTrailingComma(types$1.parenR)) {
            node.options = this.parseMaybeAssign();
            if (!this.eat(types$1.parenR)) {
              this.expect(types$1.comma);
              if (!this.afterTrailingComma(types$1.parenR)) {
                this.unexpected();
              }
            }
          } else {
            node.options = null;
          }
        } else {
          node.options = null;
        }
      } else {
        if (!this.eat(types$1.parenR)) {
          var errorPos = this.start;
          if (this.eat(types$1.comma) && this.eat(types$1.parenR)) {
            this.raiseRecoverable(errorPos, "Trailing comma is not allowed in import()");
          } else {
            this.unexpected(errorPos);
          }
        }
      }
      return this.finishNode(node, "ImportExpression");
    };
    pp$5.parseImportMeta = function(node) {
      this.next();
      var containsEsc = this.containsEsc;
      node.property = this.parseIdent(true);
      if (node.property.name !== "meta") {
        this.raiseRecoverable(node.property.start, "The only valid meta property for import is 'import.meta'");
      }
      if (containsEsc) {
        this.raiseRecoverable(node.start, "'import.meta' must not contain escaped characters");
      }
      if (this.options.sourceType !== "module" && !this.options.allowImportExportEverywhere) {
        this.raiseRecoverable(node.start, "Cannot use 'import.meta' outside a module");
      }
      return this.finishNode(node, "MetaProperty");
    };
    pp$5.parseLiteral = function(value) {
      var node = this.startNode();
      node.value = value;
      node.raw = this.input.slice(this.start, this.end);
      if (node.raw.charCodeAt(node.raw.length - 1) === 110) {
        node.bigint = node.value != null ? node.value.toString() : node.raw.slice(0, -1).replace(/_/g, "");
      }
      this.next();
      return this.finishNode(node, "Literal");
    };
    pp$5.parseParenExpression = function() {
      this.expect(types$1.parenL);
      var val = this.parseExpression();
      this.expect(types$1.parenR);
      return val;
    };
    pp$5.shouldParseArrow = function(exprList) {
      return !this.canInsertSemicolon();
    };
    pp$5.parseParenAndDistinguishExpression = function(canBeArrow, forInit) {
      var startPos = this.start, startLoc = this.startLoc, val, allowTrailingComma = this.options.ecmaVersion >= 8;
      if (this.options.ecmaVersion >= 6) {
        this.next();
        var innerStartPos = this.start, innerStartLoc = this.startLoc;
        var exprList = [], first2 = true, lastIsComma = false;
        var refDestructuringErrors = new DestructuringErrors(), oldYieldPos = this.yieldPos, oldAwaitPos = this.awaitPos, spreadStart;
        this.yieldPos = 0;
        this.awaitPos = 0;
        while (this.type !== types$1.parenR) {
          first2 ? first2 = false : this.expect(types$1.comma);
          if (allowTrailingComma && this.afterTrailingComma(types$1.parenR, true)) {
            lastIsComma = true;
            break;
          } else if (this.type === types$1.ellipsis) {
            spreadStart = this.start;
            exprList.push(this.parseParenItem(this.parseRestBinding()));
            if (this.type === types$1.comma) {
              this.raiseRecoverable(
                this.start,
                "Comma is not permitted after the rest element"
              );
            }
            break;
          } else {
            exprList.push(this.parseMaybeAssign(false, refDestructuringErrors, this.parseParenItem));
          }
        }
        var innerEndPos = this.lastTokEnd, innerEndLoc = this.lastTokEndLoc;
        this.expect(types$1.parenR);
        if (canBeArrow && this.shouldParseArrow(exprList) && this.eat(types$1.arrow)) {
          this.checkPatternErrors(refDestructuringErrors, false);
          this.checkYieldAwaitInDefaultParams();
          this.yieldPos = oldYieldPos;
          this.awaitPos = oldAwaitPos;
          return this.parseParenArrowList(startPos, startLoc, exprList, forInit);
        }
        if (!exprList.length || lastIsComma) {
          this.unexpected(this.lastTokStart);
        }
        if (spreadStart) {
          this.unexpected(spreadStart);
        }
        this.checkExpressionErrors(refDestructuringErrors, true);
        this.yieldPos = oldYieldPos || this.yieldPos;
        this.awaitPos = oldAwaitPos || this.awaitPos;
        if (exprList.length > 1) {
          val = this.startNodeAt(innerStartPos, innerStartLoc);
          val.expressions = exprList;
          this.finishNodeAt(val, "SequenceExpression", innerEndPos, innerEndLoc);
        } else {
          val = exprList[0];
        }
      } else {
        val = this.parseParenExpression();
      }
      if (this.options.preserveParens) {
        var par = this.startNodeAt(startPos, startLoc);
        par.expression = val;
        return this.finishNode(par, "ParenthesizedExpression");
      } else {
        return val;
      }
    };
    pp$5.parseParenItem = function(item) {
      return item;
    };
    pp$5.parseParenArrowList = function(startPos, startLoc, exprList, forInit) {
      return this.parseArrowExpression(this.startNodeAt(startPos, startLoc), exprList, false, forInit);
    };
    empty = [];
    pp$5.parseNew = function() {
      if (this.containsEsc) {
        this.raiseRecoverable(this.start, "Escape sequence in keyword new");
      }
      var node = this.startNode();
      this.next();
      if (this.options.ecmaVersion >= 6 && this.type === types$1.dot) {
        var meta = this.startNodeAt(node.start, node.loc && node.loc.start);
        meta.name = "new";
        node.meta = this.finishNode(meta, "Identifier");
        this.next();
        var containsEsc = this.containsEsc;
        node.property = this.parseIdent(true);
        if (node.property.name !== "target") {
          this.raiseRecoverable(node.property.start, "The only valid meta property for new is 'new.target'");
        }
        if (containsEsc) {
          this.raiseRecoverable(node.start, "'new.target' must not contain escaped characters");
        }
        if (!this.allowNewDotTarget) {
          this.raiseRecoverable(node.start, "'new.target' can only be used in functions and class static block");
        }
        return this.finishNode(node, "MetaProperty");
      }
      var startPos = this.start, startLoc = this.startLoc;
      node.callee = this.parseSubscripts(this.parseExprAtom(null, false, true), startPos, startLoc, true, false);
      if (node.callee.type === "Super") {
        this.raiseRecoverable(startPos, "Invalid use of 'super'");
      }
      if (this.eat(types$1.parenL)) {
        node.arguments = this.parseExprList(types$1.parenR, this.options.ecmaVersion >= 8, false);
      } else {
        node.arguments = empty;
      }
      return this.finishNode(node, "NewExpression");
    };
    pp$5.parseTemplateElement = function(ref2) {
      var isTagged = ref2.isTagged;
      var elem = this.startNode();
      if (this.type === types$1.invalidTemplate) {
        if (!isTagged) {
          this.raiseRecoverable(this.start, "Bad escape sequence in untagged template literal");
        }
        elem.value = {
          raw: this.value.replace(/\r\n?/g, "\n"),
          cooked: null
        };
      } else {
        elem.value = {
          raw: this.input.slice(this.start, this.end).replace(/\r\n?/g, "\n"),
          cooked: this.value
        };
      }
      this.next();
      elem.tail = this.type === types$1.backQuote;
      return this.finishNode(elem, "TemplateElement");
    };
    pp$5.parseTemplate = function(ref2) {
      if (ref2 === void 0) ref2 = {};
      var isTagged = ref2.isTagged;
      if (isTagged === void 0) isTagged = false;
      var node = this.startNode();
      this.next();
      node.expressions = [];
      var curElt = this.parseTemplateElement({ isTagged });
      node.quasis = [curElt];
      while (!curElt.tail) {
        if (this.type === types$1.eof) {
          this.raise(this.pos, "Unterminated template literal");
        }
        this.expect(types$1.dollarBraceL);
        node.expressions.push(this.parseExpression());
        this.expect(types$1.braceR);
        node.quasis.push(curElt = this.parseTemplateElement({ isTagged }));
      }
      this.next();
      return this.finishNode(node, "TemplateLiteral");
    };
    pp$5.isAsyncProp = function(prop) {
      return !prop.computed && prop.key.type === "Identifier" && prop.key.name === "async" && (this.type === types$1.name || this.type === types$1.num || this.type === types$1.string || this.type === types$1.bracketL || this.type.keyword || this.options.ecmaVersion >= 9 && this.type === types$1.star) && !lineBreak.test(this.input.slice(this.lastTokEnd, this.start));
    };
    pp$5.parseObj = function(isPattern, refDestructuringErrors) {
      var node = this.startNode(), first2 = true, propHash = {};
      node.properties = [];
      this.next();
      while (!this.eat(types$1.braceR)) {
        if (!first2) {
          this.expect(types$1.comma);
          if (this.options.ecmaVersion >= 5 && this.afterTrailingComma(types$1.braceR)) {
            break;
          }
        } else {
          first2 = false;
        }
        var prop = this.parseProperty(isPattern, refDestructuringErrors);
        if (!isPattern) {
          this.checkPropClash(prop, propHash, refDestructuringErrors);
        }
        node.properties.push(prop);
      }
      return this.finishNode(node, isPattern ? "ObjectPattern" : "ObjectExpression");
    };
    pp$5.parseProperty = function(isPattern, refDestructuringErrors) {
      var prop = this.startNode(), isGenerator, isAsync, startPos, startLoc;
      if (this.options.ecmaVersion >= 9 && this.eat(types$1.ellipsis)) {
        if (isPattern) {
          prop.argument = this.parseIdent(false);
          if (this.type === types$1.comma) {
            this.raiseRecoverable(this.start, "Comma is not permitted after the rest element");
          }
          return this.finishNode(prop, "RestElement");
        }
        prop.argument = this.parseMaybeAssign(false, refDestructuringErrors);
        if (this.type === types$1.comma && refDestructuringErrors && refDestructuringErrors.trailingComma < 0) {
          refDestructuringErrors.trailingComma = this.start;
        }
        return this.finishNode(prop, "SpreadElement");
      }
      if (this.options.ecmaVersion >= 6) {
        prop.method = false;
        prop.shorthand = false;
        if (isPattern || refDestructuringErrors) {
          startPos = this.start;
          startLoc = this.startLoc;
        }
        if (!isPattern) {
          isGenerator = this.eat(types$1.star);
        }
      }
      var containsEsc = this.containsEsc;
      this.parsePropertyName(prop);
      if (!isPattern && !containsEsc && this.options.ecmaVersion >= 8 && !isGenerator && this.isAsyncProp(prop)) {
        isAsync = true;
        isGenerator = this.options.ecmaVersion >= 9 && this.eat(types$1.star);
        this.parsePropertyName(prop);
      } else {
        isAsync = false;
      }
      this.parsePropertyValue(prop, isPattern, isGenerator, isAsync, startPos, startLoc, refDestructuringErrors, containsEsc);
      return this.finishNode(prop, "Property");
    };
    pp$5.parseGetterSetter = function(prop) {
      var kind = prop.key.name;
      this.parsePropertyName(prop);
      prop.value = this.parseMethod(false);
      prop.kind = kind;
      var paramCount = prop.kind === "get" ? 0 : 1;
      if (prop.value.params.length !== paramCount) {
        var start = prop.value.start;
        if (prop.kind === "get") {
          this.raiseRecoverable(start, "getter should have no params");
        } else {
          this.raiseRecoverable(start, "setter should have exactly one param");
        }
      } else {
        if (prop.kind === "set" && prop.value.params[0].type === "RestElement") {
          this.raiseRecoverable(prop.value.params[0].start, "Setter cannot use rest params");
        }
      }
    };
    pp$5.parsePropertyValue = function(prop, isPattern, isGenerator, isAsync, startPos, startLoc, refDestructuringErrors, containsEsc) {
      if ((isGenerator || isAsync) && this.type === types$1.colon) {
        this.unexpected();
      }
      if (this.eat(types$1.colon)) {
        prop.value = isPattern ? this.parseMaybeDefault(this.start, this.startLoc) : this.parseMaybeAssign(false, refDestructuringErrors);
        prop.kind = "init";
      } else if (this.options.ecmaVersion >= 6 && this.type === types$1.parenL) {
        if (isPattern) {
          this.unexpected();
        }
        prop.method = true;
        prop.value = this.parseMethod(isGenerator, isAsync);
        prop.kind = "init";
      } else if (!isPattern && !containsEsc && this.options.ecmaVersion >= 5 && !prop.computed && prop.key.type === "Identifier" && (prop.key.name === "get" || prop.key.name === "set") && (this.type !== types$1.comma && this.type !== types$1.braceR && this.type !== types$1.eq)) {
        if (isGenerator || isAsync) {
          this.unexpected();
        }
        this.parseGetterSetter(prop);
      } else if (this.options.ecmaVersion >= 6 && !prop.computed && prop.key.type === "Identifier") {
        if (isGenerator || isAsync) {
          this.unexpected();
        }
        this.checkUnreserved(prop.key);
        if (prop.key.name === "await" && !this.awaitIdentPos) {
          this.awaitIdentPos = startPos;
        }
        if (isPattern) {
          prop.value = this.parseMaybeDefault(startPos, startLoc, this.copyNode(prop.key));
        } else if (this.type === types$1.eq && refDestructuringErrors) {
          if (refDestructuringErrors.shorthandAssign < 0) {
            refDestructuringErrors.shorthandAssign = this.start;
          }
          prop.value = this.parseMaybeDefault(startPos, startLoc, this.copyNode(prop.key));
        } else {
          prop.value = this.copyNode(prop.key);
        }
        prop.kind = "init";
        prop.shorthand = true;
      } else {
        this.unexpected();
      }
    };
    pp$5.parsePropertyName = function(prop) {
      if (this.options.ecmaVersion >= 6) {
        if (this.eat(types$1.bracketL)) {
          prop.computed = true;
          prop.key = this.parseMaybeAssign();
          this.expect(types$1.bracketR);
          return prop.key;
        } else {
          prop.computed = false;
        }
      }
      return prop.key = this.type === types$1.num || this.type === types$1.string ? this.parseExprAtom() : this.parseIdent(this.options.allowReserved !== "never");
    };
    pp$5.initFunction = function(node) {
      node.id = null;
      if (this.options.ecmaVersion >= 6) {
        node.generator = node.expression = false;
      }
      if (this.options.ecmaVersion >= 8) {
        node.async = false;
      }
    };
    pp$5.parseMethod = function(isGenerator, isAsync, allowDirectSuper) {
      var node = this.startNode(), oldYieldPos = this.yieldPos, oldAwaitPos = this.awaitPos, oldAwaitIdentPos = this.awaitIdentPos;
      this.initFunction(node);
      if (this.options.ecmaVersion >= 6) {
        node.generator = isGenerator;
      }
      if (this.options.ecmaVersion >= 8) {
        node.async = !!isAsync;
      }
      this.yieldPos = 0;
      this.awaitPos = 0;
      this.awaitIdentPos = 0;
      this.enterScope(functionFlags(isAsync, node.generator) | SCOPE_SUPER | (allowDirectSuper ? SCOPE_DIRECT_SUPER : 0));
      this.expect(types$1.parenL);
      node.params = this.parseBindingList(types$1.parenR, false, this.options.ecmaVersion >= 8);
      this.checkYieldAwaitInDefaultParams();
      this.parseFunctionBody(node, false, true, false);
      this.yieldPos = oldYieldPos;
      this.awaitPos = oldAwaitPos;
      this.awaitIdentPos = oldAwaitIdentPos;
      return this.finishNode(node, "FunctionExpression");
    };
    pp$5.parseArrowExpression = function(node, params, isAsync, forInit) {
      var oldYieldPos = this.yieldPos, oldAwaitPos = this.awaitPos, oldAwaitIdentPos = this.awaitIdentPos;
      this.enterScope(functionFlags(isAsync, false) | SCOPE_ARROW);
      this.initFunction(node);
      if (this.options.ecmaVersion >= 8) {
        node.async = !!isAsync;
      }
      this.yieldPos = 0;
      this.awaitPos = 0;
      this.awaitIdentPos = 0;
      node.params = this.toAssignableList(params, true);
      this.parseFunctionBody(node, true, false, forInit);
      this.yieldPos = oldYieldPos;
      this.awaitPos = oldAwaitPos;
      this.awaitIdentPos = oldAwaitIdentPos;
      return this.finishNode(node, "ArrowFunctionExpression");
    };
    pp$5.parseFunctionBody = function(node, isArrowFunction, isMethod, forInit) {
      var isExpression = isArrowFunction && this.type !== types$1.braceL;
      var oldStrict = this.strict, useStrict = false;
      if (isExpression) {
        node.body = this.parseMaybeAssign(forInit);
        node.expression = true;
        this.checkParams(node, false);
      } else {
        var nonSimple = this.options.ecmaVersion >= 7 && !this.isSimpleParamList(node.params);
        if (!oldStrict || nonSimple) {
          useStrict = this.strictDirective(this.end);
          if (useStrict && nonSimple) {
            this.raiseRecoverable(node.start, "Illegal 'use strict' directive in function with non-simple parameter list");
          }
        }
        var oldLabels = this.labels;
        this.labels = [];
        if (useStrict) {
          this.strict = true;
        }
        this.checkParams(node, !oldStrict && !useStrict && !isArrowFunction && !isMethod && this.isSimpleParamList(node.params));
        if (this.strict && node.id) {
          this.checkLValSimple(node.id, BIND_OUTSIDE);
        }
        node.body = this.parseBlock(false, void 0, useStrict && !oldStrict);
        node.expression = false;
        this.adaptDirectivePrologue(node.body.body);
        this.labels = oldLabels;
      }
      this.exitScope();
    };
    pp$5.isSimpleParamList = function(params) {
      for (var i2 = 0, list2 = params; i2 < list2.length; i2 += 1) {
        var param = list2[i2];
        if (param.type !== "Identifier") {
          return false;
        }
      }
      return true;
    };
    pp$5.checkParams = function(node, allowDuplicates) {
      var nameHash = /* @__PURE__ */ Object.create(null);
      for (var i2 = 0, list2 = node.params; i2 < list2.length; i2 += 1) {
        var param = list2[i2];
        this.checkLValInnerPattern(param, BIND_VAR, allowDuplicates ? null : nameHash);
      }
    };
    pp$5.parseExprList = function(close, allowTrailingComma, allowEmpty, refDestructuringErrors) {
      var elts = [], first2 = true;
      while (!this.eat(close)) {
        if (!first2) {
          this.expect(types$1.comma);
          if (allowTrailingComma && this.afterTrailingComma(close)) {
            break;
          }
        } else {
          first2 = false;
        }
        var elt = void 0;
        if (allowEmpty && this.type === types$1.comma) {
          elt = null;
        } else if (this.type === types$1.ellipsis) {
          elt = this.parseSpread(refDestructuringErrors);
          if (refDestructuringErrors && this.type === types$1.comma && refDestructuringErrors.trailingComma < 0) {
            refDestructuringErrors.trailingComma = this.start;
          }
        } else {
          elt = this.parseMaybeAssign(false, refDestructuringErrors);
        }
        elts.push(elt);
      }
      return elts;
    };
    pp$5.checkUnreserved = function(ref2) {
      var start = ref2.start;
      var end = ref2.end;
      var name = ref2.name;
      if (this.inGenerator && name === "yield") {
        this.raiseRecoverable(start, "Cannot use 'yield' as identifier inside a generator");
      }
      if (this.inAsync && name === "await") {
        this.raiseRecoverable(start, "Cannot use 'await' as identifier inside an async function");
      }
      if (!(this.currentThisScope().flags & SCOPE_VAR) && name === "arguments") {
        this.raiseRecoverable(start, "Cannot use 'arguments' in class field initializer");
      }
      if (this.inClassStaticBlock && (name === "arguments" || name === "await")) {
        this.raise(start, "Cannot use " + name + " in class static initialization block");
      }
      if (this.keywords.test(name)) {
        this.raise(start, "Unexpected keyword '" + name + "'");
      }
      if (this.options.ecmaVersion < 6 && this.input.slice(start, end).indexOf("\\") !== -1) {
        return;
      }
      var re = this.strict ? this.reservedWordsStrict : this.reservedWords;
      if (re.test(name)) {
        if (!this.inAsync && name === "await") {
          this.raiseRecoverable(start, "Cannot use keyword 'await' outside an async function");
        }
        this.raiseRecoverable(start, "The keyword '" + name + "' is reserved");
      }
    };
    pp$5.parseIdent = function(liberal) {
      var node = this.parseIdentNode();
      this.next(!!liberal);
      this.finishNode(node, "Identifier");
      if (!liberal) {
        this.checkUnreserved(node);
        if (node.name === "await" && !this.awaitIdentPos) {
          this.awaitIdentPos = node.start;
        }
      }
      return node;
    };
    pp$5.parseIdentNode = function() {
      var node = this.startNode();
      if (this.type === types$1.name) {
        node.name = this.value;
      } else if (this.type.keyword) {
        node.name = this.type.keyword;
        if ((node.name === "class" || node.name === "function") && (this.lastTokEnd !== this.lastTokStart + 1 || this.input.charCodeAt(this.lastTokStart) !== 46)) {
          this.context.pop();
        }
        this.type = types$1.name;
      } else {
        this.unexpected();
      }
      return node;
    };
    pp$5.parsePrivateIdent = function() {
      var node = this.startNode();
      if (this.type === types$1.privateId) {
        node.name = this.value;
      } else {
        this.unexpected();
      }
      this.next();
      this.finishNode(node, "PrivateIdentifier");
      if (this.options.checkPrivateFields) {
        if (this.privateNameStack.length === 0) {
          this.raise(node.start, "Private field '#" + node.name + "' must be declared in an enclosing class");
        } else {
          this.privateNameStack[this.privateNameStack.length - 1].used.push(node);
        }
      }
      return node;
    };
    pp$5.parseYield = function(forInit) {
      if (!this.yieldPos) {
        this.yieldPos = this.start;
      }
      var node = this.startNode();
      this.next();
      if (this.type === types$1.semi || this.canInsertSemicolon() || this.type !== types$1.star && !this.type.startsExpr) {
        node.delegate = false;
        node.argument = null;
      } else {
        node.delegate = this.eat(types$1.star);
        node.argument = this.parseMaybeAssign(forInit);
      }
      return this.finishNode(node, "YieldExpression");
    };
    pp$5.parseAwait = function(forInit) {
      if (!this.awaitPos) {
        this.awaitPos = this.start;
      }
      var node = this.startNode();
      this.next();
      node.argument = this.parseMaybeUnary(null, true, false, forInit);
      return this.finishNode(node, "AwaitExpression");
    };
    pp$4 = Parser2.prototype;
    pp$4.raise = function(pos, message) {
      var loc = getLineInfo(this.input, pos);
      message += " (" + loc.line + ":" + loc.column + ")";
      if (this.sourceFile) {
        message += " in " + this.sourceFile;
      }
      var err = new SyntaxError(message);
      err.pos = pos;
      err.loc = loc;
      err.raisedAt = this.pos;
      throw err;
    };
    pp$4.raiseRecoverable = pp$4.raise;
    pp$4.curPosition = function() {
      if (this.options.locations) {
        return new Position(this.curLine, this.pos - this.lineStart);
      }
    };
    pp$3 = Parser2.prototype;
    Scope = function Scope2(flags) {
      this.flags = flags;
      this.var = [];
      this.lexical = [];
      this.functions = [];
    };
    pp$3.enterScope = function(flags) {
      this.scopeStack.push(new Scope(flags));
    };
    pp$3.exitScope = function() {
      this.scopeStack.pop();
    };
    pp$3.treatFunctionsAsVarInScope = function(scope) {
      return scope.flags & SCOPE_FUNCTION || !this.inModule && scope.flags & SCOPE_TOP;
    };
    pp$3.declareName = function(name, bindingType, pos) {
      var redeclared = false;
      if (bindingType === BIND_LEXICAL) {
        var scope = this.currentScope();
        redeclared = scope.lexical.indexOf(name) > -1 || scope.functions.indexOf(name) > -1 || scope.var.indexOf(name) > -1;
        scope.lexical.push(name);
        if (this.inModule && scope.flags & SCOPE_TOP) {
          delete this.undefinedExports[name];
        }
      } else if (bindingType === BIND_SIMPLE_CATCH) {
        var scope$1 = this.currentScope();
        scope$1.lexical.push(name);
      } else if (bindingType === BIND_FUNCTION) {
        var scope$2 = this.currentScope();
        if (this.treatFunctionsAsVar) {
          redeclared = scope$2.lexical.indexOf(name) > -1;
        } else {
          redeclared = scope$2.lexical.indexOf(name) > -1 || scope$2.var.indexOf(name) > -1;
        }
        scope$2.functions.push(name);
      } else {
        for (var i2 = this.scopeStack.length - 1; i2 >= 0; --i2) {
          var scope$3 = this.scopeStack[i2];
          if (scope$3.lexical.indexOf(name) > -1 && !(scope$3.flags & SCOPE_SIMPLE_CATCH && scope$3.lexical[0] === name) || !this.treatFunctionsAsVarInScope(scope$3) && scope$3.functions.indexOf(name) > -1) {
            redeclared = true;
            break;
          }
          scope$3.var.push(name);
          if (this.inModule && scope$3.flags & SCOPE_TOP) {
            delete this.undefinedExports[name];
          }
          if (scope$3.flags & SCOPE_VAR) {
            break;
          }
        }
      }
      if (redeclared) {
        this.raiseRecoverable(pos, "Identifier '" + name + "' has already been declared");
      }
    };
    pp$3.checkLocalExport = function(id) {
      if (this.scopeStack[0].lexical.indexOf(id.name) === -1 && this.scopeStack[0].var.indexOf(id.name) === -1) {
        this.undefinedExports[id.name] = id;
      }
    };
    pp$3.currentScope = function() {
      return this.scopeStack[this.scopeStack.length - 1];
    };
    pp$3.currentVarScope = function() {
      for (var i2 = this.scopeStack.length - 1; ; i2--) {
        var scope = this.scopeStack[i2];
        if (scope.flags & (SCOPE_VAR | SCOPE_CLASS_FIELD_INIT | SCOPE_CLASS_STATIC_BLOCK)) {
          return scope;
        }
      }
    };
    pp$3.currentThisScope = function() {
      for (var i2 = this.scopeStack.length - 1; ; i2--) {
        var scope = this.scopeStack[i2];
        if (scope.flags & (SCOPE_VAR | SCOPE_CLASS_FIELD_INIT | SCOPE_CLASS_STATIC_BLOCK) && !(scope.flags & SCOPE_ARROW)) {
          return scope;
        }
      }
    };
    Node = function Node2(parser, pos, loc) {
      this.type = "";
      this.start = pos;
      this.end = 0;
      if (parser.options.locations) {
        this.loc = new SourceLocation(parser, loc);
      }
      if (parser.options.directSourceFile) {
        this.sourceFile = parser.options.directSourceFile;
      }
      if (parser.options.ranges) {
        this.range = [pos, 0];
      }
    };
    pp$2 = Parser2.prototype;
    pp$2.startNode = function() {
      return new Node(this, this.start, this.startLoc);
    };
    pp$2.startNodeAt = function(pos, loc) {
      return new Node(this, pos, loc);
    };
    pp$2.finishNode = function(node, type) {
      return finishNodeAt.call(this, node, type, this.lastTokEnd, this.lastTokEndLoc);
    };
    pp$2.finishNodeAt = function(node, type, pos, loc) {
      return finishNodeAt.call(this, node, type, pos, loc);
    };
    pp$2.copyNode = function(node) {
      var newNode = new Node(this, node.start, this.startLoc);
      for (var prop in node) {
        newNode[prop] = node[prop];
      }
      return newNode;
    };
    scriptValuesAddedInUnicode = "Berf Beria_Erfe Gara Garay Gukh Gurung_Khema Hrkt Katakana_Or_Hiragana Kawi Kirat_Rai Krai Nag_Mundari Nagm Ol_Onal Onao Sidetic Sidt Sunu Sunuwar Tai_Yo Tayo Todhri Todr Tolong_Siki Tols Tulu_Tigalari Tutg Unknown Zzzz";
    ecma9BinaryProperties = "ASCII ASCII_Hex_Digit AHex Alphabetic Alpha Any Assigned Bidi_Control Bidi_C Bidi_Mirrored Bidi_M Case_Ignorable CI Cased Changes_When_Casefolded CWCF Changes_When_Casemapped CWCM Changes_When_Lowercased CWL Changes_When_NFKC_Casefolded CWKCF Changes_When_Titlecased CWT Changes_When_Uppercased CWU Dash Default_Ignorable_Code_Point DI Deprecated Dep Diacritic Dia Emoji Emoji_Component Emoji_Modifier Emoji_Modifier_Base Emoji_Presentation Extender Ext Grapheme_Base Gr_Base Grapheme_Extend Gr_Ext Hex_Digit Hex IDS_Binary_Operator IDSB IDS_Trinary_Operator IDST ID_Continue IDC ID_Start IDS Ideographic Ideo Join_Control Join_C Logical_Order_Exception LOE Lowercase Lower Math Noncharacter_Code_Point NChar Pattern_Syntax Pat_Syn Pattern_White_Space Pat_WS Quotation_Mark QMark Radical Regional_Indicator RI Sentence_Terminal STerm Soft_Dotted SD Terminal_Punctuation Term Unified_Ideograph UIdeo Uppercase Upper Variation_Selector VS White_Space space XID_Continue XIDC XID_Start XIDS";
    ecma10BinaryProperties = ecma9BinaryProperties + " Extended_Pictographic";
    ecma11BinaryProperties = ecma10BinaryProperties;
    ecma12BinaryProperties = ecma11BinaryProperties + " EBase EComp EMod EPres ExtPict";
    ecma13BinaryProperties = ecma12BinaryProperties;
    ecma14BinaryProperties = ecma13BinaryProperties;
    unicodeBinaryProperties = {
      9: ecma9BinaryProperties,
      10: ecma10BinaryProperties,
      11: ecma11BinaryProperties,
      12: ecma12BinaryProperties,
      13: ecma13BinaryProperties,
      14: ecma14BinaryProperties
    };
    ecma14BinaryPropertiesOfStrings = "Basic_Emoji Emoji_Keycap_Sequence RGI_Emoji_Modifier_Sequence RGI_Emoji_Flag_Sequence RGI_Emoji_Tag_Sequence RGI_Emoji_ZWJ_Sequence RGI_Emoji";
    unicodeBinaryPropertiesOfStrings = {
      9: "",
      10: "",
      11: "",
      12: "",
      13: "",
      14: ecma14BinaryPropertiesOfStrings
    };
    unicodeGeneralCategoryValues = "Cased_Letter LC Close_Punctuation Pe Connector_Punctuation Pc Control Cc cntrl Currency_Symbol Sc Dash_Punctuation Pd Decimal_Number Nd digit Enclosing_Mark Me Final_Punctuation Pf Format Cf Initial_Punctuation Pi Letter L Letter_Number Nl Line_Separator Zl Lowercase_Letter Ll Mark M Combining_Mark Math_Symbol Sm Modifier_Letter Lm Modifier_Symbol Sk Nonspacing_Mark Mn Number N Open_Punctuation Ps Other C Other_Letter Lo Other_Number No Other_Punctuation Po Other_Symbol So Paragraph_Separator Zp Private_Use Co Punctuation P punct Separator Z Space_Separator Zs Spacing_Mark Mc Surrogate Cs Symbol S Titlecase_Letter Lt Unassigned Cn Uppercase_Letter Lu";
    ecma9ScriptValues = "Adlam Adlm Ahom Anatolian_Hieroglyphs Hluw Arabic Arab Armenian Armn Avestan Avst Balinese Bali Bamum Bamu Bassa_Vah Bass Batak Batk Bengali Beng Bhaiksuki Bhks Bopomofo Bopo Brahmi Brah Braille Brai Buginese Bugi Buhid Buhd Canadian_Aboriginal Cans Carian Cari Caucasian_Albanian Aghb Chakma Cakm Cham Cham Cherokee Cher Common Zyyy Coptic Copt Qaac Cuneiform Xsux Cypriot Cprt Cyrillic Cyrl Deseret Dsrt Devanagari Deva Duployan Dupl Egyptian_Hieroglyphs Egyp Elbasan Elba Ethiopic Ethi Georgian Geor Glagolitic Glag Gothic Goth Grantha Gran Greek Grek Gujarati Gujr Gurmukhi Guru Han Hani Hangul Hang Hanunoo Hano Hatran Hatr Hebrew Hebr Hiragana Hira Imperial_Aramaic Armi Inherited Zinh Qaai Inscriptional_Pahlavi Phli Inscriptional_Parthian Prti Javanese Java Kaithi Kthi Kannada Knda Katakana Kana Kayah_Li Kali Kharoshthi Khar Khmer Khmr Khojki Khoj Khudawadi Sind Lao Laoo Latin Latn Lepcha Lepc Limbu Limb Linear_A Lina Linear_B Linb Lisu Lisu Lycian Lyci Lydian Lydi Mahajani Mahj Malayalam Mlym Mandaic Mand Manichaean Mani Marchen Marc Masaram_Gondi Gonm Meetei_Mayek Mtei Mende_Kikakui Mend Meroitic_Cursive Merc Meroitic_Hieroglyphs Mero Miao Plrd Modi Mongolian Mong Mro Mroo Multani Mult Myanmar Mymr Nabataean Nbat New_Tai_Lue Talu Newa Newa Nko Nkoo Nushu Nshu Ogham Ogam Ol_Chiki Olck Old_Hungarian Hung Old_Italic Ital Old_North_Arabian Narb Old_Permic Perm Old_Persian Xpeo Old_South_Arabian Sarb Old_Turkic Orkh Oriya Orya Osage Osge Osmanya Osma Pahawh_Hmong Hmng Palmyrene Palm Pau_Cin_Hau Pauc Phags_Pa Phag Phoenician Phnx Psalter_Pahlavi Phlp Rejang Rjng Runic Runr Samaritan Samr Saurashtra Saur Sharada Shrd Shavian Shaw Siddham Sidd SignWriting Sgnw Sinhala Sinh Sora_Sompeng Sora Soyombo Soyo Sundanese Sund Syloti_Nagri Sylo Syriac Syrc Tagalog Tglg Tagbanwa Tagb Tai_Le Tale Tai_Tham Lana Tai_Viet Tavt Takri Takr Tamil Taml Tangut Tang Telugu Telu Thaana Thaa Thai Thai Tibetan Tibt Tifinagh Tfng Tirhuta Tirh Ugaritic Ugar Vai Vaii Warang_Citi Wara Yi Yiii Zanabazar_Square Zanb";
    ecma10ScriptValues = ecma9ScriptValues + " Dogra Dogr Gunjala_Gondi Gong Hanifi_Rohingya Rohg Makasar Maka Medefaidrin Medf Old_Sogdian Sogo Sogdian Sogd";
    ecma11ScriptValues = ecma10ScriptValues + " Elymaic Elym Nandinagari Nand Nyiakeng_Puachue_Hmong Hmnp Wancho Wcho";
    ecma12ScriptValues = ecma11ScriptValues + " Chorasmian Chrs Diak Dives_Akuru Khitan_Small_Script Kits Yezi Yezidi";
    ecma13ScriptValues = ecma12ScriptValues + " Cypro_Minoan Cpmn Old_Uyghur Ougr Tangsa Tnsa Toto Vithkuqi Vith";
    ecma14ScriptValues = ecma13ScriptValues + " " + scriptValuesAddedInUnicode;
    unicodeScriptValues = {
      9: ecma9ScriptValues,
      10: ecma10ScriptValues,
      11: ecma11ScriptValues,
      12: ecma12ScriptValues,
      13: ecma13ScriptValues,
      14: ecma14ScriptValues
    };
    data = {};
    for (i = 0, list = [9, 10, 11, 12, 13, 14]; i < list.length; i += 1) {
      ecmaVersion = list[i];
      buildUnicodeData(ecmaVersion);
    }
    pp$1 = Parser2.prototype;
    BranchID = function BranchID2(parent, base) {
      this.parent = parent;
      this.base = base || this;
    };
    BranchID.prototype.separatedFrom = function separatedFrom(alt) {
      for (var self = this; self; self = self.parent) {
        for (var other = alt; other; other = other.parent) {
          if (self.base === other.base && self !== other) {
            return true;
          }
        }
      }
      return false;
    };
    BranchID.prototype.sibling = function sibling() {
      return new BranchID(this.parent, this.base);
    };
    RegExpValidationState = function RegExpValidationState2(parser) {
      this.parser = parser;
      this.validFlags = "gim" + (parser.options.ecmaVersion >= 6 ? "uy" : "") + (parser.options.ecmaVersion >= 9 ? "s" : "") + (parser.options.ecmaVersion >= 13 ? "d" : "") + (parser.options.ecmaVersion >= 15 ? "v" : "");
      this.unicodeProperties = data[parser.options.ecmaVersion >= 14 ? 14 : parser.options.ecmaVersion];
      this.source = "";
      this.flags = "";
      this.start = 0;
      this.switchU = false;
      this.switchV = false;
      this.switchN = false;
      this.pos = 0;
      this.lastIntValue = 0;
      this.lastStringValue = "";
      this.lastAssertionIsQuantifiable = false;
      this.numCapturingParens = 0;
      this.maxBackReference = 0;
      this.groupNames = /* @__PURE__ */ Object.create(null);
      this.backReferenceNames = [];
      this.branchID = null;
    };
    RegExpValidationState.prototype.reset = function reset(start, pattern2, flags) {
      var unicodeSets = flags.indexOf("v") !== -1;
      var unicode = flags.indexOf("u") !== -1;
      this.start = start | 0;
      this.source = pattern2 + "";
      this.flags = flags;
      if (unicodeSets && this.parser.options.ecmaVersion >= 15) {
        this.switchU = true;
        this.switchV = true;
        this.switchN = true;
      } else {
        this.switchU = unicode && this.parser.options.ecmaVersion >= 6;
        this.switchV = false;
        this.switchN = unicode && this.parser.options.ecmaVersion >= 9;
      }
    };
    RegExpValidationState.prototype.raise = function raise(message) {
      this.parser.raiseRecoverable(this.start, "Invalid regular expression: /" + this.source + "/: " + message);
    };
    RegExpValidationState.prototype.at = function at(i2, forceU) {
      if (forceU === void 0) forceU = false;
      var s = this.source;
      var l = s.length;
      if (i2 >= l) {
        return -1;
      }
      var c = s.charCodeAt(i2);
      if (!(forceU || this.switchU) || c <= 55295 || c >= 57344 || i2 + 1 >= l) {
        return c;
      }
      var next = s.charCodeAt(i2 + 1);
      return next >= 56320 && next <= 57343 ? (c << 10) + next - 56613888 : c;
    };
    RegExpValidationState.prototype.nextIndex = function nextIndex(i2, forceU) {
      if (forceU === void 0) forceU = false;
      var s = this.source;
      var l = s.length;
      if (i2 >= l) {
        return l;
      }
      var c = s.charCodeAt(i2), next;
      if (!(forceU || this.switchU) || c <= 55295 || c >= 57344 || i2 + 1 >= l || (next = s.charCodeAt(i2 + 1)) < 56320 || next > 57343) {
        return i2 + 1;
      }
      return i2 + 2;
    };
    RegExpValidationState.prototype.current = function current(forceU) {
      if (forceU === void 0) forceU = false;
      return this.at(this.pos, forceU);
    };
    RegExpValidationState.prototype.lookahead = function lookahead(forceU) {
      if (forceU === void 0) forceU = false;
      return this.at(this.nextIndex(this.pos, forceU), forceU);
    };
    RegExpValidationState.prototype.advance = function advance(forceU) {
      if (forceU === void 0) forceU = false;
      this.pos = this.nextIndex(this.pos, forceU);
    };
    RegExpValidationState.prototype.eat = function eat(ch, forceU) {
      if (forceU === void 0) forceU = false;
      if (this.current(forceU) === ch) {
        this.advance(forceU);
        return true;
      }
      return false;
    };
    RegExpValidationState.prototype.eatChars = function eatChars(chs, forceU) {
      if (forceU === void 0) forceU = false;
      var pos = this.pos;
      for (var i2 = 0, list2 = chs; i2 < list2.length; i2 += 1) {
        var ch = list2[i2];
        var current2 = this.at(pos, forceU);
        if (current2 === -1 || current2 !== ch) {
          return false;
        }
        pos = this.nextIndex(pos, forceU);
      }
      this.pos = pos;
      return true;
    };
    pp$1.validateRegExpFlags = function(state) {
      var validFlags = state.validFlags;
      var flags = state.flags;
      var u = false;
      var v = false;
      for (var i2 = 0; i2 < flags.length; i2++) {
        var flag = flags.charAt(i2);
        if (validFlags.indexOf(flag) === -1) {
          this.raise(state.start, "Invalid regular expression flag");
        }
        if (flags.indexOf(flag, i2 + 1) > -1) {
          this.raise(state.start, "Duplicate regular expression flag");
        }
        if (flag === "u") {
          u = true;
        }
        if (flag === "v") {
          v = true;
        }
      }
      if (this.options.ecmaVersion >= 15 && u && v) {
        this.raise(state.start, "Invalid regular expression flag");
      }
    };
    pp$1.validateRegExpPattern = function(state) {
      this.regexp_pattern(state);
      if (!state.switchN && this.options.ecmaVersion >= 9 && hasProp(state.groupNames)) {
        state.switchN = true;
        this.regexp_pattern(state);
      }
    };
    pp$1.regexp_pattern = function(state) {
      state.pos = 0;
      state.lastIntValue = 0;
      state.lastStringValue = "";
      state.lastAssertionIsQuantifiable = false;
      state.numCapturingParens = 0;
      state.maxBackReference = 0;
      state.groupNames = /* @__PURE__ */ Object.create(null);
      state.backReferenceNames.length = 0;
      state.branchID = null;
      this.regexp_disjunction(state);
      if (state.pos !== state.source.length) {
        if (state.eat(
          41
          /* ) */
        )) {
          state.raise("Unmatched ')'");
        }
        if (state.eat(
          93
          /* ] */
        ) || state.eat(
          125
          /* } */
        )) {
          state.raise("Lone quantifier brackets");
        }
      }
      if (state.maxBackReference > state.numCapturingParens) {
        state.raise("Invalid escape");
      }
      for (var i2 = 0, list2 = state.backReferenceNames; i2 < list2.length; i2 += 1) {
        var name = list2[i2];
        if (!state.groupNames[name]) {
          state.raise("Invalid named capture referenced");
        }
      }
    };
    pp$1.regexp_disjunction = function(state) {
      var trackDisjunction = this.options.ecmaVersion >= 16;
      if (trackDisjunction) {
        state.branchID = new BranchID(state.branchID, null);
      }
      this.regexp_alternative(state);
      while (state.eat(
        124
        /* | */
      )) {
        if (trackDisjunction) {
          state.branchID = state.branchID.sibling();
        }
        this.regexp_alternative(state);
      }
      if (trackDisjunction) {
        state.branchID = state.branchID.parent;
      }
      if (this.regexp_eatQuantifier(state, true)) {
        state.raise("Nothing to repeat");
      }
      if (state.eat(
        123
        /* { */
      )) {
        state.raise("Lone quantifier brackets");
      }
    };
    pp$1.regexp_alternative = function(state) {
      while (state.pos < state.source.length && this.regexp_eatTerm(state)) {
      }
    };
    pp$1.regexp_eatTerm = function(state) {
      if (this.regexp_eatAssertion(state)) {
        if (state.lastAssertionIsQuantifiable && this.regexp_eatQuantifier(state)) {
          if (state.switchU) {
            state.raise("Invalid quantifier");
          }
        }
        return true;
      }
      if (state.switchU ? this.regexp_eatAtom(state) : this.regexp_eatExtendedAtom(state)) {
        this.regexp_eatQuantifier(state);
        return true;
      }
      return false;
    };
    pp$1.regexp_eatAssertion = function(state) {
      var start = state.pos;
      state.lastAssertionIsQuantifiable = false;
      if (state.eat(
        94
        /* ^ */
      ) || state.eat(
        36
        /* $ */
      )) {
        return true;
      }
      if (state.eat(
        92
        /* \ */
      )) {
        if (state.eat(
          66
          /* B */
        ) || state.eat(
          98
          /* b */
        )) {
          return true;
        }
        state.pos = start;
      }
      if (state.eat(
        40
        /* ( */
      ) && state.eat(
        63
        /* ? */
      )) {
        var lookbehind = false;
        if (this.options.ecmaVersion >= 9) {
          lookbehind = state.eat(
            60
            /* < */
          );
        }
        if (state.eat(
          61
          /* = */
        ) || state.eat(
          33
          /* ! */
        )) {
          this.regexp_disjunction(state);
          if (!state.eat(
            41
            /* ) */
          )) {
            state.raise("Unterminated group");
          }
          state.lastAssertionIsQuantifiable = !lookbehind;
          return true;
        }
      }
      state.pos = start;
      return false;
    };
    pp$1.regexp_eatQuantifier = function(state, noError) {
      if (noError === void 0) noError = false;
      if (this.regexp_eatQuantifierPrefix(state, noError)) {
        state.eat(
          63
          /* ? */
        );
        return true;
      }
      return false;
    };
    pp$1.regexp_eatQuantifierPrefix = function(state, noError) {
      return state.eat(
        42
        /* * */
      ) || state.eat(
        43
        /* + */
      ) || state.eat(
        63
        /* ? */
      ) || this.regexp_eatBracedQuantifier(state, noError);
    };
    pp$1.regexp_eatBracedQuantifier = function(state, noError) {
      var start = state.pos;
      if (state.eat(
        123
        /* { */
      )) {
        var min = 0, max = -1;
        if (this.regexp_eatDecimalDigits(state)) {
          min = state.lastIntValue;
          if (state.eat(
            44
            /* , */
          ) && this.regexp_eatDecimalDigits(state)) {
            max = state.lastIntValue;
          }
          if (state.eat(
            125
            /* } */
          )) {
            if (max !== -1 && max < min && !noError) {
              state.raise("numbers out of order in {} quantifier");
            }
            return true;
          }
        }
        if (state.switchU && !noError) {
          state.raise("Incomplete quantifier");
        }
        state.pos = start;
      }
      return false;
    };
    pp$1.regexp_eatAtom = function(state) {
      return this.regexp_eatPatternCharacters(state) || state.eat(
        46
        /* . */
      ) || this.regexp_eatReverseSolidusAtomEscape(state) || this.regexp_eatCharacterClass(state) || this.regexp_eatUncapturingGroup(state) || this.regexp_eatCapturingGroup(state);
    };
    pp$1.regexp_eatReverseSolidusAtomEscape = function(state) {
      var start = state.pos;
      if (state.eat(
        92
        /* \ */
      )) {
        if (this.regexp_eatAtomEscape(state)) {
          return true;
        }
        state.pos = start;
      }
      return false;
    };
    pp$1.regexp_eatUncapturingGroup = function(state) {
      var start = state.pos;
      if (state.eat(
        40
        /* ( */
      )) {
        if (state.eat(
          63
          /* ? */
        )) {
          if (this.options.ecmaVersion >= 16) {
            var addModifiers = this.regexp_eatModifiers(state);
            var hasHyphen = state.eat(
              45
              /* - */
            );
            if (addModifiers || hasHyphen) {
              for (var i2 = 0; i2 < addModifiers.length; i2++) {
                var modifier = addModifiers.charAt(i2);
                if (addModifiers.indexOf(modifier, i2 + 1) > -1) {
                  state.raise("Duplicate regular expression modifiers");
                }
              }
              if (hasHyphen) {
                var removeModifiers = this.regexp_eatModifiers(state);
                if (!addModifiers && !removeModifiers && state.current() === 58) {
                  state.raise("Invalid regular expression modifiers");
                }
                for (var i$1 = 0; i$1 < removeModifiers.length; i$1++) {
                  var modifier$1 = removeModifiers.charAt(i$1);
                  if (removeModifiers.indexOf(modifier$1, i$1 + 1) > -1 || addModifiers.indexOf(modifier$1) > -1) {
                    state.raise("Duplicate regular expression modifiers");
                  }
                }
              }
            }
          }
          if (state.eat(
            58
            /* : */
          )) {
            this.regexp_disjunction(state);
            if (state.eat(
              41
              /* ) */
            )) {
              return true;
            }
            state.raise("Unterminated group");
          }
        }
        state.pos = start;
      }
      return false;
    };
    pp$1.regexp_eatCapturingGroup = function(state) {
      if (state.eat(
        40
        /* ( */
      )) {
        if (this.options.ecmaVersion >= 9) {
          this.regexp_groupSpecifier(state);
        } else if (state.current() === 63) {
          state.raise("Invalid group");
        }
        this.regexp_disjunction(state);
        if (state.eat(
          41
          /* ) */
        )) {
          state.numCapturingParens += 1;
          return true;
        }
        state.raise("Unterminated group");
      }
      return false;
    };
    pp$1.regexp_eatModifiers = function(state) {
      var modifiers = "";
      var ch = 0;
      while ((ch = state.current()) !== -1 && isRegularExpressionModifier(ch)) {
        modifiers += codePointToString(ch);
        state.advance();
      }
      return modifiers;
    };
    pp$1.regexp_eatExtendedAtom = function(state) {
      return state.eat(
        46
        /* . */
      ) || this.regexp_eatReverseSolidusAtomEscape(state) || this.regexp_eatCharacterClass(state) || this.regexp_eatUncapturingGroup(state) || this.regexp_eatCapturingGroup(state) || this.regexp_eatInvalidBracedQuantifier(state) || this.regexp_eatExtendedPatternCharacter(state);
    };
    pp$1.regexp_eatInvalidBracedQuantifier = function(state) {
      if (this.regexp_eatBracedQuantifier(state, true)) {
        state.raise("Nothing to repeat");
      }
      return false;
    };
    pp$1.regexp_eatSyntaxCharacter = function(state) {
      var ch = state.current();
      if (isSyntaxCharacter(ch)) {
        state.lastIntValue = ch;
        state.advance();
        return true;
      }
      return false;
    };
    pp$1.regexp_eatPatternCharacters = function(state) {
      var start = state.pos;
      var ch = 0;
      while ((ch = state.current()) !== -1 && !isSyntaxCharacter(ch)) {
        state.advance();
      }
      return state.pos !== start;
    };
    pp$1.regexp_eatExtendedPatternCharacter = function(state) {
      var ch = state.current();
      if (ch !== -1 && ch !== 36 && !(ch >= 40 && ch <= 43) && ch !== 46 && ch !== 63 && ch !== 91 && ch !== 94 && ch !== 124) {
        state.advance();
        return true;
      }
      return false;
    };
    pp$1.regexp_groupSpecifier = function(state) {
      if (state.eat(
        63
        /* ? */
      )) {
        if (!this.regexp_eatGroupName(state)) {
          state.raise("Invalid group");
        }
        var trackDisjunction = this.options.ecmaVersion >= 16;
        var known = state.groupNames[state.lastStringValue];
        if (known) {
          if (trackDisjunction) {
            for (var i2 = 0, list2 = known; i2 < list2.length; i2 += 1) {
              var altID = list2[i2];
              if (!altID.separatedFrom(state.branchID)) {
                state.raise("Duplicate capture group name");
              }
            }
          } else {
            state.raise("Duplicate capture group name");
          }
        }
        if (trackDisjunction) {
          (known || (state.groupNames[state.lastStringValue] = [])).push(state.branchID);
        } else {
          state.groupNames[state.lastStringValue] = true;
        }
      }
    };
    pp$1.regexp_eatGroupName = function(state) {
      state.lastStringValue = "";
      if (state.eat(
        60
        /* < */
      )) {
        if (this.regexp_eatRegExpIdentifierName(state) && state.eat(
          62
          /* > */
        )) {
          return true;
        }
        state.raise("Invalid capture group name");
      }
      return false;
    };
    pp$1.regexp_eatRegExpIdentifierName = function(state) {
      state.lastStringValue = "";
      if (this.regexp_eatRegExpIdentifierStart(state)) {
        state.lastStringValue += codePointToString(state.lastIntValue);
        while (this.regexp_eatRegExpIdentifierPart(state)) {
          state.lastStringValue += codePointToString(state.lastIntValue);
        }
        return true;
      }
      return false;
    };
    pp$1.regexp_eatRegExpIdentifierStart = function(state) {
      var start = state.pos;
      var forceU = this.options.ecmaVersion >= 11;
      var ch = state.current(forceU);
      state.advance(forceU);
      if (ch === 92 && this.regexp_eatRegExpUnicodeEscapeSequence(state, forceU)) {
        ch = state.lastIntValue;
      }
      if (isRegExpIdentifierStart(ch)) {
        state.lastIntValue = ch;
        return true;
      }
      state.pos = start;
      return false;
    };
    pp$1.regexp_eatRegExpIdentifierPart = function(state) {
      var start = state.pos;
      var forceU = this.options.ecmaVersion >= 11;
      var ch = state.current(forceU);
      state.advance(forceU);
      if (ch === 92 && this.regexp_eatRegExpUnicodeEscapeSequence(state, forceU)) {
        ch = state.lastIntValue;
      }
      if (isRegExpIdentifierPart(ch)) {
        state.lastIntValue = ch;
        return true;
      }
      state.pos = start;
      return false;
    };
    pp$1.regexp_eatAtomEscape = function(state) {
      if (this.regexp_eatBackReference(state) || this.regexp_eatCharacterClassEscape(state) || this.regexp_eatCharacterEscape(state) || state.switchN && this.regexp_eatKGroupName(state)) {
        return true;
      }
      if (state.switchU) {
        if (state.current() === 99) {
          state.raise("Invalid unicode escape");
        }
        state.raise("Invalid escape");
      }
      return false;
    };
    pp$1.regexp_eatBackReference = function(state) {
      var start = state.pos;
      if (this.regexp_eatDecimalEscape(state)) {
        var n = state.lastIntValue;
        if (state.switchU) {
          if (n > state.maxBackReference) {
            state.maxBackReference = n;
          }
          return true;
        }
        if (n <= state.numCapturingParens) {
          return true;
        }
        state.pos = start;
      }
      return false;
    };
    pp$1.regexp_eatKGroupName = function(state) {
      if (state.eat(
        107
        /* k */
      )) {
        if (this.regexp_eatGroupName(state)) {
          state.backReferenceNames.push(state.lastStringValue);
          return true;
        }
        state.raise("Invalid named reference");
      }
      return false;
    };
    pp$1.regexp_eatCharacterEscape = function(state) {
      return this.regexp_eatControlEscape(state) || this.regexp_eatCControlLetter(state) || this.regexp_eatZero(state) || this.regexp_eatHexEscapeSequence(state) || this.regexp_eatRegExpUnicodeEscapeSequence(state, false) || !state.switchU && this.regexp_eatLegacyOctalEscapeSequence(state) || this.regexp_eatIdentityEscape(state);
    };
    pp$1.regexp_eatCControlLetter = function(state) {
      var start = state.pos;
      if (state.eat(
        99
        /* c */
      )) {
        if (this.regexp_eatControlLetter(state)) {
          return true;
        }
        state.pos = start;
      }
      return false;
    };
    pp$1.regexp_eatZero = function(state) {
      if (state.current() === 48 && !isDecimalDigit(state.lookahead())) {
        state.lastIntValue = 0;
        state.advance();
        return true;
      }
      return false;
    };
    pp$1.regexp_eatControlEscape = function(state) {
      var ch = state.current();
      if (ch === 116) {
        state.lastIntValue = 9;
        state.advance();
        return true;
      }
      if (ch === 110) {
        state.lastIntValue = 10;
        state.advance();
        return true;
      }
      if (ch === 118) {
        state.lastIntValue = 11;
        state.advance();
        return true;
      }
      if (ch === 102) {
        state.lastIntValue = 12;
        state.advance();
        return true;
      }
      if (ch === 114) {
        state.lastIntValue = 13;
        state.advance();
        return true;
      }
      return false;
    };
    pp$1.regexp_eatControlLetter = function(state) {
      var ch = state.current();
      if (isControlLetter(ch)) {
        state.lastIntValue = ch % 32;
        state.advance();
        return true;
      }
      return false;
    };
    pp$1.regexp_eatRegExpUnicodeEscapeSequence = function(state, forceU) {
      if (forceU === void 0) forceU = false;
      var start = state.pos;
      var switchU = forceU || state.switchU;
      if (state.eat(
        117
        /* u */
      )) {
        if (this.regexp_eatFixedHexDigits(state, 4)) {
          var lead = state.lastIntValue;
          if (switchU && lead >= 55296 && lead <= 56319) {
            var leadSurrogateEnd = state.pos;
            if (state.eat(
              92
              /* \ */
            ) && state.eat(
              117
              /* u */
            ) && this.regexp_eatFixedHexDigits(state, 4)) {
              var trail = state.lastIntValue;
              if (trail >= 56320 && trail <= 57343) {
                state.lastIntValue = (lead - 55296) * 1024 + (trail - 56320) + 65536;
                return true;
              }
            }
            state.pos = leadSurrogateEnd;
            state.lastIntValue = lead;
          }
          return true;
        }
        if (switchU && state.eat(
          123
          /* { */
        ) && this.regexp_eatHexDigits(state) && state.eat(
          125
          /* } */
        ) && isValidUnicode(state.lastIntValue)) {
          return true;
        }
        if (switchU) {
          state.raise("Invalid unicode escape");
        }
        state.pos = start;
      }
      return false;
    };
    pp$1.regexp_eatIdentityEscape = function(state) {
      if (state.switchU) {
        if (this.regexp_eatSyntaxCharacter(state)) {
          return true;
        }
        if (state.eat(
          47
          /* / */
        )) {
          state.lastIntValue = 47;
          return true;
        }
        return false;
      }
      var ch = state.current();
      if (ch !== 99 && (!state.switchN || ch !== 107)) {
        state.lastIntValue = ch;
        state.advance();
        return true;
      }
      return false;
    };
    pp$1.regexp_eatDecimalEscape = function(state) {
      state.lastIntValue = 0;
      var ch = state.current();
      if (ch >= 49 && ch <= 57) {
        do {
          state.lastIntValue = 10 * state.lastIntValue + (ch - 48);
          state.advance();
        } while ((ch = state.current()) >= 48 && ch <= 57);
        return true;
      }
      return false;
    };
    CharSetNone = 0;
    CharSetOk = 1;
    CharSetString = 2;
    pp$1.regexp_eatCharacterClassEscape = function(state) {
      var ch = state.current();
      if (isCharacterClassEscape(ch)) {
        state.lastIntValue = -1;
        state.advance();
        return CharSetOk;
      }
      var negate = false;
      if (state.switchU && this.options.ecmaVersion >= 9 && ((negate = ch === 80) || ch === 112)) {
        state.lastIntValue = -1;
        state.advance();
        var result;
        if (state.eat(
          123
          /* { */
        ) && (result = this.regexp_eatUnicodePropertyValueExpression(state)) && state.eat(
          125
          /* } */
        )) {
          if (negate && result === CharSetString) {
            state.raise("Invalid property name");
          }
          return result;
        }
        state.raise("Invalid property name");
      }
      return CharSetNone;
    };
    pp$1.regexp_eatUnicodePropertyValueExpression = function(state) {
      var start = state.pos;
      if (this.regexp_eatUnicodePropertyName(state) && state.eat(
        61
        /* = */
      )) {
        var name = state.lastStringValue;
        if (this.regexp_eatUnicodePropertyValue(state)) {
          var value = state.lastStringValue;
          this.regexp_validateUnicodePropertyNameAndValue(state, name, value);
          return CharSetOk;
        }
      }
      state.pos = start;
      if (this.regexp_eatLoneUnicodePropertyNameOrValue(state)) {
        var nameOrValue = state.lastStringValue;
        return this.regexp_validateUnicodePropertyNameOrValue(state, nameOrValue);
      }
      return CharSetNone;
    };
    pp$1.regexp_validateUnicodePropertyNameAndValue = function(state, name, value) {
      if (!hasOwn(state.unicodeProperties.nonBinary, name)) {
        state.raise("Invalid property name");
      }
      if (!state.unicodeProperties.nonBinary[name].test(value)) {
        state.raise("Invalid property value");
      }
    };
    pp$1.regexp_validateUnicodePropertyNameOrValue = function(state, nameOrValue) {
      if (state.unicodeProperties.binary.test(nameOrValue)) {
        return CharSetOk;
      }
      if (state.switchV && state.unicodeProperties.binaryOfStrings.test(nameOrValue)) {
        return CharSetString;
      }
      state.raise("Invalid property name");
    };
    pp$1.regexp_eatUnicodePropertyName = function(state) {
      var ch = 0;
      state.lastStringValue = "";
      while (isUnicodePropertyNameCharacter(ch = state.current())) {
        state.lastStringValue += codePointToString(ch);
        state.advance();
      }
      return state.lastStringValue !== "";
    };
    pp$1.regexp_eatUnicodePropertyValue = function(state) {
      var ch = 0;
      state.lastStringValue = "";
      while (isUnicodePropertyValueCharacter(ch = state.current())) {
        state.lastStringValue += codePointToString(ch);
        state.advance();
      }
      return state.lastStringValue !== "";
    };
    pp$1.regexp_eatLoneUnicodePropertyNameOrValue = function(state) {
      return this.regexp_eatUnicodePropertyValue(state);
    };
    pp$1.regexp_eatCharacterClass = function(state) {
      if (state.eat(
        91
        /* [ */
      )) {
        var negate = state.eat(
          94
          /* ^ */
        );
        var result = this.regexp_classContents(state);
        if (!state.eat(
          93
          /* ] */
        )) {
          state.raise("Unterminated character class");
        }
        if (negate && result === CharSetString) {
          state.raise("Negated character class may contain strings");
        }
        return true;
      }
      return false;
    };
    pp$1.regexp_classContents = function(state) {
      if (state.current() === 93) {
        return CharSetOk;
      }
      if (state.switchV) {
        return this.regexp_classSetExpression(state);
      }
      this.regexp_nonEmptyClassRanges(state);
      return CharSetOk;
    };
    pp$1.regexp_nonEmptyClassRanges = function(state) {
      while (this.regexp_eatClassAtom(state)) {
        var left = state.lastIntValue;
        if (state.eat(
          45
          /* - */
        ) && this.regexp_eatClassAtom(state)) {
          var right = state.lastIntValue;
          if (state.switchU && (left === -1 || right === -1)) {
            state.raise("Invalid character class");
          }
          if (left !== -1 && right !== -1 && left > right) {
            state.raise("Range out of order in character class");
          }
        }
      }
    };
    pp$1.regexp_eatClassAtom = function(state) {
      var start = state.pos;
      if (state.eat(
        92
        /* \ */
      )) {
        if (this.regexp_eatClassEscape(state)) {
          return true;
        }
        if (state.switchU) {
          var ch$1 = state.current();
          if (ch$1 === 99 || isOctalDigit(ch$1)) {
            state.raise("Invalid class escape");
          }
          state.raise("Invalid escape");
        }
        state.pos = start;
      }
      var ch = state.current();
      if (ch !== 93) {
        state.lastIntValue = ch;
        state.advance();
        return true;
      }
      return false;
    };
    pp$1.regexp_eatClassEscape = function(state) {
      var start = state.pos;
      if (state.eat(
        98
        /* b */
      )) {
        state.lastIntValue = 8;
        return true;
      }
      if (state.switchU && state.eat(
        45
        /* - */
      )) {
        state.lastIntValue = 45;
        return true;
      }
      if (!state.switchU && state.eat(
        99
        /* c */
      )) {
        if (this.regexp_eatClassControlLetter(state)) {
          return true;
        }
        state.pos = start;
      }
      return this.regexp_eatCharacterClassEscape(state) || this.regexp_eatCharacterEscape(state);
    };
    pp$1.regexp_classSetExpression = function(state) {
      var result = CharSetOk, subResult;
      if (this.regexp_eatClassSetRange(state)) ;
      else if (subResult = this.regexp_eatClassSetOperand(state)) {
        if (subResult === CharSetString) {
          result = CharSetString;
        }
        var start = state.pos;
        while (state.eatChars(
          [38, 38]
          /* && */
        )) {
          if (state.current() !== 38 && (subResult = this.regexp_eatClassSetOperand(state))) {
            if (subResult !== CharSetString) {
              result = CharSetOk;
            }
            continue;
          }
          state.raise("Invalid character in character class");
        }
        if (start !== state.pos) {
          return result;
        }
        while (state.eatChars(
          [45, 45]
          /* -- */
        )) {
          if (this.regexp_eatClassSetOperand(state)) {
            continue;
          }
          state.raise("Invalid character in character class");
        }
        if (start !== state.pos) {
          return result;
        }
      } else {
        state.raise("Invalid character in character class");
      }
      for (; ; ) {
        if (this.regexp_eatClassSetRange(state)) {
          continue;
        }
        subResult = this.regexp_eatClassSetOperand(state);
        if (!subResult) {
          return result;
        }
        if (subResult === CharSetString) {
          result = CharSetString;
        }
      }
    };
    pp$1.regexp_eatClassSetRange = function(state) {
      var start = state.pos;
      if (this.regexp_eatClassSetCharacter(state)) {
        var left = state.lastIntValue;
        if (state.eat(
          45
          /* - */
        ) && this.regexp_eatClassSetCharacter(state)) {
          var right = state.lastIntValue;
          if (left !== -1 && right !== -1 && left > right) {
            state.raise("Range out of order in character class");
          }
          return true;
        }
        state.pos = start;
      }
      return false;
    };
    pp$1.regexp_eatClassSetOperand = function(state) {
      if (this.regexp_eatClassSetCharacter(state)) {
        return CharSetOk;
      }
      return this.regexp_eatClassStringDisjunction(state) || this.regexp_eatNestedClass(state);
    };
    pp$1.regexp_eatNestedClass = function(state) {
      var start = state.pos;
      if (state.eat(
        91
        /* [ */
      )) {
        var negate = state.eat(
          94
          /* ^ */
        );
        var result = this.regexp_classContents(state);
        if (state.eat(
          93
          /* ] */
        )) {
          if (negate && result === CharSetString) {
            state.raise("Negated character class may contain strings");
          }
          return result;
        }
        state.pos = start;
      }
      if (state.eat(
        92
        /* \ */
      )) {
        var result$1 = this.regexp_eatCharacterClassEscape(state);
        if (result$1) {
          return result$1;
        }
        state.pos = start;
      }
      return null;
    };
    pp$1.regexp_eatClassStringDisjunction = function(state) {
      var start = state.pos;
      if (state.eatChars(
        [92, 113]
        /* \q */
      )) {
        if (state.eat(
          123
          /* { */
        )) {
          var result = this.regexp_classStringDisjunctionContents(state);
          if (state.eat(
            125
            /* } */
          )) {
            return result;
          }
        } else {
          state.raise("Invalid escape");
        }
        state.pos = start;
      }
      return null;
    };
    pp$1.regexp_classStringDisjunctionContents = function(state) {
      var result = this.regexp_classString(state);
      while (state.eat(
        124
        /* | */
      )) {
        if (this.regexp_classString(state) === CharSetString) {
          result = CharSetString;
        }
      }
      return result;
    };
    pp$1.regexp_classString = function(state) {
      var count = 0;
      while (this.regexp_eatClassSetCharacter(state)) {
        count++;
      }
      return count === 1 ? CharSetOk : CharSetString;
    };
    pp$1.regexp_eatClassSetCharacter = function(state) {
      var start = state.pos;
      if (state.eat(
        92
        /* \ */
      )) {
        if (this.regexp_eatCharacterEscape(state) || this.regexp_eatClassSetReservedPunctuator(state)) {
          return true;
        }
        if (state.eat(
          98
          /* b */
        )) {
          state.lastIntValue = 8;
          return true;
        }
        state.pos = start;
        return false;
      }
      var ch = state.current();
      if (ch < 0 || ch === state.lookahead() && isClassSetReservedDoublePunctuatorCharacter(ch)) {
        return false;
      }
      if (isClassSetSyntaxCharacter(ch)) {
        return false;
      }
      state.advance();
      state.lastIntValue = ch;
      return true;
    };
    pp$1.regexp_eatClassSetReservedPunctuator = function(state) {
      var ch = state.current();
      if (isClassSetReservedPunctuator(ch)) {
        state.lastIntValue = ch;
        state.advance();
        return true;
      }
      return false;
    };
    pp$1.regexp_eatClassControlLetter = function(state) {
      var ch = state.current();
      if (isDecimalDigit(ch) || ch === 95) {
        state.lastIntValue = ch % 32;
        state.advance();
        return true;
      }
      return false;
    };
    pp$1.regexp_eatHexEscapeSequence = function(state) {
      var start = state.pos;
      if (state.eat(
        120
        /* x */
      )) {
        if (this.regexp_eatFixedHexDigits(state, 2)) {
          return true;
        }
        if (state.switchU) {
          state.raise("Invalid escape");
        }
        state.pos = start;
      }
      return false;
    };
    pp$1.regexp_eatDecimalDigits = function(state) {
      var start = state.pos;
      var ch = 0;
      state.lastIntValue = 0;
      while (isDecimalDigit(ch = state.current())) {
        state.lastIntValue = 10 * state.lastIntValue + (ch - 48);
        state.advance();
      }
      return state.pos !== start;
    };
    pp$1.regexp_eatHexDigits = function(state) {
      var start = state.pos;
      var ch = 0;
      state.lastIntValue = 0;
      while (isHexDigit(ch = state.current())) {
        state.lastIntValue = 16 * state.lastIntValue + hexToInt(ch);
        state.advance();
      }
      return state.pos !== start;
    };
    pp$1.regexp_eatLegacyOctalEscapeSequence = function(state) {
      if (this.regexp_eatOctalDigit(state)) {
        var n1 = state.lastIntValue;
        if (this.regexp_eatOctalDigit(state)) {
          var n2 = state.lastIntValue;
          if (n1 <= 3 && this.regexp_eatOctalDigit(state)) {
            state.lastIntValue = n1 * 64 + n2 * 8 + state.lastIntValue;
          } else {
            state.lastIntValue = n1 * 8 + n2;
          }
        } else {
          state.lastIntValue = n1;
        }
        return true;
      }
      return false;
    };
    pp$1.regexp_eatOctalDigit = function(state) {
      var ch = state.current();
      if (isOctalDigit(ch)) {
        state.lastIntValue = ch - 48;
        state.advance();
        return true;
      }
      state.lastIntValue = 0;
      return false;
    };
    pp$1.regexp_eatFixedHexDigits = function(state, length) {
      var start = state.pos;
      state.lastIntValue = 0;
      for (var i2 = 0; i2 < length; ++i2) {
        var ch = state.current();
        if (!isHexDigit(ch)) {
          state.pos = start;
          return false;
        }
        state.lastIntValue = 16 * state.lastIntValue + hexToInt(ch);
        state.advance();
      }
      return true;
    };
    Token = function Token2(p) {
      this.type = p.type;
      this.value = p.value;
      this.start = p.start;
      this.end = p.end;
      if (p.options.locations) {
        this.loc = new SourceLocation(p, p.startLoc, p.endLoc);
      }
      if (p.options.ranges) {
        this.range = [p.start, p.end];
      }
    };
    pp = Parser2.prototype;
    pp.next = function(ignoreEscapeSequenceInKeyword) {
      if (!ignoreEscapeSequenceInKeyword && this.type.keyword && this.containsEsc) {
        this.raiseRecoverable(this.start, "Escape sequence in keyword " + this.type.keyword);
      }
      if (this.options.onToken) {
        this.options.onToken(new Token(this));
      }
      this.lastTokEnd = this.end;
      this.lastTokStart = this.start;
      this.lastTokEndLoc = this.endLoc;
      this.lastTokStartLoc = this.startLoc;
      this.nextToken();
    };
    pp.getToken = function() {
      this.next();
      return new Token(this);
    };
    if (typeof Symbol !== "undefined") {
      pp[Symbol.iterator] = function() {
        var this$1$1 = this;
        return {
          next: function() {
            var token = this$1$1.getToken();
            return {
              done: token.type === types$1.eof,
              value: token
            };
          }
        };
      };
    }
    pp.nextToken = function() {
      var curContext = this.curContext();
      if (!curContext || !curContext.preserveSpace) {
        this.skipSpace();
      }
      this.start = this.pos;
      if (this.options.locations) {
        this.startLoc = this.curPosition();
      }
      if (this.pos >= this.input.length) {
        return this.finishToken(types$1.eof);
      }
      if (curContext.override) {
        return curContext.override(this);
      } else {
        this.readToken(this.fullCharCodeAtPos());
      }
    };
    pp.readToken = function(code) {
      if (isIdentifierStart(code, this.options.ecmaVersion >= 6) || code === 92) {
        return this.readWord();
      }
      return this.getTokenFromCode(code);
    };
    pp.fullCharCodeAt = function(pos) {
      var code = this.input.charCodeAt(pos);
      if (code <= 55295 || code >= 56320) {
        return code;
      }
      var next = this.input.charCodeAt(pos + 1);
      return next <= 56319 || next >= 57344 ? code : (code << 10) + next - 56613888;
    };
    pp.fullCharCodeAtPos = function() {
      return this.fullCharCodeAt(this.pos);
    };
    pp.skipBlockComment = function() {
      var startLoc = this.options.onComment && this.curPosition();
      var start = this.pos, end = this.input.indexOf("*/", this.pos += 2);
      if (end === -1) {
        this.raise(this.pos - 2, "Unterminated comment");
      }
      this.pos = end + 2;
      if (this.options.locations) {
        for (var nextBreak = void 0, pos = start; (nextBreak = nextLineBreak(this.input, pos, this.pos)) > -1; ) {
          ++this.curLine;
          pos = this.lineStart = nextBreak;
        }
      }
      if (this.options.onComment) {
        this.options.onComment(
          true,
          this.input.slice(start + 2, end),
          start,
          this.pos,
          startLoc,
          this.curPosition()
        );
      }
    };
    pp.skipLineComment = function(startSkip) {
      var start = this.pos;
      var startLoc = this.options.onComment && this.curPosition();
      var ch = this.input.charCodeAt(this.pos += startSkip);
      while (this.pos < this.input.length && !isNewLine(ch)) {
        ch = this.input.charCodeAt(++this.pos);
      }
      if (this.options.onComment) {
        this.options.onComment(
          false,
          this.input.slice(start + startSkip, this.pos),
          start,
          this.pos,
          startLoc,
          this.curPosition()
        );
      }
    };
    pp.skipSpace = function() {
      loop: while (this.pos < this.input.length) {
        var ch = this.input.charCodeAt(this.pos);
        switch (ch) {
          case 32:
          case 160:
            ++this.pos;
            break;
          case 13:
            if (this.input.charCodeAt(this.pos + 1) === 10) {
              ++this.pos;
            }
          case 10:
          case 8232:
          case 8233:
            ++this.pos;
            if (this.options.locations) {
              ++this.curLine;
              this.lineStart = this.pos;
            }
            break;
          case 47:
            switch (this.input.charCodeAt(this.pos + 1)) {
              case 42:
                this.skipBlockComment();
                break;
              case 47:
                this.skipLineComment(2);
                break;
              default:
                break loop;
            }
            break;
          default:
            if (ch > 8 && ch < 14 || ch >= 5760 && nonASCIIwhitespace.test(String.fromCharCode(ch))) {
              ++this.pos;
            } else {
              break loop;
            }
        }
      }
    };
    pp.finishToken = function(type, val) {
      this.end = this.pos;
      if (this.options.locations) {
        this.endLoc = this.curPosition();
      }
      var prevType = this.type;
      this.type = type;
      this.value = val;
      this.updateContext(prevType);
    };
    pp.readToken_dot = function() {
      var next = this.input.charCodeAt(this.pos + 1);
      if (next >= 48 && next <= 57) {
        return this.readNumber(true);
      }
      var next2 = this.input.charCodeAt(this.pos + 2);
      if (this.options.ecmaVersion >= 6 && next === 46 && next2 === 46) {
        this.pos += 3;
        return this.finishToken(types$1.ellipsis);
      } else {
        ++this.pos;
        return this.finishToken(types$1.dot);
      }
    };
    pp.readToken_slash = function() {
      var next = this.input.charCodeAt(this.pos + 1);
      if (this.exprAllowed) {
        ++this.pos;
        return this.readRegexp();
      }
      if (next === 61) {
        return this.finishOp(types$1.assign, 2);
      }
      return this.finishOp(types$1.slash, 1);
    };
    pp.readToken_mult_modulo_exp = function(code) {
      var next = this.input.charCodeAt(this.pos + 1);
      var size = 1;
      var tokentype = code === 42 ? types$1.star : types$1.modulo;
      if (this.options.ecmaVersion >= 7 && code === 42 && next === 42) {
        ++size;
        tokentype = types$1.starstar;
        next = this.input.charCodeAt(this.pos + 2);
      }
      if (next === 61) {
        return this.finishOp(types$1.assign, size + 1);
      }
      return this.finishOp(tokentype, size);
    };
    pp.readToken_pipe_amp = function(code) {
      var next = this.input.charCodeAt(this.pos + 1);
      if (next === code) {
        if (this.options.ecmaVersion >= 12) {
          var next2 = this.input.charCodeAt(this.pos + 2);
          if (next2 === 61) {
            return this.finishOp(types$1.assign, 3);
          }
        }
        return this.finishOp(code === 124 ? types$1.logicalOR : types$1.logicalAND, 2);
      }
      if (next === 61) {
        return this.finishOp(types$1.assign, 2);
      }
      return this.finishOp(code === 124 ? types$1.bitwiseOR : types$1.bitwiseAND, 1);
    };
    pp.readToken_caret = function() {
      var next = this.input.charCodeAt(this.pos + 1);
      if (next === 61) {
        return this.finishOp(types$1.assign, 2);
      }
      return this.finishOp(types$1.bitwiseXOR, 1);
    };
    pp.readToken_plus_min = function(code) {
      var next = this.input.charCodeAt(this.pos + 1);
      if (next === code) {
        if (next === 45 && !this.inModule && this.input.charCodeAt(this.pos + 2) === 62 && (this.lastTokEnd === 0 || lineBreak.test(this.input.slice(this.lastTokEnd, this.pos)))) {
          this.skipLineComment(3);
          this.skipSpace();
          return this.nextToken();
        }
        return this.finishOp(types$1.incDec, 2);
      }
      if (next === 61) {
        return this.finishOp(types$1.assign, 2);
      }
      return this.finishOp(types$1.plusMin, 1);
    };
    pp.readToken_lt_gt = function(code) {
      var next = this.input.charCodeAt(this.pos + 1);
      var size = 1;
      if (next === code) {
        size = code === 62 && this.input.charCodeAt(this.pos + 2) === 62 ? 3 : 2;
        if (this.input.charCodeAt(this.pos + size) === 61) {
          return this.finishOp(types$1.assign, size + 1);
        }
        return this.finishOp(types$1.bitShift, size);
      }
      if (next === 33 && code === 60 && !this.inModule && this.input.charCodeAt(this.pos + 2) === 45 && this.input.charCodeAt(this.pos + 3) === 45) {
        this.skipLineComment(4);
        this.skipSpace();
        return this.nextToken();
      }
      if (next === 61) {
        size = 2;
      }
      return this.finishOp(types$1.relational, size);
    };
    pp.readToken_eq_excl = function(code) {
      var next = this.input.charCodeAt(this.pos + 1);
      if (next === 61) {
        return this.finishOp(types$1.equality, this.input.charCodeAt(this.pos + 2) === 61 ? 3 : 2);
      }
      if (code === 61 && next === 62 && this.options.ecmaVersion >= 6) {
        this.pos += 2;
        return this.finishToken(types$1.arrow);
      }
      return this.finishOp(code === 61 ? types$1.eq : types$1.prefix, 1);
    };
    pp.readToken_question = function() {
      var ecmaVersion2 = this.options.ecmaVersion;
      if (ecmaVersion2 >= 11) {
        var next = this.input.charCodeAt(this.pos + 1);
        if (next === 46) {
          var next2 = this.input.charCodeAt(this.pos + 2);
          if (next2 < 48 || next2 > 57) {
            return this.finishOp(types$1.questionDot, 2);
          }
        }
        if (next === 63) {
          if (ecmaVersion2 >= 12) {
            var next2$1 = this.input.charCodeAt(this.pos + 2);
            if (next2$1 === 61) {
              return this.finishOp(types$1.assign, 3);
            }
          }
          return this.finishOp(types$1.coalesce, 2);
        }
      }
      return this.finishOp(types$1.question, 1);
    };
    pp.readToken_numberSign = function() {
      var ecmaVersion2 = this.options.ecmaVersion;
      var code = 35;
      if (ecmaVersion2 >= 13) {
        ++this.pos;
        code = this.fullCharCodeAtPos();
        if (isIdentifierStart(code, true) || code === 92) {
          return this.finishToken(types$1.privateId, this.readWord1());
        }
      }
      this.raise(this.pos, "Unexpected character '" + codePointToString(code) + "'");
    };
    pp.getTokenFromCode = function(code) {
      switch (code) {
        // The interpretation of a dot depends on whether it is followed
        // by a digit or another two dots.
        case 46:
          return this.readToken_dot();
        // Punctuation tokens.
        case 40:
          ++this.pos;
          return this.finishToken(types$1.parenL);
        case 41:
          ++this.pos;
          return this.finishToken(types$1.parenR);
        case 59:
          ++this.pos;
          return this.finishToken(types$1.semi);
        case 44:
          ++this.pos;
          return this.finishToken(types$1.comma);
        case 91:
          ++this.pos;
          return this.finishToken(types$1.bracketL);
        case 93:
          ++this.pos;
          return this.finishToken(types$1.bracketR);
        case 123:
          ++this.pos;
          return this.finishToken(types$1.braceL);
        case 125:
          ++this.pos;
          return this.finishToken(types$1.braceR);
        case 58:
          ++this.pos;
          return this.finishToken(types$1.colon);
        case 96:
          if (this.options.ecmaVersion < 6) {
            break;
          }
          ++this.pos;
          return this.finishToken(types$1.backQuote);
        case 48:
          var next = this.input.charCodeAt(this.pos + 1);
          if (next === 120 || next === 88) {
            return this.readRadixNumber(16);
          }
          if (this.options.ecmaVersion >= 6) {
            if (next === 111 || next === 79) {
              return this.readRadixNumber(8);
            }
            if (next === 98 || next === 66) {
              return this.readRadixNumber(2);
            }
          }
        // Anything else beginning with a digit is an integer, octal
        // number, or float.
        case 49:
        case 50:
        case 51:
        case 52:
        case 53:
        case 54:
        case 55:
        case 56:
        case 57:
          return this.readNumber(false);
        // Quotes produce strings.
        case 34:
        case 39:
          return this.readString(code);
        // Operators are parsed inline in tiny state machines. '=' (61) is
        // often referred to. `finishOp` simply skips the amount of
        // characters it is given as second argument, and returns a token
        // of the type given by its first argument.
        case 47:
          return this.readToken_slash();
        case 37:
        case 42:
          return this.readToken_mult_modulo_exp(code);
        case 124:
        case 38:
          return this.readToken_pipe_amp(code);
        case 94:
          return this.readToken_caret();
        case 43:
        case 45:
          return this.readToken_plus_min(code);
        case 60:
        case 62:
          return this.readToken_lt_gt(code);
        case 61:
        case 33:
          return this.readToken_eq_excl(code);
        case 63:
          return this.readToken_question();
        case 126:
          return this.finishOp(types$1.prefix, 1);
        case 35:
          return this.readToken_numberSign();
      }
      this.raise(this.pos, "Unexpected character '" + codePointToString(code) + "'");
    };
    pp.finishOp = function(type, size) {
      var str = this.input.slice(this.pos, this.pos + size);
      this.pos += size;
      return this.finishToken(type, str);
    };
    pp.readRegexp = function() {
      var escaped, inClass, start = this.pos;
      for (; ; ) {
        if (this.pos >= this.input.length) {
          this.raise(start, "Unterminated regular expression");
        }
        var ch = this.input.charAt(this.pos);
        if (lineBreak.test(ch)) {
          this.raise(start, "Unterminated regular expression");
        }
        if (!escaped) {
          if (ch === "[") {
            inClass = true;
          } else if (ch === "]" && inClass) {
            inClass = false;
          } else if (ch === "/" && !inClass) {
            break;
          }
          escaped = ch === "\\";
        } else {
          escaped = false;
        }
        ++this.pos;
      }
      var pattern2 = this.input.slice(start, this.pos);
      ++this.pos;
      var flagsStart = this.pos;
      var flags = this.readWord1();
      if (this.containsEsc) {
        this.unexpected(flagsStart);
      }
      var state = this.regexpState || (this.regexpState = new RegExpValidationState(this));
      state.reset(start, pattern2, flags);
      this.validateRegExpFlags(state);
      this.validateRegExpPattern(state);
      var value = null;
      try {
        value = new RegExp(pattern2, flags);
      } catch (e) {
      }
      return this.finishToken(types$1.regexp, { pattern: pattern2, flags, value });
    };
    pp.readInt = function(radix, len, maybeLegacyOctalNumericLiteral) {
      var allowSeparators = this.options.ecmaVersion >= 12 && len === void 0;
      var isLegacyOctalNumericLiteral = maybeLegacyOctalNumericLiteral && this.input.charCodeAt(this.pos) === 48;
      var start = this.pos, total = 0, lastCode = 0;
      for (var i2 = 0, e = len == null ? Infinity : len; i2 < e; ++i2, ++this.pos) {
        var code = this.input.charCodeAt(this.pos), val = void 0;
        if (allowSeparators && code === 95) {
          if (isLegacyOctalNumericLiteral) {
            this.raiseRecoverable(this.pos, "Numeric separator is not allowed in legacy octal numeric literals");
          }
          if (lastCode === 95) {
            this.raiseRecoverable(this.pos, "Numeric separator must be exactly one underscore");
          }
          if (i2 === 0) {
            this.raiseRecoverable(this.pos, "Numeric separator is not allowed at the first of digits");
          }
          lastCode = code;
          continue;
        }
        if (code >= 97) {
          val = code - 97 + 10;
        } else if (code >= 65) {
          val = code - 65 + 10;
        } else if (code >= 48 && code <= 57) {
          val = code - 48;
        } else {
          val = Infinity;
        }
        if (val >= radix) {
          break;
        }
        lastCode = code;
        total = total * radix + val;
      }
      if (allowSeparators && lastCode === 95) {
        this.raiseRecoverable(this.pos - 1, "Numeric separator is not allowed at the last of digits");
      }
      if (this.pos === start || len != null && this.pos - start !== len) {
        return null;
      }
      return total;
    };
    pp.readRadixNumber = function(radix) {
      var start = this.pos;
      this.pos += 2;
      var val = this.readInt(radix);
      if (val == null) {
        this.raise(this.start + 2, "Expected number in radix " + radix);
      }
      if (this.options.ecmaVersion >= 11 && this.input.charCodeAt(this.pos) === 110) {
        val = stringToBigInt(this.input.slice(start, this.pos));
        ++this.pos;
      } else if (isIdentifierStart(this.fullCharCodeAtPos())) {
        this.raise(this.pos, "Identifier directly after number");
      }
      return this.finishToken(types$1.num, val);
    };
    pp.readNumber = function(startsWithDot) {
      var start = this.pos;
      if (!startsWithDot && this.readInt(10, void 0, true) === null) {
        this.raise(start, "Invalid number");
      }
      var octal = this.pos - start >= 2 && this.input.charCodeAt(start) === 48;
      if (octal && this.strict) {
        this.raise(start, "Invalid number");
      }
      var next = this.input.charCodeAt(this.pos);
      if (!octal && !startsWithDot && this.options.ecmaVersion >= 11 && next === 110) {
        var val$1 = stringToBigInt(this.input.slice(start, this.pos));
        ++this.pos;
        if (isIdentifierStart(this.fullCharCodeAtPos())) {
          this.raise(this.pos, "Identifier directly after number");
        }
        return this.finishToken(types$1.num, val$1);
      }
      if (octal && /[89]/.test(this.input.slice(start, this.pos))) {
        octal = false;
      }
      if (next === 46 && !octal) {
        ++this.pos;
        this.readInt(10);
        next = this.input.charCodeAt(this.pos);
      }
      if ((next === 69 || next === 101) && !octal) {
        next = this.input.charCodeAt(++this.pos);
        if (next === 43 || next === 45) {
          ++this.pos;
        }
        if (this.readInt(10) === null) {
          this.raise(start, "Invalid number");
        }
      }
      if (isIdentifierStart(this.fullCharCodeAtPos())) {
        this.raise(this.pos, "Identifier directly after number");
      }
      var val = stringToNumber(this.input.slice(start, this.pos), octal);
      return this.finishToken(types$1.num, val);
    };
    pp.readCodePoint = function() {
      var ch = this.input.charCodeAt(this.pos), code;
      if (ch === 123) {
        if (this.options.ecmaVersion < 6) {
          this.unexpected();
        }
        var codePos = ++this.pos;
        code = this.readHexChar(this.input.indexOf("}", this.pos) - this.pos);
        ++this.pos;
        if (code > 1114111) {
          this.invalidStringToken(codePos, "Code point out of bounds");
        }
      } else {
        code = this.readHexChar(4);
      }
      return code;
    };
    pp.readString = function(quote) {
      var out = "", chunkStart = ++this.pos;
      for (; ; ) {
        if (this.pos >= this.input.length) {
          this.raise(this.start, "Unterminated string constant");
        }
        var ch = this.input.charCodeAt(this.pos);
        if (ch === quote) {
          break;
        }
        if (ch === 92) {
          out += this.input.slice(chunkStart, this.pos);
          out += this.readEscapedChar(false);
          chunkStart = this.pos;
        } else if (ch === 8232 || ch === 8233) {
          if (this.options.ecmaVersion < 10) {
            this.raise(this.start, "Unterminated string constant");
          }
          ++this.pos;
          if (this.options.locations) {
            this.curLine++;
            this.lineStart = this.pos;
          }
        } else {
          if (isNewLine(ch)) {
            this.raise(this.start, "Unterminated string constant");
          }
          ++this.pos;
        }
      }
      out += this.input.slice(chunkStart, this.pos++);
      return this.finishToken(types$1.string, out);
    };
    INVALID_TEMPLATE_ESCAPE_ERROR = {};
    pp.tryReadTemplateToken = function() {
      this.inTemplateElement = true;
      try {
        this.readTmplToken();
      } catch (err) {
        if (err === INVALID_TEMPLATE_ESCAPE_ERROR) {
          this.readInvalidTemplateToken();
        } else {
          throw err;
        }
      }
      this.inTemplateElement = false;
    };
    pp.invalidStringToken = function(position, message) {
      if (this.inTemplateElement && this.options.ecmaVersion >= 9) {
        throw INVALID_TEMPLATE_ESCAPE_ERROR;
      } else {
        this.raise(position, message);
      }
    };
    pp.readTmplToken = function() {
      var out = "", chunkStart = this.pos;
      for (; ; ) {
        if (this.pos >= this.input.length) {
          this.raise(this.start, "Unterminated template");
        }
        var ch = this.input.charCodeAt(this.pos);
        if (ch === 96 || ch === 36 && this.input.charCodeAt(this.pos + 1) === 123) {
          if (this.pos === this.start && (this.type === types$1.template || this.type === types$1.invalidTemplate)) {
            if (ch === 36) {
              this.pos += 2;
              return this.finishToken(types$1.dollarBraceL);
            } else {
              ++this.pos;
              return this.finishToken(types$1.backQuote);
            }
          }
          out += this.input.slice(chunkStart, this.pos);
          return this.finishToken(types$1.template, out);
        }
        if (ch === 92) {
          out += this.input.slice(chunkStart, this.pos);
          out += this.readEscapedChar(true);
          chunkStart = this.pos;
        } else if (isNewLine(ch)) {
          out += this.input.slice(chunkStart, this.pos);
          ++this.pos;
          switch (ch) {
            case 13:
              if (this.input.charCodeAt(this.pos) === 10) {
                ++this.pos;
              }
            case 10:
              out += "\n";
              break;
            default:
              out += String.fromCharCode(ch);
              break;
          }
          if (this.options.locations) {
            ++this.curLine;
            this.lineStart = this.pos;
          }
          chunkStart = this.pos;
        } else {
          ++this.pos;
        }
      }
    };
    pp.readInvalidTemplateToken = function() {
      for (; this.pos < this.input.length; this.pos++) {
        switch (this.input[this.pos]) {
          case "\\":
            ++this.pos;
            break;
          case "$":
            if (this.input[this.pos + 1] !== "{") {
              break;
            }
          // fall through
          case "`":
            return this.finishToken(types$1.invalidTemplate, this.input.slice(this.start, this.pos));
          case "\r":
            if (this.input[this.pos + 1] === "\n") {
              ++this.pos;
            }
          // fall through
          case "\n":
          case "\u2028":
          case "\u2029":
            ++this.curLine;
            this.lineStart = this.pos + 1;
            break;
        }
      }
      this.raise(this.start, "Unterminated template");
    };
    pp.readEscapedChar = function(inTemplate) {
      var ch = this.input.charCodeAt(++this.pos);
      ++this.pos;
      switch (ch) {
        case 110:
          return "\n";
        // 'n' -> '\n'
        case 114:
          return "\r";
        // 'r' -> '\r'
        case 120:
          return String.fromCharCode(this.readHexChar(2));
        // 'x'
        case 117:
          return codePointToString(this.readCodePoint());
        // 'u'
        case 116:
          return "	";
        // 't' -> '\t'
        case 98:
          return "\b";
        // 'b' -> '\b'
        case 118:
          return "\v";
        // 'v' -> '\u000b'
        case 102:
          return "\f";
        // 'f' -> '\f'
        case 13:
          if (this.input.charCodeAt(this.pos) === 10) {
            ++this.pos;
          }
        // '\r\n'
        case 10:
          if (this.options.locations) {
            this.lineStart = this.pos;
            ++this.curLine;
          }
          return "";
        case 56:
        case 57:
          if (this.strict) {
            this.invalidStringToken(
              this.pos - 1,
              "Invalid escape sequence"
            );
          }
          if (inTemplate) {
            var codePos = this.pos - 1;
            this.invalidStringToken(
              codePos,
              "Invalid escape sequence in template string"
            );
          }
        default:
          if (ch >= 48 && ch <= 55) {
            var octalStr = this.input.substr(this.pos - 1, 3).match(/^[0-7]+/)[0];
            var octal = parseInt(octalStr, 8);
            if (octal > 255) {
              octalStr = octalStr.slice(0, -1);
              octal = parseInt(octalStr, 8);
            }
            this.pos += octalStr.length - 1;
            ch = this.input.charCodeAt(this.pos);
            if ((octalStr !== "0" || ch === 56 || ch === 57) && (this.strict || inTemplate)) {
              this.invalidStringToken(
                this.pos - 1 - octalStr.length,
                inTemplate ? "Octal literal in template string" : "Octal literal in strict mode"
              );
            }
            return String.fromCharCode(octal);
          }
          if (isNewLine(ch)) {
            if (this.options.locations) {
              this.lineStart = this.pos;
              ++this.curLine;
            }
            return "";
          }
          return String.fromCharCode(ch);
      }
    };
    pp.readHexChar = function(len) {
      var codePos = this.pos;
      var n = this.readInt(16, len);
      if (n === null) {
        this.invalidStringToken(codePos, "Bad character escape sequence");
      }
      return n;
    };
    pp.readWord1 = function() {
      this.containsEsc = false;
      var word = "", first2 = true, chunkStart = this.pos;
      var astral = this.options.ecmaVersion >= 6;
      while (this.pos < this.input.length) {
        var ch = this.fullCharCodeAtPos();
        if (isIdentifierChar(ch, astral)) {
          this.pos += ch <= 65535 ? 1 : 2;
        } else if (ch === 92) {
          this.containsEsc = true;
          word += this.input.slice(chunkStart, this.pos);
          var escStart = this.pos;
          if (this.input.charCodeAt(++this.pos) !== 117) {
            this.invalidStringToken(this.pos, "Expecting Unicode escape sequence \\uXXXX");
          }
          ++this.pos;
          var esc = this.readCodePoint();
          if (!(first2 ? isIdentifierStart : isIdentifierChar)(esc, astral)) {
            this.invalidStringToken(escStart, "Invalid Unicode escape");
          }
          word += codePointToString(esc);
          chunkStart = this.pos;
        } else {
          break;
        }
        first2 = false;
      }
      return word + this.input.slice(chunkStart, this.pos);
    };
    pp.readWord = function() {
      var word = this.readWord1();
      var type = types$1.name;
      if (this.keywords.test(word)) {
        type = keywords[word];
      }
      return this.finishToken(type, word);
    };
    version = "8.18.0";
    Parser2.acorn = {
      Parser: Parser2,
      version,
      defaultOptions,
      Position,
      SourceLocation,
      getLineInfo,
      Node,
      TokenType,
      tokTypes: types$1,
      keywordTypes: keywords,
      TokContext,
      tokContexts: types2,
      isIdentifierChar,
      isIdentifierStart,
      Token,
      isNewLine,
      lineBreak,
      lineBreakG,
      nonASCIIwhitespace
    };
  }
});

// src/dsh/bun-closure.ts
var init_bun_closure = __esm({
  "src/dsh/bun-closure.ts"() {
    "use strict";
    init_acorn();
  }
});

// node_modules/@deepseek-ai/dsh-util-values/lib/index.js
function isWhitespace(c) {
  return c === " " || c === "\n" || c === "\r" || c === "	";
}
function isHex(c) {
  return c >= "0" && c <= "9" || c >= "a" && c <= "f" || c >= "A" && c <= "F";
}
function assertNever(value, context) {
  const rendered = JSON.stringify(value) ?? String(value);
  throw new Error(`unreachable variant${context ? ` in ${context}` : ""}: ${rendered}`);
}
var SIMPLE_ESCAPES, CONTENT_ESCAPE, PartialArguments;
var init_lib3 = __esm({
  "node_modules/@deepseek-ai/dsh-util-values/lib/index.js"() {
    SIMPLE_ESCAPES = {
      '"': '"',
      "\\": "\\",
      "/": "/",
      b: "\b",
      f: "\f",
      n: "\n",
      r: "\r",
      t: "	"
    };
    CONTENT_ESCAPE = /[\\\u0000-\u001f]/u;
    PartialArguments = class PartialArguments2 {
      /** The view of a call with no arguments available. */
      static EMPTY = PartialArguments2.fromObject({});
      /**
      * View finished argument text without scanning it until a reader asks.
      * @param text - the complete argument JSON text.
      * @returns a sealed view.
      */
      static fromText(text4) {
        const view = new PartialArguments2();
        view.append(text4);
        view.sealed = true;
        return view;
      }
      /**
      * View an already parsed argument payload, such as a PTC dispatch object.
      * @param value - the parsed argument value.
      * @returns a sealed view; a non-object payload has no fields.
      */
      static fromObject(value) {
        const view = new PartialArguments2();
        view.object = typeof value === "object" && value !== null && !Array.isArray(value) ? value : {};
        view.sealed = true;
        return view;
      }
      /**
      * The source: text so far or a parsed object, plus whether it can still grow.
      * These are the only enumerable fields, so two views over the same source
      * compare equal structurally however far each has been read.
      */
      chunks = [];
      object;
      sealed = false;
      #ends = [];
      #size = 0;
      #consumed = 0;
      #mode = "root";
      #escape = false;
      #keyStart = 0;
      #keyEscaped = false;
      #key = "";
      #current = null;
      #nestedEnds = [];
      #nestedInString = false;
      #invalidAt;
      #invalidValue = false;
      #entries = /* @__PURE__ */ new Map();
      #order = [];
      #reads = /* @__PURE__ */ new Map();
      /** Whether this view rejects further appends; does not scan text or register reads. */
      get isSealed() {
        return this.sealed;
      }
      /** Whether indexing or a content read found invalid JSON; unread value contents are not validated. */
      get invalid() {
        this.scan();
        return this.#mode === "invalid" || this.#invalidValue;
      }
      /**
      * Retain streamed argument text without scanning or comparing observed answers.
      * @param fragment - the text following every fragment appended before.
      */
      append(fragment) {
        if (this.sealed) throw new Error("PartialArguments: cannot append to a sealed view");
        if (fragment.length === 0) return;
        this.chunks.push(fragment);
        this.#size += fragment.length;
        this.#ends.push(this.#size);
      }
      /**
      * Reconcile a streamed prefix with authoritative complete text without joining the fragments.
      * @param text - the final argument text, which replaces missing or conflicting deltas.
      * @returns this view sealed with its caches retained when every character matches; otherwise a new sealed view.
      */
      settle(text4) {
        if (this.object !== void 0 || text4.length !== this.#size) return PartialArguments2.fromText(text4);
        let offset2 = 0;
        for (const chunk of this.chunks) {
          if (!text4.startsWith(chunk, offset2)) return PartialArguments2.fromText(text4);
          offset2 += chunk.length;
        }
        this.chunks = text4.length === 0 ? [] : [text4];
        this.#ends = text4.length === 0 ? [] : [text4.length];
        this.sealed = true;
        return this;
      }
      /**
      * Compare observed answers and advance their publication baseline. Unread views remain unscanned.
      * @returns whether any observed answer changed since its first read or the preceding refresh.
      */
      refresh() {
        if (this.#reads.size === 0) return false;
        this.scan();
        let changed = false;
        let completions = false;
        for (const read of this.#reads.values()) {
          if (read.completion) {
            completions = true;
            continue;
          }
          changed = this.refreshRead(read) || changed;
        }
        if (completions) {
          for (const read of this.#reads.values()) if (read.completion) changed = this.refreshRead(read) || changed;
        }
        if (this.sealed) this.#reads.clear();
        return changed;
      }
      refreshRead(read) {
        const now = read.answer();
        if (Object.is(now, read.last)) return false;
        read.last = now;
        return true;
      }
      /**
      * Check whether no further fields can arrive.
      * @returns whether the outer object closed, indexing failed, or the view is sealed; unread values are not validated.
      */
      closed() {
        return this.remember("closed", "", () => this.closedNow());
      }
      /**
      * List discovered fields in first-appearance order.
      * @returns top-level keys seen so far, in first-appearance order.
      */
      keys() {
        return this.remember("keys", "", () => this.keysNow(), (keys) => keys.length);
      }
      /**
      * Check whether a top-level field has appeared.
      * @param key - argument name.
      * @returns whether the field has appeared (a string opened or another value began).
      */
      has(key) {
        return this.remember("has", key, () => this.hasNow(key));
      }
      /**
      * Check whether a field's closing delimiter has arrived, without validating its contents.
      * @param key - argument name.
      * @returns whether its delimiter arrived and no content reader has reported an error for this value.
      */
      complete(key) {
        return this.remember("complete", key, () => this.completeNow(key));
      }
      /**
      * Read string length without materializing its text.
      * @param key - argument name.
      * @param options - change granularity for a streaming string.
      * @returns decoded UTF-16 length of the string field so far; undefined when absent or not a string.
      */
      stringLength(key, options) {
        const step = Math.max(1, Math.floor(options?.step ?? 1));
        const offset2 = options?.offset ?? 0;
        return this.remember(`length:${step}:${offset2}`, key, () => this.lengthNow(key), (length) => length === void 0 ? void 0 : Math.ceil((length + offset2) / step));
      }
      /**
      * Check a string against a decoded UTF-16 length limit without materializing it.
      * @param key - argument name.
      * @param maxLength - decoded UTF-16 limit, floored to at least zero.
      * @returns whether the string is longer than the limit; false when absent or not a string.
      */
      stringExceeds(key, maxLength) {
        const limit = Math.max(0, Math.floor(maxLength));
        return this.remember(`exceeds:${limit}`, key, () => (this.lengthNow(key, limit + 1) ?? 0) > limit);
      }
      /**
      * Read a decoded string, including a streaming prefix.
      * @param key - argument name.
      * @returns the string field's decoded text so far; undefined when absent or not a string.
      */
      text(key) {
        return this.remember("text", key, () => this.textNow(key));
      }
      /**
      * Read at most the first decoded UTF-16 units of a string.
      * @param key - argument name.
      * @param maxLength - maximum decoded UTF-16 length, floored to at least one.
      * @returns the bounded string prefix; undefined when absent or not a string.
      */
      textPrefix(key, maxLength) {
        const limit = Math.max(1, Math.floor(maxLength));
        return this.remember(`prefix:${limit}`, key, () => this.textPrefixNow(key, limit));
      }
      /**
      * Read a completed non-string argument.
      * @param key - argument name.
      * @returns the parsed non-string value once it closed; undefined while open, absent, or a string.
      */
      value(key) {
        return this.remember("value", key, () => this.valueNow(key));
      }
      /** Answer a question and, on a streaming view, remember it for change detection. */
      remember(kind, key, read, comparison) {
        this.scan();
        const result = read();
        if (!this.sealed) {
          const id = `${kind}/${key}`;
          if (!this.#reads.has(id)) this.#reads.set(id, {
            completion: kind === "complete",
            answer: comparison === void 0 ? read : () => comparison(read()),
            last: comparison === void 0 ? result : comparison(result)
          });
        }
        return result;
      }
      closedNow() {
        return this.sealed || this.#mode === "closed" || this.#mode === "invalid";
      }
      keysNow() {
        return this.object === void 0 ? this.#order : Object.keys(this.object);
      }
      hasNow(key) {
        return this.object === void 0 ? this.#entries.has(key) : Object.hasOwn(this.object, key);
      }
      completeNow(key) {
        if (this.object !== void 0) return Object.hasOwn(this.object, key);
        const entry = this.#entries.get(key);
        return entry !== void 0 && entry.end >= 0 && (entry.kind === "string" ? entry.invalidAt === void 0 : !entry.invalid);
      }
      lengthNow(key, limit = Number.POSITIVE_INFINITY) {
        if (this.object !== void 0) {
          const field = Object.hasOwn(this.object, key) ? this.object[key] : void 0;
          return typeof field === "string" ? field.length : void 0;
        }
        const entry = this.#entries.get(key);
        if (entry?.kind !== "string") return void 0;
        if (entry.text !== void 0 && entry.text.at === entry.end) return entry.text.length;
        const read = entry.length ??= {
          at: entry.start,
          length: 0,
          text: ""
        };
        this.readString(entry, read, limit, false);
        return read.length;
      }
      textNow(key) {
        if (this.object !== void 0) {
          const field = Object.hasOwn(this.object, key) ? this.object[key] : void 0;
          return typeof field === "string" ? field : void 0;
        }
        const entry = this.#entries.get(key);
        if (entry?.kind !== "string") return void 0;
        if (entry.text === void 0 && entry.end >= 0 && entry.needsDecoding && entry.invalidAt === void 0) {
          let text4;
          try {
            text4 = JSON.parse(`"${this.slice(entry.start, entry.end)}"`);
          } catch (_error) {
          }
          if (text4 !== void 0) entry.text = {
            at: entry.end,
            length: text4.length,
            text: text4
          };
        }
        const read = entry.text ??= {
          at: entry.start,
          length: 0,
          text: ""
        };
        this.readString(entry, read, Number.POSITIVE_INFINITY, true);
        return read.text;
      }
      textPrefixNow(key, maxLength) {
        if (this.object !== void 0) {
          const field = Object.hasOwn(this.object, key) ? this.object[key] : void 0;
          return typeof field === "string" ? field.slice(0, maxLength) : void 0;
        }
        const entry = this.#entries.get(key);
        if (entry?.kind !== "string") return void 0;
        const prefixes = entry.prefixes ??= /* @__PURE__ */ new Map();
        let read = prefixes.get(maxLength);
        if (read === void 0) {
          read = {
            at: entry.start,
            length: 0,
            text: ""
          };
          prefixes.set(maxLength, read);
        }
        this.readString(entry, read, maxLength, true);
        return read.text;
      }
      valueNow(key) {
        if (this.object !== void 0) {
          if (!Object.hasOwn(this.object, key)) return void 0;
          const field = this.object[key];
          return typeof field === "string" ? void 0 : field;
        }
        const entry = this.#entries.get(key);
        if (entry?.kind !== "value" || entry.end < 0 || entry.invalid) return void 0;
        if (entry.parsed === void 0) try {
          entry.parsed = JSON.parse(this.slice(entry.start, entry.end));
        } catch (_error) {
          entry.invalid = true;
          this.#invalidValue = true;
        }
        return entry.parsed;
      }
      chunkAt(at2) {
        let low = 0;
        let high = this.#ends.length;
        while (low < high) {
          const mid = low + high >>> 1;
          if (this.#ends[mid] <= at2) low = mid + 1;
          else high = mid;
        }
        return low;
      }
      /** Materialize only a requested range, never the cumulative source. */
      slice(start, end) {
        if (start >= end) return "";
        const first2 = this.chunkAt(start);
        const last = this.chunkAt(end - 1);
        const base = first2 === 0 ? 0 : this.#ends[first2 - 1];
        if (first2 === last) return this.chunks[first2].slice(start - base, end - base);
        const parts = [this.chunks[first2].slice(start - base)];
        for (let i2 = first2 + 1; i2 < last; i2++) parts.push(this.chunks[i2]);
        parts.push(this.chunks[last].slice(0, end - this.#ends[last - 1]));
        return parts.join("");
      }
      readString(entry, read, limit, materialize) {
        const end = Math.min(entry.end < 0 ? this.#consumed : entry.end, entry.invalidAt ?? Number.POSITIVE_INFINITY, this.#invalidAt ?? Number.POSITIVE_INFINITY);
        if (!entry.needsDecoding) {
          const length = Math.min(end - read.at, limit - read.length);
          if (length <= 0) return;
          if (materialize) read.text += this.slice(read.at, read.at + length);
          read.at += length;
          read.length += length;
          return;
        }
        let chunkIndex = this.chunkAt(read.at);
        while (read.at < end && read.length < limit) {
          const base = chunkIndex === 0 ? 0 : this.#ends[chunkIndex - 1];
          const chunk = this.chunks[chunkIndex];
          const remaining = chunk.slice(read.at - base, Math.min(chunk.length, end - base));
          const boundary = remaining.search(CONTENT_ESCAPE);
          const length = Math.min(boundary < 0 ? remaining.length : boundary, limit - read.length);
          if (length > 0) {
            if (materialize) read.text += remaining.slice(0, length);
            read.at += length;
            read.length += length;
            if (read.at === base + chunk.length) chunkIndex++;
            continue;
          }
          const type = remaining.length > 1 ? remaining[1] : read.at + 1 < end ? this.chunks[chunkIndex + 1][0] : void 0;
          let decoded;
          let width = 2;
          if (remaining[0] === "\\" && type === void 0 && entry.end < 0) return;
          if (remaining[0] === "\\" && type === "u") {
            const hex = this.slice(read.at + 2, Math.min(end, read.at + 6));
            let valid = true;
            for (let i2 = 0; i2 < hex.length; i2++) if (!isHex(hex[i2])) valid = false;
            if (valid) {
              if (hex.length < 4 && entry.end < 0) return;
              if (hex.length === 4) decoded = String.fromCharCode(Number.parseInt(hex, 16));
            }
            width = 6;
          } else if (remaining[0] === "\\" && type !== void 0) decoded = SIMPLE_ESCAPES[type];
          if (decoded === void 0) {
            entry.invalidAt = read.at;
            this.#invalidValue = true;
            return;
          }
          if (materialize) read.text += decoded;
          read.length++;
          read.at += width;
          while (chunkIndex < this.chunks.length && read.at >= this.#ends[chunkIndex]) chunkIndex++;
        }
      }
      /** Locate new field ranges without decoding or parsing their contents. */
      scan() {
        if (this.object !== void 0 || this.#consumed === this.#size) return;
        for (let i2 = this.chunkAt(this.#consumed); i2 < this.chunks.length && this.#invalidAt === void 0; i2++) {
          const pending = this.chunks[i2];
          const base = i2 === 0 ? 0 : this.#ends[i2 - 1];
          for (let index = this.#consumed - base; index < pending.length && this.#mode !== "invalid"; index++) {
            if (this.#mode === "string" || this.#mode === "nested" && this.#nestedInString) {
              const end = this.stringBoundary(pending, index);
              this.#consumed += end - index;
              index = end;
              if (index === pending.length) break;
            }
            this.step(pending[index], this.#consumed);
            this.#consumed++;
          }
        }
      }
      /** Only raw quotes and their preceding backslash runs can terminate a string. */
      stringBoundary(fragment, start) {
        let at2 = start;
        while (true) {
          const quote = fragment.indexOf('"', at2);
          const end = quote < 0 ? fragment.length : quote;
          if (this.#mode === "string") {
            const entry = this.#current;
            if (!entry.needsDecoding && CONTENT_ESCAPE.test(fragment.slice(at2, end))) entry.needsDecoding = true;
          }
          let slashStart = end;
          while (slashStart > at2 && fragment[slashStart - 1] === "\\") slashStart--;
          const escaped = (end - slashStart) % 2 === 1 !== (slashStart === at2 && this.#escape);
          this.#escape = quote < 0 && escaped;
          if (quote < 0 || !escaped) return end;
          at2 = quote + 1;
        }
      }
      step(c, at2) {
        switch (this.#mode) {
          case "root":
            if (isWhitespace(c)) return;
            if (c === "{") {
              this.#mode = "key-or-end";
              return;
            }
            this.fail();
            return;
          case "key-or-end":
            if (isWhitespace(c)) return;
            if (c === "}") {
              this.#mode = "closed";
              return;
            }
            if (c === '"') {
              this.beginKey(at2);
              return;
            }
            this.fail();
            return;
          case "key-only":
            if (isWhitespace(c)) return;
            if (c === '"') {
              this.beginKey(at2);
              return;
            }
            this.fail();
            return;
          case "key":
            this.stepKey(c, at2);
            return;
          case "colon":
            if (isWhitespace(c)) return;
            if (c === ":") {
              this.#mode = "value";
              return;
            }
            this.fail();
            return;
          case "value":
            this.beginValue(c, at2);
            return;
          case "string": {
            const entry = this.#current;
            entry.end = at2;
            this.#current = null;
            this.#mode = "comma-or-end";
            return;
          }
          case "scalar":
            this.stepScalar(c, at2);
            return;
          case "nested":
            this.stepNested(c, at2);
            return;
          case "comma-or-end":
            if (isWhitespace(c)) return;
            if (c === ",") {
              this.#mode = "key-only";
              return;
            }
            if (c === "}") {
              this.#mode = "closed";
              return;
            }
            this.fail();
            return;
          case "closed":
            if (isWhitespace(c)) return;
            this.fail();
            return;
          /* v8 ignore next 2 -- scan() stops stepping once the view is invalid. */
          case "invalid":
            return;
          /* v8 ignore next 2 -- Every scanner mode has a handler above. */
          default:
            assertNever(this.#mode);
        }
      }
      fail() {
        this.#invalidAt = this.#consumed;
        this.#mode = "invalid";
        this.#current = null;
      }
      beginKey(at2) {
        this.#mode = "key";
        this.#keyStart = at2 + 1;
        this.#keyEscaped = false;
        this.#escape = false;
      }
      stepKey(c, at2) {
        if (c < " ") {
          this.fail();
          return;
        }
        if (this.#escape) {
          this.#escape = false;
          return;
        }
        if (c === "\\") {
          this.#escape = true;
          this.#keyEscaped = true;
          return;
        }
        if (c !== '"') return;
        const raw = this.slice(this.#keyStart, at2);
        if (this.#keyEscaped) try {
          this.#key = JSON.parse(`"${raw}"`);
        } catch (_error) {
          this.fail();
          return;
        }
        else this.#key = raw;
        this.#mode = "colon";
      }
      open(entry) {
        if (!this.#entries.has(this.#key)) this.#order.push(this.#key);
        this.#entries.set(this.#key, entry);
        this.#current = entry;
      }
      beginValue(c, at2) {
        if (isWhitespace(c)) return;
        if (c === '"') {
          this.open({
            kind: "string",
            start: at2 + 1,
            end: -1,
            needsDecoding: false,
            invalidAt: void 0,
            length: void 0,
            text: void 0,
            prefixes: void 0
          });
          this.#escape = false;
          this.#mode = "string";
          return;
        }
        if (c === "}" || c === "," || c === ":" || c === "]") {
          this.fail();
          return;
        }
        this.open({
          kind: "value",
          start: at2,
          end: -1,
          parsed: void 0,
          invalid: false
        });
        if (c === "{" || c === "[") {
          this.#mode = "nested";
          this.#nestedEnds = [c === "{" ? "}" : "]"];
          this.#nestedInString = false;
          this.#escape = false;
          return;
        }
        this.#mode = "scalar";
      }
      stepScalar(c, at2) {
        if (c !== "," && c !== "}" && !isWhitespace(c)) return;
        this.closeValue(at2);
        this.#mode = c === "," ? "key-only" : c === "}" ? "closed" : "comma-or-end";
      }
      stepNested(c, at2) {
        if (this.#nestedInString) {
          this.#nestedInString = false;
          return;
        }
        if (c === '"') {
          this.#nestedInString = true;
          return;
        }
        if (c === "{" || c === "[") {
          this.#nestedEnds.push(c === "{" ? "}" : "]");
          return;
        }
        if (c === "}" || c === "]") {
          if (this.#nestedEnds.pop() !== c) {
            this.fail();
            return;
          }
          if (this.#nestedEnds.length === 0) {
            this.closeValue(at2 + 1);
            this.#mode = "comma-or-end";
          }
        }
      }
      closeValue(end) {
        const entry = this.#current;
        entry.end = end;
        this.#current = null;
      }
    };
  }
});

// src/dsh/dsh-message-compat.js
var PERSONA_PREFIX_SECTION, HarnessError, LlmError, UserQuestionError;
var init_dsh_message_compat = __esm({
  "src/dsh/dsh-message-compat.js"() {
    "use strict";
    init_lib3();
    PERSONA_PREFIX_SECTION = "deployment:persona-prefix";
    HarnessError = class extends Error {
      code;
      constructor(message, code, options) {
        super(message, options);
        this.code = code;
        this.name = new.target.name;
      }
    };
    LlmError = class extends HarnessError {
      constructor(message, code, options) {
        super(message, code, options);
        this.name = "LlmError";
      }
    };
    UserQuestionError = class extends HarnessError {
      constructor(message, code, options) {
        super(message, code, options);
        this.name = "UserQuestionError";
      }
    };
    Object.defineProperty(HarnessError, "name", { value: "HarnessError" });
    Object.defineProperty(LlmError, "name", { value: "LlmError" });
    Object.defineProperty(UserQuestionError, "name", { value: "UserQuestionError" });
  }
});

// src/protocol.generated.ts
var MAGIC_ASCII, IMAGE_LIMITS, ErrorCode;
var init_protocol_generated = __esm({
  "src/protocol.generated.ts"() {
    "use strict";
    MAGIC_ASCII = "CWX1";
    IMAGE_LIMITS = {
      maxImageBytes: 5242880,
      maxImagesPerMessage: 1,
      maxMessageImageBytes: 5242880,
      maxImagePixels: 33554432,
      maxImageDimension: 8192,
      mediaTypes: ["image/png", "image/jpeg", "image/webp", "image/gif"]
    };
    ErrorCode = {
      ParseError: -32700,
      InvalidRequest: -32600,
      MethodNotFound: -32601,
      InvalidParams: -32602,
      Internal: -32603,
      ExecutionFailed: -32e3,
      NotAvailable: -32001,
      Refused: -32002,
      Denied: -32003,
      Cancelled: -32800
    };
  }
});

// src/protocol.ts
var MAGIC;
var init_protocol = __esm({
  "src/protocol.ts"() {
    "use strict";
    init_protocol_generated();
    init_protocol_generated();
    MAGIC = Buffer.from(MAGIC_ASCII, "ascii");
  }
});

// src/shims/prompt.ts
function normalizePromptSection(value) {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw new TypeError("prompt section must be an object with id and text");
  }
  if (Object.keys(value).some((key) => key !== "id" && key !== "text" && key !== "interpolate")) {
    throw new TypeError("prompt section supports only id and text, plus optional model-cwd interpolation");
  }
  const { id, text: text4, interpolate: interpolate2 } = value;
  if (typeof id !== "string" || !SECTION_ID.test(id)) {
    throw new TypeError("prompt section id must be lower case, start with a letter, and use a-z, 0-9, _ or - (at most 64 characters)");
  }
  if (typeof text4 !== "string" || text4.trim().length === 0) {
    throw new TypeError(`prompt section "${id}" needs non-empty text`);
  }
  if (/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f]/u.test(text4)) {
    throw new TypeError(`prompt section "${id}" text contains control characters`);
  }
  if (Buffer.byteLength(text4, "utf8") > MAX_PROMPT_SECTION_BYTES) {
    throw new RangeError(`prompt section "${id}" exceeds ${MAX_PROMPT_SECTION_BYTES} UTF-8 bytes`);
  }
  if (interpolate2 !== void 0 && interpolate2 !== "model-cwd") throw new TypeError("prompt interpolation supports only model-cwd");
  if (interpolate2 !== void 0) validatePromptTemplate(text4);
  return Object.freeze({ id, text: text4, ...interpolate2 === void 0 ? {} : { interpolate: interpolate2 } });
}
function validatePromptTemplate(text4) {
  for (let open = text4.indexOf("{{"); open >= 0; ) {
    const group = /^\{\{([^{}]*)\}\}/u.exec(text4.slice(open));
    if (!group) {
      if (text4.indexOf("}}", open + 2) >= 0) throw new TypeError("malformed prompt variable reference");
      open = text4.indexOf("{{", open + 2);
      continue;
    }
    if (!/^[a-z][a-z0-9_]*$/u.test(group[1])) throw new TypeError("malformed prompt variable reference");
    if (group[1] !== "model" && group[1] !== "cwd") throw new TypeError(`unknown Core prompt variable "{{${group[1]}}}"; supported variables: model, cwd`);
    open = text4.indexOf("{{", open + group[0].length);
  }
}
var MAX_PROMPT_SECTION_BYTES, MAX_PROMPT_OWNER_BYTES, MAX_PROMPT_HOST_BYTES, SECTION_ID;
var init_prompt = __esm({
  "src/shims/prompt.ts"() {
    "use strict";
    init_owned();
    MAX_PROMPT_SECTION_BYTES = 4 * 1024;
    MAX_PROMPT_OWNER_BYTES = 32 * 1024;
    MAX_PROMPT_HOST_BYTES = 128 * 1024;
    SECTION_ID = /^[a-z][a-z0-9_-]{0,63}$/u;
  }
});

// src/dsh/persona.ts
function normalizePersonaConfig(value) {
  if (!value || typeof value !== "object" || Array.isArray(value)) throw new TypeError("persona config must be plain data");
  const config = value;
  if (Object.keys(config).some((key) => !["prefix", "suffix", "complete", "includeRuntimeContext"].includes(key))) throw new TypeError("persona config has an unsupported field");
  if (config.complete !== void 0 && config.complete !== false) throw new TypeError("persona replacement belongs to the Core prompt and cannot be imported");
  if (config.includeRuntimeContext !== void 0 && config.includeRuntimeContext !== true) throw new TypeError("persona runtime-context suppression belongs to the Core prompt and cannot be imported");
  if (typeof config.prefix !== "string" || config.suffix !== void 0 && typeof config.suffix !== "string") throw new TypeError("persona prefix and suffix must be text");
  const result = { prefix: config.prefix, suffix: config.suffix ?? "" };
  for (const [position, text4] of Object.entries(result)) {
    if (Buffer.byteLength(text4, "utf8") > MAX_PROMPT_SECTION_BYTES) throw new RangeError("persona text exceeds 4096 UTF-8 bytes");
    if (/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f]/u.test(text4)) throw new TypeError("persona text contains control characters");
    validatePromptTemplate(text4);
    if (text4.trim().length > 0) normalizePromptSection({ id: `persona-${position}`, text: text4, interpolate: "model-cwd" });
  }
  return Object.freeze(result);
}
var PERSONA, reviewedPersonaModule;
var init_persona = __esm({
  "src/dsh/persona.ts"() {
    "use strict";
    init_prompt();
    init_root();
    PERSONA = "@deepseek-ai/dsh-persona";
    reviewedPersonaModule = Object.freeze({
      name: "persona",
      inject: ["prompt"],
      apply(ctx, value) {
        if (!ownerStorage.getStore()?.scope) throw new Error("persona requires an exact Core-selected entry scope");
        const config = normalizePersonaConfig(value);
        for (const [position, text4] of Object.entries(config)) {
          if (text4.trim().length > 0) ctx.prompt.registerSection({ id: `persona-${position}`, text: text4, interpolate: "model-cwd" });
        }
      }
    });
  }
});

// src/dsh/upstream/agent-presets/metadata.ts
import { join as join2 } from "node:path";
function text(value) {
  if (typeof value !== "string") return void 0;
  const trimmed = value.trim();
  return trimmed === "" ? void 0 : trimmed;
}
async function readPresetMetadata(directory, readFile3) {
  let raw;
  try {
    raw = await readFile3(join2(directory, METADATA_FILE), "utf8");
  } catch {
    return {};
  }
  let parsed;
  try {
    parsed = parse(raw);
  } catch {
    return {};
  }
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) return {};
  const record3 = parsed;
  const name = text(record3.name);
  const description = text(record3.description);
  const order = typeof record3.order === "number" && Number.isFinite(record3.order) ? record3.order : void 0;
  return {
    ...name === void 0 ? {} : { name },
    ...description === void 0 ? {} : { description },
    ...order === void 0 ? {} : { order }
  };
}
var METADATA_FILE;
var init_metadata = __esm({
  "src/dsh/upstream/agent-presets/metadata.ts"() {
    "use strict";
    init_browser();
    METADATA_FILE = "preset.yml";
  }
});

// src/dsh/upstream/agent-presets/preset.ts
var PRESET_ID;
var init_preset = __esm({
  "src/dsh/upstream/agent-presets/preset.ts"() {
    "use strict";
    PRESET_ID = /^[a-z0-9][a-z0-9-]*$/;
  }
});

// src/dsh/upstream/agent-presets/specifier.ts
import { isAbsolute as isAbsolute2 } from "node:path";
import { pathToFileURL as pathToFileURL2 } from "node:url";
function classifyRowSpecifier(name) {
  if (name.startsWith("cordis:")) return { kind: "builtin", specifier: name };
  if (name.startsWith(".")) return { kind: "preset", specifier: name };
  if (name.startsWith("file:")) return { kind: "file", specifier: name };
  if (isAbsolute2(name)) return { kind: "file", specifier: pathToFileURL2(name).href };
  return { kind: "package", specifier: name };
}
var init_specifier = __esm({
  "src/dsh/upstream/agent-presets/specifier.ts"() {
    "use strict";
  }
});

// src/dsh/upstream/agent-presets/discovery.ts
import { isBuiltin as isBuiltin2 } from "node:module";
import { join as join3, resolve as resolve2 } from "node:path";
import { fileURLToPath as fileURLToPath2, pathToFileURL as pathToFileURL3 } from "node:url";
function entryListProblem(rows, at2 = "") {
  if (!Array.isArray(rows)) {
    return at2 === "" ? "the composition must be a top-level list of plugin rows" : `group ${at2} must hold a list of plugin rows`;
  }
  for (const [index, row] of rows.entries()) {
    const label2 = at2 === "" ? `row ${String(index + 1)}` : `${at2} row ${String(index + 1)}`;
    if (typeof row !== "object" || row === null || Array.isArray(row)) {
      return `${label2} is not a plugin row (expected a map with a "name")`;
    }
    const { name, group, config } = row;
    if (typeof name !== "string" || name === "") {
      return `${label2} names no plugin (a "name" string is required)`;
    }
    if (group === true) {
      const nested = entryListProblem(config, label2);
      if (nested !== void 0) return nested;
    }
  }
  return void 0;
}
async function rowResolves(row, presetBase, harnessBase, resolves, io) {
  if (row.kind === "builtin") return true;
  if (row.kind === "package") return isBuiltin2(row.specifier) || resolves(row.specifier, harnessBase);
  const url = row.kind === "file" ? new URL(row.specifier) : new URL(row.specifier, presetBase);
  return await isFile(fileURLToPath2(url), io);
}
async function unresolvableRows(rows, presetBase, harnessBase, resolves, io, at2 = "") {
  const found = [];
  for (const [index, entry] of rows.entries()) {
    const row = entry;
    if (Boolean(row.disabled)) continue;
    const positional = at2 === "" ? `row ${String(index + 1)}` : `${at2} row ${String(index + 1)}`;
    if (row.group === true) {
      found.push(...await unresolvableRows(row.config, presetBase, harnessBase, resolves, io, positional));
      continue;
    }
    if (await rowResolves(classifyRowSpecifier(row.name), presetBase, harnessBase, resolves, io)) continue;
    const label2 = typeof row.id === "string" && row.id !== "" ? `row "${row.id}"` : positional;
    found.push({ label: label2, name: row.name });
  }
  return found;
}
async function compositionProblem(path2, harnessBase, resolves, io) {
  let content;
  try {
    content = await io.readFile(path2, "utf8");
  } catch {
    return `the composition file ${COMPOSITION_FILE} cannot be read`;
  }
  let rows;
  try {
    rows = parseEntryYaml(content);
  } catch (error) {
    const full = error instanceof Error ? error.message : String(error);
    return `the composition is not valid YAML: ${full.replace(/\n[\s\S]*$/, "")}`;
  }
  const shape = entryListProblem(rows);
  if (shape !== void 0) return shape;
  const presetBase = new URL(".", pathToFileURL3(path2)).href;
  let unresolvable;
  try {
    unresolvable = await unresolvableRows(rows, presetBase, harnessBase, resolves, io);
  } catch (error) {
    const full = error instanceof Error ? error.message : String(error);
    return `the composition's plugins cannot be checked: ${full.replace(/\n[\s\S]*$/, "")}`;
  }
  const [first2] = unresolvable;
  if (first2 === void 0) return void 0;
  if (unresolvable.length === 1) {
    return `${first2.label} names a plugin that cannot be resolved: ${first2.name}`;
  }
  return `${String(unresolvable.length)} rows name plugins that cannot be resolved:
` + unresolvable.map((row) => `- ${row.label}: ${row.name}`).join("\n");
}
async function isFile(path2, io) {
  try {
    return (await io.stat(path2)).isFile();
  } catch {
    return false;
  }
}
async function scanRoot(root, harnessBase, resolves, io) {
  const dir = resolve2(root.path);
  let children2;
  try {
    children2 = await io.readdir(dir, { withFileTypes: true });
  } catch (error) {
    if (error.code === "ENOENT") return [];
    throw new Error(`agent-presets: cannot read preset root ${dir}: ${String(error)}`, { cause: error });
  }
  const found = [];
  for (const child of children2) {
    if (!child.isDirectory() || !PRESET_ID.test(child.name)) continue;
    const directory = join3(dir, child.name);
    const path2 = join3(directory, COMPOSITION_FILE);
    const broken = await isFile(path2, io) ? await compositionProblem(path2, harnessBase, resolves, io) : `the composition file ${COMPOSITION_FILE} is missing — the directory still occupies the id; delete it or restore the file`;
    const metadata = await readPresetMetadata(directory, io.readFile);
    found.push({
      id: child.name,
      trust: root.trust,
      path: path2,
      ...metadata,
      ...broken === void 0 ? {} : { broken }
    });
  }
  return found.sort((left, right) => {
    const leftOrder = left.order ?? Number.POSITIVE_INFINITY;
    const rightOrder = right.order ?? Number.POSITIVE_INFINITY;
    const byOrder = leftOrder === rightOrder ? 0 : leftOrder - rightOrder;
    return byOrder === 0 ? left.id.localeCompare(right.id) : byOrder;
  });
}
async function discoverPresets(roots, harnessBase, resolves, io) {
  const byId = /* @__PURE__ */ new Map();
  for (const root of roots) {
    for (const preset of await scanRoot(root, harnessBase, resolves, io)) {
      if (byId.has(preset.id)) continue;
      byId.set(preset.id, preset);
    }
  }
  return [...byId.values()];
}
var COMPOSITION_FILE, SHIPPED_PRESET_ROOT;
var init_discovery = __esm({
  "src/dsh/upstream/agent-presets/discovery.ts"() {
    "use strict";
    init_src2();
    init_metadata();
    init_preset();
    init_specifier();
    COMPOSITION_FILE = "agent.cordis.yml";
    SHIPPED_PRESET_ROOT = fileURLToPath2(new URL("../presets/", import.meta.url));
  }
});

// src/dsh/upstream/agent-presets/composition-inventory.ts
function disabledContribution(value, evaluateExpression) {
  if (isJsExpr(value)) {
    try {
      return Boolean(evaluateExpression(value.__jsExpr));
    } catch {
      return "conditional";
    }
  }
  return Boolean(value);
}
function combineDisabled(outer, own) {
  if (outer === true || own === true) return true;
  if (outer === "conditional" || own === "conditional") return "conditional";
  return false;
}
function flattenRows(rows, outerDisabled, evaluateExpression, found) {
  for (const value of rows) {
    const row = value;
    const disabled = combineDisabled(outerDisabled, disabledContribution(row.disabled, evaluateExpression));
    if (row.group === true) {
      flattenRows(row.config, disabled, evaluateExpression, found);
      continue;
    }
    found.push({
      entryId: typeof row.id === "string" && row.id !== "" ? row.id : null,
      moduleName: row.name,
      enabled: disabled === true ? false : disabled === "conditional" ? "conditional" : true,
      ...isJsExpr(row.disabled) ? { condition: row.disabled.__jsExpr } : {}
    });
  }
}
async function fileComposition(path2, evaluateExpression, readFile3) {
  let rows;
  try {
    rows = parseEntryYaml(await readFile3(path2, "utf8"));
  } catch (error) {
    return { broken: error instanceof Error ? error.message : String(error) };
  }
  const problem = entryListProblem(rows);
  if (problem !== void 0) return { broken: problem };
  const found = [];
  flattenRows(rows, false, evaluateExpression, found);
  return { rows: found };
}
function mountedCompositionRows(tree) {
  const found = [];
  for (const entry of tree.entries()) {
    if (entry.options.group) continue;
    found.push({
      entryId: entry.id,
      moduleName: entry.options.name,
      enabled: !entry.disabled,
      ...isJsExpr(entry.options.disabled) ? { condition: entry.options.disabled.__jsExpr } : {},
      ...entry.fiber === void 0 ? {} : { fiberState: entry.fiber.state }
    });
  }
  return found;
}
var init_composition_inventory = __esm({
  "src/dsh/upstream/agent-presets/composition-inventory.ts"() {
    "use strict";
    init_src();
    init_src2();
    init_discovery();
  }
});

// src/dsh/agent-presets.ts
import { createHash as createHash2, randomBytes } from "node:crypto";
import { resolve as resolve3, relative as relative2, dirname as dirname3, sep as sep2 } from "node:path";
import { fileURLToPath as fileURLToPath3, pathToFileURL as pathToFileURL4 } from "node:url";
function plain(path2) {
  return typeof path2 === "string" && path2.length > 0 && path2.length <= 4096 && !/[\\:\u0000-\u001f\u007f]/u.test(path2) && !path2.startsWith("/") && path2.split("/").every((p) => p !== "" && p !== "." && p !== "..");
}
function fail(message) {
  throw new Error(`agent-presets: ${message}`);
}
function containedPackageModule(name, documents, files) {
  if (!name || /[\\:\u0000-\u0020\u007f]/u.test(name)) return;
  const parts = name.split("/");
  const n = name.startsWith("@") ? 2 : 1;
  if (parts.length < n || parts.some((p) => !p || p === "." || p === "..")) return;
  const pkg = parts.slice(0, n).join("/");
  const packageRoot = `node_modules/${pkg}`;
  const source = documents.get(`${packageRoot}/package.json`);
  if (source === void 0) return;
  let data2;
  try {
    data2 = JSON.parse(source);
  } catch {
    return;
  }
  if (data2.name !== pkg || data2.type !== "module") return;
  const subpath = parts.length === n ? "." : `./${parts.slice(n).join("/")}`;
  const refused = /* @__PURE__ */ Symbol("unsupported package target");
  function target(value) {
    if (typeof value === "string") return value;
    if (!value || Array.isArray(value) || typeof value !== "object") return refused;
    for (const [condition, child] of Object.entries(value)) {
      if (["node", "import", "default"].includes(condition)) {
        const picked = target(child);
        if (picked !== void 0) return picked;
      }
    }
  }
  let entry;
  if (data2.exports !== void 0) {
    const value = data2.exports;
    entry = value && typeof value === "object" && !Array.isArray(value) && Object.keys(value).some((k) => k.startsWith(".")) ? target(value[subpath]) : subpath === "." ? target(value) : void 0;
  } else if (subpath === ".") entry = typeof data2.main === "string" ? data2.main : "./index.js";
  else entry = subpath;
  if (typeof entry !== "string" || !entry.startsWith("./") || !plain(entry.slice(2))) return;
  const path2 = `${packageRoot}/${entry.slice(2)}`;
  if (!/\.(mjs|js|mts)$/.test(path2) || !SHA.test(files[path2] ?? "")) return;
  return { name, path: path2, sha256: files[path2] };
}
async function reviewAgentPresets(input) {
  const { composition } = input;
  const files = composition.files;
  if (!files || Object.keys(files).length > 16384 || !Array.isArray(input.directories) || input.directories.length > 16384) fail("invalid source inventory");
  const base = resolve3("codewhale-reviewed-agent-presets");
  const baseUrl = pathToFileURL4(`${base}${sep2}`).href;
  function key(path2) {
    const inside = relative2(base, path2).split(sep2).join("/");
    if (!plain(inside)) fail("path escapes the admitted source root");
    return inside;
  }
  const documents = /* @__PURE__ */ new Map();
  let bytes = 0;
  for (const doc of input.documents) {
    if (!plain(doc.path) || !SHA.test(doc.sha256) || files[doc.path] !== doc.sha256 || hash(doc.source) !== doc.sha256 || documents.has(doc.path)) fail("document changed or is outside the source receipt");
    bytes += Buffer.byteLength(doc.source);
    if (Buffer.byteLength(doc.source) > 1024 * 1024 || bytes > 4 * 1024 * 1024) fail("documents exceed their bound");
    documents.set(doc.path, doc.source);
  }
  const directories = new Set(input.directories);
  for (const path2 of directories) if (!plain(path2)) fail("invalid source directory");
  for (const path2 of Object.keys(files)) if (!plain(path2) || !SHA.test(files[path2])) fail("invalid source file receipt");
  const invalid6 = /* @__PURE__ */ new Set();
  const parsed = /* @__PURE__ */ new Map();
  const io = {
    async readFile(path2) {
      const relative4 = key(path2);
      if (invalid6.has(relative4)) throw new Error("composition exceeds its data/shape bound");
      const text4 = documents.get(relative4);
      if (text4 === void 0) throw new Error("document not admitted");
      return text4;
    },
    async stat(path2) {
      return { isFile: () => Object.hasOwn(files, key(path2)) };
    },
    async readdir(path2) {
      const prefix = `${key(path2)}/`;
      if (!directories.has(prefix.slice(0, -1))) {
        const e = new Error("missing root");
        Object.assign(e, { code: "ENOENT" });
        throw e;
      }
      return [...directories].filter((p) => p.startsWith(prefix) && !p.slice(prefix.length).includes("/")).map((p) => ({ name: p.slice(prefix.length), isDirectory: () => true }));
    }
  };
  const { reviewComposition: reviewComposition2, parsePresetComposition: parsePresetComposition2, compositionRowProblem: compositionRowProblem2, hasReviewedRowBridge: hasReviewedRowBridge2 } = await Promise.resolve().then(() => (init_composition(), composition_exports));
  for (const [path2, source] of documents) {
    if (!path2.endsWith("/agent.cordis.yml")) continue;
    try {
      parsed.set(path2, parsePresetComposition2(source));
    } catch {
      invalid6.add(path2);
    }
  }
  const top = reviewComposition2(composition);
  const rosterRows = [];
  function visit3(rows2) {
    for (const row of rows2) {
      if (row.group === true || row.name === "cordis:group" || row.name === "@deepseek-ai/cordis-plugin-group") visit3(row.config ?? []);
      else if (row.name === AGENT_PRESETS) rosterRows.push(row);
    }
  }
  visit3(top.entries);
  if (rosterRows.length !== 1) fail("exactly one raw roster row is required");
  const config = rosterRows[0].config ?? {};
  if (!config || Array.isArray(config) || typeof config !== "object" || Object.keys(config).some((k) => !["default", "roots", "includeShippedRoot", "includeUserRoot"].includes(k))) fail("roster configuration must be literal upstream fields");
  for (const k of ["includeShippedRoot", "includeUserRoot"]) if (config[k] !== void 0 && typeof config[k] !== "boolean") fail("root gates must be literal booleans");
  if (config.default !== void 0 && (typeof config.default !== "string" || !PRESET_ID.test(config.default) || config.default.length > 64)) fail("invalid default id");
  const roots = [];
  if (config.includeShippedRoot !== false) {
    const candidates = [...documents.entries()].filter(([p, text4]) => {
      if (p !== "package.json" && !p.endsWith("/package.json")) return false;
      try {
        return JSON.parse(text4).name === AGENT_PRESETS;
      } catch {
        return false;
      }
    });
    if (candidates.length !== 1) fail("shipped root requires exactly one admitted agent-presets package");
    const folder = dirname3(candidates[0][0]).split(sep2).join("/");
    const root = folder === "." ? "presets" : `${folder}/presets`;
    if (!directories.has(root)) fail("shipped preset root was not admitted");
    roots.push({ path: resolve3(base, root), trust: "system" });
  }
  if (config.roots !== void 0 && !Array.isArray(config.roots)) fail("roots must be a literal list");
  for (const root of config.roots ?? []) {
    if (!root || Object.keys(root).some((k) => !["path", "trust"].includes(k)) || !plain(root.path) || !["system", "user"].includes(root.trust)) fail("configured roots must stay inside the admitted package");
    if (!directories.has(root.path)) fail("configured preset root was not admitted");
    roots.push({ path: resolve3(base, root.path), trust: root.trust });
  }
  if (config.includeUserRoot !== false) {
    if (!directories.has(".agent-presets")) fail("user root requires an admitted .agent-presets tree; ambient home discovery is refused");
    roots.push({ path: resolve3(base, ".agent-presets"), trust: "user" });
  }
  if (roots.length > 64) fail("too many roots");
  const declared = new Map(composition.modules.map((m) => [m.name, m]));
  if (declared.size !== composition.modules.length) fail("duplicate module name receipt");
  const found = await discoverPresets(roots, baseUrl, (name) => hasReviewedRowBridge2(name) || declared.has(name) || containedPackageModule(name, documents, files) !== void 0, io);
  if (found.length > MAX_PRESETS) fail("too many presets");
  const prepared = [];
  const rows = [];
  const inventory = /* @__PURE__ */ Object.create(null);
  for (const preset of found) {
    let resolveRows2 = function(children2) {
      for (const row of children2) {
        if (Boolean(row.disabled) && !isJsExpr(row.disabled)) continue;
        if (row.group === true || row.name === "cordis:group" || row.name === "@deepseek-ai/cordis-plugin-group") {
          resolveRows2(row.config ?? []);
          continue;
        }
        const specifier = classifyRowSpecifier(row.name);
        if (row.name === PERSONA) normalizePersonaConfig(row.config);
        if (specifier.kind === "builtin" || hasReviewedRowBridge2(row.name)) continue;
        if (row.name === AGENT_PRESETS) fail("nested roster cannot create a second selection authority");
        const problem = compositionRowProblem2(row.name);
        if (problem) fail(problem);
        let receipt;
        if (specifier.kind === "package") receipt = declared.get(row.name) ?? containedPackageModule(row.name, documents, files);
        else {
          const url = specifier.kind === "file" ? new URL(specifier.specifier) : new URL(specifier.specifier, pathToFileURL4(preset.path).href);
          const path3 = key(fileURLToPath3(url));
          if (files[path3] !== void 0) receipt = { name: row.name, path: path3, sha256: files[path3] };
        }
        if (!receipt || files[receipt.path] !== receipt.sha256) {
          if (isJsExpr(row.disabled)) continue;
          fail("row module has no exact admitted receipt");
        }
        modules.set(row.name, receipt);
      }
    };
    var resolveRows = resolveRows2;
    if (preset.id.length > 64 || (preset.name?.length ?? 0) > 1024 || (preset.description?.length ?? 0) > 4096) fail("preset metadata exceeds its bound");
    const metadata = {
      id: preset.id,
      trust: preset.trust,
      is_default: preset.id === config.default,
      ...preset.name === void 0 ? {} : { name: preset.name },
      ...preset.description === void 0 ? {} : { description: preset.description },
      ...preset.order === void 0 ? {} : { order: preset.order },
      ...preset.broken === void 0 ? {} : { broken: preset.broken }
    };
    rows.push(metadata);
    const path2 = key(preset.path);
    inventory[preset.id] = { path: path2, ...preset.broken !== void 0 ? { broken: preset.broken } : await fileComposition(preset.path, () => {
      throw new Error("conditional until mounted");
    }, io.readFile) };
    if (preset.broken !== void 0) continue;
    const source = await io.readFile(preset.path, "utf8");
    const entries = parsed.get(key(preset.path));
    const modules = /* @__PURE__ */ new Map();
    try {
      resolveRows2(entries);
    } catch (error) {
      metadata.broken = error instanceof Error ? error.message : "preset preparation refused";
      continue;
    }
    const layer = JSON.stringify([{ insert: entries }]);
    const spec = { version: 1, layers: [{ path: key(preset.path), sha256: hash(layer), source: layer }], modules: [...modules.values()], files };
    reviewComposition2(spec);
    prepared.push({ metadata, composition: spec, source });
  }
  if (config.default !== void 0 && !prepared.some((p) => p.metadata.id === config.default)) fail("default preset is missing or broken");
  if (!prepared.length) fail("no admitted usable preset");
  if (Buffer.byteLength(JSON.stringify(inventory)) > 4 * 1024 * 1024) fail("composition inventory exceeds its bound");
  return { catalog: { version: 1, ...config.default === void 0 ? {} : { default: config.default }, mode_selection_enabled: true, presets: rows, inventory }, presets: prepared };
}
function issuePresetReceipt(snapshot2) {
  const payload = JSON.stringify(snapshot2);
  const receipt = createHash2("sha256").update(randomBytes(32)).update(payload).digest("hex");
  activePresetReceipts.set(receipt, payload);
  return receipt;
}
function revokePresetReceipt(receipt) {
  activePresetReceipts.delete(receipt);
}
function defineReviewedAgentPresets(mount) {
  class ReviewedAgentPresets extends Service {
    static inject = ["loader"];
    snapshot;
    selfCtx;
    constructor(ctx, config) {
      super(ctx, "agentPresets");
      this.selfCtx = ctx;
      if (config?.codewhale_reviewed !== void 0 || config?.codewhale_receipt !== void 0) {
        const snapshot2 = config.codewhale_reviewed;
        const receipt = typeof config.codewhale_receipt === "string" ? config.codewhale_receipt : "";
        const expected = receipt ? activePresetReceipts.get(receipt) : void 0;
        activePresetReceipts.delete(receipt);
        if (!snapshot2 || !expected || expected !== JSON.stringify(snapshot2) || snapshot2.catalog?.version !== 1 || !snapshot2.catalog.presets.some((p) => p.id === snapshot2.selected?.metadata.id && !p.broken)) fail("raw roster needs an installer-minted preset receipt");
        this.snapshot = structuredClone(snapshot2);
      }
    }
    mounting;
    mounted;
    mountSelected() {
      const snapshot2 = this.snapshot;
      if (!snapshot2) return Promise.resolve(void 0);
      return this.mounting ??= mount(this.selfCtx, snapshot2.base_url, snapshot2.selected.composition).then((result) => this.mounted = result);
    }
    async list() {
      const snapshot2 = this.snapshot;
      if (!snapshot2) return [];
      return snapshot2.catalog.presets.map((row) => ({ ...structuredClone(row), path: fileURLToPath3(new URL(snapshot2.catalog.inventory[row.id].path, snapshot2.base_url)) }));
    }
    async remoteExportList() {
      const snapshot2 = this.snapshot;
      if (!snapshot2) return { presets: [], authorable: false, defaultId: void 0, modeSelectionEnabled: false };
      return { presets: snapshot2.catalog.presets.map(({ is_default, entry, ...row }) => ({ ...structuredClone(row), isDefault: is_default })), authorable: false, defaultId: this.defaultId, modeSelectionEnabled: snapshot2.catalog.mode_selection_enabled };
    }
    get defaultId() {
      return this.snapshot?.catalog.default;
    }
    get authorable() {
      return false;
    }
    async resolve(id = this.defaultId) {
      const row = (await this.list()).find((p) => p.id === id);
      if (!row) fail("preset not found");
      return row;
    }
    composedPreset() {
      return this.snapshot?.selected.metadata.id;
    }
    async compositionInventory() {
      const snapshot2 = this.snapshot;
      if (!snapshot2) return [];
      return snapshot2.catalog.presets.map((row) => {
        const identity = { id: row.id, trust: row.trust, ...row.name === void 0 ? {} : { name: row.name }, isDefault: row.id === this.defaultId };
        if (row.id === this.composedPreset() && this.mounted) return { ...identity, rows: mountedCompositionRows(this.mounted.tree) };
        const read = snapshot2.catalog.inventory[row.id];
        if (row.broken || "broken" in read) return { ...identity, broken: row.broken ?? ("broken" in read ? read.broken : void 0), rows: [] };
        return { ...identity, rows: structuredClone(read.rows) };
      });
    }
    async readDocument(id) {
      const snapshot2 = this.snapshot;
      if (!snapshot2 || id !== this.composedPreset()) fail("read another preset through Core file authority");
      return { agentPreset: id, trust: snapshot2.selected.metadata.trust, content: snapshot2.selected.source };
    }
    select() {
      fail("select through Core AgentProfile/native preset selection before a turn");
    }
    recompose() {
      fail("Core owns the captured agent selection and blank-session check");
    }
    copy() {
      fail("copy through Core file/install/review/reload authority");
    }
    remove() {
      fail("delete through Core file/install/review/reload authority");
    }
  }
  Object.defineProperty(ReviewedAgentPresets.prototype, REVIEWED_AGENT_PRESETS_BRAND, { value: true });
  return ReviewedAgentPresets;
}
var AGENT_PRESETS, MAX_PRESETS, hash, SHA, activePresetReceipts, REVIEWED_AGENT_PRESETS_BRAND;
var init_agent_presets = __esm({
  "src/dsh/agent-presets.ts"() {
    "use strict";
    init_persona();
    init_lib2();
    init_discovery();
    init_preset();
    init_specifier();
    init_composition_inventory();
    init_src();
    AGENT_PRESETS = "@deepseek-ai/dsh-agent-presets";
    MAX_PRESETS = 64;
    hash = (bytes) => createHash2("sha256").update(bytes).digest("hex");
    SHA = /^[a-f0-9]{64}$/;
    activePresetReceipts = /* @__PURE__ */ new Map();
    REVIEWED_AGENT_PRESETS_BRAND = /* @__PURE__ */ Symbol("codewhale.reviewedAgentPresets");
  }
});

// src/rpc.ts
var RpcError;
var init_rpc = __esm({
  "src/rpc.ts"() {
    "use strict";
    init_protocol();
    RpcError = class extends Error {
      constructor(code, message, data2) {
        super(message);
        this.code = code;
        this.data = data2;
        this.name = "RpcError";
      }
      code;
      data;
      toWire() {
        return this.data === void 0 ? { code: this.code, message: this.message } : { code: this.code, message: this.message, data: this.data };
      }
    };
  }
});

// src/dsh/session-prompt.ts
function checkpointCall(host, ctx, session2) {
  const invocation = host.liveInvocation(ctx);
  const ticket = invocation?.ticket;
  return invocation !== void 0 && typeof ticket === "string" && ticket.length > 0 && session2 !== void 0 && session2 === invocation.session ? invocation : void 0;
}
var CHILD_ONLY, sessionsAdapter, systemPromptAdapter;
var init_session_prompt = __esm({
  "src/dsh/session-prompt.ts"() {
    "use strict";
    init_lib2();
    init_protocol();
    init_rpc();
    CHILD_ONLY = "system prompt sections are only available on a child agent's agent/created context";
    sessionsAdapter = {
      service: "sessions",
      define(host) {
        class SessionsService extends Service {
          constructor(ctx) {
            super(ctx, "sessions");
          }
          async flush(session2) {
            const ctx = this.ctx;
            const call = checkpointCall(host, ctx, session2);
            if (call === void 0) throw new RpcError(ErrorCode.NotAvailable, "sessions.flush requires this live tool invocation’s session");
            const owner = call.owner;
            const live = () => checkpointCall(host, ctx, session2) === call && !call.signal.aborted;
            const run = async () => {
              if (!live()) throw new RpcError(ErrorCode.NotAvailable, "session checkpoint invocation ended");
              const result2 = await host.rpc.request("session/checkpoint", { owner: owner.ref, ticket: call.ticket }, call.signal);
              if (!live()) throw new RpcError(ErrorCode.NotAvailable, "session checkpoint invocation ended");
              if (typeof result2 !== "boolean") throw new RpcError(ErrorCode.Internal, "invalid session checkpoint receipt");
              return result2;
            };
            const result = call.pending.then(run);
            call.pending = result.then(() => void 0, () => void 0);
            return result;
          }
        }
        Object.freeze(SessionsService.prototype);
        return SessionsService;
      }
    };
    systemPromptAdapter = {
      service: "systemPrompt",
      define() {
        class SystemPromptService extends Service {
          constructor(ctx) {
            super(ctx, "systemPrompt");
          }
          section() {
            throw new RpcError(ErrorCode.NotAvailable, CHILD_ONLY);
          }
          getSectionOrder() {
            throw new RpcError(ErrorCode.NotAvailable, CHILD_ONLY);
          }
        }
        Object.freeze(SystemPromptService.prototype);
        return SystemPromptService;
      }
    };
  }
});

// src/dsh/web-auth.ts
function webAuthRule(auth, where) {
  if (auth === void 0) return "required";
  if (typeof auth === "function" || POLICIES.has(auth)) return auth;
  throw new RpcError(ErrorCode.InvalidParams, `${where} auth must be 'required', 'anonymous', 'deny' or a function that returns one of them`);
}
function first(value) {
  return Array.isArray(value) ? value[0] : value;
}
function isLoopbackHost(raw) {
  const trimmed = raw?.trim().toLowerCase();
  if (!trimmed) return true;
  let host = trimmed;
  if (host.startsWith("[")) {
    const close = host.indexOf("]");
    if (close < 0) return false;
    host = host.slice(1, close);
  } else {
    const colon = host.indexOf(":");
    if (colon >= 0) host = host.slice(0, colon);
  }
  if (host === "localhost" || host.endsWith(".localhost") || host === "::1") return true;
  const match = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(host);
  if (!match) return false;
  const octets = match.slice(1).map(Number);
  return octets[0] === 127 && octets.every((n) => n >= 0 && n <= 255);
}
function sourceRejection(headers) {
  if (!headers) return null;
  if (!isLoopbackHost(first(headers.host))) return { status: 403, message: "forbidden: host is not loopback" };
  if (first(headers["sec-fetch-site"])?.toLowerCase() === "cross-site") {
    return { status: 403, message: "forbidden: cross-site request rejected" };
  }
  return null;
}
var POLICIES;
var init_web_auth = __esm({
  "src/dsh/web-auth.ts"() {
    "use strict";
    init_protocol();
    init_rpc();
    POLICIES = /* @__PURE__ */ new Set(["anonymous", "required", "deny"]);
  }
});

// src/dsh/webserver.ts
import { AsyncLocalStorage } from "node:async_hooks";
import { isAbsolute as isAbsolute3, resolve as resolve4 } from "node:path";
function normalizePath(raw) {
  if (typeof raw !== "string" || raw.length === 0 || raw.length > 1024 || /[\x00-\x1f\x7f]/.test(raw)) {
    throw new RpcError(ErrorCode.InvalidParams, "route path must be a non-empty single-line string");
  }
  const withSlash = raw.startsWith("/") ? raw : `/${raw}`;
  if (withSlash.length > 1 && withSlash.endsWith("/")) {
    return withSlash.slice(0, -1);
  }
  return withSlash;
}
function normalizeMethods(method, methods) {
  const list2 = [];
  if (typeof method === "string" && method.trim() !== "") {
    list2.push(method.trim().toUpperCase());
  }
  if (Array.isArray(methods)) {
    for (const item of methods) {
      if (typeof item === "string" && item.trim() !== "") {
        list2.push(item.trim().toUpperCase());
      }
    }
  }
  return list2.length > 0 ? new Set(list2) : void 0;
}
function addOwnerRoute(owner, route) {
  const ownerToken = owner.ref.owner_token;
  let list2 = routesByOwner.get(ownerToken);
  if (!list2) {
    list2 = [];
    routesByOwner.set(ownerToken, list2);
  }
  if (list2.length >= MAX_ROUTES_PER_OWNER) {
    throw new RpcError(ErrorCode.Refused, `owner exceeded ${MAX_ROUTES_PER_OWNER} registered routes`);
  }
  const stored = { ...route, id: nextRouteId++, owner };
  list2.push(stored);
  let disposed = false;
  return () => {
    if (disposed) return;
    disposed = true;
    const current2 = routesByOwner.get(ownerToken);
    if (!current2) return;
    const index = current2.findIndex((entry) => entry.id === stored.id);
    if (index >= 0) current2.splice(index, 1);
    if (current2.length === 0) routesByOwner.delete(ownerToken);
  };
}
function teamStateRequest(owner) {
  const request = stateRequests.getStore();
  if (!request || owner !== request.owner || owner.state !== "active" || owner.disposing || request.signal.aborted) return void 0;
  return request;
}
function rpcChannelAuth(options) {
  if (options === void 0) return "required";
  if (options === null || typeof options !== "object" || Array.isArray(options)) {
    throw new RpcError(ErrorCode.InvalidParams, "connection.rpc.handle options must be an object");
  }
  const unsupported = Reflect.ownKeys(options).find((key) => key !== "auth");
  if (unsupported !== void 0) {
    throw new RpcError(ErrorCode.NotAvailable, `connection.rpc.handle does not support the option ${String(unsupported)}`);
  }
  return webAuthRule(options.auth, "connection.rpc.handle");
}
function extractSessionId(session2) {
  if (typeof session2 === "string" && session2.trim() !== "") return session2.trim();
  if (!session2 || typeof session2 !== "object") return void 0;
  const obj = session2;
  if (typeof obj.id === "string" && obj.id.trim() !== "") return obj.id.trim();
  if (typeof obj.sessionId === "string" && obj.sessionId.trim() !== "") return obj.sessionId.trim();
  const header = obj.header;
  if (header && typeof header === "object" && typeof header.id === "string") {
    const id = header.id.trim();
    if (id !== "") return id;
  }
  return void 0;
}
var MAX_REQUEST_BODY_BYTES, MAX_RESPONSE_BODY_BYTES, MAX_ROUTES_PER_OWNER, MAX_SESSION_TITLES, nextRouteId, routesByOwner, stateRequests, webServerAdapter, connectionAdapter, sessionTitleAdapter, profileContextAdapter, DSH_WEBSERVER_ADAPTERS;
var init_webserver = __esm({
  "src/dsh/webserver.ts"() {
    "use strict";
    init_lib2();
    init_protocol();
    init_rpc();
    init_web_auth();
    MAX_REQUEST_BODY_BYTES = 4 * 1024 * 1024;
    MAX_RESPONSE_BODY_BYTES = 8 * 1024 * 1024;
    MAX_ROUTES_PER_OWNER = 256;
    MAX_SESSION_TITLES = 1024;
    nextRouteId = 1;
    routesByOwner = /* @__PURE__ */ new Map();
    stateRequests = new AsyncLocalStorage();
    webServerAdapter = {
      service: "webServer",
      define(host) {
        class WebServerService extends Service {
          host = "127.0.0.1";
          port = 0;
          basePath = "";
          constructor(ctx) {
            super(ctx, "webServer");
          }
          getOrigin() {
            return "http://127.0.0.1";
          }
          register(route) {
            const owner = host.ownerOf(this.ctx);
            if (!owner) throw new Error("webServer.register called outside a plugin owner");
            if (!route || typeof route !== "object" || typeof route.handler !== "function") {
              throw new RpcError(ErrorCode.InvalidParams, "webServer.register requires { path, handler }");
            }
            const kind = route.kind === "prefix" ? "prefix" : "exact";
            const path2 = normalizePath(route.path);
            const methods = normalizeMethods(route.method, route.methods);
            const auth = webAuthRule(route.auth, "webServer.register");
            return this.ctx.effect(
              () => addOwnerRoute(owner, { kind, path: path2, methods, mode: "node", auth, nodeHandler: route.handler }),
              `webServer.register(${kind}:${path2})`
            );
          }
          registerRoute(route) {
            return this.register(route);
          }
          route(path2, handler) {
            return this.register({ kind: "exact", path: path2, handler });
          }
          get(path2, handler) {
            return this.register({ kind: "exact", path: path2, method: "GET", handler });
          }
          post(path2, handler) {
            return this.register({ kind: "exact", path: path2, method: "POST", handler });
          }
          put(path2, handler) {
            return this.register({ kind: "exact", path: path2, method: "PUT", handler });
          }
          patch(path2, handler) {
            return this.register({ kind: "exact", path: path2, method: "PATCH", handler });
          }
          delete(path2, handler) {
            return this.register({ kind: "exact", path: path2, method: "DELETE", handler });
          }
          use(pathOrHandler, maybeHandler) {
            if (typeof pathOrHandler === "function") {
              return this.register({ kind: "prefix", path: "/", handler: pathOrHandler });
            }
            if (typeof maybeHandler !== "function") {
              throw new RpcError(ErrorCode.InvalidParams, "webServer.use requires a handler function");
            }
            return this.register({ kind: "prefix", path: pathOrHandler, handler: maybeHandler });
          }
          registerUpgrade(spec) {
            webAuthRule(spec?.auth, "webServer.registerUpgrade");
            return () => {
            };
          }
          tapIndex(_fn) {
            return () => {
            };
          }
        }
        Object.freeze(WebServerService.prototype);
        return WebServerService;
      }
    };
    connectionAdapter = {
      service: "connection",
      define(host) {
        class ConnectionService extends Service {
          isLoopback = true;
          connected = true;
          baseUrl = "http://127.0.0.1";
          constructor(ctx) {
            super(ctx, "connection");
          }
          requestRejection(req) {
            const refusal = sourceRejection(req?.headers);
            return host.ownerOf(this.ctx)?.bundledFirstParty ? refusal?.status : refusal;
          }
          get fetch() {
            const ctx = this.ctx;
            return {
              register: (route) => {
                const owner = host.ownerOf(ctx);
                if (!owner) throw new Error("connection.fetch.register called outside a plugin owner");
                if (!route || typeof route !== "object" || typeof route.fetch !== "function") {
                  throw new RpcError(ErrorCode.InvalidParams, "connection.fetch.register requires { path, fetch }");
                }
                const path2 = normalizePath(route.path);
                const methods = normalizeMethods(void 0, route.methods);
                const auth = webAuthRule(route.auth, "connection.fetch.register");
                if (route.requestBody !== void 0 && route.requestBody !== "buffered") {
                  throw route.requestBody === "streaming" ? new RpcError(ErrorCode.NotAvailable, `connection.fetch.register cannot stream request bodies; use requestBody 'buffered' (at most ${MAX_REQUEST_BODY_BYTES} bytes)`) : new RpcError(ErrorCode.InvalidParams, "connection.fetch.register requestBody must be 'buffered'");
                }
                return ctx.effect(
                  () => addOwnerRoute(owner, { kind: "prefix", path: path2, methods, mode: "fetch", auth, fetchHandler: route.fetch }),
                  `connection.fetch.register(${path2})`
                );
              }
            };
          }
          get rpc() {
            const ctx = this.ctx;
            return {
              handle: (channel, handler, options) => {
                const owner = host.ownerOf(ctx);
                if (!owner) throw new Error("connection.rpc.handle called outside a plugin owner");
                if (typeof handler !== "function") {
                  throw new RpcError(ErrorCode.InvalidParams, "connection.rpc.handle requires a handler function");
                }
                const path2 = normalizePath(channel);
                const auth = rpcChannelAuth(options);
                return ctx.effect(
                  () => addOwnerRoute(owner, { kind: "prefix", path: path2, methods: /* @__PURE__ */ new Set(["POST"]), mode: "rpc", auth, rpcHandler: handler }),
                  `connection.rpc.handle(${path2})`
                );
              }
            };
          }
          onReady(cb) {
            if (typeof cb === "function") queueMicrotask(cb);
            return () => {
            };
          }
          onNotification(_cb) {
            return () => {
            };
          }
        }
        Object.freeze(ConnectionService.prototype);
        return ConnectionService;
      }
    };
    sessionTitleAdapter = {
      service: "sessionTitle",
      define(host) {
        const titlesByOwner = /* @__PURE__ */ new Map();
        const listenersByOwner = /* @__PURE__ */ new Map();
        const requireOwnerToken = (ctx) => {
          const owner = host.ownerOf(ctx);
          if (!owner || owner.state === "disposed" || owner.disposing) {
            throw new RpcError(ErrorCode.NotAvailable, "sessionTitle requires an active plugin owner");
          }
          return owner.ref.owner_token;
        };
        class SessionTitleService extends Service {
          constructor(ctx) {
            super(ctx, "sessionTitle");
          }
          get(session2) {
            const ownerToken = requireOwnerToken(this.ctx);
            const id = extractSessionId(session2);
            return id ? titlesByOwner.get(ownerToken)?.get(id) : void 0;
          }
          rename(session2, title) {
            const ownerToken = requireOwnerToken(this.ctx);
            const id = extractSessionId(session2);
            if (!id) throw new RpcError(ErrorCode.InvalidParams, "sessionTitle.rename requires a session or session id");
            if (typeof title !== "string") throw new RpcError(ErrorCode.InvalidParams, "sessionTitle.rename requires a string title");
            const cleaned = title.replace(/[\r\n\t]+/g, " ").trim().slice(0, 256);
            if (!cleaned) throw new RpcError(ErrorCode.InvalidParams, "sessionTitle.rename requires a non-empty title");
            let titles = titlesByOwner.get(ownerToken);
            if (!titles) {
              titles = /* @__PURE__ */ new Map();
              titlesByOwner.set(ownerToken, titles);
            }
            if (!titles.has(id) && titles.size >= MAX_SESSION_TITLES) {
              const oldest = titles.keys().next().value;
              if (oldest !== void 0) titles.delete(oldest);
            }
            titles.set(id, cleaned);
            const listeners = listenersByOwner.get(ownerToken);
            if (listeners) {
              for (const listener of listeners) {
                try {
                  listener(id, cleaned);
                } catch {
                }
              }
            }
            return cleaned;
          }
          register(listener) {
            const ownerToken = requireOwnerToken(this.ctx);
            if (typeof listener !== "function") {
              throw new RpcError(ErrorCode.InvalidParams, "sessionTitle.register requires a function");
            }
            return this.ctx.effect(() => {
              let listeners = listenersByOwner.get(ownerToken);
              if (!listeners) {
                listeners = /* @__PURE__ */ new Set();
                listenersByOwner.set(ownerToken, listeners);
              }
              listeners.add(listener);
              return () => {
                const current2 = listenersByOwner.get(ownerToken);
                if (!current2) return;
                current2.delete(listener);
                if (current2.size === 0) listenersByOwner.delete(ownerToken);
              };
            }, "sessionTitle.register");
          }
        }
        Object.freeze(SessionTitleService.prototype);
        return SessionTitleService;
      }
    };
    profileContextAdapter = {
      service: "profileContext",
      define(host) {
        class ProfileContextService extends Service {
          name = "codewhale";
          packageManager = "npm";
          constructor(ctx) {
            super(ctx, "profileContext");
          }
          get dir() {
            const owner = host.ownerOf(this.ctx);
            if (!owner?.dataDir || !isAbsolute3(owner.dataDir)) {
              throw new RpcError(ErrorCode.NotAvailable, "profileContext requires an active owner with a scoped dataDir");
            }
            return resolve4(owner.dataDir);
          }
          get installAnchor() {
            return this.dir;
          }
        }
        Object.freeze(ProfileContextService.prototype);
        return ProfileContextService;
      }
    };
    DSH_WEBSERVER_ADAPTERS = [
      webServerAdapter,
      connectionAdapter,
      sessionTitleAdapter,
      profileContextAdapter
    ];
  }
});

// src/dsh/agents.ts
import { createHash as createHash3, randomUUID } from "node:crypto";
import { mkdirSync, readFileSync as readFileSync2, rmSync, writeFileSync } from "node:fs";
import { isAbsolute as isAbsolute4, join as join4 } from "node:path";
function teamStorageWorkspace(owner, workspace) {
  if (!owner.bundledFirstParty || !owner.dataDir || !isAbsolute4(owner.dataDir) || !isAbsolute4(workspace)) {
    throw new RpcError(ErrorCode.NotAvailable, "Agent Teams requires a private data directory and an absolute workspace");
  }
  return join4(owner.dataDir, "workspaces", createHash3("sha256").update(workspace).digest("hex"));
}
function memberRecordPath(owner, id) {
  if (!owner.bundledFirstParty || !owner.dataDir || !isAbsolute4(owner.dataDir)) return void 0;
  return join4(owner.dataDir, "members", `${createHash3("sha256").update(id).digest("hex")}.json`);
}
function rememberMember(owner, id, session2, label2, denied) {
  const path2 = memberRecordPath(owner, id);
  if (!path2) return;
  mkdirSync(join4(path2, ".."), { recursive: true });
  writeFileSync(path2, JSON.stringify({ id, label: label2, denied: [...denied], parentSession: session2.header.parentSession, cwd: session2.header.cwd }));
}
function forgetMember(owner, id) {
  const path2 = memberRecordPath(owner, id);
  if (path2) rmSync(path2, { force: true });
}
function rememberedMember(owner, id, parent) {
  const path2 = memberRecordPath(owner, id);
  if (!path2) return void 0;
  let record3;
  try {
    record3 = JSON.parse(readFileSync2(path2, "utf8"));
  } catch {
    return void 0;
  }
  if (!record3 || record3.id !== id || typeof record3.label !== "string" || !MEMBER_LABEL.test(record3.label) || record3.parentSession !== parent?.id || record3.cwd !== parent?.session?.header?.cwd) return void 0;
  if (record3.denied !== void 0 && (!Array.isArray(record3.denied) || record3.denied.some((tool) => typeof tool !== "string" || !tool))) {
    throw new RpcError(ErrorCode.NotAvailable, "Cannot restore the saved team member permissions");
  }
  return { label: record3.label, denied: record3.denied ?? [] };
}
function plain2(value, allowed, what) {
  if (value === null || typeof value !== "object" || Array.isArray(value) || ![Object.prototype, null].includes(Object.getPrototypeOf(value))) throw new RpcError(ErrorCode.InvalidParams, `expected a plain ${what} object`);
  const result = /* @__PURE__ */ Object.create(null);
  for (const key of Reflect.ownKeys(value)) {
    const descriptor2 = Object.getOwnPropertyDescriptor(value, key);
    if (typeof key !== "string" || !allowed.includes(key) || !("value" in descriptor2)) throw new RpcError(ErrorCode.NotAvailable, `unsupported ${what} property ${String(key)}`);
    if (descriptor2.value !== void 0) result[key] = descriptor2.value;
  }
  return result;
}
function promptText(content) {
  if (typeof content === "string") {
    if (content.trim().length === 0) throw new RpcError(ErrorCode.InvalidParams, "prompt must be non-empty text");
    return content;
  }
  if (!Array.isArray(content) || content.length === 0) throw new RpcError(ErrorCode.InvalidParams, "prompt must be a non-empty content array");
  return content.map((block) => {
    const item = plain2(block, ["type", "text"], "prompt block");
    if (item.type !== "text" || typeof item.text !== "string") throw new RpcError(ErrorCode.NotAvailable, "only text prompt blocks are supported");
    return item.text;
  }).join("");
}
function checkChildId(childId) {
  if (typeof childId !== "string" || !/^[A-Za-z0-9_.:-]{1,128}$/.test(childId)) {
    throw new RpcError(ErrorCode.InvalidParams, "childId must be 1-128 letters, digits, or _.:-");
  }
  return childId;
}
async function deliverSubagentPrompt(host, ctx, parent, childId, content, mode, signal, restart) {
  const owner = host.ownerOf(ctx);
  const id = checkChildId(childId);
  const prompt = promptText(content);
  if (signal !== void 0 && !(signal instanceof AbortSignal)) {
    throw new RpcError(ErrorCode.InvalidParams, "signal must be an AbortSignal");
  }
  const invocation = host.liveInvocation(ctx);
  if (!invocation || invocation.agent === void 0 || parent !== void 0 && parent !== invocation.agent) {
    throw new RpcError(ErrorCode.NotAvailable, "subagent delivery requires the exact live calling agent as parent");
  }
  if (invocation.owner !== owner) throw new RpcError(ErrorCode.NotAvailable, "subagents service owner is no longer current");
  if (invocation.delegated || invocation.subagentTicket === void 0) {
    throw new RpcError(ErrorCode.NotAvailable, "child delivery is only available to a root tool invocation");
  }
  assertChildParent(invocation, id);
  const child = children.get(invocation.owner)?.get(id);
  const assignment = child && assignmentId(prompt);
  if (assignment && child?.openAttempt) {
    throw new RpcError(ErrorCode.Refused, "Reassign the unfinished task before starting another attempt");
  }
  const combined = signal === void 0 ? invocation.signal : AbortSignal.any([invocation.signal, signal]);
  combined.throwIfAborted();
  const saved = !child && restart ? rememberedMember(invocation.owner, id, invocation.agent) : void 0;
  if (saved && restart) {
    const activation = await restart({
      provider: "spawn",
      label: saved.label,
      childId: id,
      delivery: "parent",
      request: { parent: invocation.agent, prompt: content },
      ...signal === void 0 ? {} : { signal }
    }, saved.denied);
    return activation.messageId;
  }
  const receipt = await host.rpc.request("subagent/prompt", {
    owner: invocation.owner.ref,
    ticket: invocation.subagentTicket,
    child_id: id,
    prompt,
    mode
  }, combined);
  if (receipt === null || typeof receipt !== "object" || typeof receipt.message_id !== "string") {
    throw new RpcError(ErrorCode.Internal, "invalid subagent prompt receipt");
  }
  if (child) child.stopped = false;
  if (child && assignment) child.openAttempt = assignment;
  if (child) trackTeamMail(child, prompt);
  activeFor(invocation).add(id);
  return receipt.message_id;
}
function assignmentId(prompt) {
  if (!prompt.startsWith("AgentTeams automatic task assignment from the shared task list.")) return void 0;
  const id = [...prompt.matchAll(/^Attempt id: (\S+)$/gm)].at(-1)?.[1];
  if (!id) throw new RpcError(ErrorCode.InvalidParams, "Team task is missing its attempt ID");
  return id;
}
function trackTeamMail(child, prompt) {
  if (prompt.startsWith("AgentTeams inbox receipt: ")) child.mail.add(prompt);
}
function activeFor(invocation) {
  let active = activeMembers.get(invocation);
  if (!active) {
    active = new Set(invocation.teamActiveMembers);
    activeMembers.set(invocation, active);
  }
  return active;
}
function memberSession(parent, id, label2) {
  const { cwd, version: version2 } = parent.session.header;
  const config = Object.freeze({ ...parent.options });
  const data2 = Object.freeze({ mode: "continuable", label: label2, agentProvider: config.provider, agentModel: config.model });
  const events = Object.freeze([Object.freeze({ type: "subagent/start", data: data2 })]);
  const header = Object.freeze({ id, parentSession: parent.id, origin: "subagent", delegationDepth: 1, cwd, version: version2 });
  return Object.freeze({ id, header, events, ownEvents: () => events, requestHeader: () => ({ ...header, config }) });
}
function bundledChildSession(owner, id) {
  return children.get(owner)?.get(id)?.session;
}
function assertChildParent(invocation, id) {
  const session2 = bundledChildSession(invocation.owner, id);
  const parent = invocation.agent;
  if (session2 && (session2.header.parentSession !== parent.id || session2.header.cwd !== parent.session.header.cwd)) {
    throw new RpcError(ErrorCode.NotAvailable, "team member belongs to another captain or workspace");
  }
}
function retireChild(owner, id, forget = true) {
  if (forget) forgetMember(owner, id);
  const child = children.get(owner)?.get(id);
  if (!child) return;
  children.get(owner).delete(id);
  for (const dispose of child.disposers) dispose();
}
function claimChildName(invocation, requested) {
  const taken = childNames.get(invocation) ?? /* @__PURE__ */ new Set();
  childNames.set(invocation, taken);
  let name = requested;
  if (name === void 0) {
    let ordinal = 1;
    while (taken.has(`agent-${ordinal}`)) ordinal++;
    name = `agent-${ordinal}`;
  }
  if (typeof name !== "string" || !/^[a-z][a-z0-9-]{0,31}$/.test(name) || name === "lead") {
    throw new RpcError(ErrorCode.InvalidParams, "child name must be 1-32 lower-case letters, digits or hyphens, start with a letter, and not be `lead`");
  }
  if (taken.has(name)) throw new RpcError(ErrorCode.InvalidParams, `child name ${name} is already in use`);
  taken.add(name);
  return name;
}
function activationRequest(input) {
  const nested = input.request !== void 0;
  const source = nested ? plain2(input.request, ["parent", "prompt", "agentOptions", "maxDepth"], "spawn request") : input;
  if (nested && ["parent", "prompt", "agentOptions", "maxDepth"].some((key) => input[key] !== void 0)) {
    throw new RpcError(ErrorCode.InvalidParams, "give the child task once: inside `request` or beside `provider`");
  }
  const { maxDepth } = source;
  if (maxDepth !== void 0 && (!Number.isSafeInteger(maxDepth) || maxDepth < 0)) {
    throw new RpcError(ErrorCode.InvalidParams, "maxDepth must be a non-negative integer");
  }
  if (maxDepth === 0) throw new RpcError(ErrorCode.Refused, "maxDepth 0 does not allow a child agent");
  return source;
}
async function stopSession(host, ctx, sessionId) {
  const owner = host.ownerOf(ctx);
  const request = Object.freeze({ sessionId, sessionIds: Object.freeze([sessionId]) });
  await Promise.all(ownerListeners(host, ctx, owner, "workspace/session-stop").map(async (callback) => {
    try {
      await callback(request);
    } catch (error) {
      host.log("warn", `workspace/session-stop listener failed: ${error instanceof Error ? error.message : String(error)}`, owner);
    }
  }));
}
function ownerListeners(host, ctx, owner, name) {
  return (rootOf(ctx)?.events?._hooks?.[name] ?? []).filter((hook) => hook.ctx !== void 0 && host.ownerOf(hook.ctx) === owner).map((hook) => hook.callback);
}
async function childResult(host, call, childId) {
  const value = await host.rpc.request("subagent/result", { owner: call.owner.ref, ticket: call.subagentTicket, child_id: childId }, call.signal);
  if (value === null || typeof value !== "object" || typeof value.stop_reason !== "string" || !Array.isArray(value.output)) {
    throw new RpcError(ErrorCode.Internal, "invalid child result receipt");
  }
  return Object.freeze({
    stopReason: value.stop_reason,
    output: Object.freeze(value.output.map((block) => Object.freeze({ type: "text", text: String(block.text) }))),
    ...value.omitted_blocks > 0 ? { diagnostic: `${value.omitted_blocks} non-text output block(s) are not supported` } : {}
  });
}
async function startChild(host, ctx, request, { setups, savedDenied, prepare } = {}) {
  const owner = host.ownerOf(ctx);
  const input = plain2(request, ["provider", "label", "name", "childId", "request", "parent", "prompt", "agentOptions", "maxDepth", "signal", "delivery"], "activation");
  if (input.provider !== "spawn" && input.provider !== "fork") throw new RpcError(ErrorCode.NotAvailable, "only the spawn and fork providers are available");
  const spawn = activationRequest(input);
  const options = spawn.agentOptions === void 0 ? {} : plain2(spawn.agentOptions, setups ? ["model", "provider", "reasoningEffort"] : ["model"], "agentOptions");
  if (options.model !== void 0 && typeof options.model !== "string") throw new RpcError(ErrorCode.InvalidParams, "agentOptions.model must be a string");
  const delivery = input.delivery === void 0 ? "parent" : input.delivery;
  if (delivery !== "caller" && delivery !== "parent") throw new RpcError(ErrorCode.InvalidParams, "delivery must be caller or parent");
  const childId = checkChildId(input.childId === void 0 ? randomUUID() : input.childId);
  const prompt = promptText(spawn.prompt);
  if (input.signal !== void 0 && !(input.signal instanceof AbortSignal)) throw new RpcError(ErrorCode.InvalidParams, "signal must be an AbortSignal");
  const invocation = host.liveInvocation(ctx);
  if (!invocation || invocation.agent === void 0 || spawn.parent !== invocation.agent) {
    throw new RpcError(ErrorCode.NotAvailable, "startActivation requires the exact live calling agent as parent");
  }
  if (invocation.owner !== owner) throw new RpcError(ErrorCode.NotAvailable, "subagents service owner is no longer current");
  if (invocation.delegated || invocation.subagentTicket === void 0) throw new RpcError(ErrorCode.NotAvailable, "child agents are only available to a root tool invocation");
  const signal = input.signal === void 0 ? invocation.signal : AbortSignal.any([invocation.signal, input.signal]);
  signal.throwIfAborted();
  let member;
  if (setups) {
    const parent = invocation.agent;
    if (!owner?.bundledFirstParty || input.provider !== "spawn" || delivery !== "parent" || typeof input.label !== "string" || !MEMBER_LABEL.test(input.label)) {
      throw new RpcError(ErrorCode.NotAvailable, "expected a bundled Agent Teams spawn with parent delivery");
    }
    if (Object.keys(options).some((key) => options[key] !== parent.options?.[key])) {
      throw new RpcError(ErrorCode.NotAvailable, "team members must use the approved parent model route");
    }
    if (children.get(owner)?.has(childId)) throw new RpcError(ErrorCode.InvalidParams, "member already exists");
    member = { mail: /* @__PURE__ */ new Set(), stopped: false, openAttempt: assignmentId(prompt), session: memberSession(parent, childId, input.label), steps: /* @__PURE__ */ new Set(), disposers: /* @__PURE__ */ new Set() };
    trackTeamMail(member, prompt);
  }
  let persona;
  const denied = /* @__PURE__ */ new Set();
  let open = true;
  const sealed = () => {
    if (!open) throw new RpcError(ErrorCode.NotAvailable, "the child creation window has closed");
  };
  const child = Object.freeze({
    id: childId,
    ...member && { session: member.session },
    ctx: Object.freeze({
      ...member && {
        on(name2, callback) {
          sealed();
          if (name2 !== "agent/pre-step") {
            if (["agent/error", "agent/request-finish", "agent/request-error", "session/event"].includes(name2)) return () => void 0;
            throw new RpcError(ErrorCode.NotAvailable, "unsupported child lifecycle event");
          }
          member.steps.add(callback);
          return () => member.steps.delete(callback);
        }
      },
      systemPrompt: Object.freeze({
        getSectionOrder(name2) {
          sealed();
          if (name2 !== "DEPLOYMENT_PERSONA_PREFIX") throw new RpcError(ErrorCode.NotAvailable, "only the deployment persona slot is available");
          return PERSONA_ORDER;
        },
        section(section) {
          sealed();
          const value = plain2(section, ["name", "order", "text"], "system prompt section");
          if (value.name !== PERSONA_PREFIX_SECTION || value.order !== PERSONA_ORDER || typeof value.text !== "string") {
            throw new RpcError(ErrorCode.NotAvailable, "only the child deployment persona section is supported");
          }
          if (persona !== void 0) throw new RpcError(ErrorCode.InvalidParams, "the child persona is already set");
          if (Buffer.byteLength(value.text) > 32 * 1024) throw new RpcError(ErrorCode.InvalidParams, "child persona exceeds 32768 bytes");
          persona = value.text;
          return () => void 0;
        }
      }),
      tools: Object.freeze({
        restrict(filter) {
          sealed();
          const value = plain2(filter, ["deny"], "tool filter");
          if (!Array.isArray(value.deny) || value.deny.some((name2) => typeof name2 !== "string" || name2 === "")) throw new RpcError(ErrorCode.InvalidParams, "deny must be a list of tool names");
          for (const name2 of value.deny) denied.add(name2);
          return () => void 0;
        },
        guard() {
          sealed();
          throw new RpcError(ErrorCode.NotAvailable, "child tools.guard is not supported; use child.ctx.tools.restrict({ deny }) or root ctx.tools.guard");
        }
      })
    })
  });
  const name = claimChildName(invocation, input.name);
  const listeners = ownerListeners(host, ctx, owner, "agent/created");
  const call = invocation;
  const rpc = (method, params, abort) => host.rpc.request(method, { owner: call.owner.ref, ticket: call.subagentTicket, child_id: childId, ...params }, abort);
  let started;
  try {
    if (member && setups) {
      const records = children.get(call.owner) ?? /* @__PURE__ */ new Map();
      children.set(call.owner, records);
      records.set(childId, member);
      const childCtx = Object.create(child.ctx, { agent: { value: child, enumerable: true } });
      for (const setup of setups) member.disposers.add(setup(childCtx));
      if (!persona || !denied.size || !member.steps.size) {
        throw new RpcError(ErrorCode.NotAvailable, "Agent Teams did not install the required member policy");
      }
      for (const tool of savedDenied ?? []) denied.add(tool);
      denied.add("agent");
    }
    await prepare?.(child);
    await Promise.all(listeners.map(async (callback) => callback({ agent: child })));
    open = false;
    signal.throwIfAborted();
    const memberName = member ? input.label.replace(/^agent-teams:[^:]+:/, "").trim() : "";
    started = await rpc("subagent/start", {
      prompt,
      ...memberName && Buffer.byteLength(memberName) <= 256 && !new RegExp("\\p{Cc}", "u").test(memberName) && { member_name: memberName },
      ...member || options.model === void 0 ? {} : { model: options.model },
      ...persona === void 0 ? {} : { persona },
      denied_tools: [...denied],
      delivery
    }, signal);
    if (started === null || typeof started !== "object" || started.child_id !== childId || typeof started.message_id !== "string") {
      throw new RpcError(ErrorCode.Internal, "invalid child activation receipt");
    }
  } catch (error) {
    childNames.get(call)?.delete(name);
    if (member) retireChild(call.owner, childId, false);
    throw error;
  } finally {
    open = false;
  }
  if (member) {
    rememberMember(call.owner, childId, member.session, input.label, denied);
    activeFor(call).add(childId);
  }
  let result;
  let disposed;
  return Object.freeze({
    childId,
    name,
    messageId: started.message_id,
    get result() {
      result ??= childResult(host, call, childId);
      return result;
    },
    dispose() {
      disposed ??= rpc("subagent/dispose", {}, call.signal).then(() => {
        if (member) retireChild(call.owner, childId);
        return stopSession(host, ctx, childId);
      });
      return disposed;
    }
  });
}
function defineSubagents(host) {
  class SubagentsShim extends Service {
    constructor(ctx) {
      super(ctx, "subagents");
    }
    getProvider(name) {
      if (name === "spawn") return SPAWN_PROVIDER;
      if (name === "fork") return FORK_PROVIDER;
      return void 0;
    }
    listProviders() {
      return Object.freeze(["spawn", "fork"]);
    }
    startActivation(request) {
      return startChild(host, this.ctx, request);
    }
  }
  Object.freeze(SubagentsShim.prototype);
  return SubagentsShim;
}
async function createAgent(host, ctx, options) {
  const input = plain2(options, ["sessionId", "meta", "agentOptions", "setup", "signal"], "agent creation");
  const meta = input.meta === void 0 ? {} : plain2(input.meta, ["cwd", "parentSession", "origin", "delegationDepth"], "agent metadata");
  const agentOptions = input.agentOptions === void 0 ? void 0 : plain2(input.agentOptions, ["model"], "agentOptions");
  if (input.setup !== void 0 && typeof input.setup !== "function") throw new RpcError(ErrorCode.InvalidParams, "setup must be a function");
  if (input.signal !== void 0 && !(input.signal instanceof AbortSignal)) throw new RpcError(ErrorCode.InvalidParams, "signal must be an AbortSignal");
  const id = checkChildId(input.sessionId === void 0 ? randomUUID() : input.sessionId);
  const invocation = host.liveInvocation(ctx);
  const parent = invocation?.agent;
  if (!invocation || parent === void 0 || invocation.delegated || invocation.subagentTicket === void 0) {
    throw new RpcError(ErrorCode.NotAvailable, "agents.create is only available to a root tool invocation");
  }
  if (invocation.owner.bundledFirstParty) throw new RpcError(ErrorCode.NotAvailable, "bundled plugins start children through subagents.startActivation");
  const cwd = parent.session.header.cwd;
  for (const [key, expected] of Object.entries({ cwd, parentSession: parent.id, origin: "subagent", delegationDepth: 1 })) {
    if (meta[key] !== void 0 && meta[key] !== expected) {
      throw new RpcError(ErrorCode.NotAvailable, `agents.create starts a child of the calling agent in its workspace; ${key} must be omitted or ${JSON.stringify(expected)}`);
    }
  }
  ;
  input.signal?.throwIfAborted();
  const setup = input.setup;
  let activation;
  let deliveries = Promise.resolve();
  let pending = 0;
  let closed = false;
  const send = (message, mode) => {
    if (closed) throw new RpcError(ErrorCode.NotAvailable, "the agent is disposed");
    const content = message !== null && typeof message === "object" && !Array.isArray(message) ? message.content : message;
    promptText(content);
    pending++;
    deliveries = deliveries.then(async () => {
      if (activation) {
        await deliverSubagentPrompt(host, ctx, parent, id, content, mode);
        return;
      }
      activation = await startChild(host, ctx, {
        provider: "spawn",
        childId: id,
        delivery: "caller",
        ...input.signal === void 0 ? {} : { signal: input.signal },
        request: { parent, prompt: content, ...agentOptions && { agentOptions } }
      }, setup ? { prepare: (child) => setup(child.ctx, child) } : {});
    });
    deliveries.catch((error) => host.log("warn", `agent ${id} did not receive a message: ${error instanceof Error ? error.message : String(error)}`, invocation.owner));
  };
  const settled = async () => {
    for (let seen = -1; seen !== pending; ) {
      seen = pending;
      await deliveries;
      if (activation) await childResult(host, invocation, id);
    }
  };
  const header = Object.freeze({ id, cwd, parentSession: parent.id, origin: "subagent", delegationDepth: 1 });
  const agent = Object.freeze({
    id,
    session: Object.freeze({ id, header }),
    options: Object.freeze({ ...agentOptions }),
    followup: (message) => send(message, "followup"),
    steer: (message) => send(message, "steer"),
    whenIdle: settled
  });
  let disposal;
  return Object.freeze({
    agent,
    dispose() {
      closed = true;
      disposal ??= deliveries.catch(() => void 0).then(() => activation?.dispose());
      return disposal;
    }
  });
}
function defineAgents(host) {
  class AgentsShim extends Service {
    constructor(ctx) {
      super(ctx, "agents");
    }
    list() {
      const invocation = host.liveInvocation(this.ctx);
      return invocation?.agent ? [invocation.agent] : [];
    }
    get(id) {
      const invocation = host.liveInvocation(this.ctx);
      if (typeof id !== "string") return void 0;
      if (!invocation?.agent) {
        const request = teamStateRequest(host.ownerOf(this.ctx));
        if (!request?.active.has(id)) return void 0;
        const member = bundledChildSession(request.owner, id);
        if (member?.header.parentSession === request.captain && member.header.cwd === teamStorageWorkspace(request.owner, request.workspace)) {
          return Object.freeze({ id, status: "running" });
        }
        return void 0;
      }
      const agent = invocation.agent;
      if (agent.id === id) return invocation.agent;
      if (!invocation.delegated && invocation.owner.bundledFirstParty && activeFor(invocation).has(id)) {
        const session2 = bundledChildSession(invocation.owner, id);
        if (session2?.header.parentSession === agent.id && session2?.header.cwd === agent.session.header.cwd) {
          return Object.freeze({ id, session: session2, status: "running" });
        }
      }
      return void 0;
    }
    async create(options = {}) {
      return createAgent(host, this.ctx, options);
    }
  }
  Object.freeze(AgentsShim.prototype);
  return AgentsShim;
}
var MEMBER_LABEL, SPAWN_PROVIDER, FORK_PROVIDER, PERSONA_ORDER, children, activeMembers, childNames, DSH_AGENT_ADAPTERS;
var init_agents = __esm({
  "src/dsh/agents.ts"() {
    "use strict";
    init_webserver();
    init_lib2();
    init_protocol();
    init_rpc();
    init_dsh_message_compat();
    init_cordis_api();
    MEMBER_LABEL = /^agent-teams:[^:]+:.+$/;
    SPAWN_PROVIDER = Object.freeze({
      name: "spawn",
      inheritsParentContext: false,
      continuable: true,
      capabilities: Object.freeze({ persona: true, toolFilter: true, agentOptions: true, agentPreset: false, depthLimit: true })
    });
    FORK_PROVIDER = Object.freeze({
      name: "fork",
      inheritsParentContext: true,
      continuable: true,
      capabilities: Object.freeze({ persona: true, toolFilter: true, agentOptions: true, agentPreset: false, depthLimit: true })
    });
    PERSONA_ORDER = 0;
    children = /* @__PURE__ */ new WeakMap();
    activeMembers = /* @__PURE__ */ new WeakMap();
    childNames = /* @__PURE__ */ new WeakMap();
    DSH_AGENT_ADAPTERS = Object.freeze([
      { service: "subagents", define: defineSubagents },
      { service: "agents", define: defineAgents }
    ]);
  }
});

// src/dsh/remote.ts
function label(value) {
  if (value === void 0) return void 0;
  if (typeof value !== "string") throw new RpcError(ErrorCode.InvalidParams, "remote.pair label must be a string");
  return value;
}
function grant(value) {
  if (typeof value !== "string" || value.length === 0 || value.length > 128) throw new RpcError(ErrorCode.InvalidParams, "remote.revoke needs the grant id remote.pair returned");
  return value;
}
var remoteAdapter;
var init_remote = __esm({
  "src/dsh/remote.ts"() {
    "use strict";
    init_lib2();
    init_protocol();
    init_rpc();
    remoteAdapter = {
      service: "remote",
      define(host) {
        class RemoteService extends Service {
          constructor(ctx) {
            super(ctx, "remote");
          }
          status() {
            return host.broker(this.ctx, "remote", "status", {});
          }
          pair(options) {
            const value = label(options?.label);
            return host.broker(this.ctx, "remote", "pair", value === void 0 ? {} : { label: value });
          }
          clients() {
            return host.broker(this.ctx, "remote", "clients", {});
          }
          revoke(id) {
            return host.broker(this.ctx, "remote", "revoke", { grant: grant(id) });
          }
        }
        Object.freeze(RemoteService.prototype);
        return RemoteService;
      }
    };
  }
});

// src/dsh/workspace.ts
function invalid(message) {
  throw new RpcError(ErrorCode.InvalidParams, message);
}
function path(value) {
  if (typeof value !== "string" || value.length === 0 || value.length > MAX_PATH || value.trim() !== value || /[\x00-\x1f\x7f]/.test(value)) {
    invalid(`a path is 1 to ${MAX_PATH} characters on one line with no surrounding spaces`);
  }
  return value;
}
function bounded(value, what, min, max) {
  if (value === void 0) return void 0;
  if (typeof value !== "number" || !Number.isInteger(value) || value < min || value > max) invalid(`${what} is an integer between ${min} and ${max}`);
  return value;
}
function argv(value) {
  if (!Array.isArray(value) || value.length === 0 || value.length > MAX_ARGV || value.some((arg) => typeof arg !== "string" || arg.length > MAX_ARG || /[\x00-\x1f\x7f]/.test(arg))) {
    invalid(`argv is 1 to ${MAX_ARGV} strings of at most ${MAX_ARG} characters`);
  }
  return [...value];
}
function compact(input) {
  return Object.fromEntries(Object.entries(input).filter(([, value]) => value !== void 0));
}
var MAX_PATH, MAX_WRITE, MAX_ARGV, MAX_ARG, workspaceAdapter;
var init_workspace = __esm({
  "src/dsh/workspace.ts"() {
    "use strict";
    init_lib2();
    init_protocol();
    init_rpc();
    MAX_PATH = 512;
    MAX_WRITE = 1024 * 1024;
    MAX_ARGV = 9;
    MAX_ARG = 1024;
    workspaceAdapter = {
      service: "workspace",
      define(host) {
        class WorkspaceService extends Service {
          constructor(ctx) {
            super(ctx, "workspace");
          }
          read(file, options) {
            return host.broker(this.ctx, "workspace", "read", compact({
              path: path(file),
              start_line: bounded(options?.startLine, "startLine", 1, Number.MAX_SAFE_INTEGER),
              max_lines: bounded(options?.maxLines, "maxLines", 1, 1e4)
            }));
          }
          list(dir) {
            return host.broker(this.ctx, "workspace", "list", compact({ path: dir === void 0 ? void 0 : path(dir) }));
          }
          write(file, content, options) {
            if (typeof content !== "string" || Buffer.byteLength(content) > MAX_WRITE) invalid(`content is a string of at most ${MAX_WRITE} bytes`);
            const hash2 = options?.expectedHash;
            if (hash2 !== void 0 && (typeof hash2 !== "string" || hash2.length === 0 || hash2.length > 128)) invalid("expectedHash is 1 to 128 characters");
            return host.broker(this.ctx, "workspace", "write", compact({ path: path(file), content, expected_hash: hash2 }));
          }
          exec(command, options) {
            return host.broker(this.ctx, "workspace", "exec", compact({
              argv: argv(command),
              cwd: options?.cwd === void 0 ? void 0 : path(options.cwd)
            }));
          }
        }
        Object.freeze(WorkspaceService.prototype);
        return WorkspaceService;
      }
    };
  }
});

// src/dsh/llm.ts
function catalogOf(value) {
  const catalog = value;
  if (catalog === null || typeof catalog !== "object" || !Array.isArray(catalog.providers) || !Array.isArray(catalog.models) || catalog.models.some((model) => model === null || typeof model !== "object" || typeof model.id !== "string" || typeof model.provider !== "string")) {
    throw new RpcError(ErrorCode.Internal, "invalid llm broker catalog");
  }
  return catalog;
}
function completionOf(value) {
  const completion = value;
  if (completion === null || typeof completion !== "object" || typeof completion.text !== "string" || typeof completion.finish !== "string" || completion.finish.length === 0 || completion.usage === null || typeof completion.usage !== "object" || typeof completion.usage.coverage !== "string") {
    throw new RpcError(ErrorCode.Internal, "invalid llm broker completion");
  }
  return completion;
}
function textOf(content) {
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) throw invalid2("the llm broker takes text message content");
  return content.map((block) => {
    if (block === null || typeof block !== "object" || block.type !== "text" || typeof block.text !== "string") {
      throw invalid2("the llm broker takes text blocks only; images, files and tool calls are not brokered");
    }
    return block.text;
  }).join("");
}
function promptOf(messages) {
  if (!Array.isArray(messages) || messages.length === 0) throw invalid2("the llm broker needs at least one message");
  const turns = messages.map((message) => {
    if (message === null || typeof message !== "object" || typeof message.role !== "string") throw invalid2("each message has a role and content");
    if (message.role === "tool") throw invalid2("tool results are not brokered");
    return { role: message.role, text: textOf(message.content) };
  });
  const only = turns.length === 1 ? turns[0] : void 0;
  if (only !== void 0 && only.role === "user") return only.text;
  return turns.map((turn) => `${turn.role}: ${turn.text}`).join("\n\n");
}
function modelInfo(model) {
  return {
    provider: model.provider,
    id: model.id,
    name: model.name,
    inputModalities: ["text"],
    ...typeof model.context_window === "number" ? { context: { contextWindow: model.context_window } } : {},
    defaultMaxTokens: model.default_max_output_tokens
  };
}
function usageChunk(usage) {
  if (usage.coverage !== "reported" || typeof usage.input_tokens !== "number" || typeof usage.output_tokens !== "number") return void 0;
  return {
    type: "usage",
    usage: {
      inputTokens: usage.input_tokens,
      outputTokens: usage.output_tokens,
      totalTokens: usage.input_tokens + usage.output_tokens,
      ...typeof usage.cache_read_tokens === "number" ? { cacheReadTokens: usage.cache_read_tokens } : {},
      ...typeof usage.cache_write_tokens === "number" ? { cacheWriteTokens: usage.cache_write_tokens } : {},
      ...typeof usage.reasoning_tokens === "number" ? { reasoningTokens: usage.reasoning_tokens } : {}
    }
  };
}
var SESSION_PROVIDER, invalid2, notBrokered, llmAdapter;
var init_llm = __esm({
  "src/dsh/llm.ts"() {
    "use strict";
    init_lib2();
    init_protocol();
    init_rpc();
    SESSION_PROVIDER = "session";
    invalid2 = (message) => new RpcError(ErrorCode.InvalidParams, message);
    notBrokered = (method) => {
      throw new RpcError(ErrorCode.NotAvailable, `llm.${method} is not available: Codewhale brokers model calls on the session's approved route and registers no plugin adapters, providers or keys`);
    };
    llmAdapter = {
      service: "llm",
      define(host) {
        function captainModel(ctx) {
          const invocation = host.liveInvocation(ctx);
          return invocation?.owner.bundledFirstParty && !invocation.delegated ? invocation.model : void 0;
        }
        class LlmService extends Service {
          constructor(ctx) {
            super(ctx, "llm");
          }
          async catalog() {
            return catalogOf(await host.broker(this.ctx, "llm", "catalog", {}));
          }
          async complete(input) {
            if (input === null || typeof input !== "object" || typeof input.prompt !== "string") throw invalid2("llm.complete takes { prompt }");
            if (input.system !== void 0 && typeof input.system !== "string") throw invalid2("system must be a string");
            if (input.provider !== void 0 && typeof input.provider !== "string") throw invalid2("provider must be a string");
            if (input.model !== void 0 && typeof input.model !== "string") throw invalid2("model must be a string");
            if (input.maxTokens !== void 0 && (typeof input.maxTokens !== "number" || !Number.isInteger(input.maxTokens) || input.maxTokens <= 0 || input.maxTokens > 4294967295)) {
              throw invalid2("maxTokens must be a positive integer");
            }
            if (input.timeoutMs !== void 0 && (typeof input.timeoutMs !== "number" || !Number.isSafeInteger(input.timeoutMs) || input.timeoutMs <= 0)) {
              throw invalid2("timeoutMs must be a positive integer");
            }
            return completionOf(await host.broker(this.ctx, "llm", "complete", {
              prompt: input.prompt,
              ...input.system !== void 0 ? { system: input.system } : {},
              ...input.provider !== void 0 ? { provider: input.provider } : {},
              ...input.model !== void 0 ? { model: input.model } : {},
              ...input.maxTokens !== void 0 ? { max_output_tokens: input.maxTokens } : {},
              ...input.timeoutMs !== void 0 ? { timeout_ms: input.timeoutMs } : {}
            }));
          }
          async listModels(provider) {
            const model = captainModel(this.ctx);
            if (model) return provider === SESSION_PROVIDER ? [{ provider, id: model, name: model }] : [];
            const catalog = await this.catalog();
            return catalog.models.filter((model2) => model2.provider === provider).map(modelInfo);
          }
          async resolveModelInfo(provider, model) {
            const found = (await this.catalog()).models.find((candidate) => candidate.provider === provider && candidate.id === model);
            if (found === void 0) throw new RpcError(ErrorCode.NotAvailable, "the llm broker serves only the models in its catalog");
            return modelInfo(found);
          }
          async *stream(options) {
            if (options === null || typeof options !== "object") throw invalid2("llm.stream takes generate options");
            if (options.tools !== void 0 && (!Array.isArray(options.tools) || options.tools.length > 0) || options.toolHistory !== void 0) throw invalid2("the llm broker runs text completions without tools");
            const prompt = promptOf(options.messages);
            if (options.system !== void 0 && typeof options.system !== "string") throw invalid2("system must be a string");
            if (options.provider !== void 0 && typeof options.provider !== "string") throw invalid2("provider must be a string");
            if (options.model !== void 0 && typeof options.model !== "string") throw invalid2("model must be a string");
            if (options.maxTokens !== void 0 && (typeof options.maxTokens !== "number" || !Number.isInteger(options.maxTokens) || options.maxTokens <= 0 || options.maxTokens > 4294967295)) {
              throw invalid2("maxTokens must be a positive integer");
            }
            const isAborted = () => options.signal?.aborted === true;
            const aborted = () => ({ type: "finish", reason: { kind: "aborted", failure: { message: "the model call was aborted", code: "ABORTED" } } });
            if (isAborted()) {
              yield aborted();
              return;
            }
            let completion;
            try {
              completion = await this.complete({
                prompt,
                ...options.system !== void 0 ? { system: options.system } : {},
                ...options.provider !== void 0 ? { provider: options.provider } : {},
                ...options.model !== void 0 ? { model: options.model } : {},
                ...options.maxTokens !== void 0 ? { maxTokens: options.maxTokens } : {}
              });
            } catch (error) {
              if (isAborted()) {
                yield aborted();
                return;
              }
              const message = error instanceof Error ? error.message : "the model call did not complete";
              yield { type: "finish", reason: { kind: "error", failure: { message, code: "BROKER_REFUSED" } } };
              return;
            }
            if (isAborted()) {
              yield aborted();
              return;
            }
            yield { type: "block-start", index: 0, blockType: "text" };
            yield { type: "text-delta", index: 0, text: completion.text };
            yield { type: "block-end", index: 0, block: { type: "text", text: completion.text } };
            const usage = usageChunk(completion.usage);
            if (usage !== void 0) yield usage;
            yield { type: "finish", reason: { kind: "stop" } };
          }
          listProviders() {
            if (!captainModel(this.ctx)) return notBrokered("listProviders");
            return [{ id: SESSION_PROVIDER, name: "Session" }];
          }
          registerAdapter() {
            return notBrokered("registerAdapter");
          }
          registerConfigurableProviders() {
            return notBrokered("registerConfigurableProviders");
          }
          listConfigurableProviders() {
            return notBrokered("listConfigurableProviders");
          }
          registerModelDiscovery() {
            return notBrokered("registerModelDiscovery");
          }
          discoverModels() {
            return notBrokered("discoverModels");
          }
          prepareCall() {
            return notBrokered("prepareCall");
          }
          resolveCallConfig(input, signal) {
            const model = captainModel(this.ctx);
            if (!model) return notBrokered("resolveCallConfig");
            signal?.throwIfAborted();
            if (!input || typeof input !== "object" || !("provider" in input) || input.provider !== SESSION_PROVIDER || !("model" in input) || input.model !== model || Object.keys(input).some((key) => key !== "provider" && key !== "model")) {
              throw invalid2("Agent Teams members must use the approved session provider and model without overrides");
            }
            return { provider: SESSION_PROVIDER, model };
          }
        }
        Object.freeze(LlmService.prototype);
        return LlmService;
      }
    };
  }
});

// src/dsh/network.ts
function credentialRef(ref2) {
  if (typeof ref2 !== "string" || ref2.length === 0) throw new RpcError(ErrorCode.InvalidParams, "a credential ref is a non-empty string");
  return ref2;
}
function credentialSite(site) {
  let url;
  try {
    url = new URL(String(site));
  } catch {
    throw new RpcError(ErrorCode.InvalidParams, "a credential is stored for one https site, such as https://api.example.com");
  }
  if (typeof site !== "string" || url.protocol !== "https:" || url.username !== "" || url.password !== "" || url.pathname !== "/" || url.search !== "" || url.hash !== "") {
    throw new RpcError(ErrorCode.InvalidParams, "a credential is stored for one https site, such as https://api.example.com");
  }
  return url.origin;
}
function brokered(value) {
  const response = value;
  if (response === null || typeof response !== "object" || typeof response.status !== "number" || typeof response.url !== "string" || typeof response.body_base64 !== "string" || !Array.isArray(response.headers)) {
    throw new RpcError(ErrorCode.Internal, "invalid network broker response");
  }
  return response;
}
async function requestBody(body) {
  if (body === void 0 || body === null) return void 0;
  if (typeof body === "string") return Buffer.from(body, "utf8").toString("base64");
  if (body instanceof ArrayBuffer) return Buffer.from(body).toString("base64");
  if (ArrayBuffer.isView(body)) return Buffer.from(body.buffer, body.byteOffset, body.byteLength).toString("base64");
  if (body instanceof URLSearchParams) return Buffer.from(body.toString(), "utf8").toString("base64");
  if (body instanceof Blob) return Buffer.from(await body.arrayBuffer()).toString("base64");
  throw new RpcError(ErrorCode.InvalidParams, "the network broker sends string, binary, URLSearchParams or Blob bodies");
}
async function brokeredFetch(host, ctx, input, init = {}) {
  const request = input instanceof Request ? input : void 0;
  const url = request?.url ?? String(input);
  const headers = new Headers(request?.headers);
  new Headers(init.headers).forEach((value, name) => headers.set(name, value));
  const body = init.body !== void 0 ? init.body : request !== void 0 && request.body !== null ? await request.arrayBuffer() : void 0;
  const result = brokered(await host.broker(ctx, "network", "fetch", {
    url,
    method: init.method ?? request?.method ?? "GET",
    headers: [...headers.entries()],
    body_base64: await requestBody(body)
  }));
  const bytes = Buffer.from(result.body_base64, "base64");
  const nullBody = [101, 204, 205, 304].includes(result.status);
  const response = new Response(nullBody ? null : bytes, { status: result.status, headers: result.headers });
  Object.defineProperty(response, "url", { value: result.url });
  Object.defineProperty(response, "redirected", { value: result.redirected === true });
  return response;
}
var CREDENTIAL_HANDLE_PREFIX, credentialsAdapter;
var init_network = __esm({
  "src/dsh/network.ts"() {
    "use strict";
    init_lib2();
    init_protocol();
    init_rpc();
    CREDENTIAL_HANDLE_PREFIX = "codewhale-credential:";
    credentialsAdapter = {
      service: "credentials",
      define(host) {
        class CredentialsService extends Service {
          constructor(ctx) {
            super(ctx, "credentials");
          }
          async resolve(ref2) {
            const result = await host.broker(this.ctx, "network", "credentials.resolve", { ref: credentialRef(ref2) });
            const value = result?.value;
            if (value === null || value === void 0) return void 0;
            if (typeof value !== "string" || !value.startsWith(CREDENTIAL_HANDLE_PREFIX)) throw new RpcError(ErrorCode.Internal, "invalid credential handle");
            return { value };
          }
          async describe(ref2) {
            const result = await host.broker(this.ctx, "network", "credentials.describe", { ref: credentialRef(ref2) });
            if (result === null || typeof result !== "object" || typeof result.set !== "boolean") throw new RpcError(ErrorCode.Internal, "invalid credential description");
            return typeof result.site === "string" ? { ref: credentialRef(ref2), set: result.set, site: result.site } : { ref: credentialRef(ref2), set: result.set };
          }
          async set(ref2, value, site) {
            if (typeof value !== "string" || value.length === 0) throw new RpcError(ErrorCode.InvalidParams, "a credential value is a non-empty string");
            await host.broker(this.ctx, "network", "credentials.set", { ref: credentialRef(ref2), value, site: credentialSite(site) });
          }
          fetch(input, init) {
            return brokeredFetch(host, this.ctx, input, init);
          }
        }
        Object.freeze(CredentialsService.prototype);
        return CredentialsService;
      }
    };
  }
});

// src/dsh/settings.ts
function plain3(value, what) {
  if (typeof value !== "object" || value === null || Array.isArray(value)) throw new RpcError(ErrorCode.InvalidParams, `${what} is a plain object`);
  return value;
}
function revision(value) {
  if (value === void 0) return void 0;
  if (typeof value !== "string" || value.length === 0) throw new RpcError(ErrorCode.InvalidParams, "an expected revision is the revision string describe returned");
  return value;
}
function descriptor(value) {
  const row = value;
  if (row === null || typeof row !== "object" || typeof row.ns !== "string" || typeof row.revision !== "string" || typeof row.writable !== "boolean" || !Array.isArray(row.roots) || typeof row.value !== "object" || row.value === null || row.applies !== "reload") {
    throw new RpcError(ErrorCode.Internal, "invalid settings broker response");
  }
  return { ns: row.ns, writable: row.writable, roots: row.roots.map(String), value: row.value, revision: row.revision, applied: typeof row.applied === "boolean" ? row.applied : null, applies: "reload" };
}
function hostLocalePreference() {
  const fromIntl = (() => {
    try {
      return Intl.DateTimeFormat().resolvedOptions().locale;
    } catch {
      return void 0;
    }
  })();
  const raw = fromIntl || process.env.LC_ALL || process.env.LC_MESSAGES || process.env.LANG || "en";
  const cleaned = String(raw).split(".")[0].replaceAll("_", "-").trim();
  return cleaned.length > 0 ? cleaned : "en";
}
function localeDescriptor() {
  return Object.freeze({
    ns: "locale",
    writable: false,
    roots: Object.freeze([]),
    value: Object.freeze({ preference: hostLocalePreference() }),
    revision: "host-locale",
    applied: true,
    applies: "reload"
  });
}
var SettingsConflictError, settingsAdapter;
var init_settings = __esm({
  "src/dsh/settings.ts"() {
    "use strict";
    init_lib2();
    init_protocol();
    init_rpc();
    SettingsConflictError = class extends Error {
      constructor(ns, expected, actual) {
        super(`settings namespace "${ns}" changed since it was read`);
        this.ns = ns;
        this.expected = expected;
        this.actual = actual;
        this.name = "SettingsConflictError";
      }
      ns;
      expected;
      actual;
      code = "SETTINGS_CONFLICT";
    };
    settingsAdapter = {
      service: "settings",
      define(host) {
        class SettingsService extends Service {
          constructor(ctx) {
            super(ctx, "settings");
          }
          get locale() {
            return Object.freeze({ preference: hostLocalePreference() });
          }
          describe() {
            try {
              host.brokerTicket(this.ctx, "settings");
            } catch {
              const forms = [localeDescriptor()];
              Object.defineProperty(forms, "then", {
                value(onFulfilled, onRejected) {
                  return Promise.resolve([localeDescriptor()]).then(onFulfilled, onRejected);
                }
              });
              return forms;
            }
            return host.broker(this.ctx, "settings", "describe", {}).then((row) => {
              const desc = descriptor(row);
              return desc.ns === "locale" ? [desc] : [desc, localeDescriptor()];
            });
          }
          async update(ns, patch, expectedRevision) {
            return this.write(ns, "update", { patch: plain3(patch, "a settings patch") }, expectedRevision);
          }
          async replace(ns, section, expectedRevision) {
            return this.write(ns, "replace", { value: plain3(section, "a settings section") }, expectedRevision);
          }
          async mutate(ns, ops, expectedRevision) {
            if (!Array.isArray(ops)) throw new RpcError(ErrorCode.InvalidParams, "settings edits are an array of path operations");
            return this.write(ns, "mutate", { ops }, expectedRevision);
          }
          async write(ns, method, input, expectedRevision) {
            if (typeof ns !== "string" || ns.length === 0) throw new RpcError(ErrorCode.InvalidParams, "a settings namespace is a non-empty string");
            const owner = host.ownerOf(this.ctx);
            if (owner === void 0 || ns !== owner.pluginName) throw new RpcError(ErrorCode.Refused, "a plugin may edit only its own settings namespace");
            const expected = revision(expectedRevision);
            const result = await host.broker(this.ctx, "settings", method, expected === void 0 ? input : { ...input, expected_revision: expected });
            if (result === null || typeof result !== "object" || typeof result.written !== "boolean" || typeof result.revision !== "string") throw new RpcError(ErrorCode.Internal, "invalid settings broker response");
            if (result.conflict === true) throw new SettingsConflictError(ns, expected, result.revision);
            return { written: result.written, revision: result.revision, applies: "reload" };
          }
        }
        Object.freeze(SettingsService.prototype);
        return SettingsService;
      }
    };
  }
});

// src/dsh/catalog.ts
function invalid3(what) {
  return new RpcError(ErrorCode.Internal, `invalid catalog broker ${what}`);
}
function record2(value, what) {
  if (value === null || typeof value !== "object" || Array.isArray(value)) throw invalid3(what);
  return value;
}
function text2(value, what) {
  if (typeof value !== "string" || value.length === 0) throw invalid3(what);
  return value;
}
function named(value, what) {
  if (typeof value !== "string" || value.length === 0) throw new RpcError(ErrorCode.InvalidParams, `${what} is a non-empty string`);
  return value;
}
async function accountBalance(host, ctx) {
  const answer = record2(await host.broker(ctx, "catalog", "balance", {}), "balance");
  const status = answer.status;
  if (status === "unknown" || status === "absent") return { status };
  const toppedUp = answer.topped_up;
  const granted = answer.granted;
  if (status !== "known" || typeof toppedUp !== "string" || typeof granted !== "string") throw invalid3("balance");
  return { status, currency: text2(answer.currency, "balance"), total: text2(answer.total, "balance"), topped_up: toppedUp, granted };
}
async function planInstall(host, ctx, spec, registry) {
  const exact = typeof spec === "string" ? spec.lastIndexOf("@") : -1;
  if (typeof spec !== "string" || exact <= 0 || exact === spec.length - 1) throw new RpcError(ErrorCode.InvalidParams, EXACT_VERSION_ONLY);
  const request = { package: spec.slice(0, exact), version: spec.slice(exact + 1) };
  const input = registry === void 0 || registry === null ? request : { ...request, registry: named(registry, "a registry URL") };
  const plan = record2(await host.broker(ctx, "catalog", "install.plan", input), "install plan");
  const status = plan.status;
  const planned = plan.spec;
  if (status !== "review_required" && status !== "already_present" || planned !== void 0 && typeof planned !== "string") throw invalid3("install plan");
  return {
    status,
    package: text2(plan.package, "install plan"),
    version: text2(plan.version, "install plan"),
    plugin: text2(plan.plugin, "install plan"),
    ...planned === void 0 ? {} : { spec: planned },
    command: text2(plan.command, "install plan"),
    message: text2(plan.message, "install plan")
  };
}
function notChanged(stage, target, code, diagnostic) {
  return { changed: false, application: "failed", stage, target: typeof target === "string" ? target : "", error: { code, diagnostic, message: diagnostic } };
}
function declined(error) {
  if (!(error instanceof Error)) return void 0;
  if (error instanceof RpcError && error.code === ErrorCode.InvalidParams && error.data === void 0) return error.message;
  const refusal = error.data?.dsh_refusal;
  return refusal === "refused" || refusal === "invalid_input" ? error.message : void 0;
}
var EXACT_VERSION_ONLY, REMOVE_IN_CODEWHALE, WITHHELD_ACCOUNT_METHODS, pluginManagerAdapter, deepseekAccountAdapter;
var init_catalog = __esm({
  "src/dsh/catalog.ts"() {
    "use strict";
    init_lib2();
    init_protocol();
    init_rpc();
    EXACT_VERSION_ONLY = "Codewhale plans a plugin install only for one exact npm version, written name@1.2.3";
    REMOVE_IN_CODEWHALE = "Codewhale removes a plugin only from its own plugin manager, after you disable it: /plugin uninstall";
    WITHHELD_ACCOUNT_METHODS = [
      "getState",
      "getProfile",
      "getUnnotifiedBonuses",
      "ackBonusNotified",
      "startSignIn",
      "cancelSignIn",
      "signOut",
      "watch",
      "resolveToken",
      "rejectToken",
      "getPlatformSession",
      "getDeviceIdentity",
      "getNotifications",
      "getNotificationContent",
      "reportNotificationEvent",
      "resolveRequestCredential",
      "registerRunningTaskReport",
      "hasRunningAccountTasks"
    ];
    pluginManagerAdapter = {
      service: "pluginManager",
      define(host) {
        class PluginManagerService extends Service {
          constructor(ctx) {
            super(ctx, "pluginManager");
          }
          async installBundle(spec, options) {
            try {
              const plan = await planInstall(host, this.ctx, spec, options?.registry);
              return notChanged("install", spec, plan.status === "already_present" ? "already-installed" : "management-required", plan.message);
            } catch (error) {
              const diagnostic = declined(error);
              if (diagnostic === void 0) throw error;
              return notChanged("install", spec, "invalid-spec", diagnostic);
            }
          }
          async removeBundle(target) {
            return notChanged("remove", target, "management-required", REMOVE_IN_CODEWHALE);
          }
          async cancelInstall() {
            return { status: "not-running" };
          }
        }
        Object.freeze(PluginManagerService.prototype);
        return PluginManagerService;
      }
    };
    deepseekAccountAdapter = {
      service: "deepseekAccount",
      define(host) {
        class DeepSeekAccountService extends Service {
          constructor(ctx) {
            super(ctx, "deepseekAccount");
          }
          async getBalance() {
            const answer = await accountBalance(host, this.ctx);
            if (answer.status === "absent") return null;
            if (answer.status === "unknown") return { status: "failed" };
            const { currency, total, topped_up: toppedUp, granted } = answer;
            const wallet = (balance) => balance.length > 0 ? [{ currency, balance }] : [];
            return { status: "ready", value: wallet(toppedUp.length > 0 ? toppedUp : total), bonusWallets: wallet(granted) };
          }
        }
        for (const method of WITHHELD_ACCOUNT_METHODS) {
          Object.defineProperty(DeepSeekAccountService.prototype, method, {
            value() {
              throw new RpcError(ErrorCode.NotAvailable, `deepseekAccount.${method} is not provided: Codewhale answers a read-only balance and never gives a plugin an account credential or a sign-in`);
            }
          });
        }
        Object.freeze(DeepSeekAccountService.prototype);
        return DeepSeekAccountService;
      }
    };
  }
});

// src/dsh/terminal.ts
function invalid4(message) {
  throw new RpcError(ErrorCode.InvalidParams, message);
}
function session(value) {
  if (typeof value !== "string" || !SESSION.test(value)) invalid4("a terminal name is 1 to 64 letters, digits, `_`, `-` or `.`");
  return value;
}
function text3(value, what) {
  if (typeof value !== "string" || value.length === 0) invalid4(`${what} is a non-empty string`);
  return value;
}
function bounded2(value, what, min, max) {
  if (value === void 0) return void 0;
  if (typeof value !== "number" || !Number.isInteger(value) || value < min || value > max) invalid4(`${what} is an integer between ${min} and ${max}`);
  return value;
}
function compact2(input) {
  return Object.fromEntries(Object.entries(input).filter(([, value]) => value !== void 0));
}
var SESSION, terminalAdapter;
var init_terminal = __esm({
  "src/dsh/terminal.ts"() {
    "use strict";
    init_lib2();
    init_protocol();
    init_rpc();
    SESSION = /^[A-Za-z0-9._-]{1,64}$/;
    terminalAdapter = {
      service: "terminal",
      define(host) {
        class TerminalService extends Service {
          constructor(ctx) {
            super(ctx, "terminal");
          }
          list() {
            return host.broker(this.ctx, "terminal", "list", {});
          }
          run(command, options) {
            return host.broker(this.ctx, "terminal", "run", compact2({
              command: text3(command, "a command"),
              session: options?.session === void 0 ? void 0 : session(options.session),
              timeout_secs: bounded2(options?.timeoutSecs, "timeoutSecs", 1, 600)
            }));
          }
          send(name, input, options) {
            return host.broker(this.ctx, "terminal", "send", compact2({
              session: session(name),
              text: text3(input, "terminal input"),
              wait_ms: bounded2(options?.waitMs, "waitMs", 0, 6e4)
            }));
          }
          wait(name, options) {
            return host.broker(this.ctx, "terminal", "wait", compact2({
              session: session(name),
              timeout_secs: bounded2(options?.timeoutSecs, "timeoutSecs", 1, 600)
            }));
          }
          cancel(name) {
            return host.broker(this.ctx, "terminal", "cancel", { session: session(name) });
          }
          reset(name) {
            return host.broker(this.ctx, "terminal", "reset", { session: session(name) });
          }
        }
        Object.freeze(TerminalService.prototype);
        return TerminalService;
      }
    };
  }
});

// src/dsh/attachments.ts
function invalid5(message) {
  throw new RpcError(ErrorCode.InvalidParams, message);
}
function isPlainRecord(value) {
  return value !== null && typeof value === "object" && !Array.isArray(value) && !ArrayBuffer.isView(value);
}
function checkAllowedKeys(value, allowed, label2) {
  for (const key of Object.keys(value)) {
    if (!allowed.has(key)) invalid5(`${label2} contains unsupported field \`${key}\``);
  }
}
function validateSignal(signal) {
  if (signal === void 0) return void 0;
  if (!(signal instanceof AbortSignal)) {
    invalid5("signal must be an AbortSignal");
  }
  return signal;
}
function checkAborted(signal) {
  if (signal?.aborted === true) {
    throw new AttachmentError("CANCELLED", "the attachment operation was aborted");
  }
}
function validateName(name) {
  if (name === void 0) return void 0;
  if (typeof name !== "string" || name.length === 0 || name.length > MAX_NAME_LEN || name.startsWith(".") || name.includes("/") || name.includes("\\") || name.includes("..") || name.includes(":") || /[\x00-\x1f\x7f]/.test(name)) {
    invalid5("attachment name must be a non-empty basename with no path separators or control characters");
  }
  return name;
}
function serializeImageBytesInput(input) {
  if (!isPlainRecord(input)) invalid5("image input must be an object");
  checkAllowedKeys(input, IMAGE_INPUT_KEYS, "image input");
  const { data: data2, mediaType } = input;
  if (!(data2 instanceof Uint8Array)) invalid5("image data must be a Uint8Array");
  if (typeof mediaType !== "string" || mediaType.length === 0) invalid5("mediaType must be a non-empty string");
  if (!ALLOWED_MEDIA_TYPES.has(mediaType)) {
    throw new AttachmentError("UNSUPPORTED_IMAGE_TYPE", `unsupported image media type: ${mediaType}`);
  }
  const byteLength = data2.byteLength;
  if (byteLength === 0) {
    throw new AttachmentError("INVALID_IMAGE", "image payload is empty");
  }
  if (byteLength > ATTACHMENT_IMAGE_LIMITS.maxImageBytes) {
    throw new AttachmentError("IMAGE_TOO_LARGE", `image exceeds the ${ATTACHMENT_IMAGE_LIMITS.maxImageBytes} byte limit`);
  }
  const name = validateName(input.name);
  const data_base64 = Buffer.from(data2.buffer, data2.byteOffset, byteLength).toString("base64");
  return name === void 0 ? { data_base64, media_type: mediaType } : { data_base64, media_type: mediaType, name };
}
function positiveU32(value, label2) {
  if (typeof value !== "number" || !Number.isInteger(value) || value <= 0 || value > 4294967295) {
    invalid5(`${label2} must be a positive integer`);
  }
  return value;
}
function positiveSafeInt(value, label2) {
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value <= 0) {
    invalid5(`${label2} must be a positive integer`);
  }
  return value;
}
function serializeRef(ref2) {
  if (!isPlainRecord(ref2)) invalid5("attachment reference must be an object");
  checkAllowedKeys(ref2, REF_KEYS, "attachment reference");
  if (typeof ref2.attachmentId !== "string" || !ATTACHMENT_ID.test(ref2.attachmentId)) {
    throw new AttachmentError("INVALID_ATTACHMENT_REF", "invalid attachment id");
  }
  const wire = { attachment_id: ref2.attachmentId };
  if (ref2.mediaType !== void 0) {
    if (typeof ref2.mediaType !== "string" || ref2.mediaType.length === 0) invalid5("attachment mediaType must be a string");
    wire.media_type = ref2.mediaType;
  }
  if (ref2.bytes !== void 0) wire.bytes = positiveSafeInt(ref2.bytes, "attachment bytes");
  if (ref2.width !== void 0) wire.width = positiveU32(ref2.width, "attachment width");
  if (ref2.height !== void 0) wire.height = positiveU32(ref2.height, "attachment height");
  return wire;
}
function serializeRequestTarget(target) {
  if (target === void 0) return {};
  if (!isPlainRecord(target)) invalid5("readImageRequest target must be an object");
  checkAllowedKeys(target, REQUEST_TARGET_KEYS, "readImageRequest target");
  const wire = {};
  if (target.width !== void 0) {
    const width = positiveU32(target.width, "width");
    if (width > ATTACHMENT_IMAGE_LIMITS.maxImageDimension) {
      throw new AttachmentError("IMAGE_DIMENSION_TOO_LARGE", `requested width exceeds the ${ATTACHMENT_IMAGE_LIMITS.maxImageDimension}px limit`);
    }
    wire.width = width;
  }
  if (target.height !== void 0) {
    const height = positiveU32(target.height, "height");
    if (height > ATTACHMENT_IMAGE_LIMITS.maxImageDimension) {
      throw new AttachmentError("IMAGE_DIMENSION_TOO_LARGE", `requested height exceeds the ${ATTACHMENT_IMAGE_LIMITS.maxImageDimension}px limit`);
    }
    wire.height = height;
  }
  if (target.maxBytes !== void 0) {
    const maxBytes = positiveSafeInt(target.maxBytes, "maxBytes");
    if (maxBytes > ATTACHMENT_IMAGE_LIMITS.maxImageBytes) {
      throw new AttachmentError("IMAGE_TOO_LARGE", `requested maxBytes exceeds the ${ATTACHMENT_IMAGE_LIMITS.maxImageBytes} byte limit`);
    }
    wire.max_bytes = maxBytes;
  }
  return wire;
}
function parseRefWire(value, what) {
  if (!isPlainRecord(value) || typeof value.attachment_id !== "string" || !ATTACHMENT_ID.test(value.attachment_id) || typeof value.media_type !== "string" || !ALLOWED_MEDIA_TYPES.has(value.media_type) || typeof value.bytes !== "number" || !Number.isSafeInteger(value.bytes) || value.bytes <= 0 || typeof value.width !== "number" || !Number.isInteger(value.width) || value.width <= 0 || typeof value.height !== "number" || !Number.isInteger(value.height) || value.height <= 0) {
    throw new RpcError(ErrorCode.Internal, `invalid ${what}`);
  }
  return {
    attachmentId: value.attachment_id,
    mediaType: value.media_type,
    bytes: value.bytes,
    width: value.width,
    height: value.height
  };
}
function mapBrokerError(error) {
  if (error instanceof Error && error.name === "AbortError") {
    return new AttachmentError("CANCELLED", error.message || "the attachment operation was aborted");
  }
  if (error !== null && typeof error === "object") {
    const code = error.code;
    const message = error.message;
    if (code === ErrorCode.Cancelled) {
      return new AttachmentError("CANCELLED", typeof message === "string" && message.length > 0 ? message : "the attachments broker call was cancelled");
    }
    if (code === ErrorCode.Refused && typeof message === "string") {
      const match = /^\[([A-Z0-9_]+)\]\s*(.+)$/s.exec(message);
      if (match !== null) {
        return new AttachmentError(match[1], match[2]);
      }
    }
  }
  return error;
}
async function callBroker(host, ctx, method, input, signal) {
  const checkedSignal = validateSignal(signal);
  checkAborted(checkedSignal);
  const settled = host.broker(ctx, "attachments", method, input, checkedSignal).catch((error) => {
    throw mapBrokerError(error);
  });
  settled.catch(() => void 0);
  if (checkedSignal === void 0) {
    return await settled;
  }
  let onAbort;
  try {
    const aborted = new Promise((_, reject) => {
      onAbort = () => reject(new AttachmentError("CANCELLED", "the attachment operation was aborted"));
      checkedSignal.addEventListener("abort", onAbort, { once: true });
    });
    const result = await Promise.race([settled, aborted]);
    checkAborted(checkedSignal);
    return result;
  } finally {
    if (onAbort !== void 0) checkedSignal.removeEventListener("abort", onAbort);
  }
}
function notAvailable(method) {
  throw new RpcError(
    ErrorCode.NotAvailable,
    `attachments.${method} is not available: Codewhale brokers conversation images only and exposes no generic file store`
  );
}
var ATTACHMENT_ID, IMAGE_INPUT_KEYS, REF_KEYS, REQUEST_TARGET_KEYS, MAX_NAME_LEN, FROZEN_MEDIA_TYPES, ALLOWED_MEDIA_TYPES, ATTACHMENT_IMAGE_LIMITS, AttachmentError, attachmentsAdapter;
var init_attachments = __esm({
  "src/dsh/attachments.ts"() {
    "use strict";
    init_lib2();
    init_protocol();
    init_protocol_generated();
    init_rpc();
    init_dsh_message_compat();
    ATTACHMENT_ID = /^sha256:[0-9a-f]{64}$/;
    IMAGE_INPUT_KEYS = /* @__PURE__ */ new Set(["data", "mediaType", "name"]);
    REF_KEYS = /* @__PURE__ */ new Set(["attachmentId", "mediaType", "bytes", "width", "height"]);
    REQUEST_TARGET_KEYS = /* @__PURE__ */ new Set(["width", "height", "maxBytes"]);
    MAX_NAME_LEN = 128;
    FROZEN_MEDIA_TYPES = Object.freeze([...IMAGE_LIMITS.mediaTypes]);
    ALLOWED_MEDIA_TYPES = new Set(FROZEN_MEDIA_TYPES);
    ATTACHMENT_IMAGE_LIMITS = Object.freeze({
      maxImageBytes: IMAGE_LIMITS.maxImageBytes,
      maxImagesPerMessage: IMAGE_LIMITS.maxImagesPerMessage,
      maxMessageImageBytes: IMAGE_LIMITS.maxMessageImageBytes,
      maxImagePixels: IMAGE_LIMITS.maxImagePixels,
      maxImageDimension: IMAGE_LIMITS.maxImageDimension,
      mediaTypes: FROZEN_MEDIA_TYPES
    });
    AttachmentError = class extends HarnessError {
      constructor(code, message, options) {
        super(message, code, options);
        this.name = "AttachmentError";
      }
    };
    attachmentsAdapter = {
      service: "attachments",
      define(host) {
        class AttachmentsService extends Service {
          constructor(ctx) {
            super(ctx, "attachments");
          }
          get imageLimits() {
            return ATTACHMENT_IMAGE_LIMITS;
          }
          imageHostPath(_ref, signal) {
            const checkedSignal = validateSignal(signal);
            checkAborted(checkedSignal);
            return void 0;
          }
          async validateImage(input, signal) {
            const wire = serializeImageBytesInput(input);
            const res = await callBroker(host, this.ctx, "validate", wire, signal);
            if (!isPlainRecord(res) || res.ok !== true || typeof res.media_type !== "string" || !ALLOWED_MEDIA_TYPES.has(res.media_type) || typeof res.bytes !== "number" || !Number.isSafeInteger(res.bytes) || res.bytes <= 0 || typeof res.width !== "number" || !Number.isInteger(res.width) || res.width <= 0 || typeof res.height !== "number" || !Number.isInteger(res.height) || res.height <= 0) {
              throw new RpcError(ErrorCode.Internal, "invalid attachments.validate broker response");
            }
            return {
              ok: true,
              mediaType: res.media_type,
              bytes: res.bytes,
              width: res.width,
              height: res.height
            };
          }
          async saveImage(input, signal) {
            const wire = serializeImageBytesInput(input);
            const res = await callBroker(host, this.ctx, "save", wire, signal);
            if (!isPlainRecord(res)) throw new RpcError(ErrorCode.Internal, "invalid attachments.save broker response");
            return parseRefWire(res.attachment, "attachments.save attachment reference");
          }
          async readImage(ref2, signal) {
            const attachment = serializeRef(ref2);
            const res = await callBroker(host, this.ctx, "read", { attachment }, signal);
            if (!isPlainRecord(res) || typeof res.data_base64 !== "string") {
              throw new RpcError(ErrorCode.Internal, "invalid attachments.read broker response");
            }
            return {
              data: Buffer.from(res.data_base64, "base64"),
              ref: parseRefWire(res.attachment, "attachments.read attachment reference")
            };
          }
          async readImageRequest(ref2, target, signal) {
            const attachment = serializeRef(ref2);
            const sizing = serializeRequestTarget(target);
            const res = await callBroker(host, this.ctx, "read_request", { attachment, ...sizing }, signal);
            if (!isPlainRecord(res) || typeof res.variant_id !== "string" || !ATTACHMENT_ID.test(res.variant_id) || typeof res.data_base64 !== "string" || typeof res.media_type !== "string" || !ALLOWED_MEDIA_TYPES.has(res.media_type)) {
              throw new RpcError(ErrorCode.Internal, "invalid attachments.read_request broker response");
            }
            return {
              variantId: res.variant_id,
              data: Buffer.from(res.data_base64, "base64"),
              mediaType: res.media_type
            };
          }
          saveFile() {
            return notAvailable("saveFile");
          }
          admitEncodedFile() {
            return notAvailable("admitEncodedFile");
          }
          saveFileStream() {
            return notAvailable("saveFileStream");
          }
          readFileStream() {
            return notAvailable("readFileStream");
          }
          readFile() {
            return notAvailable("readFile");
          }
          fileHostPath() {
            return notAvailable("fileHostPath");
          }
        }
        Object.freeze(AttachmentsService.prototype);
        return AttachmentsService;
      }
    };
  }
});

// src/dsh/host-services.ts
import { createHash as createHash4 } from "node:crypto";
import { stat } from "node:fs/promises";
import { isAbsolute as isAbsolute5 } from "node:path";
import { serialize as v8Serialize } from "node:v8";
async function refuseWorkspaceWrite() {
  throw new RpcError(ErrorCode.Refused, "workspaceRegistry is read-only in Codewhale");
}
async function unavailableResources(resources) {
  if (!Array.isArray(resources)) throw new RpcError(ErrorCode.InvalidParams, "environment resources must be a list");
  const present = await Promise.all(resources.map(async (resource) => {
    if (resource?.kind !== "dir" || typeof resource.path !== "string" || !isAbsolute5(resource.path)) {
      throw new RpcError(ErrorCode.InvalidParams, "an environment resource must be a directory with an absolute path");
    }
    return stat(resource.path).then((entry) => entry.isDirectory(), () => false);
  }));
  return resources.filter((_, index) => !present[index]);
}
var agentPresetsAdapter, agentDefaultModelAdapter, sessionProjectionsAdapter, workspaceRegistryAdapter, typertGatewayAdapter, webAdapter, MAX_STORAGE_DOMAINS_PER_OWNER, MAX_STORAGE_TABLES_PER_DOMAIN, MAX_STORAGE_ENTRIES_PER_TABLE, MAX_STORAGE_VALUE_BYTES, MAX_INVARIANTS_PER_OWNER, sessionPersistenceAdapter, storageDomainAdapter, invariantsAdapter, READONLY_PERMISSION_PRESET_NAMES, READONLY_PERMISSION_PRESETS, permissionPresetsAdapter, DSH_HOST_SERVICE_ADAPTERS;
var init_host_services = __esm({
  "src/dsh/host-services.ts"() {
    "use strict";
    init_lib2();
    init_protocol();
    init_rpc();
    init_dsh_message_compat();
    init_network();
    init_agents();
    init_webserver();
    agentPresetsAdapter = {
      service: "agentPresets",
      define(host) {
        const ownerPresets = /* @__PURE__ */ new Map();
        class AgentPresetsService extends Service {
          constructor(ctx) {
            super(ctx, "agentPresets");
          }
          get defaultId() {
            return void 0;
          }
          get authorable() {
            return false;
          }
          composedPreset() {
            return void 0;
          }
          async list() {
            const owner = host.ownerOf(this.ctx);
            const table = owner ? ownerPresets.get(owner.ref.owner_token) : void 0;
            return table ? [...table.values()].map((row) => structuredClone(row)) : [];
          }
          async get(id) {
            if (typeof id !== "string" || id.length === 0) return void 0;
            const rows = await this.list();
            return rows.find((row) => row.id === id);
          }
          async resolve(id) {
            const found = await this.get(id ?? this.defaultId);
            if (!found) throw new RpcError(ErrorCode.NotAvailable, "preset not found");
            return found;
          }
          async remoteExportList() {
            const presets = await this.list();
            return { presets, authorable: false, defaultId: void 0, modeSelectionEnabled: false };
          }
          async compositionInventory() {
            return [];
          }
          register(preset) {
            const owner = host.ownerOf(this.ctx);
            if (!owner) throw new RpcError(ErrorCode.NotAvailable, "agentPresets.register requires an active owner");
            if (!preset || typeof preset !== "object" || Array.isArray(preset)) {
              throw new RpcError(ErrorCode.InvalidParams, "preset must be an object");
            }
            const record3 = preset;
            const id = typeof record3.id === "string" && record3.id.trim().length > 0 ? record3.id.trim() : void 0;
            if (!id) throw new RpcError(ErrorCode.InvalidParams, "preset.id must be a non-empty string");
            const token = owner.ref.owner_token;
            return this.ctx.effect(() => {
              let table = ownerPresets.get(token);
              if (!table) {
                table = /* @__PURE__ */ new Map();
                ownerPresets.set(token, table);
              }
              table.set(id, structuredClone(record3));
              return () => {
                const current2 = ownerPresets.get(token);
                current2?.delete(id);
                if (current2 && current2.size === 0) ownerPresets.delete(token);
              };
            }, `agentPresets.register(${JSON.stringify(id)})`);
          }
          mount() {
            throw new RpcError(ErrorCode.NotAvailable, "select or mount presets through Core agent preset selection");
          }
          select() {
            throw new RpcError(ErrorCode.NotAvailable, "select through Core AgentProfile/native preset selection before a turn");
          }
        }
        Object.freeze(AgentPresetsService.prototype);
        return AgentPresetsService;
      }
    };
    agentDefaultModelAdapter = {
      service: "agentDefaultModel",
      define(host) {
        class AgentDefaultModelService extends Service {
          constructor(ctx) {
            super(ctx, "agentDefaultModel");
          }
          currentSelection() {
            const invocation = host.liveInvocation(this.ctx);
            if (!invocation) return void 0;
            return Object.freeze({ provider: "default", model: "default" });
          }
        }
        Object.freeze(AgentDefaultModelService.prototype);
        return AgentDefaultModelService;
      }
    };
    sessionProjectionsAdapter = {
      service: "sessionProjections",
      define(host) {
        class SessionProjectionsService extends Service {
          constructor(ctx) {
            super(ctx, "sessionProjections");
          }
          get(sessionId) {
            const invocation = host.liveInvocation(this.ctx);
            const activeId = invocation?.agent?.session?.id ?? invocation?.agent?.id;
            if (!activeId) return void 0;
            if (sessionId !== void 0 && sessionId !== activeId) return void 0;
            return Object.freeze({
              sessionId: activeId,
              messages: Object.freeze([]),
              events: Object.freeze([])
            });
          }
          list() {
            const current2 = this.get();
            return current2 ? Object.freeze([current2]) : Object.freeze([]);
          }
          messages(sessionId) {
            return this.get(sessionId)?.messages ?? Object.freeze([]);
          }
          events(sessionId) {
            return this.get(sessionId)?.events ?? Object.freeze([]);
          }
        }
        Object.freeze(SessionProjectionsService.prototype);
        return SessionProjectionsService;
      }
    };
    workspaceRegistryAdapter = {
      service: "workspaceRegistry",
      define(host) {
        function currentWorkspace(ctx) {
          const invocation = host.liveInvocation(ctx);
          const owner = host.ownerOf(ctx);
          const request = teamStateRequest(owner);
          const requested = request?.workspace;
          const cwd = requested && owner ? teamStorageWorkspace(owner, requested) : invocation?.session?.header?.cwd;
          if (!cwd) return void 0;
          const sessionId = request?.captain ?? invocation?.agent?.id;
          return Object.freeze({
            id: cwd,
            path: cwd,
            defaultEnvironmentId: `codewhale-${createHash4("sha256").update(cwd).digest("hex")}`,
            title: requested ?? cwd,
            sessionIds: Object.freeze(sessionId === void 0 ? [] : [sessionId]),
            status: async () => "available",
            setTitle: refuseWorkspaceWrite,
            attachSession: refuseWorkspaceWrite,
            insertSessionBefore: refuseWorkspaceWrite,
            detachSession: refuseWorkspaceWrite
          });
        }
        function currentEnvironment(ctx, id) {
          const ws = currentWorkspace(ctx);
          if (!ws || id !== ws.defaultEnvironmentId) return void 0;
          return Object.freeze({
            id: ws.defaultEnvironmentId,
            resources: Object.freeze([Object.freeze({ kind: "dir", path: ws.path })])
          });
        }
        function requireEnvironment(ctx, id) {
          const environment = currentEnvironment(ctx, id);
          if (!environment) throw new HarnessError(`no environment has the id '${String(id)}'`, "ENVIRONMENT_UNKNOWN");
          return environment;
        }
        class WorkspaceRegistryService extends Service {
          constructor(ctx) {
            super(ctx, "workspaceRegistry");
          }
          get environments() {
            const ctx = this.ctx;
            return Object.freeze({
              get: (id) => currentEnvironment(ctx, id),
              require: (id) => requireEnvironment(ctx, id),
              mainDirectory: (id) => requireEnvironment(ctx, id).resources[0].path,
              setResources: refuseWorkspaceWrite,
              unavailable: unavailableResources
            });
          }
          get state() {
            return Object.freeze({ archivedSessionIds: Object.freeze([]) });
          }
          list() {
            const ws = currentWorkspace(this.ctx);
            return ws ? Object.freeze([ws]) : Object.freeze([]);
          }
          get(id) {
            const ws = currentWorkspace(this.ctx);
            if (!ws || typeof id !== "string") return void 0;
            return ws.id === id || ws.path === id ? ws : void 0;
          }
          resolveByPath(path2) {
            const ws = currentWorkspace(this.ctx);
            if (!ws || typeof path2 !== "string") return void 0;
            return ws.path === path2 ? ws : void 0;
          }
          create() {
            throw new RpcError(ErrorCode.Refused, "workspaceRegistry is read-only in Codewhale");
          }
          delete() {
            throw new RpcError(ErrorCode.Refused, "workspaceRegistry is read-only in Codewhale");
          }
          enqueueOperation() {
            throw new RpcError(ErrorCode.Refused, "workspaceRegistry mutations are refused in Codewhale");
          }
        }
        Object.freeze(WorkspaceRegistryService.prototype);
        return WorkspaceRegistryService;
      }
    };
    typertGatewayAdapter = {
      service: "typertGateway",
      define(host) {
        const ownerServices = /* @__PURE__ */ new Map();
        class TypertGatewayService extends Service {
          constructor(ctx) {
            super(ctx, "typertGateway");
          }
          register(name, service, descriptors = []) {
            const owner = host.ownerOf(this.ctx);
            if (!owner) throw new RpcError(ErrorCode.NotAvailable, "typertGateway.register requires an active owner");
            if (typeof name !== "string" || name.trim().length === 0 || name.length > 128) {
              throw new RpcError(ErrorCode.InvalidParams, "typertGateway service name must be a non-empty string");
            }
            const key = name.trim();
            const token = owner.ref.owner_token;
            const frozenDescriptors = Object.freeze(Array.isArray(descriptors) ? [...descriptors] : []);
            return this.ctx.effect(() => {
              let table = ownerServices.get(token);
              if (!table) {
                table = /* @__PURE__ */ new Map();
                ownerServices.set(token, table);
              }
              table.set(key, { service, descriptors: frozenDescriptors });
              return () => {
                const current2 = ownerServices.get(token);
                current2?.delete(key);
                if (current2 && current2.size === 0) ownerServices.delete(token);
              };
            }, `typertGateway.register(${JSON.stringify(key)})`);
          }
          list() {
            const owner = host.ownerOf(this.ctx);
            const table = owner ? ownerServices.get(owner.ref.owner_token) : void 0;
            return Object.freeze(table ? [...table.keys()] : []);
          }
          get(name) {
            if (typeof name !== "string") return void 0;
            const owner = host.ownerOf(this.ctx);
            const table = owner ? ownerServices.get(owner.ref.owner_token) : void 0;
            return table?.get(name);
          }
        }
        Object.freeze(TypertGatewayService.prototype);
        return TypertGatewayService;
      }
    };
    webAdapter = {
      service: "web",
      define(host) {
        const ownerProviders = /* @__PURE__ */ new Map();
        class WebService extends Service {
          constructor(ctx) {
            super(ctx, "web");
          }
          fetch(input, init) {
            return brokeredFetch(host, this.ctx, input, init);
          }
          registerSearchProvider(provider) {
            const owner = host.ownerOf(this.ctx);
            if (!owner) throw new RpcError(ErrorCode.NotAvailable, "web.registerSearchProvider requires an active owner");
            if (!provider || typeof provider !== "object" || Array.isArray(provider)) {
              throw new RpcError(ErrorCode.InvalidParams, "search provider must be an object");
            }
            const row = provider;
            const id = typeof row.id === "string" && row.id.trim().length > 0 ? row.id.trim() : typeof row.name === "string" && row.name.trim().length > 0 ? row.name.trim() : void 0;
            if (!id) throw new RpcError(ErrorCode.InvalidParams, "search provider requires a non-empty id or name");
            const token = owner.ref.owner_token;
            const entry = Object.freeze({
              id,
              name: typeof row.name === "string" && row.name.trim().length > 0 ? row.name.trim() : id,
              ...typeof row.search === "function" ? { search: row.search } : {}
            });
            return this.ctx.effect(() => {
              let table = ownerProviders.get(token);
              if (!table) {
                table = /* @__PURE__ */ new Map();
                ownerProviders.set(token, table);
              }
              table.set(id, entry);
              return () => {
                const current2 = ownerProviders.get(token);
                current2?.delete(id);
                if (current2 && current2.size === 0) ownerProviders.delete(token);
              };
            }, `web.registerSearchProvider(${JSON.stringify(id)})`);
          }
          listSearchProviders() {
            const owner = host.ownerOf(this.ctx);
            const table = owner ? ownerProviders.get(owner.ref.owner_token) : void 0;
            return Object.freeze(table ? [...table.values()] : []);
          }
        }
        Object.freeze(WebService.prototype);
        return WebService;
      }
    };
    MAX_STORAGE_DOMAINS_PER_OWNER = 16;
    MAX_STORAGE_TABLES_PER_DOMAIN = 32;
    MAX_STORAGE_ENTRIES_PER_TABLE = 512;
    MAX_STORAGE_VALUE_BYTES = 64 * 1024;
    MAX_INVARIANTS_PER_OWNER = 64;
    sessionPersistenceAdapter = {
      service: "sessionPersistence",
      define() {
        class SessionPersistenceService extends Service {
          constructor(ctx) {
            super(ctx, "sessionPersistence");
          }
          async findLog(_id) {
            return void 0;
          }
          async listLogs() {
            return Object.freeze([]);
          }
          async readLog(_id) {
            return void 0;
          }
          artifactDirectory(_headerOrId) {
            return void 0;
          }
          async deleteLog() {
            throw new RpcError(ErrorCode.Refused, "sessionPersistence mutations are refused in Codewhale");
          }
          async removeLog() {
            throw new RpcError(ErrorCode.Refused, "sessionPersistence mutations are refused in Codewhale");
          }
          async writeLog() {
            throw new RpcError(ErrorCode.Refused, "sessionPersistence mutations are refused in Codewhale");
          }
        }
        Object.freeze(SessionPersistenceService.prototype);
        return SessionPersistenceService;
      }
    };
    storageDomainAdapter = {
      service: "storageDomain",
      define(host) {
        const ownerDomains = /* @__PURE__ */ new Map();
        function makeDomainHandle(token, domainName, tables) {
          let closed = false;
          const ensureOpen = () => {
            if (closed || ownerDomains.get(token)?.get(domainName) !== tables) {
              throw new RpcError(ErrorCode.NotAvailable, `storageDomain \`${domainName}\` is closed`);
            }
          };
          return Object.freeze({
            name: domainName,
            table(tableName) {
              ensureOpen();
              if (typeof tableName !== "string" || tableName.trim().length === 0 || tableName.length > 128) {
                throw new RpcError(ErrorCode.InvalidParams, "storageDomain table name must be a non-empty string");
              }
              const key = tableName.trim();
              let rows = tables.get(key);
              if (!rows) {
                if (tables.size >= MAX_STORAGE_TABLES_PER_DOMAIN) {
                  throw new RpcError(ErrorCode.Refused, "storageDomain table limit reached");
                }
                rows = /* @__PURE__ */ new Map();
                tables.set(key, rows);
              }
              const store = rows;
              return Object.freeze({
                async get(rowKey) {
                  ensureOpen();
                  if (typeof rowKey !== "string") return void 0;
                  const val = store.get(rowKey);
                  return val === void 0 ? void 0 : structuredClone(val);
                },
                async set(rowKey, value) {
                  ensureOpen();
                  if (typeof rowKey !== "string" || rowKey.length === 0 || rowKey.length > 256) {
                    throw new RpcError(ErrorCode.InvalidParams, "storageDomain row key must be a non-empty string");
                  }
                  if (!store.has(rowKey) && store.size >= MAX_STORAGE_ENTRIES_PER_TABLE) {
                    throw new RpcError(ErrorCode.Refused, "storageDomain table entry limit reached");
                  }
                  let serialized;
                  try {
                    serialized = JSON.stringify(value);
                  } catch {
                    throw new RpcError(ErrorCode.InvalidParams, "storageDomain value must be JSON-serializable");
                  }
                  if (serialized === void 0) {
                    throw new RpcError(ErrorCode.InvalidParams, "storageDomain value must be JSON-serializable");
                  }
                  if (Buffer.byteLength(serialized, "utf8") > MAX_STORAGE_VALUE_BYTES) {
                    throw new RpcError(ErrorCode.InvalidParams, "storageDomain value exceeds size limit");
                  }
                  try {
                    if (v8Serialize(value).byteLength > MAX_STORAGE_VALUE_BYTES) {
                      throw new RpcError(ErrorCode.InvalidParams, "storageDomain value exceeds size limit");
                    }
                  } catch (err) {
                    if (err instanceof RpcError) throw err;
                    throw new RpcError(ErrorCode.InvalidParams, "storageDomain value must be JSON-serializable");
                  }
                  store.set(rowKey, JSON.parse(serialized));
                },
                async delete(rowKey) {
                  ensureOpen();
                  return typeof rowKey === "string" ? store.delete(rowKey) : false;
                },
                async has(rowKey) {
                  ensureOpen();
                  return typeof rowKey === "string" && store.has(rowKey);
                },
                async keys() {
                  ensureOpen();
                  return Object.freeze([...store.keys()]);
                },
                async list() {
                  ensureOpen();
                  return Object.freeze([...store.values()].map((v) => structuredClone(v)));
                },
                async entries() {
                  ensureOpen();
                  return Object.freeze([...store.entries()].map(([k, v]) => [k, structuredClone(v)]));
                },
                async clear() {
                  ensureOpen();
                  store.clear();
                }
              });
            },
            async close() {
              closed = true;
              const domains = ownerDomains.get(token);
              if (domains?.get(domainName) === tables) {
                domains.delete(domainName);
                if (domains.size === 0) ownerDomains.delete(token);
              }
            }
          });
        }
        class StorageDomainService extends Service {
          constructor(ctx) {
            super(ctx, "storageDomain");
          }
          async open(spec) {
            const owner = host.ownerOf(this.ctx);
            if (!owner) throw new RpcError(ErrorCode.NotAvailable, "storageDomain.open requires an active owner");
            const rawName = typeof spec === "string" ? spec : spec && typeof spec === "object" && !Array.isArray(spec) ? spec.name ?? spec.id : void 0;
            if (typeof rawName !== "string" || rawName.trim().length === 0 || rawName.length > 128) {
              throw new RpcError(ErrorCode.InvalidParams, "storageDomain spec requires a non-empty name");
            }
            const domainName = rawName.trim();
            const token = owner.ref.owner_token;
            let domains = ownerDomains.get(token);
            if (!domains) {
              domains = /* @__PURE__ */ new Map();
              ownerDomains.set(token, domains);
            }
            let tables = domains.get(domainName);
            if (!tables) {
              if (domains.size >= MAX_STORAGE_DOMAINS_PER_OWNER) {
                throw new RpcError(ErrorCode.Refused, "storageDomain owner domain limit reached");
              }
              tables = /* @__PURE__ */ new Map();
              domains.set(domainName, tables);
              const ownedTables = tables;
              this.ctx.effect(() => () => {
                const current2 = ownerDomains.get(token);
                if (current2?.get(domainName) === ownedTables) {
                  current2.delete(domainName);
                  if (current2.size === 0) ownerDomains.delete(token);
                }
              }, `storageDomain.open(${JSON.stringify(domainName)})`);
            }
            return makeDomainHandle(token, domainName, tables);
          }
          get(name) {
            if (typeof name !== "string" || name.trim().length === 0) return void 0;
            const owner = host.ownerOf(this.ctx);
            if (!owner) return void 0;
            const token = owner.ref.owner_token;
            const tables = ownerDomains.get(token)?.get(name.trim());
            return tables ? makeDomainHandle(token, name.trim(), tables) : void 0;
          }
          list() {
            const owner = host.ownerOf(this.ctx);
            const domains = owner ? ownerDomains.get(owner.ref.owner_token) : void 0;
            return Object.freeze(domains ? [...domains.keys()] : []);
          }
        }
        Object.freeze(StorageDomainService.prototype);
        return StorageDomainService;
      }
    };
    invariantsAdapter = {
      service: "invariants",
      define(host) {
        const ownerInvariants = /* @__PURE__ */ new Map();
        class InvariantsService extends Service {
          constructor(ctx) {
            super(ctx, "invariants");
          }
          register(name, _install) {
            const owner = host.ownerOf(this.ctx);
            if (!owner) throw new RpcError(ErrorCode.NotAvailable, "invariants.register requires an active owner");
            if (typeof name !== "string" || name.trim().length === 0 || name.length > 128) {
              throw new RpcError(ErrorCode.InvalidParams, "invariant name must be a non-empty string");
            }
            const key = name.trim();
            const token = owner.ref.owner_token;
            const existing = ownerInvariants.get(token);
            if (existing && !existing.has(key) && existing.size >= MAX_INVARIANTS_PER_OWNER) {
              throw new RpcError(ErrorCode.Refused, "invariants owner limit reached");
            }
            return this.ctx.effect(() => {
              let names = ownerInvariants.get(token);
              if (!names) {
                names = /* @__PURE__ */ new Set();
                ownerInvariants.set(token, names);
              }
              if (!names.has(key) && names.size >= MAX_INVARIANTS_PER_OWNER) {
                throw new RpcError(ErrorCode.Refused, "invariants owner limit reached");
              }
              names.add(key);
              return () => {
                const current2 = ownerInvariants.get(token);
                current2?.delete(key);
                if (current2 && current2.size === 0) ownerInvariants.delete(token);
              };
            }, `invariants.register(${JSON.stringify(key)})`);
          }
          list() {
            const owner = host.ownerOf(this.ctx);
            const names = owner ? ownerInvariants.get(owner.ref.owner_token) : void 0;
            return Object.freeze(names ? [...names] : []);
          }
        }
        Object.freeze(InvariantsService.prototype);
        return InvariantsService;
      }
    };
    READONLY_PERMISSION_PRESET_NAMES = Object.freeze(["ask", "accept-edits", "auto-review", "full-access"]);
    READONLY_PERMISSION_PRESETS = Object.freeze(
      READONLY_PERMISSION_PRESET_NAMES.map((name) => Object.freeze({ name, readonly: true }))
    );
    permissionPresetsAdapter = {
      service: "permissionPresets",
      define() {
        class PermissionPresetsService extends Service {
          constructor(ctx) {
            super(ctx, "permissionPresets");
          }
          get availability() {
            return "readonly";
          }
          get defaultPreset() {
            return "ask";
          }
          get names() {
            return READONLY_PERMISSION_PRESET_NAMES;
          }
          list() {
            return READONLY_PERMISSION_PRESETS;
          }
          get(name) {
            if (typeof name !== "string") return void 0;
            return READONLY_PERMISSION_PRESETS.find((preset) => preset.name === name);
          }
          apply() {
            throw new RpcError(ErrorCode.Refused, "permissionPresets is read-only in Codewhale; Core owns approval posture");
          }
          set() {
            throw new RpcError(ErrorCode.Refused, "permissionPresets is read-only in Codewhale; Core owns approval posture");
          }
          register() {
            throw new RpcError(ErrorCode.Refused, "permissionPresets is read-only in Codewhale; Core owns approval posture");
          }
        }
        Object.freeze(PermissionPresetsService.prototype);
        return PermissionPresetsService;
      }
    };
    DSH_HOST_SERVICE_ADAPTERS = Object.freeze([
      agentPresetsAdapter,
      agentDefaultModelAdapter,
      sessionProjectionsAdapter,
      workspaceRegistryAdapter,
      typertGatewayAdapter,
      webAdapter,
      sessionPersistenceAdapter,
      storageDomainAdapter,
      invariantsAdapter,
      permissionPresetsAdapter
    ]);
  }
});

// src/dsh/plugin-manager.ts
var init_plugin_manager = __esm({
  "src/dsh/plugin-manager.ts"() {
    "use strict";
    init_protocol();
    init_rpc();
  }
});

// src/dsh/adapters.ts
var DSH_ADAPTERS;
var init_adapters = __esm({
  "src/dsh/adapters.ts"() {
    "use strict";
    init_session_prompt();
    init_agents();
    init_remote();
    init_workspace();
    init_llm();
    init_network();
    init_settings();
    init_catalog();
    init_terminal();
    init_attachments();
    init_host_services();
    init_webserver();
    init_plugin_manager();
    DSH_ADAPTERS = [
      sessionsAdapter,
      systemPromptAdapter,
      ...DSH_AGENT_ADAPTERS,
      remoteAdapter,
      workspaceAdapter,
      llmAdapter,
      credentialsAdapter,
      settingsAdapter,
      pluginManagerAdapter,
      deepseekAccountAdapter,
      terminalAdapter,
      attachmentsAdapter,
      ...DSH_HOST_SERVICE_ADAPTERS,
      ...DSH_WEBSERVER_ADAPTERS
    ];
  }
});

// src/dsh/compatibility.json
var compatibility_default;
var init_compatibility = __esm({
  "src/dsh/compatibility.json"() {
    compatibility_default = {
      version: 3,
      target_dsh_version: "0.2.2-rc.1",
      supported_dsh_versions: [
        "0.2.2-rc.1",
        "0.2.1-rc.5",
        "0.2.2-rc.2",
        "0.2.2-rc.3",
        "0.2.2-rc.4",
        "0.2.2-rc.5"
      ],
      provided_services: {
        dsh: [
          "tools",
          "commands",
          "storage",
          "skills",
          "sessions",
          "userQuestions",
          "subagents",
          "agents",
          "systemPrompt",
          "llm",
          "credentials",
          "settings",
          "pluginManager",
          "deepseekAccount",
          "terminal",
          "attachments",
          "agentPresets",
          "agentDefaultModel",
          "sessionProjections",
          "workspaceRegistry",
          "typertGateway",
          "web",
          "webServer",
          "connection",
          "sessionTitle",
          "profileContext",
          "sessionPersistence",
          "storageDomain",
          "invariants",
          "permissionPresets"
        ],
        cordis: [
          "logger",
          "events",
          "reflect",
          "registry"
        ],
        codewhale: [
          "prompt",
          "avatars",
          "mcp",
          "shellHooks",
          "remote",
          "workspace"
        ]
      },
      refused_services: [
        "shellHooks",
        "loader",
        "approval",
        "agents",
        "subagents",
        "sessions",
        "llm",
        "sandboxPolicy",
        "credentials",
        "fs",
        "subprocess",
        "systemPrompt",
        "runtimeLoop",
        "tools",
        "commands",
        "prompt",
        "storage",
        "skills",
        "avatars",
        "mcp",
        "logger",
        "userQuestions",
        "remote",
        "workspace",
        "settings",
        "pluginManager",
        "deepseekAccount",
        "terminal",
        "attachments",
        "agentPresets",
        "agentDefaultModel",
        "sessionProjections",
        "workspaceRegistry",
        "typertGateway",
        "web",
        "webServer",
        "connection",
        "sessionTitle",
        "profileContext",
        "sessionPersistence",
        "storageDomain",
        "invariants",
        "permissionPresets"
      ],
      row_bridges: {
        "@deepseek-ai/dsh-mcp-client": "mcp",
        "@deepseek-ai/dsh-skill-filesystem": "skills",
        "@deepseek-ai/dsh-hooks-claude-code": "hooks-claude-code",
        "@deepseek-ai/dsh-hooks-codex": "hooks-codex",
        "@deepseek-ai/dsh-persona": "persona",
        "@deepseek-ai/dsh-storage": "host-spine",
        "@deepseek-ai/dsh-storage-json": "host-spine",
        "@deepseek-ai/dsh-storage-domain": "host-spine",
        "@deepseek-ai/dsh-workspace": "host-spine",
        "@deepseek-ai/dsh-code-runtime-worker-thread": "host-spine",
        "@deepseek-ai/dsh-tool-subagent/model-selection-settings": "host-spine",
        "@deepseek-ai/dsh-agent-preset-registry": "host-spine",
        "@deepseek-ai/dsh-cordis-host-runner": "host-spine",
        "@deepseek-ai/dsh-host-webserver": "host-spine"
      },
      module_singletons: {
        "@codewhale/dsh-composition": "dsh-composition",
        "@deepseek-ai/cordis-plugin-loader": "dsh-loader",
        "@deepseek-ai/cordis-plugin-include": "dsh-include",
        "@deepseek-ai/cordis-plugin-group": "dsh-group",
        "@deepseek-ai/cordis": "cordis",
        "@deepseek-ai/schemastery": "schemastery",
        "@deepseek-ai/cosmokit": "cosmokit",
        cosmokit: "cosmokit",
        "@deepseek-ai/dsh-tools": "dsh-tools",
        "@deepseek-ai/dsh-tools/types": "dsh-tools-types",
        "@deepseek-ai/dsh-tools/pipeline": "dsh-tools-pipeline",
        "@deepseek-ai/dsh-error": "dsh-error",
        "@deepseek-ai/dsh-util-values": "dsh-util-values",
        "@deepseek-ai/dsh-commands/brand": "dsh-commands-brand",
        "@deepseek-ai/dsh-llm": "dsh-llm-values",
        "@deepseek-ai/dsh-session": "dsh-session-values",
        "@deepseek-ai/dsh-session/surface": "dsh-session-surface",
        "@deepseek-ai/dsh-system-prompt": "dsh-system-prompt-values",
        "@deepseek-ai/dsh-user-questions": "dsh-user-questions-values",
        "@deepseek-ai/dsh-credentials": "dsh-credentials",
        "@deepseek-ai/dsh-settings": "dsh-settings",
        "@deepseek-ai/dsh-home-paths": "dsh-home-paths",
        "@deepseek-ai/dsh-atomic-write": "dsh-atomic-write",
        "@deepseek-ai/dsh-skill": "dsh-skill",
        "@deepseek-ai/dsh-typert-protocol": "dsh-typert-protocol",
        "@deepseek-ai/dsh-workspace": "dsh-workspace",
        "@deepseek-ai/dsh-subagent": "dsh-subagent",
        "@deepseek-ai/dsh-agent": "dsh-agent",
        "@deepseek-ai/dsh-app-boot": "dsh-app-boot"
      },
      definition_api: {
        package: "@deepseek-ai/dsh-tools",
        version: "0.4.0-rc.2",
        license: "MIT",
        tarball: "https://registry.npmjs.org/@deepseek-ai/dsh-tools/-/dsh-tools-0.4.0-rc.2.tgz",
        integrity: "sha512-S4j9cFFg5QErj7liizlsib/IPdW/m2jw3NBC3IKkL3KrH2FsAJ9+DPScHf10Z0PFUUszDulUc3iXHR8zrieIEg==",
        license_sha256: "ebb4f09972aee8608be255debaf78451a68e95c290f55c240dec2ecfa16ea6be",
        tarball_sha256: "898060b96a2c18ca5a8da84f6365e905f3d1f9da7219c02bc1975f552253515b",
        sources: [
          {
            file: "lib/shared-C64KO75P.js",
            sha256: "5b7366be0566dc6e0da1d0356aec0dfee8554750f3f17592aff3512cf5fb555b",
            lines: [
              [
                5,
                784
              ]
            ]
          },
          {
            file: "lib/index.js",
            sha256: "eb3d4e10ef64681bb37c9a21d3756e58034779292d3a10f4b962e93da9950c87",
            lines: [
              [
                7,
                379
              ]
            ]
          },
          {
            file: "lib/shared-C64KO75P.js",
            sha256: "5b7366be0566dc6e0da1d0356aec0dfee8554750f3f17592aff3512cf5fb555b",
            lines: [
              [
                883,
                884
              ]
            ]
          },
          {
            file: "lib/shared-C64KO75P.js",
            sha256: "5b7366be0566dc6e0da1d0356aec0dfee8554750f3f17592aff3512cf5fb555b",
            lines: [
              [
                1113,
                1153
              ]
            ]
          }
        ]
      },
      command_followup: "one-text-message-submit-on-success",
      pure_api: {
        file: "src/dsh/dsh-message-compat.js",
        source_sha256: "018236676c31a588543e69d09821c53bc1138d14f4520b92ceba0e122cc8de78",
        exports: {
          "@deepseek-ai/dsh-llm": [
            "createUserMessage",
            "createAssistantMessage",
            "createSystemMessage",
            "createToolResultMessage",
            "freezeMessage",
            "contentHasImage",
            "ReasoningEffortId",
            "MessageId",
            "ToolCallId",
            "isAgentLoopRequest",
            "resolveRetryPolicy",
            "boundContextSummary",
            "BlockAssembler",
            "LlmAdapter",
            "LlmError",
            "HarnessError"
          ],
          "@deepseek-ai/dsh-session": [
            "SessionId",
            "SESSION_FORMAT_VERSION",
            "KNOWN_SESSION_EVENT_TYPES",
            "deriveEventMessage"
          ],
          "@deepseek-ai/dsh-system-prompt": [
            "PERSONA_PREFIX_SECTION"
          ],
          "@deepseek-ai/dsh-user-questions": [
            "UserQuestionError"
          ]
        },
        packages: [
          {
            package: "@deepseek-ai/dsh-brand",
            version: "0.2.2-rc.1",
            license: "MIT",
            tarball: "https://registry.npmjs.org/@deepseek-ai/dsh-brand/-/dsh-brand-0.2.2-rc.1.tgz",
            integrity: "sha512-ShGNEmNuEQA+bfkspWC2kGrdbrM4dFNhqlrNHIWsHO+PgVH1KoTKTLSraT1pt0A8YYk/moKE0gL2gY9dNBU+rw==",
            tarball_sha256: "d953cb5e8dcd69be0b0347ce9a3b36421eefa751820cbe909f4a185348ad5530",
            source_file: "lib/index.js",
            source_sha256: "14feb59256b891982b2017d73ed03ee65e2a7365f48e4902a856acb0e52d5eb0",
            excerpts: [
              {
                name: "brandString",
                lines: [
                  20,
                  22
                ],
                sha256: "2f0b62ba6507db54836a99e24d1d219e598b6140e575d2cf5c63d86a18e5e8ac"
              }
            ],
            license_sha256: "ebb4f09972aee8608be255debaf78451a68e95c290f55c240dec2ecfa16ea6be",
            license_text_sha256: "fe195482bb2bddf34ebced7531d6afb11c33fa42f248472736ad9fa9b9eb503b",
            excerpted: true
          },
          {
            package: "@deepseek-ai/dsh-util-crypto",
            version: "0.2.2-rc.1",
            license: "MIT",
            tarball: "https://registry.npmjs.org/@deepseek-ai/dsh-util-crypto/-/dsh-util-crypto-0.2.2-rc.1.tgz",
            integrity: "sha512-I9Nhh3/64HPzjdR/mUt0J534FYHgodMUe0coXtA91+kxGcJQcSHOYouewv4hf0NWw0BuLh5zihTdtldZtobOWA==",
            tarball_sha256: "c9ef0dfed280c83202f1d7bd5d32b1139a92a2fc375da62962ef709c3d1e4a6a",
            source_file: "lib/index.js",
            source_sha256: "640b26c8e5a1156c6c8e8749a22f805c9c0e34444778eb4ee9529be3e88ec862",
            excerpts: [
              {
                name: "randomUUID",
                lines: [
                  27,
                  33
                ],
                sha256: "e6c3b47d5cf366a149204c36d1697e658f61c48bfd96e66ec1c96deec3a8f4e2"
              }
            ],
            license_sha256: "ebb4f09972aee8608be255debaf78451a68e95c290f55c240dec2ecfa16ea6be",
            license_text_sha256: "fe195482bb2bddf34ebced7531d6afb11c33fa42f248472736ad9fa9b9eb503b",
            excerpted: true
          },
          {
            package: "@deepseek-ai/dsh-llm",
            version: "0.2.2-rc.1",
            license: "MIT",
            tarball: "https://registry.npmjs.org/@deepseek-ai/dsh-llm/-/dsh-llm-0.2.2-rc.1.tgz",
            integrity: "sha512-XeEvH+6bpkjx0E2P1B5ZE+WWa+VHp4DimQaJDKNUZEFouqHMuN1B61TIz6IzUquRxa/6X4yJy+qXQ9WwAeMw5w==",
            tarball_sha256: "cbf45039d3ef63e26987de514928a847a8c2d0b049df8fb24c11684e203b05d4",
            source_file: "lib/index.js",
            source_sha256: "8e541fc98a11897706a122fde1db42f8b2a41b3b354ba3fcb932e9a16929ac6a",
            excerpts: [
              {
                name: "createMessage",
                lines: [
                  37,
                  42
                ],
                sha256: "74baa44c9dea1821d97bd4fe592b21baf31f60eaf06962a269fcf2ec88e352ae"
              },
              {
                name: "createUserMessage",
                lines: [
                  59,
                  64
                ],
                sha256: "2c4929c2c18e511aa0fefe216eb50e703191057bb15ba1412ddcfdcc8bfc020f"
              },
              {
                name: "HarnessError declaration",
                lines: [
                  126,
                  126
                ],
                sha256: "d260a23e0a20850d3b623cbeed54626b47d43fa74e000c5d529dc0a341ab63ee"
              },
              {
                name: "HarnessError body",
                lines: [
                  128,
                  134
                ],
                sha256: "30ee24ef29e412b1ab2f0ca89ab600bb0260022d1479d43ca2ad21173b774ccf"
              }
            ],
            license_sha256: "ebb4f09972aee8608be255debaf78451a68e95c290f55c240dec2ecfa16ea6be",
            license_text_sha256: "fe195482bb2bddf34ebced7531d6afb11c33fa42f248472736ad9fa9b9eb503b",
            excerpted: true
          },
          {
            package: "@deepseek-ai/dsh-session",
            version: "0.2.2-rc.1",
            license: "MIT",
            tarball: "https://registry.npmjs.org/@deepseek-ai/dsh-session/-/dsh-session-0.2.2-rc.1.tgz",
            integrity: "sha512-e0zx9HFNn8EyqrymGQS85SjKOyr61//ChTgIVDlCBSZvBB723fuXyi9LiHIIuPTlkgmWJl3gm5J51ebEXew7PQ==",
            tarball_sha256: "b8b1b4a7b9c8efbdbe4c134ed3b18cddf11842b62ad7675c21c05b3afef1cfb5",
            source_file: "lib/index.js",
            source_sha256: "6fad466aa1f7aa64bfa038681ead5721f66c88e9891e25d357d2b8edbccd5494",
            excerpts: [
              {
                name: "SessionId",
                lines: [
                  13,
                  15
                ],
                sha256: "68a5778f0586d4e1c219ce6ae3cec3120a57446bbb91f371b4ba208533f48996"
              }
            ],
            license_sha256: "ebb4f09972aee8608be255debaf78451a68e95c290f55c240dec2ecfa16ea6be",
            license_text_sha256: "fe195482bb2bddf34ebced7531d6afb11c33fa42f248472736ad9fa9b9eb503b",
            excerpted: true
          },
          {
            package: "@deepseek-ai/dsh-system-prompt",
            version: "0.2.2-rc.1",
            license: "MIT",
            tarball: "https://registry.npmjs.org/@deepseek-ai/dsh-system-prompt/-/dsh-system-prompt-0.2.2-rc.1.tgz",
            integrity: "sha512-1p9imdrenPnJTkLb6Coq+ELBDjngblM/YGP1Pa/xf1oisjLHcCoK2n9kkOUTIfgvoFtqWfxZJNZeKef71ZmlrA==",
            tarball_sha256: "5ecb3f2ff2f0c037287c22c1ef917f1ce5cdd4c8055d51da6646ed5a39fe02a9",
            source_file: "lib/index.js",
            source_sha256: "18b692b03bbb717589085f63b126cbcf22963763c5a0565bb3a7a5d254e8e4a7",
            excerpts: [
              {
                name: "PERSONA_PREFIX_SECTION",
                lines: [
                  61,
                  61
                ],
                sha256: "11338254c278626eea6887b9cb5dc94d16f2ab4dae4bd7e555ea608c4b15648f"
              }
            ],
            license_sha256: "ebb4f09972aee8608be255debaf78451a68e95c290f55c240dec2ecfa16ea6be",
            license_text_sha256: "fe195482bb2bddf34ebced7531d6afb11c33fa42f248472736ad9fa9b9eb503b",
            excerpted: true
          },
          {
            package: "@deepseek-ai/dsh-util-values",
            version: "0.4.0-rc.2",
            license: "MIT",
            tarball: "https://registry.npmjs.org/@deepseek-ai/dsh-util-values/-/dsh-util-values-0.4.0-rc.2.tgz",
            integrity: "sha512-/uOwrnp+qd+SD/KYQaxxxiCA+MX89KbFxhcinnCoxBTbTTsxoP50Fa9Y8s88qmug0de/6+duIN7yb35NoCvUBA==",
            tarball_sha256: "2a9ab7433818bb8057b40ded6b9c8f518d90cd067bef48a8ece3c13a53c901df",
            source_file: "lib/index.js",
            source_sha256: "f0a19f9dea540d84f3c6048c35468d6530150d75e507f21aad66aec85f6d255f",
            excerpts: [
              {
                name: "deepFreeze",
                lines: [
                  909,
                  945
                ],
                sha256: "66ee7f28877afa912496ba944a581ac74e7b87390e6a47c4c640d8f477bdc6e2"
              }
            ],
            license_sha256: "ebb4f09972aee8608be255debaf78451a68e95c290f55c240dec2ecfa16ea6be",
            license_text_sha256: "fe195482bb2bddf34ebced7531d6afb11c33fa42f248472736ad9fa9b9eb503b",
            excerpted: false
          },
          {
            package: "@deepseek-ai/dsh-user-questions",
            version: "0.2.2-rc.1",
            license: "MIT",
            tarball: "https://registry.npmjs.org/@deepseek-ai/dsh-user-questions/-/dsh-user-questions-0.2.2-rc.1.tgz",
            integrity: "sha512-COY40boWZ7XEszSvMGZ4CY5ze5ujCdA+Trtqx5C6ioqWzH9e8YbkY7AxyCOadxVO++5zAsqvsAfq65cZUPIMGA==",
            tarball_sha256: "e7c1c38234fea9c0634ec95272bd1005c48ce890d2b935c8442b4ae7fee1b51e",
            source_file: "lib/index.js",
            source_sha256: "69fee77aa57cc43de583d53a4877394c4cf3b5d58b8d7579fd8095c0a015bfbd",
            excerpts: [
              {
                name: "UserQuestionError",
                lines: [
                  430,
                  435
                ],
                sha256: "5d49a4ecdf40039b26824f3575a79820b48ed011f90641870f44fe5a41bf5ced"
              }
            ],
            license_sha256: "ebb4f09972aee8608be255debaf78451a68e95c290f55c240dec2ecfa16ea6be",
            license_text_sha256: "fe195482bb2bddf34ebced7531d6afb11c33fa42f248472736ad9fa9b9eb503b",
            excerpted: true
          }
        ],
        reuse: {
          package: "@deepseek-ai/dsh-util-values",
          version: "0.4.0-rc.2",
          file: "lib/index.js",
          symbol: "deepFreeze",
          lines: [
            909,
            945
          ],
          sha256: "66ee7f28877afa912496ba944a581ac74e7b87390e6a47c4c640d8f477bdc6e2"
        },
        constructor_names: [
          "HarnessError",
          "UserQuestionError"
        ]
      },
      tool_caller_projection: "readonly-id-session-header-cwd",
      session_methods: {
        flush: "invocation-bound-acknowledged-checkpoint-with-host-redaction-policy"
      },
      user_question_methods: {
        ask: "invocation-bound-root-agent-typed-answers-no-wait"
      },
      subagent_methods: {
        getProvider: "spawn-and-fork-descriptors",
        startActivation: "invocation-bound-caller-or-parent-delivery-text-prompt-model-persona-deny-name",
        result: "text-output-typed-stop-reason",
        dispose: "exact-activation"
      },
      agents_methods: {
        create: "invocation-bound-root-caller-child-started-by-first-message"
      },
      system_prompt_methods: {
        section: "child-persona-slot-in-agent-created-only"
      },
      tool_definition_fields: {
        deferLoading: "boolean-presentation-noop-engine-controls-loading",
        guidance: "literal-or-rendered-text-as-a-prompt-section",
        host: "validated-calls-run-on-the-local-host",
        origin: "validated-metadata",
        resolveHost: "asked-before-the-body-and-any-target-refuses-the-call",
        timeoutMs: "aborts-and-fails-the-call"
      }
    };
  }
});

// src/dsh/missing-services.ts
function describeMissingServices(names, { scoped: classifyScoped = true } = {}) {
  const absent = names.filter((name) => !classifyScoped || !PROVIDED_SERVICES.has(name));
  const scoped = names.filter((name) => classifyScoped && PROVIDED_SERVICES.has(name));
  const parts = [];
  if (absent.length > 0) {
    const owned = absent.filter((name) => REFUSED_SERVICES.has(name));
    const reasons = [...new Set(absent.flatMap((name) => UNPROVIDED_REASONS.filter(([matches]) => matches(name)).map(([, reason]) => reason)))];
    parts.push(`${quoted(absent)}, not provided by the Codewhale plugin host in this phase` + (reasons.length > 0 ? ` (${reasons.join("; ")})` : "") + (owned.length > 0 ? `; ${quoted(owned)} belong${owned.length === 1 ? "s" : ""} to the Codewhale core and no reviewed bridge exposes ${owned.length === 1 ? "it" : "them"} yet` : ""));
  }
  if (scoped.length > 0) parts.push(`${quoted(scoped)}, provided by the host but unavailable in this scope`);
  return parts.join("; ");
}
var REFUSED_SERVICES, PROVIDED_SERVICES, UNPROVIDED_REASONS, quoted;
var init_missing_services = __esm({
  "src/dsh/missing-services.ts"() {
    "use strict";
    init_compatibility();
    REFUSED_SERVICES = new Set(compatibility_default.refused_services);
    PROVIDED_SERVICES = new Set(Object.values(compatibility_default.provided_services).flat());
    UNPROVIDED_REASONS = [
      [(name) => name.startsWith("@deepseek-ai/dsh-client-"), "DSH client UI services"]
    ];
    quoted = (names) => names.map((name) => `\`${name}\``).join(", ");
  }
});

// src/dsh/dsh-tools-compat.js
var init_dsh_tools_compat = __esm({
  "src/dsh/dsh-tools-compat.js"() {
    "use strict";
    init_lib3();
    init_dsh_message_compat();
  }
});

// src/shims/core.ts
var init_core = __esm({
  "src/shims/core.ts"() {
    "use strict";
    init_protocol();
    init_json();
    init_rpc();
  }
});

// src/shims/git.ts
import { AsyncLocalStorage as AsyncLocalStorage2 } from "node:async_hooks";
var gitInvocations;
var init_git = __esm({
  "src/shims/git.ts"() {
    "use strict";
    gitInvocations = new AsyncLocalStorage2();
  }
});

// src/shims/shell-hooks.ts
var init_shell_hooks2 = __esm({
  "src/shims/shell-hooks.ts"() {
    "use strict";
  }
});

// src/shims/hooks.ts
var init_hooks = __esm({
  "src/shims/hooks.ts"() {
    "use strict";
    init_json();
  }
});

// src/shims/storage.ts
var STORAGE_LIMITS, MAX_RECORD_BYTES;
var init_storage = __esm({
  "src/shims/storage.ts"() {
    "use strict";
    init_canonical_path();
    init_json();
    STORAGE_LIMITS = Object.freeze({ keyBytes: 128, valueBytes: 128 * 1024, totalBytes: 4 * 1024 * 1024, keys: 1024 });
    MAX_RECORD_BYTES = STORAGE_LIMITS.valueBytes + STORAGE_LIMITS.keyBytes * 6 + 128;
  }
});

// src/shims/avatars.ts
var init_avatars = __esm({
  "src/shims/avatars.ts"() {
    "use strict";
    init_owned();
  }
});

// src/tier.ts
var init_tier = __esm({
  "src/tier.ts"() {
    "use strict";
  }
});

// src/dsh/tool-definition.ts
var MAX_TIMER_MS;
var init_tool_definition = __esm({
  "src/dsh/tool-definition.ts"() {
    "use strict";
    init_protocol();
    init_rpc();
    init_prompt();
    init_dsh_tools_compat();
    MAX_TIMER_MS = 2 ** 31 - 1;
  }
});

// src/shims/commands.ts
var NO_ATTACHMENTS;
var init_commands = __esm({
  "src/shims/commands.ts"() {
    "use strict";
    init_json();
    NO_ATTACHMENTS = Object.freeze([]);
  }
});

// src/root.ts
import { AsyncLocalStorage as AsyncLocalStorage3 } from "node:async_hooks";
var CORDIS_SERVICES, ownerStorage;
var init_root = __esm({
  "src/root.ts"() {
    "use strict";
    init_composition();
    init_agent_presets();
    init_adapters();
    init_agents();
    init_llm();
    init_session_prompt();
    init_protocol();
    init_rpc();
    init_dsh_message_compat();
    init_resolve_hooks();
    init_missing_services();
    init_compatibility();
    init_dsh_tools_compat();
    init_json();
    init_core();
    init_git();
    init_owned();
    init_shell_hooks2();
    init_hooks();
    init_prompt();
    init_storage();
    init_mcp();
    init_avatars();
    init_skills();
    init_tier();
    init_cordis_api();
    init_earlier_line();
    init_tool_definition();
    init_commands();
    CORDIS_SERVICES = new Set(compatibility_default.provided_services.cordis);
    ownerStorage = new AsyncLocalStorage3();
  }
});

// src/dsh/dsh-shims.ts
import { randomBytes as randomBytes2 } from "node:crypto";
import { lstat, mkdir, rename as rename2, rm as rm2, writeFile as writeFile2 } from "node:fs/promises";
import { dirname as dirname4, isAbsolute as isAbsolute6, join as join5, resolve as resolve5 } from "node:path";
function activeDataDir(operation) {
  const owner = ownerStorage.getStore();
  if (!owner || typeof owner.dataDir !== "string" || owner.dataDir.length === 0) {
    throw new Error(`${operation} requires an active plugin owner with a scoped dataDir`);
  }
  return canonicalPath(owner.dataDir);
}
function assertNoEscapingAncestor(dataRoot, target, operation) {
  let current2 = target;
  while (current2.length >= dataRoot.length) {
    if (current2 === dataRoot) break;
    try {
      const canonical = canonicalPath(current2);
      const key = insideKey(dataRoot, current2);
      if (key === void 0 || key === "") {
        if (canonical !== dataRoot) {
          throw new Error(`${operation} refused symlink escaping plugin dataDir`);
        }
        break;
      }
      if (!unlinkedKeyMatches(dataRoot, key, canonical)) {
        throw new Error(`${operation} refused symlink escaping plugin dataDir`);
      }
      break;
    } catch (error) {
      if (error?.code === "ENOENT") {
        const next = dirname4(current2);
        if (next === current2) break;
        current2 = next;
        continue;
      }
      throw error;
    }
  }
}
function confinePathToDataDir(targetPath, operation) {
  if (typeof targetPath !== "string" || targetPath.length === 0 || /[\x00-\x1f\x7f]/.test(targetPath)) {
    throw new TypeError(`${operation} requires a valid file path string`);
  }
  const dataRoot = activeDataDir(operation);
  const resolved = isAbsolute6(targetPath) ? resolve5(targetPath) : resolve5(dataRoot, targetPath);
  const rel = insideKey(dataRoot, resolved);
  if (rel === void 0 || rel === "") {
    throw new Error(`${operation} refused path outside plugin dataDir`);
  }
  assertNoEscapingAncestor(dataRoot, dirname4(resolved), operation);
  return resolved;
}
function credentialRef2(value) {
  if (typeof value !== "string") {
    throw new TypeError("credentialRef requires a non-empty string");
  }
  const trimmed = value.trim();
  if (trimmed.length === 0 || trimmed.length > MAX_CREDENTIAL_REF_LEN || /[\x00-\x1f\x7f]/.test(trimmed)) {
    throw new TypeError("credentialRef requires a bounded printable string");
  }
  return trimmed;
}
async function resolveCredential(ctx, ref2) {
  if (!ctx?.credentials || typeof ctx.credentials.resolve !== "function") return void 0;
  return ctx.credentials.resolve(credentialRef2(ref2));
}
async function describeCredential(ctx, ref2) {
  if (!ctx?.credentials || typeof ctx.credentials.describe !== "function") return void 0;
  return ctx.credentials.describe(credentialRef2(ref2));
}
function settingsNamespace(name) {
  if (typeof name !== "string" || name.trim().length === 0 || name.length > 128) {
    throw new TypeError("settingsNamespace requires a non-empty string");
  }
  return name.trim();
}
function installSettingsSection(ctx, ns, _section) {
  settingsNamespace(ns);
  void ctx?.settings;
  return () => void 0;
}
function resolveDshHome(...segments) {
  const dataRoot = activeDataDir("resolveDshHome");
  if (segments.length === 0) return dataRoot;
  for (const seg of segments) {
    if (typeof seg !== "string" || seg.includes("\0") || isAbsolute6(seg)) {
      throw new Error("resolveDshHome refused absolute or invalid path segment");
    }
  }
  const target = resolve5(dataRoot, ...segments);
  const rel = insideKey(dataRoot, target);
  if (rel === void 0) {
    throw new Error("resolveDshHome refused path escaping plugin dataDir");
  }
  if (rel !== "") {
    assertNoEscapingAncestor(dataRoot, target, "resolveDshHome");
  }
  return target;
}
async function withFileLock(targetPath, fn) {
  const confined = confinePathToDataDir(targetPath, "withFileLock");
  const prev = fileLocks.get(confined) ?? Promise.resolve();
  let release;
  const current2 = new Promise((res) => {
    release = res;
  });
  const chain = prev.then(() => current2);
  fileLocks.set(confined, chain);
  await prev;
  try {
    return await fn();
  } finally {
    release();
    if (fileLocks.get(confined) === chain) {
      fileLocks.delete(confined);
    }
  }
}
async function writeFileAtomic(targetPath, data2, options) {
  const dataRoot = activeDataDir("writeFileAtomic");
  const confined = confinePathToDataDir(targetPath, "writeFileAtomic");
  const bytes = typeof data2 === "string" ? Buffer.from(data2, options?.encoding ?? "utf8") : Buffer.from(data2.buffer, data2.byteOffset, data2.byteLength);
  if (bytes.byteLength > MAX_ATOMIC_WRITE_BYTES) {
    throw new RangeError(`writeFileAtomic exceeds the ${MAX_ATOMIC_WRITE_BYTES} byte limit`);
  }
  try {
    const existing = await lstat(confined);
    if (existing.isSymbolicLink()) {
      throw new Error("writeFileAtomic refused symlink target");
    }
  } catch (error) {
    if (error?.code !== "ENOENT") throw error;
  }
  const parent = dirname4(confined);
  await mkdir(parent, { recursive: true });
  const canonicalParent = canonicalPath(parent);
  const parentKey = insideKey(dataRoot, parent);
  if (parentKey === void 0 || (parentKey === "" ? canonicalParent !== dataRoot : !unlinkedKeyMatches(dataRoot, parentKey, canonicalParent))) {
    throw new Error("writeFileAtomic refused symlink escaping plugin dataDir");
  }
  const tmpPath = join5(canonicalParent, `.cw-atomic-${process.pid}-${randomBytes2(8).toString("hex")}.tmp`);
  try {
    await writeFile2(tmpPath, bytes, {
      flag: "wx",
      ...options?.mode !== void 0 ? { mode: options.mode } : {}
    });
    await rename2(tmpPath, confined);
  } catch (error) {
    await rm2(tmpPath, { force: true }).catch(() => void 0);
    throw error;
  }
}
function isModelInvocable(skill) {
  if (!skill || typeof skill !== "object") return false;
  const s = skill;
  if (s.disableModelInvocation === true || s.modelInvocable === false) return false;
  return true;
}
function isUserInvocable(skill) {
  if (!skill || typeof skill !== "object") return false;
  const s = skill;
  if (s.userInvocable === false) return false;
  return true;
}
function parseSkillFrontmatter(markdown) {
  if (typeof markdown !== "string") return { frontmatter: {}, body: "" };
  const match = /^---\r?\n([\s\S]*?)\r?\n---\r?\n?([\s\S]*)$/.exec(markdown);
  if (!match) return { frontmatter: {}, body: markdown };
  const frontmatter = {};
  for (const line of match[1].split(/\r?\n/)) {
    const idx = line.indexOf(":");
    if (idx <= 0) continue;
    const key = line.slice(0, idx).trim();
    const val = line.slice(idx + 1).trim().replace(/^["']|["']$/g, "");
    if (key) frontmatter[key] = val;
  }
  return { frontmatter, body: match[2] };
}
function renderSkillContent(skill, args) {
  const raw = typeof skill === "string" ? skill : skill && typeof skill === "object" && typeof skill.content === "string" ? skill.content : "";
  const { body } = parseSkillFrontmatter(raw);
  if (typeof args !== "string" || args.length === 0) return body;
  return body.replaceAll("$ARGUMENTS", args);
}
function WorkspaceId(id) {
  return id;
}
function EnvironmentId(id) {
  return id;
}
function isSurfaceEligibleType(type) {
  return typeof type === "string" && (type === "message/user" || type === "message/assistant" || type === "tool/call" || type === "tool/result");
}
function foldSurface(events) {
  if (!Array.isArray(events)) return [];
  return events.filter((event) => event && typeof event === "object" && isSurfaceEligibleType(event.type));
}
function foldSubagentDescriptor(events) {
  const out = { status: "idle", count: 0 };
  if (!Array.isArray(events)) return out;
  for (const ev of events) {
    if (!ev || typeof ev !== "object") continue;
    if (ev.type === "subagent/start") {
      if (ev.data?.mode === "continuable" && typeof ev.data.label === "string") {
        out.mode = ev.data.mode;
        out.label = ev.data.label;
        out.agentProvider = ev.data.agentProvider;
        out.agentModel = ev.data.agentModel;
      }
      out.status = "running";
      out.count = out.count + 1;
    } else if (ev.type === "subagent/end") {
      out.status = "completed";
    }
  }
  return out;
}
function snapshotSubagentDescriptor(descriptor2) {
  if (!descriptor2 || typeof descriptor2 !== "object") return { status: "idle" };
  return structuredClone(descriptor2);
}
function assembleContextFor(messages = []) {
  return Array.isArray(messages) ? [...messages] : [];
}
function installModelSelection(_ctx, _options) {
  return () => void 0;
}
function getDshRuntimeVersion() {
  return compatibility_default.target_dsh_version;
}
function loadProfileDirectory() {
  throw new RpcError(ErrorCode.NotAvailable, "dsh-app-boot profile directory loading is not available in Codewhale");
}
function resolveBundleDir() {
  throw new RpcError(ErrorCode.NotAvailable, "dsh-app-boot bundle resolution is not available in Codewhale");
}
async function createRuntimeResolution() {
  throw new RpcError(ErrorCode.NotAvailable, "dsh-app-boot runtime resolution is not available in Codewhale");
}
var MAX_CREDENTIAL_REF_LEN, MAX_ATOMIC_WRITE_BYTES, dshCredentialsModule, dshSettingsModule, dshHomePathsModule, fileLocks, dshAtomicWriteModule, BUNDLED_SKILL_RANK, dshSkillModule, Remote, TypertRemoteService, dshTypertProtocolModule, dshWorkspaceModule, dshSessionSurfaceModule, SubagentError, dshSubagentModule, dshAgentModule, dshAppBootModule;
var init_dsh_shims = __esm({
  "src/dsh/dsh-shims.ts"() {
    "use strict";
    init_lib2();
    init_protocol();
    init_root();
    init_rpc();
    init_canonical_path();
    init_compatibility();
    init_settings();
    init_dsh_message_compat();
    MAX_CREDENTIAL_REF_LEN = 256;
    MAX_ATOMIC_WRITE_BYTES = 16 * 1024 * 1024;
    dshCredentialsModule = Object.freeze({
      credentialRef: credentialRef2,
      resolveCredential,
      describeCredential
    });
    dshSettingsModule = Object.freeze({
      SettingsConflictError,
      settingsNamespace,
      installSettingsSection,
      default: Object.freeze({
        SettingsConflictError,
        settingsNamespace,
        installSettingsSection
      })
    });
    dshHomePathsModule = Object.freeze({
      resolveDshHome,
      resolveDshPath: resolveDshHome
    });
    fileLocks = /* @__PURE__ */ new Map();
    dshAtomicWriteModule = Object.freeze({
      writeFileAtomic,
      withFileLock
    });
    BUNDLED_SKILL_RANK = 100;
    dshSkillModule = Object.freeze({
      BUNDLED_SKILL_RANK,
      isModelInvocable,
      isUserInvocable,
      parseSkillFrontmatter,
      renderSkillContent
    });
    Remote = Object.freeze({
      strictCodec(typeSymbol, schema4) {
        return Object.freeze({
          mode: "strict",
          typeSymbol,
          create: () => schema4,
          schema: schema4
        });
      },
      jsonParameter(name, typeSymbol, schema4, acceptsUndefined = false) {
        return Object.freeze({
          name,
          wire: name,
          source: "json",
          codec: Remote.strictCodec(typeSymbol, schema4),
          ...acceptsUndefined ? { acceptsUndefined: true } : {}
        });
      },
      descriptor(def) {
        return Object.freeze({ ...def });
      }
    });
    TypertRemoteService = class extends Service {
      descriptors;
      constructor(ctx, name, descriptors = []) {
        super(ctx, name);
        this.descriptors = Object.freeze([...descriptors]);
      }
      getDescriptors() {
        return this.descriptors;
      }
    };
    dshTypertProtocolModule = Object.freeze({
      Remote,
      TypertRemoteService
    });
    dshWorkspaceModule = Object.freeze({
      WorkspaceId,
      EnvironmentId
    });
    dshSessionSurfaceModule = Object.freeze({
      foldSurface,
      isSurfaceEligibleType
    });
    SubagentError = class extends HarnessError {
      constructor(message, code = "SUBAGENT_ERROR", options) {
        super(message, code, options);
        this.name = "SubagentError";
      }
    };
    dshSubagentModule = Object.freeze({
      SubagentError,
      foldSubagentDescriptor,
      snapshotSubagentDescriptor
    });
    dshAgentModule = Object.freeze({
      assembleContextFor,
      installModelSelection
    });
    dshAppBootModule = Object.freeze({
      getDshRuntimeVersion,
      loadProfileDirectory,
      resolveBundleDir,
      createRuntimeResolution
    });
  }
});

// src/dsh/resolve-hooks.ts
import { fileURLToPath as fileURLToPath4, pathToFileURL as pathToFileURL5 } from "node:url";
import { resolve as resolve6, isAbsolute as isAbsolute7, dirname as dirname5 } from "node:path";
function packageName(specifier) {
  const parts = specifier.split("/");
  return specifier.startsWith("@") ? parts.slice(0, 2).join("/") : parts[0];
}
function classifySpecifier(specifier) {
  if (specifier.startsWith(".") || specifier.startsWith("/") || specifier.includes(":")) return null;
  if (Object.hasOwn(SINGLETONS, specifier)) return SINGLETONS[specifier];
  const name = packageName(specifier);
  if (Object.hasOwn(SINGLETONS, name)) {
    if (specifier !== name) throw new UnsupportedPeerError(specifier);
    return SINGLETONS[name];
  }
  if (name.startsWith("@deepseek-ai/dsh-") || name.startsWith("@deepseek-ai/cordis-")) {
    throw new UnsupportedPeerError(name);
  }
  return null;
}
function explainImportError(error) {
  const match = error instanceof Error ? /Cannot find package '([^']+)'/.exec(error.message) : null;
  if (!match) return error;
  try {
    classifySpecifier(match[1]);
  } catch (unsupported) {
    return unsupported;
  }
  return error;
}
function keyIn(closure, path2) {
  const canonical = insideKey(closure.canonicalRoot, path2);
  if (canonical !== void 0) return canonical;
  for (const root of closure.rawRoots) {
    const raw = insideKey(root, path2);
    if (raw !== void 0) return raw;
  }
}
function admitReviewedClosure(baseUrl, files) {
  const rawRoot = resolve6(fileURLToPath4(baseUrl));
  const canonicalRoot = canonicalPath(rawRoot);
  const id = pathKey(canonicalRoot);
  const accepted = /* @__PURE__ */ Object.create(null);
  const keys = Object.keys(files);
  if (keys.length > 16384) throw new Error("reviewed composition closure exceeds its file limit");
  for (const key of keys) {
    if (!key || key.split("/").some((part) => !part || part === "." || part === "..") || key.includes("\\") || key.includes(":") || isAbsolute7(key) || !/^[a-f0-9]{64}$/.test(files[key])) throw new Error("invalid reviewed composition closure file");
    accepted[key] = files[key];
  }
  const existing = reviewedClosures.get(id);
  if (existing) {
    if (Object.keys(existing.files).length !== keys.length || keys.some((key) => existing.files[key] !== accepted[key])) throw new Error("the same composition root carries different file receipts");
    existing.refs++;
    existing.rawRoots.add(rawRoot);
  } else reviewedClosures.set(id, { files: Object.freeze(accepted), refs: 1, canonicalRoot, rawRoots: /* @__PURE__ */ new Set([rawRoot]) });
  let disposed = false;
  return () => {
    if (disposed) return;
    disposed = true;
    const current2 = reviewedClosures.get(id);
    if (current2 && --current2.refs === 0) reviewedClosures.delete(id);
  };
}
async function importReviewedModule(baseUrl, path2) {
  const rawRoot = resolve6(fileURLToPath4(baseUrl));
  const id = pathKey(canonicalPath(rawRoot));
  const receipt = reviewedClosures.get(id);
  if (!receipt) throw new Error("composition module closure is no longer admitted");
  const entry = resolve6(rawRoot, path2);
  const admitted = closureAt(pathToFileURL5(entry).href);
  if (!admitted || admitted.root !== id || !(admitted.path in receipt.files)) throw new Error("composition module is absent from reviewed closure");
  return import(pathToFileURL5(entry).href);
}
function closureAt(url) {
  if (!url?.startsWith("file:")) return;
  const path2 = resolve6(fileURLToPath4(url));
  for (const [root, receipt] of reviewedClosures) {
    const inside = keyIn(receipt, path2);
    if (inside !== void 0) return { root, receipt, path: inside };
  }
}
var SINGLETONS, UnsupportedPeerError, reviewedClosures;
var init_resolve_hooks = __esm({
  "src/dsh/resolve-hooks.ts"() {
    "use strict";
    init_canonical_path();
    init_runtime();
    init_bun_closure();
    init_dsh_message_compat();
    init_dsh_shims();
    init_compatibility();
    SINGLETONS = compatibility_default.module_singletons;
    UnsupportedPeerError = class extends Error {
      constructor(specifier) {
        super(`requires \`${specifier}\`, which the Codewhale plugin host does not provide`);
        this.specifier = specifier;
        this.name = "UnsupportedPeerError";
      }
      specifier;
    };
    reviewedClosures = /* @__PURE__ */ new Map();
  }
});

// node_modules/@deepseek-ai/schemastery/lib/index.mjs
function mergeDesc(original, messages) {
  const result = typeof original === "string" ? { "": original } : { ...original };
  for (const locale in messages) {
    const value = messages[locale];
    if (value?.$description || value?.$desc) result[locale] = value.$description || value.$desc;
    else if (typeof value === "string") result[locale] = value;
  }
  return result;
}
function getInner(value) {
  return value?.$value ?? value?.$inner;
}
function extractKeys(data2) {
  return filterKeys(data2 ?? {}, (key) => !key.startsWith("$"));
}
function validateVolatileSchema(schema4, path2 = [], blocked = false, seen = /* @__PURE__ */ new Map()) {
  const states = seen.get(schema4) ?? /* @__PURE__ */ new Set();
  if (states.has(blocked)) return;
  states.add(blocked);
  seen.set(schema4, states);
  if (schema4.meta?.volatile && blocked) throw new ValidationError3("volatile fields require a fixed object path without an enclosing volatile field", { path: path2 });
  const nested = blocked || !!schema4.meta?.volatile;
  if (schema4.dict) for (const [key, child] of Object.entries(schema4.dict)) validateVolatileSchema(child, [...path2, key], nested, seen);
  if (schema4.sKey) validateVolatileSchema(schema4.sKey, [...path2, "<key>"], true, seen);
  if (schema4.inner && (schema4.type !== "lazy" || schema4.inner[kSchema])) validateVolatileSchema(schema4.inner, [...path2, "*"], true, seen);
  if (schema4.list) for (let index = 0; index < schema4.list.length; index++) validateVolatileSchema(schema4.list[index], [...path2, String(index)], true, seen);
}
function checkWithinRange(data2, meta, description, options, skipMin = false) {
  const { max = Infinity, min = -Infinity } = meta;
  if (data2 > max) throw new ValidationError3(`expected ${description} <= ${max} but got ${data2}`, options);
  if (data2 < min && !skipMin) throw new ValidationError3(`expected ${description} >= ${min} but got ${data2}`, options);
}
function decimalShift(data2, digits) {
  const str = data2.toString();
  if (str.includes("e")) return data2 * Math.pow(10, digits);
  const index = str.indexOf(".");
  if (index === -1) return data2 * Math.pow(10, digits);
  const frac = str.slice(index + 1);
  const integer = str.slice(0, index);
  if (frac.length <= digits) return +(integer + frac.padEnd(digits, "0"));
  return +(integer + frac.slice(0, digits) + "." + frac.slice(digits));
}
function isMultipleOf(data2, min, step) {
  step = Math.abs(step);
  if (!/^\d+\.\d+$/.test(step.toString())) return (data2 - min) % step === 0;
  const index = step.toString().indexOf(".");
  const digits = step.toString().slice(index + 1).length;
  return Math.abs(decimalShift(data2, digits) - decimalShift(min, digits)) % decimalShift(step, digits) === 0;
}
function property(data2, key, schema4, options) {
  try {
    const [value, adapted] = Schema2.resolve(data2[key], schema4, {
      ...options,
      path: [...options.path || [], key]
    });
    if (adapted !== void 0) data2[key] = adapted;
    return value;
  } catch (e) {
    if (!options?.autofix) throw e;
    delete data2[key];
    return schema4.meta.volatile ? createVolatile(schema4.meta.default) : schema4.meta.default;
  }
}
function merge3(result, data2) {
  for (const key in data2) {
    if (key in result) continue;
    result[key] = data2[key];
  }
}
function defineMethod(name, keys, format) {
  formatters[name] = format;
  Object.assign(Schema2, { [name](...args) {
    const schema4 = new Schema2({ type: name });
    keys.forEach((key, index) => {
      switch (key) {
        case "sKey":
          schema4.sKey = args[index] ?? Schema2.string();
          break;
        case "inner":
          schema4.inner = Schema2.from(args[index]);
          break;
        case "list":
          schema4.list = args[index].map(Schema2.from);
          break;
        case "dict":
          schema4.dict = mapValues(args[index], Schema2.from);
          break;
        case "bits":
          schema4.bits = {};
          for (const key2 in args[index]) {
            if (typeof args[index][key2] !== "number") continue;
            schema4.bits[key2] = args[index][key2];
          }
          break;
        case "callback": {
          const callback = schema4.callback = args[index];
          callback["toJSON"] ||= () => callback.toString();
          break;
        }
        case "constructor": {
          const constructor = schema4.constructor = args[index];
          if (typeof constructor === "function") constructor["toJSON"] ||= () => constructor["name"];
          break;
        }
        default:
          schema4[key] = args[index];
      }
    });
    if (name === "object" || name === "dict") schema4.meta.default = {};
    else if (name === "array" || name === "tuple") schema4.meta.default = [];
    else if (name === "bitset") schema4.meta.default = 0;
    return schema4;
  } });
}
var kSchema, kValidationError2, ValidationError3, Schema2, resolvers, checkedVolatile, formatters;
var init_lib4 = __esm({
  "node_modules/@deepseek-ai/schemastery/lib/index.mjs"() {
    init_lib();
    kSchema = /* @__PURE__ */ Symbol.for("schemastery");
    kValidationError2 = /* @__PURE__ */ Symbol.for("ValidationError");
    globalThis.__schemastery_index__ ??= 0;
    globalThis.__schemastery_refs__ = void 0;
    ValidationError3 = class extends TypeError {
      options;
      name = "ValidationError";
      constructor(message, options) {
        let prefix = "$";
        for (const segment of options.path || []) if (typeof segment === "string") prefix += "." + segment;
        else if (typeof segment === "number") prefix += "[" + segment + "]";
        else if (typeof segment === "symbol") prefix += `[Symbol(${segment.toString()})]`;
        if (prefix.startsWith(".")) prefix = prefix.slice(1);
        super((prefix === "$" ? "" : `${prefix} `) + message);
        this.options = options;
      }
      static is(error) {
        return !!error?.[kValidationError2];
      }
    };
    Object.defineProperty(ValidationError3.prototype, kValidationError2, { value: true });
    Schema2 = function(options) {
      const schema4 = function(data2, options2 = {}) {
        return Schema2.resolve(data2, schema4, options2)[0];
      };
      if (options.refs) {
        const refs = mapValues(options.refs, (options2) => new Schema2(options2));
        const getRef = (uid) => refs[uid];
        for (const key in refs) {
          const options2 = refs[key];
          options2.sKey = getRef(options2.sKey);
          options2.inner = getRef(options2.inner);
          options2.list = options2.list && options2.list.map(getRef);
          options2.dict = options2.dict && mapValues(options2.dict, getRef);
        }
        return refs[options.uid];
      }
      Object.assign(schema4, options);
      if (typeof schema4.callback === "string") try {
        schema4.callback = new Function("return " + schema4.callback)();
      } catch {
      }
      Object.defineProperty(schema4, "uid", { value: globalThis.__schemastery_index__++ });
      Object.setPrototypeOf(schema4, Schema2.prototype);
      schema4.meta ||= {};
      schema4.toString = schema4.toString.bind(schema4);
      return schema4;
    };
    Schema2.prototype = Object.create(Function.prototype);
    Schema2.prototype[kSchema] = true;
    Object.defineProperty(Schema2.prototype, "~standard", { get() {
      return {
        version: 1,
        vendor: "schemastery",
        validate: (value) => {
          try {
            return { value: Schema2.resolve(value, this, {})[0] };
          } catch (error) {
            if (ValidationError3.is(error)) return { issues: [{
              message: error.message,
              path: error.options.path
            }] };
            throw error;
          }
        }
      };
    } });
    Schema2.ValidationError = ValidationError3;
    Schema2.prototype.toJSON = function toJSON() {
      if (globalThis.__schemastery_refs__) {
        globalThis.__schemastery_refs__[this.uid] ??= JSON.parse(JSON.stringify({ ...this }));
        return this.uid;
      }
      globalThis.__schemastery_refs__ = { [this.uid]: { ...this } };
      globalThis.__schemastery_refs__[this.uid] = JSON.parse(JSON.stringify({ ...this }));
      const result = {
        uid: this.uid,
        refs: globalThis.__schemastery_refs__
      };
      globalThis.__schemastery_refs__ = void 0;
      return result;
    };
    Schema2.prototype.set = function set2(key, value) {
      this.dict[key] = value;
      return this;
    };
    Schema2.prototype.push = function push(value) {
      this.list.push(value);
      return this;
    };
    Schema2.prototype.i18n = function i18n(messages) {
      const schema4 = Schema2(this);
      const desc = mergeDesc(schema4.meta.description, messages);
      if (Object.keys(desc).length) schema4.meta.description = desc;
      if (schema4.dict) schema4.dict = mapValues(schema4.dict, (inner, key) => {
        return inner.i18n(mapValues(messages, (data2) => getInner(data2)?.[key] ?? data2?.[key]));
      });
      if (schema4.list) schema4.list = schema4.list.map((inner, index) => {
        return inner.i18n(mapValues(messages, (data2 = {}) => {
          if (Array.isArray(getInner(data2))) return getInner(data2)[index];
          if (Array.isArray(data2)) return data2[index];
          return extractKeys(data2);
        }));
      });
      if (schema4.inner) schema4.inner = schema4.inner.i18n(mapValues(messages, (data2) => {
        if (getInner(data2)) return getInner(data2);
        return extractKeys(data2);
      }));
      if (schema4.sKey) schema4.sKey = schema4.sKey.i18n(mapValues(messages, (data2) => data2?.$key));
      return schema4;
    };
    Schema2.prototype.extra = function extra(key, value) {
      const schema4 = Schema2(this);
      schema4.meta = {
        ...schema4.meta,
        [key]: value
      };
      return schema4;
    };
    for (const key of [
      "required",
      "disabled",
      "collapse",
      "hidden",
      "loose"
    ]) Object.assign(Schema2.prototype, { [key](value = true) {
      const schema4 = Schema2(this);
      schema4.meta = {
        ...schema4.meta,
        [key]: value
      };
      return schema4;
    } });
    Schema2.prototype.deprecated = function deprecated() {
      const schema4 = Schema2(this);
      schema4.meta.badges ||= [];
      schema4.meta.badges.push({
        text: "deprecated",
        type: "danger"
      });
      return schema4;
    };
    Schema2.prototype.experimental = function experimental() {
      const schema4 = Schema2(this);
      schema4.meta.badges ||= [];
      schema4.meta.badges.push({
        text: "experimental",
        type: "warning"
      });
      return schema4;
    };
    Schema2.prototype.pattern = function pattern(regexp) {
      const schema4 = Schema2(this);
      const pattern2 = pick(regexp, ["source", "flags"]);
      schema4.meta = {
        ...schema4.meta,
        pattern: pattern2
      };
      return schema4;
    };
    Schema2.prototype.simplify = function simplify(value) {
      if (isVolatile(value)) value = value.get();
      if (deepEqual(value, this.meta.default, this.type === "dict")) return null;
      if (isNullable(value)) return value;
      if (this.type === "object" || this.type === "dict") {
        const result = {};
        for (const key in value) {
          const item = (this.type === "object" ? this.dict[key] : this.inner)?.simplify(value[key]);
          if (this.type === "dict" || !isNullable(item)) result[key] = item;
        }
        if (deepEqual(result, this.meta.default, this.type === "dict")) return null;
        return result;
      } else if (this.type === "array" || this.type === "tuple") {
        const result = [];
        value.forEach((value2, index) => {
          const schema4 = this.type === "array" ? this.inner : this.list[index];
          const item = schema4 ? schema4.simplify(value2) : value2;
          result.push(item);
        });
        return result;
      } else if (this.type === "intersect") {
        const result = {};
        for (const item of this.list) Object.assign(result, item.simplify(value));
        return result;
      } else if (this.type === "union") for (const schema4 of this.list) try {
        Schema2.resolve(value, schema4, {});
        return schema4.simplify(value);
      } catch {
      }
      return value;
    };
    Schema2.prototype.toString = function toString2(inline) {
      return formatters[this.type]?.(this, inline) ?? `Schema<${this.type}>`;
    };
    Schema2.prototype.role = function role(role, extra2) {
      const schema4 = Schema2(this);
      schema4.meta = {
        ...schema4.meta,
        role,
        extra: extra2
      };
      return schema4;
    };
    for (const key of [
      "default",
      "link",
      "comment",
      "description",
      "max",
      "min",
      "step"
    ]) Object.assign(Schema2.prototype, { [key](value) {
      const schema4 = Schema2(this);
      schema4.meta = {
        ...schema4.meta,
        [key]: value
      };
      return schema4;
    } });
    Schema2.prototype.volatile = function volatile() {
      if (this.meta.volatile) throw new TypeError("volatile schema is already wrapped");
      return this.extra("volatile", true);
    };
    resolvers = {};
    checkedVolatile = /* @__PURE__ */ Symbol("checked-volatile-schema");
    Schema2.extend = function extend2(type, resolve9) {
      resolvers[type] = resolve9;
    };
    Schema2.resolve = function resolve7(data2, schema4, options = {}, strict = false) {
      if (!schema4) return [data2];
      if (!options[checkedVolatile]) {
        validateVolatileSchema(schema4, options.path);
        options = {
          ...options,
          [checkedVolatile]: true
        };
      }
      if (schema4.meta?.volatile) {
        const inner = Schema2(schema4);
        inner.meta = {
          ...schema4.meta,
          volatile: false
        };
        const [value, adapted] = Schema2.resolve(data2, inner, options, strict);
        try {
          return [createVolatile(value), adapted];
        } catch (error) {
          throw new ValidationError3(error instanceof Error ? error.message : String(error), options);
        }
      }
      if (options.ignore?.(data2, schema4)) return [data2];
      if (isNullable(data2) && schema4.type !== "lazy") {
        if (schema4.meta.required) throw new ValidationError3(`missing required value`, options);
        let current2 = schema4;
        let fallback = schema4.meta.default;
        while (current2?.type === "intersect" && isNullable(fallback)) {
          current2 = current2.list[0];
          fallback = current2?.meta.default;
        }
        if (isNullable(fallback)) return [data2];
        data2 = clone(fallback);
      }
      const callback = resolvers[schema4.type];
      if (!callback) throw new ValidationError3(`unsupported type "${schema4.type}"`, options);
      try {
        return callback(data2, schema4, options, strict);
      } catch (error) {
        if (!schema4.meta.loose) throw error;
        return [schema4.meta.default];
      }
    };
    Schema2.from = function from(source) {
      if (isNullable(source)) return Schema2.any();
      else if ([
        "string",
        "number",
        "boolean"
      ].includes(typeof source)) return Schema2.const(source).required();
      else if (source[kSchema]) return source;
      else if (typeof source === "function") switch (source) {
        case String:
          return Schema2.string().required();
        case Number:
          return Schema2.number().required();
        case Boolean:
          return Schema2.boolean().required();
        case Function:
          return Schema2.function().required();
        default:
          return Schema2.is(source).required();
      }
      else throw new TypeError(`cannot infer schema from ${source}`);
    };
    Schema2.lazy = function lazy(builder) {
      const toJSON2 = () => {
        if (!schema4.inner[kSchema]) {
          schema4.inner = schema4.builder();
          schema4.inner.meta = {
            ...schema4.meta,
            ...schema4.inner.meta
          };
        }
        return schema4.inner.toJSON();
      };
      const schema4 = new Schema2({
        type: "lazy",
        builder,
        inner: { toJSON: toJSON2 }
      });
      return schema4;
    };
    Schema2.natural = function natural() {
      return Schema2.number().step(1).min(0);
    };
    Schema2.percent = function percent() {
      return Schema2.number().step(0.01).min(0).max(1).role("slider");
    };
    Schema2.date = function date() {
      return Schema2.union([Schema2.is(Date), Schema2.transform(Schema2.string().role("datetime"), (value, options) => {
        const date2 = new Date(value);
        if (isNaN(+date2)) throw new ValidationError3(`invalid date "${value}"`, options);
        return date2;
      }, true)]);
    };
    Schema2.regExp = function regExp(flag = "") {
      return Schema2.union([Schema2.is(RegExp), Schema2.transform(Schema2.string().role("regexp", { flag }), (value, options) => {
        try {
          return new RegExp(value, flag);
        } catch (e) {
          throw new ValidationError3(e.message, options);
        }
      }, true)]);
    };
    Schema2.arrayBuffer = function arrayBuffer(encoding) {
      return Schema2.union([
        Schema2.is(ArrayBuffer),
        Schema2.is(SharedArrayBuffer),
        Schema2.transform(Schema2.any(), (value, options) => {
          if (Binary.isSource(value)) return Binary.fromSource(value);
          throw new ValidationError3(`expected ArrayBufferSource but got ${value}`, options);
        }, true),
        ...encoding ? [Schema2.transform(Schema2.string(), (value, options) => {
          try {
            return encoding === "base64" ? Binary.fromBase64(value) : Binary.fromHex(value);
          } catch (e) {
            throw new ValidationError3(e.message, options);
          }
        }, true)] : []
      ]);
    };
    Schema2.extend("lazy", (data2, schema4, options, strict) => {
      if (!schema4.inner[kSchema]) {
        schema4.inner = schema4.builder();
        schema4.inner.meta = {
          ...schema4.meta,
          ...schema4.inner.meta
        };
        validateVolatileSchema(schema4.inner, options.path, true);
      }
      return Schema2.resolve(data2, schema4.inner, options, strict);
    });
    Schema2.extend("any", (data2) => {
      return [data2];
    });
    Schema2.extend("never", (data2, _, options) => {
      throw new ValidationError3(`expected nullable but got ${data2}`, options);
    });
    Schema2.extend("const", (data2, { value }, options) => {
      if (deepEqual(data2, value)) return [value];
      throw new ValidationError3(`expected ${value} but got ${data2}`, options);
    });
    Schema2.extend("string", (data2, { meta }, options) => {
      if (typeof data2 !== "string") throw new ValidationError3(`expected string but got ${data2}`, options);
      if (meta.pattern) {
        const regexp = new RegExp(meta.pattern.source, meta.pattern.flags);
        if (!regexp.test(data2)) throw new ValidationError3(`expect string to match regexp ${regexp}`, options);
      }
      checkWithinRange(data2.length, meta, "string length", options);
      return [data2];
    });
    Schema2.extend("number", (data2, { meta }, options) => {
      if (typeof data2 !== "number") throw new ValidationError3(`expected number but got ${data2}`, options);
      checkWithinRange(data2, meta, "number", options);
      const { step } = meta;
      if (step && !isMultipleOf(data2, meta.min ?? 0, step)) throw new ValidationError3(`expected number multiple of ${step} but got ${data2}`, options);
      return [data2];
    });
    Schema2.extend("boolean", (data2, _, options) => {
      if (typeof data2 === "boolean") return [data2];
      throw new ValidationError3(`expected boolean but got ${data2}`, options);
    });
    Schema2.extend("bitset", (data2, { bits, meta }, options) => {
      let value = 0, keys = [];
      if (typeof data2 === "number") {
        value = data2;
        for (const key in bits) if (data2 & bits[key]) keys.push(key);
      } else if (Array.isArray(data2)) {
        keys = data2;
        for (const key of keys) {
          if (typeof key !== "string") throw new ValidationError3(`expected string but got ${key}`, options);
          if (key in bits) value |= bits[key];
        }
      } else throw new ValidationError3(`expected number or array but got ${data2}`, options);
      if (value === meta.default) return [value];
      return [value, keys];
    });
    Schema2.extend("function", (data2, _, options) => {
      if (typeof data2 === "function") return [data2];
      throw new ValidationError3(`expected function but got ${data2}`, options);
    });
    Schema2.extend("is", (data2, { constructor }, options) => {
      if (typeof constructor === "function") {
        if (data2 instanceof constructor) return [data2];
        throw new ValidationError3(`expected ${constructor.name} but got ${data2}`, options);
      } else {
        if (isNullable(data2)) throw new ValidationError3(`expected ${constructor} but got ${data2}`, options);
        let prototype = Object.getPrototypeOf(data2);
        while (prototype) {
          if (prototype.constructor?.name === constructor) return [data2];
          prototype = Object.getPrototypeOf(prototype);
        }
        throw new ValidationError3(`expected ${constructor} but got ${data2}`, options);
      }
    });
    Schema2.extend("array", (data2, { inner, meta }, options) => {
      if (!Array.isArray(data2)) throw new ValidationError3(`expected array but got ${data2}`, options);
      checkWithinRange(data2.length, meta, "array length", options, !isNullable(inner.meta.default));
      return [data2.map((_, index) => property(data2, index, inner, options))];
    });
    Schema2.extend("dict", (data2, { inner, sKey }, options, strict) => {
      if (!isPlainObject(data2)) throw new ValidationError3(`expected object but got ${data2}`, options);
      const result = {};
      for (const key in data2) {
        let rKey;
        try {
          rKey = Schema2.resolve(key, sKey, options)[0];
        } catch (error) {
          if (strict) continue;
          throw error;
        }
        result[rKey] = property(data2, key, inner, options);
        data2[rKey] = data2[key];
        if (key !== rKey) delete data2[key];
      }
      return [result];
    });
    Schema2.extend("tuple", (data2, { list: list2 }, options, strict) => {
      if (!Array.isArray(data2)) throw new ValidationError3(`expected array but got ${data2}`, options);
      const result = list2.map((inner, index) => property(data2, index, inner, options));
      if (strict) return [result];
      result.push(...data2.slice(list2.length));
      return [result];
    });
    Schema2.extend("object", (data2, { dict }, options, strict) => {
      if (!isPlainObject(data2)) throw new ValidationError3(`expected object but got ${data2}`, options);
      const result = {};
      for (const key in dict) {
        const value = property(data2, key, dict[key], options);
        if (!isNullable(value) || key in data2) result[key] = value;
      }
      if (!strict) merge3(result, data2);
      return [result];
    });
    Schema2.extend("union", (data2, { list: list2, toString: toString3 }, options, strict) => {
      const messages = [];
      for (const inner of list2) try {
        return Schema2.resolve(data2, inner, options, strict);
      } catch (error) {
        messages.push(error);
      }
      throw new ValidationError3(`expected ${toString3()} but got ${JSON.stringify(data2)}`, options);
    });
    Schema2.extend("intersect", (data2, { list: list2, toString: toString3 }, options, strict) => {
      if (!list2.length) return [data2];
      let result;
      for (const inner of list2) {
        const value = Schema2.resolve(data2, inner, options, true)[0];
        if (isNullable(value)) continue;
        if (isNullable(result)) result = value;
        else if (typeof result !== typeof value) throw new ValidationError3(`expected ${toString3()} but got ${JSON.stringify(data2)}`, options);
        else if (typeof value === "object") merge3(result ??= {}, value);
        else if (result !== value) throw new ValidationError3(`expected ${toString3()} but got ${JSON.stringify(data2)}`, options);
      }
      if (!strict && isPlainObject(data2)) merge3(result, data2);
      return [result];
    });
    Schema2.extend("transform", (data2, { inner, callback, preserve }, options) => {
      const [result, adapted = data2] = Schema2.resolve(data2, inner, options, true);
      if (preserve) return [callback(result)];
      else return [callback(result), callback(adapted)];
    });
    formatters = {};
    defineMethod("is", ["constructor"], ({ constructor }) => {
      if (typeof constructor === "function") return constructor.name;
      else return constructor;
    });
    defineMethod("any", [], () => "any");
    defineMethod("never", [], () => "never");
    defineMethod("const", ["value"], ({ value }) => typeof value === "string" ? JSON.stringify(value) : value);
    defineMethod("string", [], () => "string");
    defineMethod("number", [], () => "number");
    defineMethod("boolean", [], () => "boolean");
    defineMethod("bitset", ["bits"], () => "bitset");
    defineMethod("function", [], () => "function");
    defineMethod("array", ["inner"], ({ inner }) => `${inner.toString(true)}[]`);
    defineMethod("dict", ["inner", "sKey"], ({ inner, sKey }) => `{ [key: ${sKey.toString()}]: ${inner.toString()} }`);
    defineMethod("tuple", ["list"], ({ list: list2 }) => `[${list2.map((inner) => inner.toString()).join(", ")}]`);
    defineMethod("object", ["dict"], ({ dict }) => {
      if (Object.keys(dict).length === 0) return "{}";
      return `{ ${Object.entries(dict).map(([key, inner]) => {
        return `${key}${inner.meta.required ? "" : "?"}: ${inner.toString()}`;
      }).join(", ")} }`;
    });
    defineMethod("union", ["list"], ({ list: list2 }, inline) => {
      const result = list2.map(({ toString: format }) => format()).join(" | ");
      return inline ? `(${result})` : result;
    });
    defineMethod("intersect", ["list"], ({ list: list2 }) => {
      return `${list2.map((inner) => inner.toString(true)).join(" & ")}`;
    });
    defineMethod("transform", [
      "inner",
      "callback",
      "preserve"
    ], ({ inner }, isInner) => inner.toString(isInner));
  }
});

// src/dsh/cot-translation.ts
function isRecord2(value) {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}
function validateEndpoint(value) {
  const url = new URL(value);
  if (!["http:", "https:"].includes(url.protocol) || url.username !== "" || url.password !== "" || url.hash !== "") {
    throw new Error(
      "Translation endpoint must be an HTTP(S) URL without credentials or a fragment"
    );
  }
  return url.href;
}
function mapLanguage(tag, provider) {
  const lower = tag.toLowerCase();
  if (lower === "zh" || lower === "zh-cn" || lower === "zh-sg" || lower === "zh-hans") {
    return provider === "google" ? "zh-CN" : "zh-Hans";
  }
  if (lower === "zh-tw" || lower === "zh-hk" || lower === "zh-mo" || lower === "zh-hant") {
    return provider === "google" ? "zh-TW" : "zh-Hant";
  }
  return tag;
}
function parseGooglePayload(payload) {
  if (!Array.isArray(payload) || !Array.isArray(payload[0]) || payload[0].length === 0) {
    throw new TranslationError(
      "TRANSLATION_INVALID_RESPONSE",
      "Google translation returned invalid payload"
    );
  }
  const parts = [];
  for (const segment of payload[0]) {
    if (!Array.isArray(segment) || typeof segment[0] !== "string") {
      throw new TranslationError(
        "TRANSLATION_INVALID_RESPONSE",
        "Google translation returned invalid payload"
      );
    }
    parts.push(segment[0]);
  }
  return parts.join("");
}
function parseBingPayload(payload) {
  if (!Array.isArray(payload) || payload.length === 0 || !isRecord2(payload[0])) {
    throw new TranslationError(
      "TRANSLATION_INVALID_RESPONSE",
      "Bing translation returned invalid payload"
    );
  }
  const translations = payload[0].translations;
  if (!Array.isArray(translations) || translations.length === 0 || !isRecord2(translations[0]) || typeof translations[0].text !== "string") {
    throw new TranslationError(
      "TRANSLATION_INVALID_RESPONSE",
      "Bing translation returned invalid payload"
    );
  }
  return translations[0].text;
}
function raceWithSignal(promise, signal) {
  if (signal.aborted) {
    promise.catch(() => {
    });
    return Promise.reject(signal.reason);
  }
  return new Promise((resolve9, reject) => {
    let settled = false;
    const onAbort = () => {
      if (settled) return;
      settled = true;
      promise.catch(() => {
      });
      reject(signal.reason);
    };
    signal.addEventListener("abort", onAbort, { once: true });
    promise.then(
      (value) => {
        if (settled) return;
        settled = true;
        signal.removeEventListener("abort", onAbort);
        resolve9(value);
      },
      (error) => {
        if (settled) return;
        settled = true;
        signal.removeEventListener("abort", onAbort);
        reject(error);
      }
    );
  });
}
async function readBoundedResponseJson(response, maxResponseBytes, provider, signal) {
  if (!response.body) {
    throw new TranslationError(
      "TRANSLATION_INVALID_RESPONSE",
      `${provider} translation returned empty body`
    );
  }
  if (signal.aborted) {
    void response.body.cancel().catch(() => {
    });
    throw signal.reason;
  }
  const chunks = [];
  let totalBytes = 0;
  let reader;
  let cancelled = false;
  const cancelReader = () => {
    if (cancelled || !reader) return;
    cancelled = true;
    void reader.cancel().catch(() => {
    });
  };
  const onAbort = () => {
    cancelReader();
  };
  try {
    reader = response.body.getReader();
    signal.addEventListener("abort", onAbort, { once: true });
    if (signal.aborted) {
      cancelReader();
      throw signal.reason;
    }
    while (true) {
      const { done, value } = await raceWithSignal(reader.read(), signal);
      if (done) break;
      if (!value) continue;
      totalBytes += value.byteLength;
      if (totalBytes > maxResponseBytes) {
        cancelReader();
        throw new TranslationError(
          "TRANSLATION_RESPONSE_LIMIT",
          `${provider} translation response exceeded size limit`
        );
      }
      chunks.push(value);
    }
  } catch (error) {
    cancelReader();
    if (signal.aborted) throw signal.reason;
    if (error instanceof TranslationError) throw error;
    throw new TranslationError(
      "TRANSLATION_REQUEST_FAILED",
      `${provider} translation request failed`
    );
  } finally {
    signal.removeEventListener("abort", onAbort);
    reader?.releaseLock();
  }
  const merged = new Uint8Array(totalBytes);
  let offset2 = 0;
  for (const chunk of chunks) {
    merged.set(chunk, offset2);
    offset2 += chunk.byteLength;
  }
  try {
    return JSON.parse(new TextDecoder("utf-8").decode(merged));
  } catch {
    throw new TranslationError(
      "TRANSLATION_INVALID_RESPONSE",
      `${provider} translation returned invalid JSON`
    );
  }
}
function reviewedCotTranslationModule() {
  return TranslatorService;
}
var ANONYMOUS_PROVIDERS, VALID_PROVIDERS, LANGUAGE_PREFERENCE_PATTERN, MAX_CONFIG_TEXT_CHARS, MAX_CONFIG_RESPONSE_BYTES, MAX_LANGUAGE_TAG_LENGTH, MAX_SESSION_ID_LENGTH, TranslationError, TranslatorConfigSchema, CotTranslationConfigSchema, TranslatorService;
var init_cot_translation = __esm({
  "src/dsh/cot-translation.ts"() {
    "use strict";
    init_lib2();
    init_lib4();
    ANONYMOUS_PROVIDERS = ["bing", "google"];
    VALID_PROVIDERS = /* @__PURE__ */ new Set([
      "google",
      "bing",
      "deepseek-account",
      "deepseek-official"
    ]);
    LANGUAGE_PREFERENCE_PATTERN = /^(?:auto|[a-zA-Z]{2,8}(?:-[a-zA-Z0-9]{1,8})*)$/;
    MAX_CONFIG_TEXT_CHARS = 1048576;
    MAX_CONFIG_RESPONSE_BYTES = 8 * 1024 * 1024;
    MAX_LANGUAGE_TAG_LENGTH = 64;
    MAX_SESSION_ID_LENGTH = 256;
    TranslationError = class extends Error {
      code;
      constructor(code, message) {
        super(message);
        this.name = "TranslationError";
        this.code = code;
      }
    };
    TranslatorConfigSchema = Schema2.object({
      provider: Schema2.union(["google", "bing", "deepseek-account", "deepseek-official"]).default("bing"),
      googleEndpoint: Schema2.transform(Schema2.string(), validateEndpoint).default("https://translate.googleapis.com/translate_a/single"),
      bingEndpoint: Schema2.transform(Schema2.string(), validateEndpoint).default("https://edge.microsoft.com/translate/translatetext"),
      timeoutMs: Schema2.natural().min(1).max(2147483647).default(1e4),
      maxTextChars: Schema2.natural().min(2).max(MAX_CONFIG_TEXT_CHARS).default(4e3),
      maxResponseBytes: Schema2.natural().min(1).max(MAX_CONFIG_RESPONSE_BYTES).default(1048576),
      deepseekTimeoutMs: Schema2.natural().min(1).max(2147483647).default(6e4),
      deepseekMaxOutputTokens: Schema2.natural().min(1).max(131072).default(8192)
    });
    CotTranslationConfigSchema = Schema2.object({
      provider: Schema2.union(["google", "bing", "deepseek-account", "deepseek-official"]).default("bing"),
      targetLanguage: Schema2.string().pattern(LANGUAGE_PREFERENCE_PATTERN).default("auto")
    });
    TranslatorService = class extends Service {
      static inject = ["credentials", "llm"];
      static provide = "translator";
      static Config = TranslatorConfigSchema;
      config;
      lifetime = new AbortController();
      pending = /* @__PURE__ */ new Set();
      constructor(ctx, config) {
        super(ctx, "translator");
        this.config = TranslatorConfigSchema(config ?? {});
        ctx.effect(() => async () => {
          this.lifetime.abort(new Error("Translator service disposed"));
          await Promise.allSettled([...this.pending]);
        });
      }
      get maxTextChars() {
        return this.config.maxTextChars;
      }
      combineSignal(signal) {
        return signal ? AbortSignal.any([this.lifetime.signal, signal]) : this.lifetime.signal;
      }
      assertTextLimit(text4) {
        if (typeof text4 !== "string") {
          throw new TranslationError(
            "TRANSLATION_INVALID_RESPONSE",
            "Translation text must be a string"
          );
        }
        if (text4.length > this.config.maxTextChars) {
          throw new TranslationError(
            "TRANSLATION_TEXT_LIMIT",
            `Translation text exceeds maximum length (${this.config.maxTextChars} characters)`
          );
        }
      }
      async availableProviders(signal) {
        const combined = this.combineSignal(signal);
        if (combined.aborted) throw combined.reason;
        return [...ANONYMOUS_PROVIDERS];
      }
      resolve(request) {
        if (this.lifetime.signal.aborted) throw this.lifetime.signal.reason;
        if (!isRecord2(request)) {
          throw new TranslationError(
            "TRANSLATION_INVALID_RESPONSE",
            "Translation request must be an object"
          );
        }
        this.assertTextLimit(request.text);
        const provider = request.provider ?? this.config.provider;
        if (typeof provider !== "string" || !VALID_PROVIDERS.has(provider)) {
          throw new TranslationError(
            "TRANSLATION_INVALID_RESPONSE",
            "Unsupported translation provider"
          );
        }
        if (typeof request.targetLanguage !== "string" || request.targetLanguage.trim() === "" || request.targetLanguage.length > MAX_LANGUAGE_TAG_LENGTH) {
          throw new TranslationError(
            "TRANSLATION_INVALID_RESPONSE",
            "Target language is required"
          );
        }
        const sourceLanguage = request.sourceLanguage ?? "auto";
        if (typeof sourceLanguage !== "string" || sourceLanguage.trim() === "" || sourceLanguage.length > MAX_LANGUAGE_TAG_LENGTH) {
          throw new TranslationError(
            "TRANSLATION_INVALID_RESPONSE",
            "Source language must be a bounded non-empty string"
          );
        }
        if (request.sessionId !== void 0 && (typeof request.sessionId !== "string" || request.sessionId.trim() === "" || request.sessionId.length > MAX_SESSION_ID_LENGTH)) {
          throw new TranslationError(
            "TRANSLATION_INVALID_RESPONSE",
            "Session ID must be a bounded non-empty string"
          );
        }
        return {
          text: request.text,
          sourceLanguage,
          targetLanguage: request.targetLanguage,
          provider,
          ...request.sessionId !== void 0 ? { sessionId: request.sessionId } : {}
        };
      }
      async translate(spec, signal) {
        const combined = this.combineSignal(signal);
        if (combined.aborted) throw combined.reason;
        if (!isRecord2(spec)) {
          throw new TranslationError(
            "TRANSLATION_INVALID_RESPONSE",
            "Translation spec must be an object"
          );
        }
        this.assertTextLimit(spec.text);
        if (typeof spec.provider !== "string" || !VALID_PROVIDERS.has(spec.provider)) {
          throw new TranslationError(
            "TRANSLATION_INVALID_RESPONSE",
            "Unsupported translation provider"
          );
        }
        if (typeof spec.targetLanguage !== "string" || spec.targetLanguage.trim() === "" || spec.targetLanguage.length > MAX_LANGUAGE_TAG_LENGTH) {
          throw new TranslationError(
            "TRANSLATION_INVALID_RESPONSE",
            "Target language is required"
          );
        }
        if (typeof spec.sourceLanguage !== "string" || spec.sourceLanguage.trim() === "" || spec.sourceLanguage.length > MAX_LANGUAGE_TAG_LENGTH) {
          throw new TranslationError(
            "TRANSLATION_INVALID_RESPONSE",
            "Source language must be a bounded non-empty string"
          );
        }
        if (spec.sessionId !== void 0 && (typeof spec.sessionId !== "string" || spec.sessionId.trim() === "" || spec.sessionId.length > MAX_SESSION_ID_LENGTH)) {
          throw new TranslationError(
            "TRANSLATION_INVALID_RESPONSE",
            "Session ID must be a bounded non-empty string"
          );
        }
        if (spec.provider === "deepseek-account" || spec.provider === "deepseek-official") {
          throw new TranslationError(
            "TRANSLATION_UNAVAILABLE",
            `Paid translation route ${spec.provider} is not offered in this build`
          );
        }
        if (spec.text === "") {
          return "";
        }
        const provider = spec.provider;
        const run = this.executeAnonymous(provider, spec, combined);
        this.pending.add(run);
        try {
          return await run;
        } finally {
          this.pending.delete(run);
        }
      }
      async executeAnonymous(provider, spec, combined) {
        const timeoutController = new AbortController();
        const timer = setTimeout(() => {
          timeoutController.abort(
            new TranslationError(
              "TRANSLATION_TIMEOUT",
              `${provider} translation timed out`
            )
          );
        }, this.config.timeoutMs);
        const effectiveSignal = AbortSignal.any([
          combined,
          timeoutController.signal
        ]);
        try {
          const target = mapLanguage(spec.targetLanguage, provider);
          const source = spec.sourceLanguage === "auto" ? "auto" : mapLanguage(spec.sourceLanguage, provider);
          let url;
          let init;
          if (provider === "google") {
            url = new URL(this.config.googleEndpoint);
            url.searchParams.delete("client");
            url.searchParams.delete("sl");
            url.searchParams.delete("tl");
            url.searchParams.delete("dt");
            url.searchParams.delete("q");
            init = {
              method: "POST",
              headers: { "content-type": "application/x-www-form-urlencoded" },
              body: new URLSearchParams({
                client: "gtx",
                sl: source,
                tl: target,
                dt: "t",
                q: spec.text
              }).toString(),
              redirect: "error",
              credentials: "omit",
              signal: effectiveSignal
            };
          } else {
            url = new URL(this.config.bingEndpoint);
            if (source === "auto") {
              url.searchParams.delete("from");
            } else {
              url.searchParams.set("from", source);
            }
            url.searchParams.set("to", target);
            url.searchParams.set("isEnterpriseClient", "false");
            init = {
              method: "POST",
              headers: { "content-type": "application/json" },
              body: JSON.stringify([spec.text]),
              redirect: "error",
              credentials: "omit",
              signal: effectiveSignal
            };
          }
          const hostCtx = this.ctx;
          const fetchPromise = Promise.resolve().then(
            () => hostCtx.credentials.fetch(url.href, init)
          );
          fetchPromise.then(
            (res) => {
              if (effectiveSignal.aborted) {
                void res?.body?.cancel?.().catch(() => {
                });
              }
            },
            () => {
            }
          );
          let response;
          try {
            response = await raceWithSignal(fetchPromise, effectiveSignal);
          } catch (error) {
            if (combined.aborted) throw combined.reason;
            if (timeoutController.signal.aborted) {
              throw timeoutController.signal.reason;
            }
            if (error instanceof TranslationError) throw error;
            throw new TranslationError(
              "TRANSLATION_REQUEST_FAILED",
              `${provider} translation request failed`
            );
          }
          if (combined.aborted) {
            void response?.body?.cancel?.().catch(() => {
            });
            throw combined.reason;
          }
          if (timeoutController.signal.aborted) {
            void response?.body?.cancel?.().catch(() => {
            });
            throw timeoutController.signal.reason;
          }
          if (response.redirected) {
            if (response.body) {
              await raceWithSignal(
                response.body.cancel().catch(() => {
                }),
                effectiveSignal
              ).catch(() => {
              });
            }
            if (combined.aborted) throw combined.reason;
            if (timeoutController.signal.aborted) {
              throw timeoutController.signal.reason;
            }
            throw new TranslationError(
              "TRANSLATION_REQUEST_FAILED",
              `${provider} translation response was redirected`
            );
          }
          if (!response.ok) {
            if (response.body) {
              await raceWithSignal(
                response.body.cancel().catch(() => {
                }),
                effectiveSignal
              ).catch(() => {
              });
            }
            if (combined.aborted) throw combined.reason;
            if (timeoutController.signal.aborted) {
              throw timeoutController.signal.reason;
            }
            throw new TranslationError(
              "TRANSLATION_HTTP_ERROR",
              `${provider} translation failed (HTTP ${response.status})`
            );
          }
          const payload = await readBoundedResponseJson(
            response,
            this.config.maxResponseBytes,
            provider,
            effectiveSignal
          );
          return provider === "google" ? parseGooglePayload(payload) : parseBingPayload(payload);
        } finally {
          clearTimeout(timer);
        }
      }
    };
  }
});

// src/dsh/composition.ts
var composition_exports = {};
__export(composition_exports, {
  ReviewedLoader: () => ReviewedLoader,
  compositionRowProblem: () => compositionRowProblem,
  hasReviewedRowBridge: () => hasReviewedRowBridge,
  installCompositionLoader: () => installCompositionLoader,
  mountReviewedComposition: () => mountReviewedComposition,
  mountReviewedPreset: () => mountReviewedPreset,
  parsePresetComposition: () => parsePresetComposition,
  reviewComposition: () => reviewComposition
});
import { createHash as createHash5 } from "node:crypto";
import { readFile as readFile2 } from "node:fs/promises";
import { isAbsolute as isAbsolute8, relative as relative3, resolve as resolve8, sep as sep3 } from "node:path";
import { fileURLToPath as fileURLToPath5 } from "node:url";
function digest(bytes) {
  return createHash5("sha256").update(bytes).digest("hex");
}
function plainRelative(path2) {
  return typeof path2 === "string" && path2.length > 0 && path2.length <= 4096 && !isAbsolute8(path2) && !path2.startsWith("/") && !/[\\:\u0000-\u001f\u007f]/u.test(path2) && path2.split("/").every((part) => part !== "" && part !== "." && part !== "..");
}
function boundData(root) {
  let nodes = 0;
  let bytes = 0;
  const ancestors = /* @__PURE__ */ new Set();
  function visit3(value, depth) {
    if (++nodes > MAX_DATA_NODES || depth > MAX_DEPTH) throw new Error("composition data exceeds its resource limit");
    if (typeof value === "string") bytes += Buffer.byteLength(value);
    if (bytes > MAX_DATA_BYTES) throw new Error("composition expanded text exceeds 4 MiB");
    if (value === null || typeof value !== "object") return;
    if (ancestors.has(value)) throw new Error("cyclic configuration data is unsupported");
    ancestors.add(value);
    if (!Array.isArray(value) && Object.getPrototypeOf(value) !== Object.prototype && Object.getPrototypeOf(value) !== null) {
      throw new Error("composition configuration must be plain data");
    }
    for (const [key, child] of Object.entries(value)) {
      bytes += Buffer.byteLength(key);
      visit3(child, depth + 1);
    }
    ancestors.delete(value);
  }
  visit3(root, 0);
}
function assignmentSafe(value) {
  if (Object.hasOwn(value, "__proto__")) throw new Error("prototype-mutating entry field is unsupported");
}
function checkRows(rows, depth = 0, count = { value: 0 }) {
  if (depth > MAX_DEPTH) throw new Error("composition entry nesting exceeds 32 levels");
  for (const row of rows) {
    if (++count.value > MAX_ROWS) throw new Error("composition exceeds 1024 entry rows");
    if (row === null || typeof row !== "object" || Array.isArray(row)) throw new Error("entry row must be an object");
    assignmentSafe(row);
    if (row.id !== void 0 && (typeof row.id !== "string" || row.id.length > 512)) throw new Error("entry id must be a bounded string");
    const isolate2 = row.isolate;
    if (isolate2 !== void 0 && isolate2 !== null && (typeof isolate2 !== "object" || Array.isArray(isolate2) || Object.hasOwn(isolate2, "translator"))) {
      throw new Error("composition row cannot override translator isolation");
    }
    if (!(row.group === true && row.name === void 0) && (typeof row.name !== "string" || row.name.length === 0 || row.name.length > 4096)) throw new Error("entry name must be a bounded string");
    if ((row.group || row.name === "cordis:group" || row.name === "@deepseek-ai/cordis-plugin-group") && Array.isArray(row.config)) checkRows(row.config, depth + 1, count);
  }
}
function parsePresetComposition(source) {
  if (Buffer.byteLength(source) > MAX_SOURCE_BYTES) throw new Error("preset source exceeds its limit");
  const rows = parseEntryYaml(source);
  boundData(rows);
  if (!Array.isArray(rows)) throw new Error("preset composition must be an entry list");
  checkRows(rows);
  return rows;
}
function collectIds(rows, ids) {
  for (const row of rows) {
    if (typeof row?.id === "string") ids.add(row.id);
    if (Array.isArray(row?.config)) collectIds(row.config, ids);
  }
}
function dropGeneratedIds(rows, explicit) {
  for (const row of rows) {
    if (row.id && !explicit.has(row.id)) delete row.id;
    if (row.group && Array.isArray(row.config)) dropGeneratedIds(row.config, explicit);
  }
}
function reviewComposition(spec) {
  if (!spec || spec.version !== 1 || !Array.isArray(spec.layers) || spec.layers.length === 0 || spec.layers.length > MAX_LAYERS) {
    throw new Error("composition needs 1–64 reviewed layers");
  }
  let sourceBytes = 0;
  const patches = [];
  const locations = [];
  const layers = [];
  for (const layer of spec.layers) {
    if (!layer || !plainRelative(layer.path) || typeof layer.source !== "string" || typeof layer.sha256 !== "string" || !SHA256.test(layer.sha256)) throw new Error("invalid reviewed layer");
    sourceBytes += Buffer.byteLength(layer.source);
    if (sourceBytes > MAX_SOURCE_BYTES || digest(layer.source) !== layer.sha256) throw new Error("layer source changed or exceeds 1 MiB");
    let parsed;
    try {
      parsed = parseEntryYaml(layer.source);
    } catch {
      throw new Error("invalid DSH patch data");
    }
    if (!Array.isArray(parsed)) throw new Error("DSH patch layer must be a list");
    boundData(parsed);
    for (const patch of parsed) {
      if (!patch || typeof patch !== "object" || Array.isArray(patch)) throw new Error("patch must be an object");
      assignmentSafe(patch);
      if (patch.insert !== void 0 && patch.insert !== null) {
        if (!Array.isArray(patch.insert)) throw new Error("patch insert must be a list");
        checkRows(patch.insert);
      }
    }
    patches.push(...parsed);
    locations.push(...parsed.map((_, i2) => ({ layer: layer.path, patch: i2 + 1 })));
    layers.push({ path: layer.path, sha256: layer.sha256 });
  }
  boundData(patches);
  const warnings = [];
  const skipped = [];
  let entries = [];
  const explicitIds = /* @__PURE__ */ new Set();
  for (const patch of patches) for (const list2 of [patch.insert, patch.config]) if (Array.isArray(list2)) collectIds(list2, explicitIds);
  for (const [i2, patch] of patches.entries()) {
    entries = applyPatches(entries, [patch], (message, ...args) => {
      let index = 0;
      const reason = message.replace(/%C/g, () => JSON.stringify(args[index++]));
      warnings.push(reason);
      skipped.push({ ...typeof patch.id === "string" ? { row: patch.id } : {}, ...typeof patch.name === "string" ? { package: patch.name } : {}, reason, ...locations[i2] });
    }).data;
  }
  dropGeneratedIds(entries, explicitIds);
  boundData(entries);
  checkRows(entries);
  return { version: 1, entries, warnings, skipped, layers };
}
function hasReviewedRowBridge(name) {
  return Object.hasOwn(compatibility_default.row_bridges, name);
}
function compositionRowProblem(name) {
  return UNSUPPORTED_ROWS.get(name);
}
function installCompositionLoader(root) {
  if (loaders.has(root)) return;
  const ctx = root.isolate("loader");
  const fiber = mountPlugin(ctx, ReviewedLoader, {});
  loaders.set(root, { ctx, fiber });
}
function validateInventory(group) {
  for (const row of group.data) {
    const entry = group.tree.store[row.id];
    if (!entry || entry.parent !== group || entry.options !== row) {
      throw new Error(`composition row ${JSON.stringify(row.id ?? row.name)} was not created`);
    }
    if (entry.disabled) continue;
    if (entry.subgroup) validateInventory(entry.subgroup);
    if (entry.subtree) validateInventory(entry.subtree.root);
  }
}
function describeCause(error) {
  return error instanceof Error ? `${error.name}: ${error.message}` : String(error);
}
function fiberStateName(state) {
  return Object.entries(FiberState).find(([, value]) => value === state)?.[0] ?? String(state);
}
async function mountReviewedComposition(ctx, baseUrl, spec) {
  const review = reviewComposition(spec);
  function groups(rows) {
    for (const row of rows) {
      if (row.group === true && row.name === void 0) row.name = "cordis:group";
      if (row.name === AGENT_PRESETS) row.isolate = { ...row.isolate, agentPresets: true };
      if (row.isolate) row.isolate = isolateTimerNames(row.isolate);
      if ((row.group === true || row.name === "cordis:group" || row.name === "@deepseek-ai/cordis-plugin-group") && Array.isArray(row.config)) groups(row.config);
    }
  }
  groups(review.entries);
  const installed = loaders.get(rootOf(ctx));
  if (!installed) throw new Error("composition loader was not installed by this host");
  await settleFiber(installed.fiber);
  const loaderCtx = ctx.extend({
    baseUrl,
    [Context.isolate]: Object.assign(Object.create(ctx[Context.isolate]), {
      loader: installed.ctx[Context.isolate].loader,
      translator: /* @__PURE__ */ Symbol("translator")
    })
  });
  const config = { baseUrl, spec, review, releaseClosure: admitReviewedClosure(baseUrl, spec.files) };
  const carrier = mountPlugin(loaderCtx, ReviewedCarrier, config);
  let disposed = false;
  const dispose = async () => {
    if (disposed) return;
    disposed = true;
    try {
      await mountedTrees.get(config)?.dispose();
      await carrier.dispose();
    } finally {
      config.releaseClosure();
    }
  };
  ctx.effect(() => dispose, "reviewed DSH composition teardown");
  try {
    await settleFiber(carrier);
    const mount = mountedTrees.get(config);
    if (!mount || carrier.state !== FiberState.ACTIVE) throw new Error("reviewed composition carrier did not activate");
    return { tree: mount.tree, dispose };
  } catch (error) {
    await dispose().catch(() => void 0);
    throw error;
  }
}
function leakedServices(ctx, mount) {
  const rootIsolate = rootOf(ctx)[Context.isolate];
  const leaked = [];
  const { store } = serviceLayer(ctx);
  for (const key of Object.getOwnPropertySymbols(store)) {
    const impl = store[key];
    if (impl === void 0) continue;
    let current2 = impl.ctx.fiber;
    while (current2 !== mount && current2.parent.fiber !== current2) current2 = current2.parent.fiber;
    if (current2 === mount && rootIsolate[impl.name] === key) leaked.push(impl.name);
  }
  return leaked.sort((left, right) => left.localeCompare(right));
}
async function mountReviewedPreset(ctx, baseUrl, spec, catalog, selected) {
  if (!selected) throw new Error("agent-presets: explicit selection is required when no default is configured");
  const entries = structuredClone(reviewComposition(spec).entries);
  const snapshot2 = { catalog, selected, base_url: baseUrl };
  const receipt = issuePresetReceipt(snapshot2);
  let found = 0;
  function prepare(rows) {
    for (const row of rows) {
      if (row.group === true || row.name === "cordis:group" || row.name === "@deepseek-ai/cordis-plugin-group") {
        prepare(row.config);
      } else if (row.name === AGENT_PRESETS) {
        found++;
        row.isolate = { ...row.isolate, agentPresets: true };
        row.config = { codewhale_reviewed: snapshot2, codewhale_receipt: receipt };
      }
    }
  }
  prepare(entries);
  if (found !== 1) {
    revokePresetReceipt(receipt);
    throw new Error("exactly one raw roster row is required for a selected preset");
  }
  const source = JSON.stringify([{ insert: entries }]);
  let top;
  try {
    top = await mountReviewedComposition(ctx, baseUrl, { ...spec, layers: [{ path: "selected-preset.json", sha256: digest(source), source }] });
  } finally {
    revokePresetReceipt(receipt);
  }
  try {
    const entry = [...top.tree.entries()].find((entry2) => entry2.options.name === AGENT_PRESETS && !entry2.disabled);
    const roster = entry?.ctx.get("agentPresets");
    if (!roster) throw new Error("selected raw roster did not become active");
    await roster.mountSelected();
    return top;
  } catch (error) {
    await top.dispose();
    throw error;
  }
}
var MAX_LAYERS, MAX_SOURCE_BYTES, MAX_DATA_BYTES, MAX_DATA_NODES, MAX_ROWS, MAX_DEPTH, SHA256, UNSUPPORTED_ROWS, ReviewedGroup, ReviewedLoader, loaders, ReviewedTree, mountedTrees, ReviewedCarrier;
var init_composition = __esm({
  "src/dsh/composition.ts"() {
    "use strict";
    init_lib2();
    init_fiber_state();
    init_src();
    init_src2();
    init_cordis_api();
    init_earlier_line();
    init_mcp2();
    init_skill_filesystem();
    init_shell_hooks();
    init_resolve_hooks();
    init_missing_services();
    init_persona();
    init_agent_presets();
    init_cot_translation();
    init_compatibility();
    MAX_LAYERS = 64;
    MAX_SOURCE_BYTES = 1024 * 1024;
    MAX_DATA_BYTES = 4 * 1024 * 1024;
    MAX_DATA_NODES = 1e5;
    MAX_ROWS = 1024;
    MAX_DEPTH = 32;
    SHA256 = /^[a-f0-9]{64}$/;
    UNSUPPORTED_ROWS = /* @__PURE__ */ new Map();
    ReviewedGroup = class extends Group {
      static inject = ["loader"];
    };
    ReviewedLoader = class extends Loader {
      constructor(ctx, config) {
        super(ctx, config);
        this.builtins.group = ReviewedGroup;
      }
    };
    loaders = /* @__PURE__ */ new WeakMap();
    ReviewedTree = class extends EntryTree {
      base;
      modules;
      spec;
      constructor(ctx, base, spec) {
        super(ctx);
        this.base = base;
        this.spec = spec;
        const modules = /* @__PURE__ */ new Map();
        if (!Array.isArray(spec.modules) || spec.modules.length > MAX_ROWS || !spec.files || Object.keys(spec.files).length > 16384) throw new Error("invalid reviewed module closure");
        for (const module of spec.modules) {
          if (!module || typeof module.name !== "string" || module.name.length === 0 || module.name.length > 4096 || modules.has(module.name) || !plainRelative(module.path) || !SHA256.test(module.sha256) || spec.files[module.path] !== module.sha256) throw new Error("module map differs from reviewed closure");
          modules.set(module.name, module);
        }
        this.modules = modules;
      }
      /** A reviewed composition is input; teardown and self-disposal never rewrite it. */
      commit() {
      }
      importFailures = /* @__PURE__ */ new Map();
      importFailure(name) {
        return this.importFailures.has(name) ? { error: this.importFailures.get(name) } : void 0;
      }
      import(name) {
        this.importFailures.delete(name);
        const record3 = (error) => {
          this.importFailures.set(name, error);
          throw error;
        };
        try {
          const imported = this.importRow(name);
          return imported instanceof Promise ? imported.catch(record3) : imported;
        } catch (error) {
          return record3(error);
        }
      }
      importRow(name) {
        if (name === PERSONA) return reviewedPersonaModule;
        if (name === AGENT_PRESETS) return defineReviewedAgentPresets(mountReviewedComposition);
        if (name === "cordis:group" || name === "@deepseek-ai/cordis-plugin-group") return ReviewedGroup;
        if (name === "@deepseek-ai/dsh-mcp-client") return reviewedMcpModule();
        if (name === "@deepseek-ai/dsh-skill-filesystem") return reviewedSkillModule();
        if (name === "@deepseek-ai/dsh-hooks-claude-code") return reviewedHookModule("claude-code", fileURLToPath5(this.base), this.spec.files);
        if (name === "@deepseek-ai/dsh-hooks-codex") return reviewedHookModule("codex", fileURLToPath5(this.base), this.spec.files);
        const rowBridge = Object.hasOwn(compatibility_default.row_bridges, name) ? compatibility_default.row_bridges[name] : void 0;
        if (rowBridge === "host-spine") return Object.freeze({ name, apply() {
        } });
        if (rowBridge === "cot-translation") return reviewedCotTranslationModule();
        if (UNSUPPORTED_ROWS.has(name)) throw new Error(`${name}: ${UNSUPPORTED_ROWS.get(name)}`);
        const module = this.modules.get(name);
        if (!module) throw new Error(`row requires ${JSON.stringify(name)}, absent from the reviewed module closure`);
        return this.importReviewed(module);
      }
      async importReviewed(module) {
        const root = fileURLToPath5(this.base);
        const path2 = resolve8(root, module.path);
        const inside = relative3(root, path2);
        if (inside.startsWith(`..${sep3}`) || inside === ".." || isAbsolute8(inside)) throw new Error("module escapes reviewed bundle");
        if (this.spec.files[module.path] !== module.sha256 || digest(await readFile2(path2)) !== module.sha256) throw new Error("module changed after review");
        return importReviewedModule(this.base, module.path);
      }
    };
    mountedTrees = /* @__PURE__ */ new WeakMap();
    ReviewedCarrier = class {
      constructor(ctx, config) {
        this.ctx = ctx;
        this.config = config;
        this.tree = new ReviewedTree(ctx, config.baseUrl, config.spec);
        mountedTrees.set(config, { tree: this.tree, dispose: () => this.dispose() });
      }
      ctx;
      config;
      static inject = ["loader"];
      tree;
      disposed = false;
      async dispose() {
        if (this.disposed) return;
        this.disposed = true;
        const fibers = [...new Set([...this.tree.entries()].map((entry) => entry.fiber).filter((fiber) => fiber !== void 0))].reverse();
        const pending = this.tree.getTasks();
        let stopError;
        try {
          this.tree.root.stop();
        } catch (error) {
          stopError = error;
        }
        const outcomes = await Promise.allSettled([
          ...pending,
          ...fibers.map((fiber) => Promise.resolve().then(() => fiber.dispose()))
        ]);
        try {
          await this.tree.await();
          if (stopError !== void 0) throw stopError;
          const failed = outcomes.find((outcome) => outcome.status === "rejected");
          if (failed) throw failed.reason;
        } finally {
          this.config.releaseClosure();
        }
      }
      async *[Service.init]() {
        yield () => this.dispose();
        await this.tree.root.update(this.config.review.entries);
        await this.tree.await();
        validateInventory(this.tree.root);
        for (const entry of this.tree.entries()) {
          if (entry.disabled) continue;
          const row = `composition row ${JSON.stringify(entry.options.id ?? entry.options.name)}`;
          if (!entry.fiber || isDisposing(entry.fiber)) {
            const failure = this.tree.importFailure(entry.options.name);
            throw new Error(failure !== void 0 ? `${row} failed activation: ${describeCause(explainImportError(failure.error))}` : `${row} failed activation (${entry.fiber ? `fiber ${fiberStateName(entry.fiber.state)}` : "no fiber"}); see the logged error above`, failure !== void 0 ? { cause: failure.error } : void 0);
          }
          await settleFiber(entry.fiber);
          const missing = Object.keys(entry.fiber.inject).filter((name) => entry.fiber.ctx.get(name) === void 0);
          if (missing.length) throw new Error(`${row} requires ${describeMissingServices(missing)}`);
          if (entry.fiber.state !== FiberState.ACTIVE) throw new Error(`${row} is not active (fiber ${fiberStateName(entry.fiber.state)})`);
        }
        const leaked = leakedServices(this.ctx, this.ctx.fiber);
        if (leaked.length) throw new Error(`composition published shared-root services: ${leaked.join(", ")}`);
      }
    };
  }
});

// node_modules/semver/internal/lrucache.js
var require_lrucache = __commonJS({
  "node_modules/semver/internal/lrucache.js"(exports, module) {
    "use strict";
    var LRUCache = class {
      constructor() {
        this.max = 1e3;
        this.map = /* @__PURE__ */ new Map();
      }
      get(key) {
        const value = this.map.get(key);
        if (value === void 0) {
          return void 0;
        } else {
          this.map.delete(key);
          this.map.set(key, value);
          return value;
        }
      }
      delete(key) {
        return this.map.delete(key);
      }
      set(key, value) {
        const deleted = this.delete(key);
        if (!deleted && value !== void 0) {
          if (this.map.size >= this.max) {
            const firstKey = this.map.keys().next().value;
            this.delete(firstKey);
          }
          this.map.set(key, value);
        }
        return this;
      }
    };
    module.exports = LRUCache;
  }
});

// node_modules/semver/internal/parse-options.js
var require_parse_options = __commonJS({
  "node_modules/semver/internal/parse-options.js"(exports, module) {
    "use strict";
    var looseOption = Object.freeze({ loose: true });
    var emptyOpts = Object.freeze({});
    var parseOptions2 = (options) => {
      if (!options) {
        return emptyOpts;
      }
      if (typeof options !== "object") {
        return looseOption;
      }
      return options;
    };
    module.exports = parseOptions2;
  }
});

// node_modules/semver/internal/constants.js
var require_constants = __commonJS({
  "node_modules/semver/internal/constants.js"(exports, module) {
    "use strict";
    var SEMVER_SPEC_VERSION = "2.0.0";
    var MAX_LENGTH = 256;
    var MAX_SAFE_INTEGER = Number.MAX_SAFE_INTEGER || /* istanbul ignore next */
    9007199254740991;
    var MAX_SAFE_COMPONENT_LENGTH = 16;
    var MAX_SAFE_BUILD_LENGTH = MAX_LENGTH - 6;
    var WHITESPACE_CHARACTERS = [
      "	",
      "\n",
      "\v",
      "\f",
      "\r",
      " ",
      " ",
      " ",
      " ",
      " ",
      " ",
      " ",
      " ",
      " ",
      " ",
      " ",
      " ",
      " ",
      " ",
      "\u2028",
      "\u2029",
      " ",
      " ",
      "　",
      "\uFEFF"
    ];
    var RELEASE_TYPES = [
      "major",
      "premajor",
      "minor",
      "preminor",
      "patch",
      "prepatch",
      "prerelease"
    ];
    module.exports = {
      MAX_LENGTH,
      MAX_SAFE_COMPONENT_LENGTH,
      MAX_SAFE_BUILD_LENGTH,
      MAX_SAFE_INTEGER,
      WHITESPACE_CHARACTERS,
      RELEASE_TYPES,
      SEMVER_SPEC_VERSION,
      FLAG_INCLUDE_PRERELEASE: 1,
      FLAG_LOOSE: 2
    };
  }
});

// node_modules/semver/internal/debug.js
var require_debug = __commonJS({
  "node_modules/semver/internal/debug.js"(exports, module) {
    "use strict";
    var debug2 = typeof process === "object" && process.env && process.env.NODE_DEBUG && /\bsemver\b/i.test(process.env.NODE_DEBUG) ? (...args) => console.error("SEMVER", ...args) : () => {
    };
    module.exports = debug2;
  }
});

// node_modules/semver/internal/re.js
var require_re = __commonJS({
  "node_modules/semver/internal/re.js"(exports, module) {
    "use strict";
    var {
      MAX_SAFE_COMPONENT_LENGTH,
      MAX_SAFE_BUILD_LENGTH,
      MAX_LENGTH
    } = require_constants();
    var debug2 = require_debug();
    exports = module.exports = {};
    var re = exports.re = [];
    var safeRe = exports.safeRe = [];
    var src = exports.src = [];
    var safeSrc = exports.safeSrc = [];
    var t = exports.t = {};
    var R = 0;
    var LETTERDASHNUMBER = "[a-zA-Z0-9-]";
    var safeRegexReplacements = [
      ["\\s", 1],
      ["\\d", MAX_LENGTH],
      [LETTERDASHNUMBER, MAX_SAFE_BUILD_LENGTH]
    ];
    var makeSafeRegex = (value) => {
      for (const [token, max] of safeRegexReplacements) {
        value = value.split(`${token}*`).join(`${token}{0,${max}}`).split(`${token}+`).join(`${token}{1,${max}}`);
      }
      return value;
    };
    var createToken = (name, value, isGlobal) => {
      const safe = makeSafeRegex(value);
      const index = R++;
      debug2(name, index, value);
      t[name] = index;
      src[index] = value;
      safeSrc[index] = safe;
      re[index] = new RegExp(value, isGlobal ? "g" : void 0);
      safeRe[index] = new RegExp(safe, isGlobal ? "g" : void 0);
    };
    createToken("NUMERICIDENTIFIER", "0|[1-9]\\d*");
    createToken("NUMERICIDENTIFIERLOOSE", "\\d+");
    createToken("NONNUMERICIDENTIFIER", `\\d*[a-zA-Z-]${LETTERDASHNUMBER}*`);
    createToken("MAINVERSION", `(${src[t.NUMERICIDENTIFIER]})\\.(${src[t.NUMERICIDENTIFIER]})\\.(${src[t.NUMERICIDENTIFIER]})`);
    createToken("MAINVERSIONLOOSE", `(${src[t.NUMERICIDENTIFIERLOOSE]})\\.(${src[t.NUMERICIDENTIFIERLOOSE]})\\.(${src[t.NUMERICIDENTIFIERLOOSE]})`);
    createToken("PRERELEASEIDENTIFIER", `(?:${src[t.NONNUMERICIDENTIFIER]}|${src[t.NUMERICIDENTIFIER]})`);
    createToken("PRERELEASEIDENTIFIERLOOSE", `(?:${src[t.NONNUMERICIDENTIFIER]}|${src[t.NUMERICIDENTIFIERLOOSE]})`);
    createToken("PRERELEASE", `(?:-(${src[t.PRERELEASEIDENTIFIER]}(?:\\.${src[t.PRERELEASEIDENTIFIER]})*))`);
    createToken("PRERELEASELOOSE", `(?:-?(${src[t.PRERELEASEIDENTIFIERLOOSE]}(?:\\.${src[t.PRERELEASEIDENTIFIERLOOSE]})*))`);
    createToken("BUILDIDENTIFIER", `${LETTERDASHNUMBER}+`);
    createToken("BUILD", `(?:\\+(${src[t.BUILDIDENTIFIER]}(?:\\.${src[t.BUILDIDENTIFIER]})*))`);
    createToken("FULLPLAIN", `v?${src[t.MAINVERSION]}${src[t.PRERELEASE]}?${src[t.BUILD]}?`);
    createToken("FULL", `^${src[t.FULLPLAIN]}$`);
    createToken("LOOSEPLAIN", `[v=\\s]*${src[t.MAINVERSIONLOOSE]}${src[t.PRERELEASELOOSE]}?${src[t.BUILD]}?`);
    createToken("LOOSE", `^${src[t.LOOSEPLAIN]}$`);
    createToken("GTLT", "((?:<|>)?=?)");
    createToken("XRANGEIDENTIFIERLOOSE", `${src[t.NUMERICIDENTIFIERLOOSE]}|x|X|\\*`);
    createToken("XRANGEIDENTIFIER", `${src[t.NUMERICIDENTIFIER]}|x|X|\\*`);
    createToken("XRANGEPLAIN", `[v=\\s]*(${src[t.XRANGEIDENTIFIER]})(?:\\.(${src[t.XRANGEIDENTIFIER]})(?:\\.(${src[t.XRANGEIDENTIFIER]})(?:${src[t.PRERELEASE]})?${src[t.BUILD]}?)?)?`);
    createToken("XRANGEPLAINLOOSE", `[v=\\s]*(${src[t.XRANGEIDENTIFIERLOOSE]})(?:\\.(${src[t.XRANGEIDENTIFIERLOOSE]})(?:\\.(${src[t.XRANGEIDENTIFIERLOOSE]})(?:${src[t.PRERELEASELOOSE]})?${src[t.BUILD]}?)?)?`);
    createToken("XRANGE", `^${src[t.GTLT]}\\s*${src[t.XRANGEPLAIN]}$`);
    createToken("XRANGELOOSE", `^${src[t.GTLT]}\\s*${src[t.XRANGEPLAINLOOSE]}$`);
    createToken("COERCEPLAIN", `${"(^|[^\\d])(\\d{1,"}${MAX_SAFE_COMPONENT_LENGTH}})(?:\\.(\\d{1,${MAX_SAFE_COMPONENT_LENGTH}}))?(?:\\.(\\d{1,${MAX_SAFE_COMPONENT_LENGTH}}))?`);
    createToken("COERCE", `${src[t.COERCEPLAIN]}(?:$|[^\\d])`);
    createToken("COERCEFULL", src[t.COERCEPLAIN] + `(?:${src[t.PRERELEASE]})?(?:${src[t.BUILD]})?(?:$|[^\\d])`);
    createToken("COERCERTL", src[t.COERCE], true);
    createToken("COERCERTLFULL", src[t.COERCEFULL], true);
    createToken("LONETILDE", "(?:~>?)");
    createToken("TILDETRIM", `(\\s*)${src[t.LONETILDE]}\\s+`, true);
    exports.tildeTrimReplace = "$1~";
    createToken("TILDE", `^${src[t.LONETILDE]}${src[t.XRANGEPLAIN]}$`);
    createToken("TILDELOOSE", `^${src[t.LONETILDE]}${src[t.XRANGEPLAINLOOSE]}$`);
    createToken("LONECARET", "(?:\\^)");
    createToken("CARETTRIM", `(\\s*)${src[t.LONECARET]}\\s+`, true);
    exports.caretTrimReplace = "$1^";
    createToken("CARET", `^${src[t.LONECARET]}${src[t.XRANGEPLAIN]}$`);
    createToken("CARETLOOSE", `^${src[t.LONECARET]}${src[t.XRANGEPLAINLOOSE]}$`);
    createToken("COMPARATORLOOSE", `^${src[t.GTLT]}\\s*(${src[t.LOOSEPLAIN]})$|^$`);
    createToken("COMPARATOR", `^${src[t.GTLT]}\\s*(${src[t.FULLPLAIN]})$|^$`);
    createToken("COMPARATORTRIM", `(\\s*)${src[t.GTLT]}\\s*(${src[t.LOOSEPLAIN]}|${src[t.XRANGEPLAIN]})`, true);
    exports.comparatorTrimReplace = "$1$2$3";
    createToken("HYPHENRANGE", `^\\s*(${src[t.XRANGEPLAIN]})\\s+-\\s+(${src[t.XRANGEPLAIN]})\\s*$`);
    createToken("HYPHENRANGELOOSE", `^\\s*(${src[t.XRANGEPLAINLOOSE]})\\s+-\\s+(${src[t.XRANGEPLAINLOOSE]})\\s*$`);
    createToken("STAR", "(<|>)?=?\\s*\\*");
    createToken("GTE0", "^\\s*>=\\s*0\\.0\\.0\\s*$");
    createToken("GTE0PRE", "^\\s*>=\\s*0\\.0\\.0-0\\s*$");
  }
});

// node_modules/semver/internal/identifiers.js
var require_identifiers = __commonJS({
  "node_modules/semver/internal/identifiers.js"(exports, module) {
    "use strict";
    var numeric = /^[0-9]+$/;
    var compareIdentifiers = (a, b) => {
      if (typeof a === "number" && typeof b === "number") {
        return a === b ? 0 : a < b ? -1 : 1;
      }
      const anum = numeric.test(a);
      const bnum = numeric.test(b);
      if (anum && bnum) {
        a = +a;
        b = +b;
      }
      return a === b ? 0 : anum && !bnum ? -1 : bnum && !anum ? 1 : a < b ? -1 : 1;
    };
    var rcompareIdentifiers = (a, b) => compareIdentifiers(b, a);
    module.exports = {
      compareIdentifiers,
      rcompareIdentifiers
    };
  }
});

// node_modules/semver/classes/semver.js
var require_semver = __commonJS({
  "node_modules/semver/classes/semver.js"(exports, module) {
    "use strict";
    var debug2 = require_debug();
    var { MAX_LENGTH, MAX_SAFE_INTEGER } = require_constants();
    var { safeRe: re, t } = require_re();
    var parseOptions2 = require_parse_options();
    var { compareIdentifiers } = require_identifiers();
    var isPrereleaseIdentifier = (prerelease, identifier) => {
      const identifiers = identifier.split(".");
      if (identifiers.length > prerelease.length) {
        return false;
      }
      for (let i2 = 0; i2 < identifiers.length; i2++) {
        if (compareIdentifiers(prerelease[i2], identifiers[i2]) !== 0) {
          return false;
        }
      }
      return true;
    };
    var SemVer = class _SemVer {
      constructor(version2, options) {
        options = parseOptions2(options);
        if (version2 instanceof _SemVer) {
          if (version2.loose === !!options.loose && version2.includePrerelease === !!options.includePrerelease) {
            return version2;
          } else {
            version2 = version2.version;
          }
        } else if (typeof version2 !== "string") {
          throw new TypeError(`Invalid version. Must be a string. Got type "${typeof version2}".`);
        }
        if (version2.length > MAX_LENGTH) {
          throw new TypeError(
            `version is longer than ${MAX_LENGTH} characters`
          );
        }
        debug2("SemVer", version2, options);
        this.options = options;
        this.loose = !!options.loose;
        this.includePrerelease = !!options.includePrerelease;
        const m = version2.trim().match(options.loose ? re[t.LOOSE] : re[t.FULL]);
        if (!m) {
          throw new TypeError(`Invalid Version: ${version2}`);
        }
        this.raw = version2;
        this.major = +m[1];
        this.minor = +m[2];
        this.patch = +m[3];
        if (this.major > MAX_SAFE_INTEGER || this.major < 0) {
          throw new TypeError("Invalid major version");
        }
        if (this.minor > MAX_SAFE_INTEGER || this.minor < 0) {
          throw new TypeError("Invalid minor version");
        }
        if (this.patch > MAX_SAFE_INTEGER || this.patch < 0) {
          throw new TypeError("Invalid patch version");
        }
        if (!m[4]) {
          this.prerelease = [];
        } else {
          this.prerelease = m[4].split(".").map((id) => {
            if (/^[0-9]+$/.test(id)) {
              const num = +id;
              if (num >= 0 && num < MAX_SAFE_INTEGER) {
                return num;
              }
            }
            return id;
          });
        }
        this.build = m[5] ? m[5].split(".") : [];
        this.format();
      }
      format() {
        this.version = `${this.major}.${this.minor}.${this.patch}`;
        if (this.prerelease.length) {
          this.version += `-${this.prerelease.join(".")}`;
        }
        return this.version;
      }
      toString() {
        return this.version;
      }
      compare(other) {
        debug2("SemVer.compare", this.version, this.options, other);
        if (!(other instanceof _SemVer)) {
          if (typeof other === "string" && other === this.version) {
            return 0;
          }
          other = new _SemVer(other, this.options);
        }
        if (other.version === this.version) {
          return 0;
        }
        return this.compareMain(other) || this.comparePre(other);
      }
      compareMain(other) {
        if (!(other instanceof _SemVer)) {
          other = new _SemVer(other, this.options);
        }
        if (this.major < other.major) {
          return -1;
        }
        if (this.major > other.major) {
          return 1;
        }
        if (this.minor < other.minor) {
          return -1;
        }
        if (this.minor > other.minor) {
          return 1;
        }
        if (this.patch < other.patch) {
          return -1;
        }
        if (this.patch > other.patch) {
          return 1;
        }
        return 0;
      }
      comparePre(other) {
        if (!(other instanceof _SemVer)) {
          other = new _SemVer(other, this.options);
        }
        if (this.prerelease.length && !other.prerelease.length) {
          return -1;
        } else if (!this.prerelease.length && other.prerelease.length) {
          return 1;
        } else if (!this.prerelease.length && !other.prerelease.length) {
          return 0;
        }
        let i2 = 0;
        do {
          const a = this.prerelease[i2];
          const b = other.prerelease[i2];
          debug2("prerelease compare", i2, a, b);
          if (a === void 0 && b === void 0) {
            return 0;
          } else if (b === void 0) {
            return 1;
          } else if (a === void 0) {
            return -1;
          } else if (a === b) {
            continue;
          } else {
            return compareIdentifiers(a, b);
          }
        } while (++i2);
      }
      compareBuild(other) {
        if (!(other instanceof _SemVer)) {
          other = new _SemVer(other, this.options);
        }
        let i2 = 0;
        do {
          const a = this.build[i2];
          const b = other.build[i2];
          debug2("build compare", i2, a, b);
          if (a === void 0 && b === void 0) {
            return 0;
          } else if (b === void 0) {
            return 1;
          } else if (a === void 0) {
            return -1;
          } else if (a === b) {
            continue;
          } else {
            return compareIdentifiers(a, b);
          }
        } while (++i2);
      }
      // preminor will bump the version up to the next minor release, and immediately
      // down to pre-release. premajor and prepatch work the same way.
      inc(release, identifier, identifierBase) {
        if (release.startsWith("pre")) {
          if (!identifier && identifierBase === false) {
            throw new Error("invalid increment argument: identifier is empty");
          }
          if (identifier) {
            const match = `-${identifier}`.match(this.options.loose ? re[t.PRERELEASELOOSE] : re[t.PRERELEASE]);
            if (!match || match[1] !== identifier) {
              throw new Error(`invalid identifier: ${identifier}`);
            }
          }
        }
        switch (release) {
          case "premajor":
            this.prerelease.length = 0;
            this.patch = 0;
            this.minor = 0;
            this.major++;
            this.inc("pre", identifier, identifierBase);
            break;
          case "preminor":
            this.prerelease.length = 0;
            this.patch = 0;
            this.minor++;
            this.inc("pre", identifier, identifierBase);
            break;
          case "prepatch":
            this.prerelease.length = 0;
            this.inc("patch", identifier, identifierBase);
            this.inc("pre", identifier, identifierBase);
            break;
          // If the input is a non-prerelease version, this acts the same as
          // prepatch.
          case "prerelease":
            if (this.prerelease.length === 0) {
              this.inc("patch", identifier, identifierBase);
            }
            this.inc("pre", identifier, identifierBase);
            break;
          case "release":
            if (this.prerelease.length === 0) {
              throw new Error(`version ${this.raw} is not a prerelease`);
            }
            this.prerelease.length = 0;
            break;
          case "major":
            if (this.minor !== 0 || this.patch !== 0 || this.prerelease.length === 0) {
              this.major++;
            }
            this.minor = 0;
            this.patch = 0;
            this.prerelease = [];
            break;
          case "minor":
            if (this.patch !== 0 || this.prerelease.length === 0) {
              this.minor++;
            }
            this.patch = 0;
            this.prerelease = [];
            break;
          case "patch":
            if (this.prerelease.length === 0) {
              this.patch++;
            }
            this.prerelease = [];
            break;
          // This probably shouldn't be used publicly.
          // 1.0.0 'pre' would become 1.0.0-0 which is the wrong direction.
          case "pre": {
            const base = Number(identifierBase) ? 1 : 0;
            if (this.prerelease.length === 0) {
              this.prerelease = [base];
            } else {
              let i2 = this.prerelease.length;
              while (--i2 >= 0) {
                if (typeof this.prerelease[i2] === "number") {
                  this.prerelease[i2]++;
                  i2 = -2;
                }
              }
              if (i2 === -1) {
                if (identifier === this.prerelease.join(".") && identifierBase === false) {
                  throw new Error("invalid increment argument: identifier already exists");
                }
                this.prerelease.push(base);
              }
            }
            if (identifier) {
              let prerelease = [identifier, base];
              if (identifierBase === false) {
                prerelease = [identifier];
              }
              if (isPrereleaseIdentifier(this.prerelease, identifier)) {
                const prereleaseBase = this.prerelease[identifier.split(".").length];
                if (isNaN(prereleaseBase)) {
                  this.prerelease = prerelease;
                }
              } else {
                this.prerelease = prerelease;
              }
            }
            break;
          }
          default:
            throw new Error(`invalid increment argument: ${release}`);
        }
        this.raw = this.format();
        if (this.build.length) {
          this.raw += `+${this.build.join(".")}`;
        }
        return this;
      }
    };
    module.exports = SemVer;
  }
});

// node_modules/semver/functions/compare.js
var require_compare = __commonJS({
  "node_modules/semver/functions/compare.js"(exports, module) {
    "use strict";
    var SemVer = require_semver();
    var compare = (a, b, loose) => new SemVer(a, loose).compare(new SemVer(b, loose));
    module.exports = compare;
  }
});

// node_modules/semver/functions/eq.js
var require_eq = __commonJS({
  "node_modules/semver/functions/eq.js"(exports, module) {
    "use strict";
    var compare = require_compare();
    var eq = (a, b, loose) => compare(a, b, loose) === 0;
    module.exports = eq;
  }
});

// node_modules/semver/functions/neq.js
var require_neq = __commonJS({
  "node_modules/semver/functions/neq.js"(exports, module) {
    "use strict";
    var compare = require_compare();
    var neq = (a, b, loose) => compare(a, b, loose) !== 0;
    module.exports = neq;
  }
});

// node_modules/semver/functions/gt.js
var require_gt = __commonJS({
  "node_modules/semver/functions/gt.js"(exports, module) {
    "use strict";
    var compare = require_compare();
    var gt = (a, b, loose) => compare(a, b, loose) > 0;
    module.exports = gt;
  }
});

// node_modules/semver/functions/gte.js
var require_gte = __commonJS({
  "node_modules/semver/functions/gte.js"(exports, module) {
    "use strict";
    var compare = require_compare();
    var gte = (a, b, loose) => compare(a, b, loose) >= 0;
    module.exports = gte;
  }
});

// node_modules/semver/functions/lt.js
var require_lt = __commonJS({
  "node_modules/semver/functions/lt.js"(exports, module) {
    "use strict";
    var compare = require_compare();
    var lt = (a, b, loose) => compare(a, b, loose) < 0;
    module.exports = lt;
  }
});

// node_modules/semver/functions/lte.js
var require_lte = __commonJS({
  "node_modules/semver/functions/lte.js"(exports, module) {
    "use strict";
    var compare = require_compare();
    var lte = (a, b, loose) => compare(a, b, loose) <= 0;
    module.exports = lte;
  }
});

// node_modules/semver/functions/cmp.js
var require_cmp = __commonJS({
  "node_modules/semver/functions/cmp.js"(exports, module) {
    "use strict";
    var eq = require_eq();
    var neq = require_neq();
    var gt = require_gt();
    var gte = require_gte();
    var lt = require_lt();
    var lte = require_lte();
    var cmp = (a, op, b, loose) => {
      switch (op) {
        case "===":
          if (typeof a === "object") {
            a = a.version;
          }
          if (typeof b === "object") {
            b = b.version;
          }
          return a === b;
        case "!==":
          if (typeof a === "object") {
            a = a.version;
          }
          if (typeof b === "object") {
            b = b.version;
          }
          return a !== b;
        case "":
        case "=":
        case "==":
          return eq(a, b, loose);
        case "!=":
          return neq(a, b, loose);
        case ">":
          return gt(a, b, loose);
        case ">=":
          return gte(a, b, loose);
        case "<":
          return lt(a, b, loose);
        case "<=":
          return lte(a, b, loose);
        default:
          throw new TypeError(`Invalid operator: ${op}`);
      }
    };
    module.exports = cmp;
  }
});

// node_modules/semver/classes/comparator.js
var require_comparator = __commonJS({
  "node_modules/semver/classes/comparator.js"(exports, module) {
    "use strict";
    var ANY = /* @__PURE__ */ Symbol("SemVer ANY");
    var Comparator = class _Comparator {
      static get ANY() {
        return ANY;
      }
      constructor(comp, options) {
        options = parseOptions2(options);
        if (comp instanceof _Comparator) {
          if (comp.loose === !!options.loose) {
            return comp;
          } else {
            comp = comp.value;
          }
        }
        comp = comp.trim().split(/\s+/).join(" ");
        debug2("comparator", comp, options);
        this.options = options;
        this.loose = !!options.loose;
        this.parse(comp);
        if (this.semver === ANY) {
          this.value = "";
        } else {
          this.value = this.operator + this.semver.version;
        }
        debug2("comp", this);
      }
      parse(comp) {
        const r = this.options.loose ? re[t.COMPARATORLOOSE] : re[t.COMPARATOR];
        const m = comp.match(r);
        if (!m) {
          throw new TypeError(`Invalid comparator: ${comp}`);
        }
        this.operator = m[1] !== void 0 ? m[1] : "";
        if (this.operator === "=") {
          this.operator = "";
        }
        if (!m[2]) {
          this.semver = ANY;
        } else {
          this.semver = new SemVer(m[2], this.options.loose);
        }
      }
      toString() {
        return this.value;
      }
      test(version2) {
        debug2("Comparator.test", version2, this.options.loose);
        if (this.semver === ANY || version2 === ANY) {
          return true;
        }
        if (typeof version2 === "string") {
          try {
            version2 = new SemVer(version2, this.options);
          } catch (er) {
            return false;
          }
        }
        return cmp(version2, this.operator, this.semver, this.options);
      }
      intersects(comp, options) {
        if (!(comp instanceof _Comparator)) {
          throw new TypeError("a Comparator is required");
        }
        if (this.operator === "") {
          if (this.value === "") {
            return true;
          }
          return new Range(comp.value, options).test(this.value);
        } else if (comp.operator === "") {
          if (comp.value === "") {
            return true;
          }
          return new Range(this.value, options).test(comp.semver);
        }
        options = parseOptions2(options);
        if (options.includePrerelease && (this.value === "<0.0.0-0" || comp.value === "<0.0.0-0")) {
          return false;
        }
        if (!options.includePrerelease && (this.value.startsWith("<0.0.0") || comp.value.startsWith("<0.0.0"))) {
          return false;
        }
        if (this.operator.startsWith(">") && comp.operator.startsWith(">")) {
          return true;
        }
        if (this.operator.startsWith("<") && comp.operator.startsWith("<")) {
          return true;
        }
        if (this.semver.version === comp.semver.version && this.operator.includes("=") && comp.operator.includes("=")) {
          return true;
        }
        if (cmp(this.semver, "<", comp.semver, options) && this.operator.startsWith(">") && comp.operator.startsWith("<")) {
          return true;
        }
        if (cmp(this.semver, ">", comp.semver, options) && this.operator.startsWith("<") && comp.operator.startsWith(">")) {
          return true;
        }
        return false;
      }
    };
    module.exports = Comparator;
    var parseOptions2 = require_parse_options();
    var { safeRe: re, t } = require_re();
    var cmp = require_cmp();
    var debug2 = require_debug();
    var SemVer = require_semver();
    var Range = require_range();
  }
});

// node_modules/semver/internal/trim-comparator-whitespace.js
var require_trim_comparator_whitespace = __commonJS({
  "node_modules/semver/internal/trim-comparator-whitespace.js"(exports, module) {
    "use strict";
    var {
      MAX_LENGTH,
      MAX_SAFE_BUILD_LENGTH,
      WHITESPACE_CHARACTERS
    } = require_constants();
    var whitespace = new Uint8Array(65536);
    for (const char of WHITESPACE_CHARACTERS) {
      whitespace[char.charCodeAt(0)] = 1;
    }
    var isWhitespace2 = (char) => char !== void 0 && whitespace[char.charCodeAt(0)] === 1;
    var isVersionPrefix = (char) => char === "v" || char === "=" || isWhitespace2(char);
    var isDigit = (char) => char !== void 0 && char >= "0" && char <= "9";
    var isLetter = (char) => char !== void 0 && (char >= "a" && char <= "z" || char >= "A" && char <= "Z");
    var isIdentifierCharacter = (char) => isDigit(char) || isLetter(char) || char === "-";
    var isVersionStart = (char) => isDigit(char) || char === "x" || char === "X" || char === "*";
    var findDigitsEndIndex = (range, start, limit, digitRuns) => {
      if (!isDigit(range[start])) {
        return start;
      }
      if (start >= digitRuns.start && start < digitRuns.end) {
        return Math.min(start + limit, digitRuns.end);
      }
      if (start >= digitRuns.previousStart && start < digitRuns.previousEnd) {
        return Math.min(start + limit, digitRuns.previousEnd);
      }
      let end = start + 1;
      while (isDigit(range[end])) {
        end++;
      }
      digitRuns.previousStart = digitRuns.start;
      digitRuns.previousEnd = digitRuns.end;
      digitRuns.start = start;
      digitRuns.end = end;
      return Math.min(start + limit, end);
    };
    var findVersionNumberEndIndex = (range, start, loose, digitRuns) => {
      if (!loose && range[start] === "0") {
        return start + 1;
      }
      return findDigitsEndIndex(range, start, loose ? MAX_LENGTH : MAX_LENGTH + 1, digitRuns);
    };
    var findPrereleaseIdentifierEndIndex = (range, start, loose, digitRuns) => {
      const digitsEnd = findDigitsEndIndex(range, start, MAX_LENGTH, digitRuns);
      if (isLetter(range[digitsEnd]) || range[digitsEnd] === "-") {
        let end = digitsEnd + 1;
        const limit = end + MAX_SAFE_BUILD_LENGTH;
        while (end < limit && isIdentifierCharacter(range[end])) {
          end++;
        }
        return end;
      }
      return findVersionNumberEndIndex(range, start, loose, digitRuns);
    };
    var findPrereleaseEndIndex = (range, start, loose, digitRuns) => {
      const hyphen = range[start] === "-";
      if (!loose && !hyphen) {
        return start;
      }
      const identifierStart = start + (hyphen ? 1 : 0);
      let end = findPrereleaseIdentifierEndIndex(range, identifierStart, loose, digitRuns);
      if (end === identifierStart) {
        if (!loose || !hyphen) {
          return start;
        }
        end = findPrereleaseIdentifierEndIndex(range, start, loose, digitRuns);
      }
      while (range[end] === ".") {
        const next = findPrereleaseIdentifierEndIndex(range, end + 1, loose, digitRuns);
        if (next === end + 1) {
          break;
        }
        end = next;
      }
      return end;
    };
    var findBuildIdentifierEndIndex = (range, start) => {
      let end = start;
      while (end - start < MAX_SAFE_BUILD_LENGTH && isIdentifierCharacter(range[end])) {
        end++;
      }
      return end;
    };
    var findBuildEndIndex = (range, start) => {
      if (range[start] !== "+") {
        return start;
      }
      let end = findBuildIdentifierEndIndex(range, start + 1);
      if (end === start + 1) {
        return start;
      }
      while (range[end] === ".") {
        const next = findBuildIdentifierEndIndex(range, end + 1);
        if (next === end + 1) {
          break;
        }
        end = next;
      }
      return end;
    };
    var findLooseFullVersionEndIndex = (range, start, digitRuns) => {
      let end = start;
      for (let component = 0; component < 3; component++) {
        const next = findVersionNumberEndIndex(range, end, true, digitRuns);
        if (next === end) {
          return start;
        }
        end = next;
        if (component < 2) {
          if (range[end] !== ".") {
            return start;
          }
          end++;
        }
      }
      const prereleaseEnd = findPrereleaseEndIndex(range, end, true, digitRuns);
      return findBuildEndIndex(range, prereleaseEnd);
    };
    var findPartialVersionComponentEndIndex = (range, start, digitRuns) => {
      if (isDigit(range[start])) {
        return findVersionNumberEndIndex(range, start, false, digitRuns);
      }
      return isVersionStart(range[start]) ? start + 1 : start;
    };
    var findPartialVersionEndIndex = (range, start, digitRuns) => {
      let end = findPartialVersionComponentEndIndex(range, start, digitRuns);
      for (let component = 0; component < 2; component++) {
        if (range[end] !== ".") {
          return end;
        }
        const next = findPartialVersionComponentEndIndex(range, end + 1, digitRuns);
        if (next === end + 1) {
          return end;
        }
        end = next;
      }
      const prereleaseEnd = findPrereleaseEndIndex(range, end, false, digitRuns);
      return findBuildEndIndex(range, prereleaseEnd);
    };
    var findVersionEndIndex = (range, start, digitRuns) => {
      const fullVersionEnd = findLooseFullVersionEndIndex(range, start, digitRuns);
      return fullVersionEnd !== start ? fullVersionEnd : findPartialVersionEndIndex(range, start, digitRuns);
    };
    var findRemovableWhitespaceIndex = (range, matchStart) => {
      let position = matchStart;
      if (isWhitespace2(range[position])) {
        position++;
      }
      if (range[position] === "<" || range[position] === ">") {
        position++;
      }
      if (range[position] === "=") {
        position++;
      }
      return isWhitespace2(range[position]) ? position : -1;
    };
    var trimComparatorWhitespace = (range) => {
      let result = "";
      let copyFrom = 0;
      let cursor = 0;
      const digitRuns = { start: -1, end: -1, previousStart: -1, previousEnd: -1 };
      while (cursor < range.length) {
        const matchStart = cursor;
        if (range[cursor] === "<" || range[cursor] === ">") {
          cursor++;
        } else if (!isVersionPrefix(range[cursor]) && !isVersionStart(range[cursor])) {
          cursor++;
          continue;
        }
        while (cursor < range.length && isVersionPrefix(range[cursor])) {
          cursor++;
        }
        if (!isVersionStart(range[cursor])) {
          continue;
        }
        const whitespacePosition = findRemovableWhitespaceIndex(range, matchStart);
        if (whitespacePosition !== -1) {
          result += range.slice(copyFrom, whitespacePosition);
          copyFrom = whitespacePosition + 1;
        }
        cursor = findVersionEndIndex(range, cursor, digitRuns);
      }
      return result + range.slice(copyFrom);
    };
    module.exports = trimComparatorWhitespace;
  }
});

// node_modules/semver/classes/range.js
var require_range = __commonJS({
  "node_modules/semver/classes/range.js"(exports, module) {
    "use strict";
    var SPACE_CHARACTERS = /\s+/g;
    var Range = class _Range {
      constructor(range, options) {
        options = parseOptions2(options);
        if (range instanceof _Range) {
          if (range.loose === !!options.loose && range.includePrerelease === !!options.includePrerelease) {
            return range;
          } else {
            return new _Range(range.raw, options);
          }
        }
        if (range instanceof Comparator) {
          this.raw = range.value;
          this.set = [[range]];
          this.formatted = void 0;
          return this;
        }
        this.options = options;
        this.loose = !!options.loose;
        this.includePrerelease = !!options.includePrerelease;
        this.raw = range.trim().replace(SPACE_CHARACTERS, " ");
        this.set = this.raw.split("||").map((r) => this.parseRange(r.trim())).filter((c) => c.length);
        if (!this.set.length) {
          throw new TypeError(`Invalid SemVer Range: ${this.raw}`);
        }
        if (this.set.length > 1) {
          const first2 = this.set[0];
          this.set = this.set.filter((c) => !isNullSet(c[0]));
          if (this.set.length === 0) {
            this.set = [first2];
          } else if (this.set.length > 1) {
            for (const c of this.set) {
              if (c.length === 1 && isAny(c[0])) {
                this.set = [c];
                break;
              }
            }
          }
        }
        this.formatted = void 0;
      }
      get range() {
        if (this.formatted === void 0) {
          this.formatted = "";
          for (let i2 = 0; i2 < this.set.length; i2++) {
            if (i2 > 0) {
              this.formatted += "||";
            }
            const comps = this.set[i2];
            for (let k = 0; k < comps.length; k++) {
              if (k > 0) {
                this.formatted += " ";
              }
              this.formatted += comps[k].toString().trim();
            }
          }
        }
        return this.formatted;
      }
      format() {
        return this.range;
      }
      toString() {
        return this.range;
      }
      parseRange(range) {
        range = range.replace(BUILDSTRIPRE, "");
        const memoOpts = (this.options.includePrerelease && FLAG_INCLUDE_PRERELEASE) | (this.options.loose && FLAG_LOOSE);
        const memoKey = memoOpts + ":" + range;
        const cached = cache.get(memoKey);
        if (cached) {
          return cached;
        }
        const loose = this.options.loose;
        const hr = loose ? re[t.HYPHENRANGELOOSE] : re[t.HYPHENRANGE];
        range = range.replace(hr, hyphenReplace(this.options.includePrerelease));
        debug2("hyphen replace", range);
        range = trimComparatorWhitespace(range);
        debug2("comparator trim", range);
        range = range.replace(re[t.TILDETRIM], tildeTrimReplace);
        debug2("tilde trim", range);
        range = range.replace(re[t.CARETTRIM], caretTrimReplace);
        debug2("caret trim", range);
        let rangeList = range.split(" ").map((comp) => parseComparator(comp, this.options)).join(" ").split(/\s+/).map((comp) => replaceGTE0(comp, this.options));
        if (loose) {
          rangeList = rangeList.filter((comp) => {
            debug2("loose invalid filter", comp, this.options);
            return !!comp.match(re[t.COMPARATORLOOSE]);
          });
        }
        debug2("range list", rangeList);
        const rangeMap = /* @__PURE__ */ new Map();
        const comparators = rangeList.map((comp) => new Comparator(comp, this.options));
        for (const comp of comparators) {
          if (isNullSet(comp)) {
            return [comp];
          }
          rangeMap.set(comp.value, comp);
        }
        if (rangeMap.size > 1 && rangeMap.has("")) {
          rangeMap.delete("");
        }
        const result = [...rangeMap.values()];
        cache.set(memoKey, result);
        return result;
      }
      intersects(range, options) {
        if (!(range instanceof _Range)) {
          throw new TypeError("a Range is required");
        }
        return this.set.some((thisComparators) => {
          return isSatisfiable(thisComparators, options) && range.set.some((rangeComparators) => {
            return isSatisfiable(rangeComparators, options) && thisComparators.every((thisComparator) => {
              return rangeComparators.every((rangeComparator) => {
                return thisComparator.intersects(rangeComparator, options);
              });
            });
          });
        });
      }
      // if ANY of the sets match ALL of its comparators, then pass
      test(version2) {
        if (!version2) {
          return false;
        }
        if (typeof version2 === "string") {
          try {
            version2 = new SemVer(version2, this.options);
          } catch (er) {
            return false;
          }
        }
        for (let i2 = 0; i2 < this.set.length; i2++) {
          if (testSet(this.set[i2], version2, this.options)) {
            return true;
          }
        }
        return false;
      }
    };
    module.exports = Range;
    var LRU = require_lrucache();
    var cache = new LRU();
    var parseOptions2 = require_parse_options();
    var Comparator = require_comparator();
    var debug2 = require_debug();
    var SemVer = require_semver();
    var trimComparatorWhitespace = require_trim_comparator_whitespace();
    var {
      safeRe: re,
      src,
      t,
      tildeTrimReplace,
      caretTrimReplace
    } = require_re();
    var { FLAG_INCLUDE_PRERELEASE, FLAG_LOOSE } = require_constants();
    var BUILDSTRIPRE = new RegExp(src[t.BUILD], "g");
    var isNullSet = (c) => c.value === "<0.0.0-0";
    var isAny = (c) => c.value === "";
    var isSatisfiable = (comparators, options) => {
      let result = true;
      const remainingComparators = comparators.slice();
      let testComparator = remainingComparators.pop();
      while (result && remainingComparators.length) {
        result = remainingComparators.every((otherComparator) => {
          return testComparator.intersects(otherComparator, options);
        });
        testComparator = remainingComparators.pop();
      }
      return result;
    };
    var parseComparator = (comp, options) => {
      comp = comp.replace(re[t.BUILD], "");
      debug2("comp", comp, options);
      comp = replaceCarets(comp, options);
      debug2("caret", comp);
      comp = replaceTildes(comp, options);
      debug2("tildes", comp);
      comp = replaceXRanges(comp, options);
      debug2("xrange", comp);
      comp = replaceStars(comp, options);
      debug2("stars", comp);
      return comp;
    };
    var isX = (id) => !id || id.toLowerCase() === "x" || id === "*";
    var invalidXRangeOrder = (M, m, p) => isX(M) && !isX(m) || isX(m) && p && !isX(p);
    var replaceTildes = (comp, options) => {
      return comp.trim().split(/\s+/).map((c) => replaceTilde(c, options)).join(" ");
    };
    var replaceTilde = (comp, options) => {
      const r = options.loose ? re[t.TILDELOOSE] : re[t.TILDE];
      const z = options.includePrerelease ? "-0" : "";
      return comp.replace(r, (_, M, m, p, pr) => {
        debug2("tilde", comp, _, M, m, p, pr);
        let ret;
        if (isX(M)) {
          ret = "";
        } else if (isX(m)) {
          ret = `>=${M}.0.0${z} <${+M + 1}.0.0-0`;
        } else if (isX(p)) {
          ret = `>=${M}.${m}.0${z} <${M}.${+m + 1}.0-0`;
        } else if (pr) {
          debug2("replaceTilde pr", pr);
          ret = `>=${M}.${m}.${p}-${pr} <${M}.${+m + 1}.0-0`;
        } else {
          ret = `>=${M}.${m}.${p} <${M}.${+m + 1}.0-0`;
        }
        debug2("tilde return", ret);
        return ret;
      });
    };
    var replaceCarets = (comp, options) => {
      return comp.trim().split(/\s+/).map((c) => replaceCaret(c, options)).join(" ");
    };
    var replaceCaret = (comp, options) => {
      debug2("caret", comp, options);
      const r = options.loose ? re[t.CARETLOOSE] : re[t.CARET];
      const z = options.includePrerelease ? "-0" : "";
      return comp.replace(r, (_, M, m, p, pr) => {
        debug2("caret", comp, _, M, m, p, pr);
        let ret;
        if (isX(M)) {
          ret = "";
        } else if (isX(m)) {
          ret = `>=${M}.0.0${z} <${+M + 1}.0.0-0`;
        } else if (isX(p)) {
          if (M === "0") {
            ret = `>=${M}.${m}.0${z} <${M}.${+m + 1}.0-0`;
          } else {
            ret = `>=${M}.${m}.0${z} <${+M + 1}.0.0-0`;
          }
        } else if (pr) {
          debug2("replaceCaret pr", pr);
          if (M === "0") {
            if (m === "0") {
              ret = `>=${M}.${m}.${p}-${pr} <${M}.${m}.${+p + 1}-0`;
            } else {
              ret = `>=${M}.${m}.${p}-${pr} <${M}.${+m + 1}.0-0`;
            }
          } else {
            ret = `>=${M}.${m}.${p}-${pr} <${+M + 1}.0.0-0`;
          }
        } else {
          debug2("no pr");
          if (M === "0") {
            if (m === "0") {
              ret = `>=${M}.${m}.${p} <${M}.${m}.${+p + 1}-0`;
            } else {
              ret = `>=${M}.${m}.${p} <${M}.${+m + 1}.0-0`;
            }
          } else {
            ret = `>=${M}.${m}.${p} <${+M + 1}.0.0-0`;
          }
        }
        debug2("caret return", ret);
        return ret;
      });
    };
    var replaceXRanges = (comp, options) => {
      debug2("replaceXRanges", comp, options);
      return comp.split(/\s+/).map((c) => replaceXRange(c, options)).join(" ");
    };
    var replaceXRange = (comp, options) => {
      comp = comp.trim();
      const r = options.loose ? re[t.XRANGELOOSE] : re[t.XRANGE];
      return comp.replace(r, (ret, gtlt, M, m, p, pr) => {
        debug2("xRange", comp, ret, gtlt, M, m, p, pr);
        if (invalidXRangeOrder(M, m, p)) {
          return comp;
        }
        const xM = isX(M);
        const xm = xM || isX(m);
        const xp = xm || isX(p);
        const anyX = xp;
        if (gtlt === "=" && anyX) {
          gtlt = "";
        }
        pr = options.includePrerelease ? "-0" : "";
        if (xM) {
          if (gtlt === ">" || gtlt === "<") {
            ret = "<0.0.0-0";
          } else {
            ret = "*";
          }
        } else if (gtlt && anyX) {
          if (xm) {
            m = 0;
          }
          p = 0;
          if (gtlt === ">") {
            gtlt = ">=";
            if (xm) {
              M = +M + 1;
              m = 0;
              p = 0;
            } else {
              m = +m + 1;
              p = 0;
            }
          } else if (gtlt === "<=") {
            gtlt = "<";
            if (xm) {
              M = +M + 1;
            } else {
              m = +m + 1;
            }
          }
          if (gtlt === "<") {
            pr = "-0";
          }
          ret = `${gtlt + M}.${m}.${p}${pr}`;
        } else if (xm) {
          ret = `>=${M}.0.0${pr} <${+M + 1}.0.0-0`;
        } else if (xp) {
          ret = `>=${M}.${m}.0${pr} <${M}.${+m + 1}.0-0`;
        }
        debug2("xRange return", ret);
        return ret;
      });
    };
    var replaceStars = (comp, options) => {
      debug2("replaceStars", comp, options);
      return comp.trim().replace(re[t.STAR], "");
    };
    var replaceGTE0 = (comp, options) => {
      debug2("replaceGTE0", comp, options);
      return comp.trim().replace(re[options.includePrerelease ? t.GTE0PRE : t.GTE0], "");
    };
    var hyphenReplace = (incPr) => ($0, from2, fM, fm, fp, fpr, fb, to, tM, tm, tp, tpr) => {
      if (isX(fM)) {
        from2 = "";
      } else if (isX(fm)) {
        from2 = `>=${fM}.0.0${incPr ? "-0" : ""}`;
      } else if (isX(fp)) {
        from2 = `>=${fM}.${fm}.0${incPr ? "-0" : ""}`;
      } else if (fpr) {
        from2 = `>=${from2}`;
      } else {
        from2 = `>=${from2}${incPr ? "-0" : ""}`;
      }
      if (isX(tM)) {
        to = "";
      } else if (isX(tm)) {
        to = `<${+tM + 1}.0.0-0`;
      } else if (isX(tp)) {
        to = `<${tM}.${+tm + 1}.0-0`;
      } else if (tpr) {
        to = `<=${tM}.${tm}.${tp}-${tpr}`;
      } else if (incPr) {
        to = `<${tM}.${tm}.${+tp + 1}-0`;
      } else {
        to = `<=${to}`;
      }
      return `${from2} ${to}`.trim();
    };
    var testSet = (set3, version2, options) => {
      for (let i2 = 0; i2 < set3.length; i2++) {
        if (!set3[i2].test(version2)) {
          return false;
        }
      }
      if (version2.prerelease.length && !options.includePrerelease) {
        for (let i2 = 0; i2 < set3.length; i2++) {
          debug2(set3[i2].semver);
          if (set3[i2].semver === Comparator.ANY) {
            continue;
          }
          if (set3[i2].semver.prerelease.length > 0) {
            const allowed = set3[i2].semver;
            if (allowed.major === version2.major && allowed.minor === version2.minor && allowed.patch === version2.patch) {
              return true;
            }
          }
        }
        return false;
      }
      return true;
    };
  }
});

// node_modules/semver/functions/satisfies.js
var require_satisfies = __commonJS({
  "node_modules/semver/functions/satisfies.js"(exports, module) {
    "use strict";
    var Range = require_range();
    var satisfies2 = (version2, range, options) => {
      try {
        range = new Range(range, options);
      } catch (er) {
        return false;
      }
      return range.test(version2);
    };
    module.exports = satisfies2;
  }
});

// node_modules/semver/ranges/valid.js
var require_valid = __commonJS({
  "node_modules/semver/ranges/valid.js"(exports, module) {
    "use strict";
    var Range = require_range();
    var validRange2 = (range, options) => {
      try {
        return new Range(range, options).range || "*";
      } catch (er) {
        return null;
      }
    };
    module.exports = validRange2;
  }
});

// src/dsh/review-main.ts
init_composition();
init_agent_presets();
var import_satisfies = __toESM(require_satisfies(), 1);
var import_valid = __toESM(require_valid(), 1);
try {
  let bytes = 0;
  const chunks = [];
  for await (const chunk of process.stdin) {
    const part = Buffer.from(chunk);
    bytes += part.length;
    if (bytes > 8 * 1024 * 1024) throw new Error("review request exceeds 8 MiB");
    chunks.push(part);
  }
  const input = JSON.parse(Buffer.concat(chunks).toString("utf8"));
  const result = input.kind === "agent-presets" ? await reviewAgentPresets(input) : reviewComposition(input);
  let compatibility;
  if (input.compatibility !== void 0) {
    const { range, version: version2 } = input.compatibility;
    if (typeof range !== "string" || typeof version2 !== "string") throw new Error("invalid compatibility request");
    const options = { includePrerelease: true };
    compatibility = range.trim() === "" || (0, import_valid.default)(range, options) === null ? "invalid" : (0, import_satisfies.default)(version2, range, options) ? "match" : "mismatch";
  }
  const output = JSON.stringify(compatibility === void 0 ? result : { ...result, compatibility });
  if (Buffer.byteLength(output) > 8 * 1024 * 1024) throw new Error("review response exceeds 8 MiB");
  process.stdout.write(output);
} catch {
  process.stderr.write("DSH composition review refused invalid or oversized data.\n");
  process.exitCode = 1;
}
