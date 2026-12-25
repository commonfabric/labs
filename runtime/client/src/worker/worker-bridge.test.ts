/** Checks what the page learns about a browser core that stopped. */

import {
  assertEquals,
  assertInstanceOf,
  assertMatch,
  assertRejects,
} from "@std/assert";
import { it } from "@commonfabric/test-support/test";

import { openWorkerCore } from "./worker-bridge.ts";

/** A core whose `alloc` returns 8. Its other two functions trap. */
function stoppingCore(): Uint8Array<ArrayBuffer> {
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
      ...[4, 0, 1, 0, 0x0b],
    ]),
  ]);
}

/** The address of the `unreachable` in the function that `tick` calls. */
const TICK = "0x" + (stoppingCore().length - 2).toString(16);

it("tells the place at which the browser core stopped", async () => {
  const worker = openWorkerCore(stoppingCore());
  try {
    const error = await assertRejects(
      async () => await worker.core.tick(1),
      Error,
      "Browser core worker failed",
    );
    assertInstanceOf(error.cause, Error);
    // Not the address of `dealloc`, which would trap as well.
    const [, first] = (error.cause.stack ?? "").split("\n");
    assertMatch(first, new RegExp(`:wasm-function\\[\\d+\\]:${TICK}\\)?$`));
    assertEquals(worker.failed, true);
  } finally {
    worker.close();
  }
});
