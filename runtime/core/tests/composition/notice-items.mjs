// Uses Node to run the native CLI and the optional Wasm evaluator on one wire fixture.
// deno-lint-ignore-file no-external-import

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { spawnSync } from "node:child_process";

const [native, wasm] = process.argv.slice(2);
const { instance } = await WebAssembly.instantiate(await readFile(wasm));
const { alloc, dealloc, evaluate, memory } = instance.exports;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

function portable(request) {
  const bytes = encoder.encode(request);
  const address = alloc(bytes.length);
  assert.notEqual(address, 0);
  new Uint8Array(memory.buffer, address, bytes.length).set(bytes);
  const reply = evaluate(address, bytes.length);
  assert.notEqual(reply, 0n);
  const start = Number(reply >> 32n);
  const length = Number(reply & 0xffff_ffffn);
  const result = decoder.decode(new Uint8Array(memory.buffer, start, length));
  dealloc(start, length);
  return result;
}

let input = "";
for await (const chunk of process.stdin) input += chunk;
const cases = JSON.parse(input);
const wire = cases.flatMap(({ kept, unkept, snapshot, actor }) =>
  [kept, unkept].map((plan) =>
    JSON.stringify({ op: "read", plan, snapshot, actor })
  )
);
const cli = spawnSync(native, {
  input: wire.join("\n") + "\n",
  encoding: "utf8",
});
assert.equal(cli.status, 0, cli.stderr);
const nativeRows = cli.stdout.trimEnd().split("\n");
assert.equal(nativeRows.length, wire.length);
for (const [index, { snapshot, actor, stored }] of cases.entries()) {
  const items = Object.entries(snapshot.notices ?? {})
    .filter(([, row]) => row.issuer === actor.id)
    .toSorted(([left], [right]) =>
      Buffer.compare(Buffer.from(left), Buffer.from(right))
    )
    .flatMap(([key, row]) =>
      row.told && row.title.trim() !== ""
        ? (row.expanded && row.told ? ["summary", "details"] : ["summary"]).map(
          (
            subkey,
          ) => ({
            $key: JSON.stringify([key, subkey]),
            noticeId: key,
            label: row.title.trim(),
          }),
        )
        : []
    )
    .slice(0, 32);
  assert.deepEqual(stored, { items });
  for (const at of [2 * index, 2 * index + 1]) {
    assert.equal(portable(wire[at]), nativeRows[at]);
    const result = JSON.parse(nativeRows[at]);
    assert.equal(result.ok, true, JSON.stringify(result));
    assert.deepEqual(result.view, { items });
  }
}
console.log(
  `Plain JS, native/Wasm bytes, and SQLite agree on ${cases.length} views`,
);
