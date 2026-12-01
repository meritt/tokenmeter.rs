const VERSION = '@VERSION@';
const STATUS = ['ok', 'invalid_utf8', 'invalid_argument', 'internal', 'input_too_large', 'tokenization'];
const MAX_BYTES = 1048576;
const GROUPS = { size: 20, status: 0, tokens: 4, truncated: 8, pairs: 12, length: 16 };
const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });

export class TokenMeterError extends Error {
  constructor(code) {
    super(code);
    this.name = 'TokenMeterError';
    this.code = code;
  }
}

export async function load(module) {
  let exports;
  try {
    exports = WebAssembly.Module.exports(module);
  } catch {
    throw new TokenMeterError('invalid_argument');
  }
  if (!exports.some(item => item.name === 'tokenmeter_version' && item.kind === 'function')) {
    throw new TokenMeterError('version');
  }
  let instance;
  try {
    instance = await WebAssembly.instantiate(module, {});
  } catch {
    throw new TokenMeterError('internal');
  }
  return new TokenMeter(instance.exports);
}

function encode(text) {
  if (typeof text !== 'string') throw new TokenMeterError('invalid_argument');
  if (text.length > MAX_BYTES) throw new TokenMeterError('input_too_large');
  if (!text.isWellFormed()) throw new TokenMeterError('invalid_utf8');
  const bytes = encoder.encode(text);
  if (bytes.length > MAX_BYTES) throw new TokenMeterError('input_too_large');
  return bytes;
}

class TokenMeter {
  #exports;

  constructor(exports) {
    this.#exports = exports;
    this.#run(() => {
      if (this.#cString('tokenmeter_version') !== VERSION) throw new TokenMeterError('version');
      this.version = VERSION;
      this.encoding = this.#cString('tokenmeter_encoding');
      this.#check(this.#call('tokenmeter_prepare'));
    });
  }

  count(text) {
    return this.#run(() => this.#withText(text, 4, (bytes, input, out) => {
      this.#check(this.#call('tokenmeter_count', input, bytes.length, out));
      return new DataView(this.#exports.memory.buffer, out, 4).getUint32(0, true);
    }));
  }

  split(text, limit = 200) {
    return this.#run(() => {
      if (!Number.isInteger(limit) || limit < 0 || limit > 0xffffffff) throw new TokenMeterError('invalid_argument');
      return this.#withText(text, GROUPS.size, (bytes, input, out) => {
        this.#call('tokenmeter_split', input, bytes.length, limit, out);
        try {
          return this.#groups(bytes, out);
        } finally {
          if (this.#exports) this.#call('tokenmeter_split_free', out);
        }
      });
    });
  }

  #groups(bytes, out) {
    const buffer = this.#exports.memory.buffer;
    const view = new DataView(buffer, out, GROUPS.size);
    this.#check(view.getUint32(GROUPS.status, true));
    const pairs = new Uint32Array(buffer, view.getUint32(GROUPS.pairs, true), view.getUint32(GROUPS.length, true) * 2);
    const groups = [];
    let start = 0;
    for (let i = 0; i < pairs.length; i += 2) {
      groups.push({ text: decoder.decode(bytes.subarray(start, pairs[i])), tokens: pairs[i + 1] });
      start = pairs[i];
    }
    return {
      tokens: view.getUint32(GROUPS.tokens, true),
      groups,
      truncated: view.getUint32(GROUPS.truncated, true) !== 0,
    };
  }

  #withText(text, size, use) {
    const bytes = encode(text);
    return this.#buffer(size, out => this.#buffer(bytes.length, input => {
      new Uint8Array(this.#exports.memory.buffer, input, bytes.length).set(bytes);
      return use(bytes, input, out);
    }));
  }

  #buffer(size, use) {
    const p = this.#call('tokenmeter_alloc', size) >>> 0;
    if (!p && size) this.#fatal();
    try {
      return use(p);
    } finally {
      if (this.#exports && p) this.#call('tokenmeter_dealloc', p, size);
    }
  }

  #cString(name) {
    const p = this.#call(name) >>> 0;
    const bytes = new Uint8Array(this.#exports.memory.buffer);
    const end = bytes.indexOf(0, p);
    if (end < 0) this.#fatal();
    return decoder.decode(bytes.subarray(p, end));
  }

  #check(status) {
    if (status === 0) return;
    const code = STATUS[status];
    if (!code || code === 'internal') this.#fatal();
    throw new TokenMeterError(code);
  }

  #call(name, ...args) {
    try {
      return this.#exports[name](...args);
    } catch {
      this.#fatal();
    }
  }

  #run(use) {
    if (!this.#exports) throw new TokenMeterError('internal');
    try {
      return use();
    } catch (error) {
      if (error instanceof TokenMeterError) throw error;
      this.#fatal();
    }
  }

  #fatal() {
    this.#exports = null;
    throw new TokenMeterError('internal');
  }
}
