import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { EngineSession } from "../../src/driver/engine.ts";
import {
  type Bytes,
  decodeServerMessage,
  encodeMessage,
  type FirstMessage,
} from "../../src/protocol/mod.ts";
import { writePlanTable } from "../../src/protocol/plan-table.ts";
import { signedSocket } from "../session.fixture.ts";

const hash = "11".repeat(32);
const whole = writePlanTable(new Map([[hash, Uint8Array.of(1, 2, 3)]]));
const named = writePlanTable(new Map([[hash, new Uint8Array()]]));

/** Returns the bytes of a baseline for the first view of a session. */
function baseline(plans: Bytes, seq = 1n) {
  return encodeMessage({
    kind: "first",
    seq,
    subId: 0x10000,
    requestId: 1,
    generation: 7n,
    positions: { space: 5n, user: 6n },
    plans,
    identifiers: Uint8Array.of(4),
    labels: Uint8Array.of(5),
    rows: Uint8Array.of(6),
    supportRows: Uint8Array.of(7),
    changes: Uint8Array.of(8),
  } as FirstMessage);
}

/** Delivers `bytes` to a new view, and returns what its two readers get. */
async function open(session: EngineSession, bytes: Bytes) {
  const view = session.mount();
  const screen = view.open({
    space: "22".repeat(32),
    instance: "33".repeat(32),
    view: 0,
    subId: 1,
    parameters: new Uint8Array(),
    window: { cursor: new Uint8Array(), count: 1 },
    includeChanges: true,
  });
  const message = decodeServerMessage(bytes);
  if (message.kind !== "first") throw new Error("Expected a baseline");
  session.receive(message, bytes);
  const delivered: Bytes[] = [];
  view.listen((bytes) => delivered.push(bytes));
  view.adopt({
    kind: "subscribe",
    requestId: 1,
    space: "22".repeat(32),
    view: 0,
    subId: view.subId,
    parameters: new Uint8Array(),
    window: { cursor: new Uint8Array(), count: 1 },
    heldPlanHashes: [],
    includeChanges: true,
  });
  return { screen: await screen, delivered };
}

describe("EngineSession", () => {
  describe("instance members", () => {
    describe("receive()", () => {
      it("gives the host and the worker a named plan with its bytes", async () => {
        const session = new EngineSession(signedSocket(), {
          fill: () => whole,
        });

        const { screen, delivered } = await open(session, baseline(named));

        expect(screen.plans).toEqual(whole);
        expect(delivered).toEqual([baseline(whole)]);
      });

      it("passes the received bytes on when they are complete", async () => {
        const session = new EngineSession(signedSocket(), {
          fill: (table) => table,
        });
        const bytes = baseline(whole);

        const { delivered } = await open(session, bytes);

        expect(delivered[0]).toBe(bytes);
      });

      it("throws given a plan that cannot be filled", () => {
        const session = new EngineSession(signedSocket(), {
          fill() {
            throw new Error("not kept");
          },
        });
        const bytes = baseline(named);
        const message = decodeServerMessage(bytes);
        if (message.kind !== "first") throw new Error("Expected a baseline");

        expect(() => session.receive(message, bytes)).toThrow("not kept");
      });
    });
  });
});
