/** Replays the same byte calls in the native CLI and a WebAssembly instance. */

// These built-ins belong to the Node replay host.
// deno-lint-ignore no-external-import
import assert from "node:assert/strict";
// deno-lint-ignore no-external-import
import { Buffer } from "node:buffer";
// deno-lint-ignore no-external-import
import { spawnSync } from "node:child_process";
// deno-lint-ignore no-external-import
import { readFile } from "node:fs/promises";

import {
  corpus,
  generatedFunctions,
  lanes,
  mutantCase,
  seed,
} from "./corpus.mjs";
import { byte, join, Reader, u32 } from "./wire.mjs";

const [native, recordPlan, wasmPath, mutantPath] = process.argv.slice(2);
assert.ok(
  native && recordPlan && wasmPath,
  "expected native CLI, plan recorder, and Wasm paths",
);

function run(command, args, input) {
  const result = spawnSync(command, args, {
    input,
    maxBuffer: 32 * 1024 * 1024,
  });
  if (result.error) throw result.error;
  assert.equal(result.status, 0, `${command}: ${result.stderr}`);
  return result;
}

function replayNative(calls) {
  const stream = join(
    ...calls.map(({ opcode, bytes }) =>
      join(byte(opcode), u32(bytes.length), bytes)
    ),
  );
  const result = run(native, [], stream);
  const count = /^ABI entries=(\d+)\n$/.exec(result.stderr.toString());
  assert.ok(count, "native host reported its call count");
  const reader = new Reader(result.stdout);
  const observations = calls.map(() => reader.blob());
  reader.finish();
  return { entries: Number(count[1]), observations };
}

async function replayWasm(path, calls) {
  const { instance } = await WebAssembly.instantiate(await readFile(path));
  const {
    memory,
    alloc,
    dealloc,
    reset,
    install,
    evaluate_batch,
    check_flows,
    run_operation,
  } = instance.exports;
  const handlers = [install, evaluate_batch, check_flows, run_operation];
  let entries = 0;
  const observations = calls.map(({ opcode, bytes, name }) => {
    entries++;
    if (opcode === 4) {
      assert.equal(bytes.length, 0);
      reset();
      return Buffer.alloc(0);
    }
    const address = alloc(bytes.length) >>> 0;
    assert.ok(address, `${name}: alloc failed`);
    new Uint8Array(memory.buffer, address, bytes.length).set(bytes);
    const packed = handlers[opcode](address, bytes.length);
    assert.notEqual(packed, 0n, `${name}: missing reply`);
    const offset = Number(BigInt.asUintN(64, packed) >> 32n);
    const size = Number(packed & 0xffffffffn);
    const copy = Buffer.from(new Uint8Array(memory.buffer, offset, size));
    dealloc(offset, size);
    return copy;
  });
  reset();
  return { entries, observations };
}

/** Reports the first differing byte, including the replay call that produced it. */
function compare(calls, expected, actual) {
  assert.equal(expected.entries, calls.length, "native ABI entries");
  assert.equal(actual.entries, expected.entries, "native and Wasm ABI entries");
  for (const [index, { name }] of calls.entries()) {
    const left = expected.observations[index];
    const right = actual.observations[index];
    if (!left.equals(right)) {
      const limit = Math.min(left.length, right.length);
      let offset = 0;
      while (offset < limit && left[offset] === right[offset]) offset++;
      const from = Math.max(0, offset - 4);
      const to = offset + 8;
      const native = left.subarray(from, to).toString("hex");
      const wasm = right.subarray(from, to).toString("hex");
      throw new Error(
        `ABI parity mismatch at call ${index + 1} (${name}), byte ${offset}; ` +
          `native=${native} (${left.length} bytes), Wasm=${wasm} (${right.length} bytes)`,
      );
    }
  }
}

const calls = corpus(
  run(recordPlan, []).stdout,
  run(recordPlan, [String(seed)]).stdout,
  run(recordPlan, ["flows"]).stdout,
  run(recordPlan, ["flows-unknown"]).stdout,
);
const nativeRun = replayNative(calls);
const wasmRun = await replayWasm(wasmPath, calls);
compare(calls, nativeRun, wasmRun);
for (const [index, { name, check }] of calls.entries()) {
  try {
    check(nativeRun.observations[index]);
  } catch (error) {
    throw new Error(`Unexpected observation at call ${index + 1} (${name})`, {
      cause: error,
    });
  }
}
const size = nativeRun.observations.reduce(
  (total, value) => total + value.length,
  0,
);
console.log(
  `Two builds agree on ${calls.length} byte calls and ${size} reply bytes; ` +
    `${generatedFunctions} generated functions × ${lanes} inputs (seed ${seed}); ` +
    `ABI entries native=${nativeRun.entries}, Wasm=${wasmRun.entries}.`,
);

if (mutantPath) {
  const mutantRun = await replayWasm(mutantPath, calls);
  assert.throws(
    () => compare(calls, nativeRun, mutantRun),
    (error) => {
      assert.match(error.message, /^ABI parity mismatch at call \d+/);
      assert.ok(error.message.includes(mutantCase), error.message);
      console.log(
        `T-VERIFY-1 rejected the UTF-16 Wasm build: ${error.message}`,
      );
      return true;
    },
    "the byte comparison must reject a Wasm build using UTF-16 ordering",
  );
}
