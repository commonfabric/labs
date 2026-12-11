// Compares the authored grouped summary with an independent nested-read oracle.
// deno-lint-ignore-file no-external-import
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { parity } from "./parity.mjs";

const [native, wasm, artifact] = process.argv.slice(2);
const { plan } = JSON.parse(await readFile(artifact, "utf8"));
const { exact, close } = await parity(native, wasm);
const actor = { id: "fixture-reader", role: "reader" };

function dataset(size) {
  const rooms = {};
  const reservations = {};
  for (let i = 0; i < size; i++) {
    const key = "r" + String(i).padStart(5, "0");
    rooms[key] = { code: String(i % 13), name: "Room " + i };
    reservations["p" + key] = { roomCode: String(i % 9), seats: i % 7 + 1 };
  }
  return { rooms, reservations };
}

function oracle({ rooms, reservations }) {
  return Object.entries(rooms).slice(0, 20).map(([key, room]) => {
    const sizes = Object.values(reservations)
      .filter((row) => row.roomCode === room.code).map((row) => row.seats).sort(
        (a, b) => a - b,
      );
    return {
      $key: key,
      room: room.name,
      bookings: sizes.length,
      occupied: sizes.reduce((sum, size) => sum + size, 0),
      smallest: sizes[0] ?? null,
      largest: sizes.at(-1) ?? null,
    };
  });
}

try {
  for (const size of [100, 1000, 10000]) {
    const snapshot = dataset(size);
    const expected = oracle(snapshot);
    const input = { op: "read", plan, snapshot, actor };
    const times = [];
    for (let run = 0; run < 8; run++) {
      const { result, nativeMs, wasmMs } = await exact(input);
      assert.equal(result.ok, true, JSON.stringify(result));
      assert.deepEqual(result.view.utilization, expected);
      times.push({ nativeMs, wasmMs });
    }
    const median = (name) =>
      times.slice(1).map((time) => time[name])
        .sort((a, b) => a - b)[3].toFixed(3);
    console.log(
      `${size} rows per relation: 20 visible summaries, native IPC ${
        median("nativeMs")
      } ms, Wasm wire ${median("wasmMs")} ms`,
    );
  }
} finally {
  close();
}
