// deno-lint-ignore-file no-external-import
import assert from "node:assert/strict";
import { parity } from "./parity.mjs";

const chunks = [];
for await (const chunk of process.stdin) chunks.push(chunk);
const { plan } = JSON.parse(Buffer.concat(chunks).toString());
const [native, wasm, mode] = process.argv.slice(2);
const { exact, close } = await parity(native, wasm);
const captured = mode === "captured";

function median(samples) {
  return [...samples].sort((left, right) => left - right)[
    Math.floor(samples.length / 2)
  ].toFixed(2);
}

try {
  for (const history of [100, 1000, 10000]) {
    const snapshot = {
      preferences: { ada: { route: "A" }, bo: { route: "B" } },
      departures: {},
      reminders: {},
    };
    if (captured) delete snapshot.preferences.ada;
    for (let index = 0; index < history; index++) {
      snapshot.departures[`history-${index}`] = {
        route: "Other line",
        caption: "Old public departure",
      };
      snapshot.reminders[JSON.stringify(["ada", `history-${index}`])] = {
        line: "Other line",
        issuer: "ada",
        caption: "Old private reminder",
      };
    }
    for (const [route, issuer] of [["A", "ada"], ["B", "bo"]]) {
      for (const suffix of ["1", "2"]) {
        snapshot.departures[`${route}${suffix}`] = {
          route,
          caption: `Departure ${suffix}`,
        };
        snapshot.reminders[JSON.stringify([issuer, `${route}${suffix}`])] = {
          line: route,
          issuer,
          caption: `${issuer} reminder ${suffix}`,
        };
      }
      const other = issuer === "ada" ? "bo" : "ada";
      snapshot.reminders[JSON.stringify([other, `${route}-other`])] = {
        line: route,
        issuer: other,
        caption: "Private matching reminder",
      };
    }
    const nativeSamples = [];
    const wasmSamples = [];
    for (let index = 0; index < 9; index++) {
      const actor = { id: index % 2 ? "bo" : "ada", role: "reader" };
      const expected = {};
      const route = snapshot.preferences[actor.id]?.route ??
        (captured ? "A" : null);
      for (
        const [name, column] of [
          ["departures", "route"],
          ["reminders", "line"],
        ]
      ) {
        const rows = Object.entries(snapshot[name]).filter(([, row]) =>
          row[column] === route && (!row.issuer || row.issuer === actor.id)
        ).sort(([left], [right]) => left < right ? -1 : left > right ? 1 : 0);
        expected[name] = {
          rows: rows.map(([$key, { caption }]) => ({ $key, caption })),
        };
      }
      const { result, nativeMs, wasmMs } = await exact({
        op: "read",
        plan,
        snapshot,
        actor,
      });
      assert.equal(result.ok, true, JSON.stringify(result));
      assert.deepEqual(result.view, expected);
      assert.equal(result.view.departures.rows.length, 2);
      assert.equal(result.view.reminders.rows.length, 2);
      if (index > 0) {
        nativeSamples.push(nativeMs);
        wasmSamples.push(wasmMs);
      }
    }
    console.log(JSON.stringify({
      unrelatedRowsPerProvider: history,
      rowsPerResult: 2,
      nativeWireMedianMs: median(nativeSamples),
      wasmWireMedianMs: median(wasmSamples),
    }));
  }
} finally {
  close();
}
