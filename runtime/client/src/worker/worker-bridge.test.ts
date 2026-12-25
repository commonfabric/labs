/** Checks what the page learns about a browser core that stopped. */

import {
  assert,
  assertEquals,
  assertInstanceOf,
  assertRejects,
} from "@std/assert";
import { it } from "@commonfabric/test-support/test";

import { openWorkerCore } from "./worker-bridge.ts";

/**
 * A core of three functions. `alloc` returns 8, `dealloc` traps, and every
 * other entry runs `body`.
 */
function stoppingCore(body: number[]): Uint8Array<ArrayBuffer> {
  const text = (value: string) => [
    value.length,
    ...new TextEncoder().encode(value),
  ];
  const section = (id: number, bytes: number[]) => [id, bytes.length, ...bytes];
  const entries = ["deliver", "submit", "unsubscribe", "guest_can_write"];
  const functions: [string, number][] = [
    ["alloc", 0],
    ["dealloc", 1],
    ["tick", 2],
    ...entries.map((name): [string, number] => [name, 2]),
  ];
  return new Uint8Array([
    ...[0, 0x61, 0x73, 0x6d, 1, 0, 0, 0],
    // A function without parameters, and one whose result is an i32.
    ...section(1, [2, 0x60, 0, 0, 0x60, 0, 1, 0x7f]),
    ...section(3, [3, 1, 0, 0]),
    ...section(5, [1, 0, 1]),
    ...section(7, [
      functions.length + 1,
      ...[...text("memory"), 2, 0],
      ...functions.flatMap(([name, index]) => [...text(name), 0, index]),
    ]),
    ...section(10, [
      3,
      ...[4, 0, 0x41, 8, 0x0b],
      ...[3, 0, 0, 0x0b],
      ...[body.length + 2, 0, ...body, 0x0b],
    ]),
  ]);
}

it("tells the place at which the browser core stopped", async () => {
  // No operation and `unreachable`, or a call of itself without an end.
  for (const body of [[1, 0], [0x10, 2]]) {
    const module = stoppingCore(body);
    const worker = openWorkerCore(module.slice());
    try {
      const error = await assertRejects(
        async () => await worker.core.tick(1),
        Error,
        "Browser core worker failed",
      );
      assertInstanceOf(error.cause, Error);
      const [, first] = (error.cause.stack ?? "").split("\n");
      // Deno prints 0 for the number of every function, unlike the browsers.
      const [, address] = /:wasm-function\[\d+\]:0x([0-9a-f]+)\)?$/
        .exec(first) ?? [];
      // The code of `tick` is the end of the module. It has a byte before
      // `body` and one after it.
      assert(parseInt(address, 16) >= module.length - body.length - 2, first);
      assertEquals(worker.failed, true);
    } finally {
      worker.close();
    }
  }
});
