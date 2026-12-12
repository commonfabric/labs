import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import { ceilings, checkBudget, firstTransport } from "../src/boot/mod.ts";
import {
  decodeClientMessage,
  encodeMessage,
  type SubscribeMessage,
} from "../src/protocol/mod.ts";
import { inventory } from "../scripts/check-ui-replaced-imports.ts";

describe("first screen", () => {
  it("T-CLIENT-20 drains early frames after HTTP and sends a running subscription without changes", () => {
    const subscription: SubscribeMessage = {
      kind: "subscribe",
      requestId: 1,
      subId: 1,
      space: "0100",
      instance: "0080",
      view: 1,
      parameters: new Uint8Array(),
      window: { cursor: new Uint8Array(), count: 1 },
      heldPlanHashes: [],
      includeChanges: true,
    };
    const request = encodeMessage(subscription);
    const received: number[] = [];
    const forwarded: unknown[] = [];
    const transport = firstTransport(request, Uint8Array.of(1), {
      listen(listener) {
        listener.receive(Uint8Array.of(2));
        return () => {};
      },
      send(bytes) {
        forwarded.push(decodeClientMessage(bytes));
        return true;
      },
      close() {},
    });
    transport.listen({
      connected() {},
      receive(bytes) {
        received.push(bytes[0]);
      },
      fail(error) {
        throw error;
      },
    });
    expect(received).toEqual([]);
    expect(() => transport.send(Uint8Array.of(0))).toThrow();
    transport.send(request);
    expect(received).toEqual([1, 2]);
    const running = {
      ...subscription,
      requestId: 2,
      subId: 2,
      includeChanges: false,
    };
    transport.send(encodeMessage(running));
    expect(forwarded).toEqual([running]);
  });
  it("enforces both JS budgets and the strict WASM limit at the next byte", () => {
    const sample = {
      ...ceilings,
      decodedWasm: 1000000,
    };
    checkBudget(sample, true);
    for (const limit of ["js", "decodedJs", "wasm"] as const) {
      expect(() =>
        checkBudget({ ...sample, [limit]: sample[limit] + 1 }, limit === "wasm")
      ).toThrow();
    }
  });
  it("enforces the startup limit independently of strict WASM size", () => {
    const sample = { ...ceilings, decodedWasm: 1000000 };
    checkBudget(sample, false);
    for (const startMs of [0, NaN, Infinity, ceilings.startMs + 1]) {
      expect(() => checkBudget({ ...sample, startMs }, false)).toThrow(
        "WASM startup",
      );
    }
  });
  it("checks every migrated control for replaced package imports", async () => {
    await inventory();
  });
});
