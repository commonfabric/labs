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
          refused() {},
        });

        const { screen, delivered } = await open(session, baseline(named));

        expect(screen.plans).toEqual(whole);
        expect(delivered).toEqual([baseline(whole)]);
      });

      it("passes the received bytes on when they are complete", async () => {
        const session = new EngineSession(signedSocket(), {
          fill: (table) => table,
          refused() {},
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
          refused() {},
        });
        const bytes = baseline(named);
        const message = decodeServerMessage(bytes);
        if (message.kind !== "first") throw new Error("Expected a baseline");

        expect(() => session.receive(message, bytes)).toThrow("not kept");
      });

      const refusal = { kind: "refusal", seq: 1n, requestId: 1 } as const;
      const refused = { ...refusal, reason: "refused" } as const;
      const frame = {
        kind: "frame",
        seq: 1n,
        plans: new Uint8Array(),
        identifiers: new Uint8Array(),
        labels: new Uint8Array(),
        deltas: [],
        outcomes: [],
      } as const;
      const denial = { requestId: 1, code: "not-found" } as const;
      const bound = { limit: "rows", value: 1n } as const;
      const [mounted, directory] = [0x10000, 0xffff_ffff];
      const cases: [string, number, Parameters<EngineSession["receive"]>[0]][] =
        [
          ["a view of the page", 1, { ...refused, subId: mounted }],
          ["a view whose plan cannot run", 1, {
            ...refused,
            subId: mounted,
            code: "unavailable",
          }],
          ["an open view in a frame", 1, {
            ...frame,
            refusals: [{ ...denial, subId: mounted }],
          }],
          ["a view for a bound", 0, {
            ...refused,
            subId: mounted,
            code: "budget",
            bound,
          }],
          ["a view while it is busy", 0, {
            ...refusal,
            subId: mounted,
            reason: "busy",
            retryAfterMs: 60_000,
          }],
          ["a read of the directory", 0, { ...refused, subId: directory }],
          ["a read of the directory in a frame", 0, {
            ...frame,
            refusals: [{ ...denial, subId: directory }],
          }],
          ["no view in a frame", 0, frame],
        ];
      for (const [name, times, message] of cases) {
        const what = times ? "reports" : "does not report";
        it(`${what} the refusal of ${name}`, () => {
          let calls = 0;
          const session = new EngineSession(signedSocket(), {
            fill: (table) => table,
            refused: () => calls++,
          });
          session.mount();

          session.receive(message, new Uint8Array());

          expect(calls).toBe(times);
        });
      }

      it("forgets the plans of a refused part in its own space", () => {
        const spaces: (string | undefined)[] = [];
        const session = new EngineSession(signedSocket(), {
          fill: (table) => table,
          refused: (space) => spaces.push(space),
        });
        const view = session.mount();
        const subId = view.nextPart()!;
        const space = "44".repeat(32);
        const sub = {
          kind: "subscribe",
          requestId: 1,
          space: "22".repeat(32),
          view: 0,
          subId: view.subId,
          parameters: new Uint8Array(),
          window: { cursor: new Uint8Array(), count: 1 },
          heldPlanHashes: [],
          includeChanges: true,
        } as const;
        view.adopt(sub);
        view.adopt({ ...sub, requestId: 2, subId, space, page: "public" });

        session.receive({ ...refused, subId, requestId: 2 }, new Uint8Array());
        session.receive(
          { ...frame, seq: 2n, refusals: [{ ...denial, subId }] },
          new Uint8Array(),
        );
        view.forget(subId);
        session.receive({ ...refused, seq: 3n, subId }, new Uint8Array());

        expect(spaces).toEqual([space, space]);
      });

      it("ignores a refusal for a view that already closed", () => {
        const spaces: (string | undefined)[] = [];
        const session = new EngineSession(signedSocket(), {
          fill: (table) => table,
          refused: (space) => spaces.push(space),
        });
        const view = session.mount();
        view.close();

        session.receive({ ...refused, subId: view.subId }, new Uint8Array());

        expect(spaces).toEqual([]);
      });

      it("reports the space of a view that this session opened", async () => {
        const spaces: (string | undefined)[] = [];
        const session = new EngineSession(signedSocket(), {
          fill: (table) => table,
          refused: (space) => spaces.push(space),
        });
        await open(session, baseline(whole));

        session.receive(
          { ...refused, seq: 2n, subId: mounted },
          new Uint8Array(),
        );

        expect(spaces).toEqual(["22".repeat(32)]);
      });
    });
  });
});
