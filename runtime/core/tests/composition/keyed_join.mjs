// Runs the same authored plan on both execution profiles.
// deno-lint-ignore-file no-external-import
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { parity } from "./parity.mjs";

const [native, wasm, artifactPath] = process.argv.slice(2);
const { plan } = JSON.parse(await readFile(artifactPath, "utf8"));
const { exact, close } = await parity(native, wasm);

const actor = { id: "fixture-reader", role: "reader" };
const base = { op: "read", plan, actor };
const duplicate = {
  rooms: {
    "east": { code: "x", name: "East" },
    "west": { code: "x", name: "West" },
  },
  reservations: {
    "1": { roomCode: "x", attendee: "Alex" },
    "2": { roomCode: "x", attendee: "Alex" },
    "3": { roomCode: "missing", attendee: "Other" },
  },
};
try {
  const first = (await exact({ ...base, snapshot: duplicate })).result;
  assert.equal(first.ok, true, JSON.stringify(first));
  const keys = first.view.assignments.map((pair) => JSON.parse(pair.$key));
  assert.deepEqual(keys, [
    ["east", "1"],
    ["east", "2"],
    ["west", "1"],
    ["west", "2"],
  ]);
  const edited = structuredClone(duplicate);
  edited.rooms.east.name = "East annex";
  const retained = (await exact({ ...base, snapshot: edited })).result;
  assert.deepEqual(
    retained.view.assignments.map((pair) => JSON.parse(pair.$key)),
    keys,
  );
  assert.equal(retained.view.assignments[0].room, "East annex");

  for (
    const modify of [
      (p) => p.tables.rooms.read = "issuer",
      (p) => delete p.viewInputs.relations.rooms,
      (p) => p.view.assignments.left.key = "absent",
      (p) => p.view.assignments.limit = 4097,
    ]
  ) {
    const rejected = structuredClone(plan);
    modify(rejected);
    const reply =
      (await exact({ ...base, plan: rejected, snapshot: duplicate })).result;
    assert.equal(reply.error.code, "invalid_plan");
  }

  for (const size of [100, 1000, 10000]) {
    const rooms = {}, reservations = {};
    for (let i = 0; i < size; i++) {
      const key = String(i).padStart(5, "0");
      rooms["r" + key] = { code: key, name: "Room " + key };
      reservations["s" + key] = {
        roomCode: i === 0 || i === size - 1 ? key : "unmatched-" + key,
        attendee: "Guest " + key,
      };
    }
    const times = [];
    for (let run = 0; run < 8; run++) {
      const { result, nativeMs, wasmMs } = await exact({
        ...base,
        snapshot: { rooms, reservations },
      });
      assert.equal(result.ok, true, JSON.stringify(result));
      const expected = [];
      for (const i of [0, size - 1]) {
        const key = String(i).padStart(5, "0");
        expected.push({
          $key: JSON.stringify(["r" + key, "s" + key]),
          room: "Room " + key,
          attendee: "Guest " + key,
        });
      }
      assert.deepEqual(result.view.assignments, expected);
      times.push({ nativeMs, wasmMs });
    }
    const median = (name) =>
      times.slice(1).map((time) => time[name])
        .sort((a, b) => a - b)[3].toFixed(3);
    console.log(
      `${size} rows/side: 2 matches, native IPC ${
        median("nativeMs")
      } ms, Wasm wire ${median("wasmMs")} ms`,
    );
  }
} finally {
  close();
}
