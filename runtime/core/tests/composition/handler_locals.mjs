// Compares authored scalar locals across native and Wasm with direct JS results.
// deno-lint-ignore-file no-external-import
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { parity } from "./parity.mjs";

const [native, wasm, artifactPath] = process.argv.slice(2);
const { plan } = JSON.parse(await readFile(artifactPath, "utf8"));
const { exact, close } = await parity(native, wasm);

function reference(args) {
  let label = args.preferred.trim();
  if (label === "") label = args.fallback.trim();
  let hours = args.minutes / args.interval;
  if (args.priority) {
    hours *= 1.25;
    if (hours < 2) hours += 0.25;
  } else {
    hours += 0.25;
  }
  if (Number.isNaN(hours)) hours = 0;
  const first = hours;
  hours += 0.5;
  return {
    label,
    first: Math.floor(first * 100),
    second: Math.floor(hours * 100),
  };
}

try {
  for (
    const [minutes, interval, priority, preferred] of [
      [90, 60, true, " "],
      [90, 60, false, " South "],
      [180, 60, true, " North "],
      [180, 60, false, " Outer "],
      [0, 0, false, " Zero "],
      [0, 0, true, " NaN "],
    ]
  ) {
    const args = { minutes, interval, priority, preferred, fallback: " Dock " };
    const { result } = await exact({
      op: "event",
      plan,
      event: "estimate",
      args,
      actor: { id: "writer", role: "writer" },
    });
    assert.deepEqual(result.view.estimates, [{
      $key: "current",
      ...reference(args),
    }]);
  }
  console.log(
    "Native and Wasm match JavaScript branch captures, scalar updates, and the NaN intermediate",
  );
} finally {
  close();
}
