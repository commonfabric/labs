/** Exercises the same binary request and refusal through the browser export and native CLI. */

// deno-lint-ignore-file no-external-import

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFile } from "node:fs/promises";

const [native, wasm] = process.argv.slice(2);
assert(
  native && wasm,
  "Pass the paths to the native CLI and WebAssembly module",
);
const { instance } = await WebAssembly.instantiate(await readFile(wasm));
const { alloc, install, evaluate, evaluate_prepared, dealloc, memory } =
  instance.exports;
const encoder = new TextEncoder();

function exchange(method, body) {
  const bytes = encoder.encode(body);
  const pointer = alloc(bytes.length);
  assert.notEqual(pointer, 0);
  assert.equal(alloc(bytes.length), 0, "one request buffer per instance");
  new Uint8Array(memory.buffer, pointer, bytes.length).set(bytes);
  assert.equal(method(pointer, bytes.length + 1), 0n);
  const packed = method(pointer, bytes.length);
  assert.notEqual(packed, 0n);
  const start = Number(BigInt.asUintN(32, packed >> 32n));
  const length = Number(packed & 0xffff_ffffn);
  const result = new TextDecoder().decode(
    new Uint8Array(memory.buffer, start, length),
  );
  dealloc(start, length);
  return result;
}

function roundTrip(body) {
  const result = exchange(evaluate, body);
  const cli = spawnSync(native, { input: body + "\n", encoding: "utf8" });
  assert.equal(cli.status, 0, cli.stderr);
  assert.equal(result, cli.stdout.trimEnd());
  return JSON.parse(result);
}

const request = {
  op: "event",
  event: "save",
  actor: { id: "ada", role: "writer" },
  snapshot: {},
  plan: {
    tables: {
      notes: { fields: { title: "string" }, write: "self", read: "self" },
    },
    events: {
      save: [{
        op: "put",
        table: "notes",
        key: { $: "actor" },
        fields: { title: "hello" },
      }],
    },
    view: { $: "rows", table: "notes" },
  },
};

assert.deepEqual(roundTrip(JSON.stringify(request)).view, [
  { $key: "ada", title: "hello" },
]);
const { plan, ...turn } = request;
const runPrepared = (turn) =>
  JSON.parse(exchange(evaluate_prepared, JSON.stringify(turn)));
assert.equal(runPrepared(turn).error.code, "invalid_plan");
assert.deepEqual(JSON.parse(exchange(install, JSON.stringify(plan))), {
  ok: true,
  allRowsVisible: false,
});
assert.deepEqual(runPrepared(turn), roundTrip(JSON.stringify(request)));
request.actor.role = "reader";
assert.equal(roundTrip(JSON.stringify(request)).error.code, "refused");
assert.equal(runPrepared(turn).error.code, "refused");
request.plan.view.table = "missing";
assert.equal(roundTrip(JSON.stringify(request)).error.code, "invalid_plan");
assert.equal(JSON.parse(exchange(install, JSON.stringify(plan))).ok, false);
assert.equal(runPrepared(turn).error.code, "invalid_plan");
assert.equal(roundTrip("{broken json").error.code, "invalid_request");
