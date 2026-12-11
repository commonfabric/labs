// Drives the same JSON wire request through the native CLI and Wasm.
// deno-lint-ignore-file no-external-import
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { readFile } from "node:fs/promises";
import { createInterface } from "node:readline";

export async function parity(native, wasm) {
  const { instance } = await WebAssembly.instantiate(await readFile(wasm));
  const { alloc, dealloc, evaluate, memory } = instance.exports;
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();
  const child = spawn(native, [], { stdio: ["pipe", "pipe", "inherit"] });
  const replies = createInterface({ input: child.stdout })
    [Symbol.asyncIterator]();

  function portable(request) {
    const bytes = encoder.encode(request);
    const address = alloc(bytes.length);
    assert.notEqual(address, 0);
    new Uint8Array(memory.buffer, address, bytes.length).set(bytes);
    const answer = evaluate(address, bytes.length);
    assert.notEqual(answer, 0n);
    const start = Number(answer >> 32n);
    const length = Number(answer & 0xffff_ffffn);
    const result = decoder.decode(new Uint8Array(memory.buffer, start, length));
    dealloc(start, length);
    return result;
  }

  async function exact(request) {
    const wire = JSON.stringify(request);
    const start = performance.now();
    child.stdin.write(wire + "\n");
    const { value: result, done } = await replies.next();
    const received = performance.now();
    assert.equal(done, false);
    assert.equal(portable(wire), result);
    return {
      result: JSON.parse(result),
      nativeMs: received - start,
      wasmMs: performance.now() - received,
    };
  }
  return {
    exact,
    close() {
      child.stdin.end();
      child.kill();
    },
  };
}
