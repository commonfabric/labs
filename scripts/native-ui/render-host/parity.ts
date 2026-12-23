/** Compare a recording of a mounted list, its reorder and its removal. */
import { assert, assertEquals } from "@std/assert";
import { readCoreReply } from "../../../runtime/client/src/protocol/binary.ts";
import { decodeServerMessage } from "../../../runtime/client/src/protocol/codec.ts";

const bootstrap = Deno.args[2] === "--bootstrap";
const module = await WebAssembly.instantiate(await Deno.readFile(Deno.args[0]));
const { memory, alloc, dealloc, deliver, tick } = module.instance.exports as {
  memory: WebAssembly.Memory;
  alloc: (size: number) => number;
  dealloc: (start: number, size: number) => void;
  deliver: (start: number, size: number) => bigint;
  tick: (start: number, size: number) => bigint;
};
function call(operation: typeof tick, frame: Uint8Array) {
  const ptr = alloc(frame.length);
  new Uint8Array(memory.buffer, ptr, frame.length).set(frame);
  const result = operation(ptr, frame.length);
  const start = Number(result >> 32n), size = Number(result & 0xffffffffn);
  const response = new Uint8Array(memory.buffer, start, size).slice();
  dealloc(start, size);
  return readCoreReply(response);
}
const recording = await Deno.readFile(Deno.args[1]);
let offset = 0;
function read() {
  const length = new DataView(recording.buffer).getUint32(offset, true);
  offset += 4;
  const value = recording.subarray(offset, offset + length);
  offset += length;
  return value;
}
for (let i = 0; i < 4; i++) {
  const frame = read();
  call(deliver, frame);
  const changes = call(
    tick,
    new Uint8Array([67, 82, 65, 66, 1, ...Array(8).fill(0)]),
  );
  // Only the browser receives the optional deadline and presence trailer.
  assertEquals(
    changes.slice(-12),
    new Uint8Array([...Array(8).fill(255), 0, 0, 0, 0]),
  );
  const browser = changes.slice(0, -12);
  const native = readCoreReply(read());
  if (i === 0) {
    const first = decodeServerMessage(frame);
    assert(first.kind === "first");
    assertEquals(first.changes !== undefined, bootstrap);
    if (first.changes !== undefined) {
      // The browser adopts checked commands on delivery. Its next tick
      // must be empty, while native still owes its renderer a first paint.
      assert(first.changes.length > 8);
      assertEquals(native, first.changes);
      assertEquals(browser, new Uint8Array(8));
      continue;
    }
  }
  assertEquals(native, browser);
}
assertEquals(offset, recording.length);
console.log("Four native change lists match browser Wasm byte for byte");
