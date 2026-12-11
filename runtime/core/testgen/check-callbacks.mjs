/** Compares generated requests through native and WebAssembly callback exports. */

// deno-lint-ignore-file no-external-import

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFile } from "node:fs/promises";
import process from "node:process";

const [generator, native, wasm] = process.argv.slice(2);
assert(
  generator && native && wasm,
  "Pass generator, native ABI and Wasm paths",
);
const { instance } = await WebAssembly.instantiate(await readFile(wasm));
const { alloc, dealloc, run_operation, memory } = instance.exports;

const batch = spawnSync(generator, { encoding: "utf8", maxBuffer: 4_000_000 });
assert.equal(batch.status, 0, batch.stderr);
const cases = batch.stdout.trimEnd().split("\n").map((line) =>
  JSON.parse(line)
);

const encoder = new TextEncoder();
const decoder = new TextDecoder();
for (const { seed, fault, request, output } of cases) {
  const context = `seed ${seed}, ${fault ?? "valid callback"}`;
  const bytes = encoder.encode(request);
  const pointer = alloc(bytes.length);
  assert.notEqual(pointer, 0, context);
  new Uint8Array(memory.buffer, pointer, bytes.length).set(bytes);
  const packed = run_operation(pointer, bytes.length);
  assert.notEqual(packed, 0n, context);
  const start = Number(BigInt.asUintN(32, packed >> 32n));
  const length = Number(packed & 0xffff_ffffn);
  const reply = decoder.decode(new Uint8Array(memory.buffer, start, length));
  dealloc(start, length);

  const authority = spawnSync(native, ["--operation"], {
    input: request + "\n",
    encoding: "utf8",
  });
  assert.equal(authority.status, 0, `${context}: ${authority.stderr}`);
  assert.equal(reply + "\n", authority.stdout, context);
  const actual = JSON.parse(reply);
  if (fault) {
    assert.deepEqual(
      actual,
      { ok: false, error: { code: "invalid_callback" } },
      context,
    );
  } else {
    assert.equal(actual.ok, true, context);
    assert.deepEqual(actual.output, output, context);
    assert.ok(
      Number.isSafeInteger(actual.fuelUsed) && actual.fuelUsed > 0,
      context,
    );
  }
}

assert.ok(cases.some(({ fault }) => fault === null));
assert.ok(cases.some(({ fault }) => fault !== null));
console.log(`Matched ${cases.length} native and WebAssembly callback replies`);
