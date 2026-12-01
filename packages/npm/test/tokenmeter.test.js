import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { test } from 'node:test';
import { pathToFileURL } from 'node:url';

const consumer = process.env.TOKENMETER_PACKAGE;
const entry = consumer
  ? pathToFileURL(createRequire(resolve(consumer, 'package.json')).resolve('@meritt/tokenmeter-wasm'))
  : new URL('../dist/tokenmeter.js', import.meta.url);
const { load, TokenMeterError } = await import(entry);
const manifest = JSON.parse(await readFile(new URL('package.json', entry), 'utf8'));
const module = await WebAssembly.compile(await readFile(new URL('tokenmeter.wasm', entry)));
const tokens = await load(module);
const corpusPath = process.env.TOKENMETER_CORPUS ?? new URL('../../../testdata/o200k.tsv', import.meta.url);
const corpus = (await readFile(corpusPath, 'utf8'))
  .split('\n')
  .filter(Boolean)
  .map(line => {
    const [ids, hex] = line.split('\t');
    return { text: Buffer.from(hex, 'hex').toString('utf8'), tokens: ids ? ids.split(',').length : 0 };
  });

function errorCode(code) {
  return error => error instanceof TokenMeterError && error.code === code;
}

function interceptExports(t, call) {
  const instantiate = WebAssembly.instantiate;
  t.mock.method(WebAssembly, 'instantiate', async (...args) => {
    const { exports } = await instantiate(...args);
    const wrapped = { ...exports };
    for (const [name, value] of Object.entries(exports)) {
      if (typeof value === 'function') wrapped[name] = (...args) => call(name, value, args, exports);
    }
    return { exports: wrapped };
  });
}

test('loads only a compiled module and checks its version before preparing the ABI', async t => {
  for (const input of [undefined, new Uint8Array(), 'tokenmeter.wasm', Promise.resolve(module)]) {
    await assert.rejects(load(input), errorCode('invalid_argument'));
  }
  const calls = [];
  interceptExports(t, (name, call, args, exports) => {
    calls.push(name);
    if (name === 'tokenmeter_version') return exports.tokenmeter_encoding();
    return call(...args);
  });
  await assert.rejects(load(module), errorCode('version'));
  assert.deepEqual(calls, ['tokenmeter_version']);
});

test('counts a phrase from the site and returns zero for empty input', () => {
  assert.equal(tokens.version, manifest.version);
  assert.equal(tokens.encoding, 'o200k_base');
  assert.equal(tokens.count('Пользователи — это наше всё.'), 9);
  assert.equal(tokens.count(''), 0);
  assert.equal(tokens.count('x\uFEFFy'), 3);
  assert.deepEqual(tokens.split('', 0), { tokens: 0, groups: [], truncated: false });
});

test('defaults to 200 groups, checks the wasm32 limit and preserves original text', () => {
  for (const limit of [null, -1, 0.5, NaN, Infinity, 2 ** 32]) {
    assert.throws(() => tokens.split('a', limit), errorCode('invalid_argument'));
  }
  assert.deepEqual(tokens.split('a', 0), { tokens: 1, groups: [], truncated: true });
  for (const limit of [1, 200, 0xffffffff]) {
    assert.deepEqual(tokens.split('a', limit), { tokens: 1, groups: [{ text: 'a', tokens: 1 }], truncated: false });
  }
  const long = ' hello'.repeat(201);
  assert.deepEqual(tokens.split(long), tokens.split(long, 200));
  assert.equal(tokens.split(long).groups.length, 200);
  assert.equal(tokens.split(long).truncated, true);
  for (const text of ['\uFEFFabc', 'x\uFEFFy', '👩🏽‍💻 é 🇷🇺 ไทย\r\n', 'a' + '\u0301'.repeat(4500)]) {
    const split = tokens.split(text);
    assert.equal(split.groups.map(group => group.text).join(''), text);
    assert.equal(split.truncated, false);
  }
});

test('checks the input size and UTF-8 before passing text to Wasm', () => {
  const size = 1048576;
  const text = ' ok!'.repeat(size / 4);
  assert.ok(tokens.count(text) > 0);
  for (const oversized of [text + 'a', 'é'.repeat(size / 2 + 1)]) {
    assert.throws(() => tokens.count(oversized), errorCode('input_too_large'));
    assert.throws(() => tokens.split(oversized, 0), errorCode('input_too_large'));
  }
  assert.throws(() => tokens.count('a\ud800b'), errorCode('invalid_utf8'));
  assert.throws(() => tokens.split('\udc00', 0), errorCode('invalid_utf8'));
  assert.throws(() => tokens.count(13), errorCode('invalid_argument'));
});

test('matches corpus counts and the exact groups of each displayed prefix', () => {
  assert.ok(corpus.length > 0);
  for (const { text, tokens: expected } of corpus) {
    assert.equal(tokens.count(text), expected);
    const full = tokens.split(text, 0xffffffff);
    assert.equal(full.tokens, expected);
    assert.equal(full.truncated, false);
    assert.equal(full.groups.map(group => group.text).join(''), text);
    assert.equal(full.groups.reduce((sum, group) => sum + group.tokens, 0), expected);
    const prefix = tokens.split(text, 200);
    assert.equal(prefix.tokens, expected);
    assert.deepEqual(prefix.groups, full.groups.slice(0, 200));
    assert.equal(prefix.truncated, full.groups.length > 200);
  }
});

test('a tokenization error leaves the next request usable', async t => {
  let refuse = true;
  interceptExports(t, (name, call, args) => {
    if (name === 'tokenmeter_count' && refuse) {
      refuse = false;
      return 5;
    }
    return call(...args);
  });
  const meter = await load(module);
  assert.throws(() => meter.count('a'), errorCode('tokenization'));
  assert.equal(meter.count('a'), 1);
});

test('a trap or internal status retires an instance before cleanup or another request', async t => {
  const failures = [
    ['split', () => { throw new WebAssembly.RuntimeError('test'); }],
    ['count', () => 3],
  ];
  for (const [method, fail] of failures) {
    await t.test(method, async t => {
      const calls = [];
      let inject = true;
      interceptExports(t, (name, call, args) => {
        calls.push(name);
        return inject && name === 'tokenmeter_' + method ? fail() : call(...args);
      });
      const meter = await load(module);
      assert.throws(() => meter[method]('a', 1), errorCode('internal'));
      assert.equal(calls.at(-1), 'tokenmeter_' + method);
      const total = calls.length;
      assert.throws(() => meter.count('b'), errorCode('internal'));
      assert.throws(() => meter.split('b', 1), errorCode('internal'));
      assert.equal(calls.length, total);
      inject = false;
      const fresh = await load(module);
      assert.equal(fresh.count('b'), 1);
    });
  }
});

test('releases the groups and both buffers on a JS decoding error', async t => {
  const calls = [];
  interceptExports(t, (name, call, args) => {
    calls.push(name);
    return call(...args);
  });
  const meter = await load(module);
  t.mock.method(TextDecoder.prototype, 'decode', () => { throw new TypeError('test'); });
  assert.throws(() => meter.split('a', 1), errorCode('internal'));
  assert.deepEqual(calls.slice(-3), ['tokenmeter_split_free', 'tokenmeter_dealloc', 'tokenmeter_dealloc']);
});
