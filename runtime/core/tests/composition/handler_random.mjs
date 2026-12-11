// Compare the authored handler on native and Wasm against an independent draw oracle.
// deno-lint-ignore-file no-external-import
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { parity } from "./parity.mjs";

const [native, wasm, artifactPath, observedPath] = process.argv.slice(2);
const { plan } = JSON.parse(await readFile(artifactPath, "utf8"));
const observed = JSON.parse(await readFile(observedPath, "utf8"));
const { exact, close } = await parity(native, wasm);
const base = {
  op: "event",
  plan,
  actor: { id: "operator", role: "writer" },
  event: "sample",
};

function draws(seed, count) {
  let state = BigInt("0x" + seed);
  const u64 = (x) => BigInt.asUintN(64, x);
  return Array.from({ length: count }, () => {
    state = u64(state + 0x9e3779b97f4a7c15n);
    let x = u64((state ^ (state >> 30n)) * 0xbf58476d1ce4e5b9n);
    x = u64((x ^ (x >> 27n)) * 0x94d049bb133111ebn);
    // Top 16 bits equal floor(draw * 65536).
    return Number((x ^ (x >> 31n)) >> 48n);
  });
}

try {
  for (const randomSeed of ["0000000000000000", "ffffffffffffffff"]) {
    const expected = draws(randomSeed, 3);
    for (const extra of [false, true]) {
      const input = { ...base, randomSeed, args: { extra } };
      const { result } = await exact(input);
      assert.deepEqual(result.patches, [{
        table: "samples",
        key: extra ? "extra" : "current",
        row: { first: expected[0], second: expected[extra ? 2 : 1] },
      }]);
      assert.deepEqual((await exact(input)).result, result);
    }
  }
  for (
    const randomSeed of [
      undefined,
      0,
      "ffff",
      "FFFFFFFFFFFFFFFF",
      "000000000000000g",
    ]
  ) {
    const { result } = await exact({
      ...base,
      randomSeed,
      args: { extra: false },
    });
    assert.equal(result.ok, false);
  }
  const invalidPlan = { ...plan, view: { random: { $: "random" } } };
  const bad = await exact({ ...base, plan: invalidPlan, op: "read" });
  assert.equal(bad.result.error.code, "invalid_plan");

  for (const { seed, row, extra } of observed) {
    const request = { ...base, randomSeed: seed, args: { extra } };
    const { result } = await exact(request);
    assert.deepEqual(result.view.samples, [row]);
  }
  console.log(
    "Native and Wasm agree for known seeds, branches, malformed inputs, and recorded hosted draws",
  );
} finally {
  close();
}
