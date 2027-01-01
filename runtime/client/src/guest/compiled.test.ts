import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { bumpSecond } from "../../test/guest/compiled.ts";
import type { RenderEvent } from "../render/change.ts";
import type { GuestNode, ValueShape } from "../render/ir.ts";
import { UnavailableValue } from "../render/sinks.ts";
import { compiledGuestHost, guestSession } from "./compiled.ts";

describe("Compiled guest calls", () => {
  it("shares guest file reads only within one space and session", () => {
    const unexpected = () => {
      throw new Error("Unexpected guest request");
    };
    const session = guestSession(
      new URL("https://example.org"),
      "viewer",
      unexpected,
      unexpected,
    );
    const space = "1".repeat(64);
    const hash = "2".repeat(64);
    const load = session.plan(space, hash);
    expect(session.plan(space, hash)).toBe(load);
    expect(session.plan("3".repeat(64), hash)).not.toBe(load);
    session.retire();
    session.resume();
    expect(session.plan(space, hash)).not.toBe(load);
  });

  it("refuses stale handles and submits only the visible duplicate", async () => {
    const file = { specifier: "", hash: "", type: "", size: 0 };
    const node: GuestNode = {
      kind: "Guest",
      version: 1,
      grants: [],
      document: file,
      script: file,
      assets: new Map(),
      bindings: [
        {
          kind: "collection",
          name: "items",
          hole: 3,
          shape: {
            kind: "record",
            name: "",
            fields: [
              { kind: "string", name: "name", fields: [] },
              { kind: "number", name: "count", fields: [] },
            ],
          },
        },
        {
          kind: "verb",
          name: "bump",
          shape: {
            kind: "record",
            name: "",
            fields: [{ kind: "ref", name: "item", fields: [] }],
          },
        },
      ],
      events: new Map([["bump", {
        target: { kind: "Handler", handler: 1 },
        argument_row_type: 1,
        arguments: new Map([[0, { kind: "Handle", name: "item" }]]),
        lookups: [],
        session_reads: new Set(),
        prediction: { kind: "ConfirmedOnly" },
      }]]),
    };
    const rows = ["a", "b"].map((id) => ({
      0: { relation: 5, id: id.repeat(64) },
      1: { 0: "A", 1: 0 },
    }));
    const sent: RenderEvent[] = [];
    const result = await bumpSecond(
      node,
      1,
      4,
      new Map([[3, rows]]),
      (event) => {
        sent.push(event);
        return Promise.resolve({ kind: "committed" });
      },
    );
    expect(result).toEqual({ kind: "committed" });
    expect(sent).toEqual([{
      instance: 1,
      subId: 1,
      bindingIndex: 4,
      eventType: "bump",
      handles: { item: rows[1][0] },
      payload: {},
    }]);
  });

  it("tells the guest that an input is withheld and keeps the others", () => {
    const file = { specifier: "", hash: "", type: "", size: 0 };
    const text: ValueShape = { kind: "string", name: "", fields: [] };
    const row: ValueShape = {
      kind: "record",
      name: "",
      fields: [{ kind: "string", name: "name", fields: [] }],
    };
    const host = compiledGuestHost(
      { viewer: "did:example:viewer", bounds },
      {
        kind: "Guest",
        version: 1,
        grants: [],
        document: file,
        script: file,
        assets: new Map(),
        bindings: [
          { kind: "input", name: "title", hole: 0, shape: text },
          { kind: "input", name: "price", hole: 1, shape: text },
          { kind: "input", name: "fruit", hole: 2, shape: row },
          { kind: "collection", name: "items", hole: 3, shape: row },
        ],
        events: new Map(),
      },
      1,
      0,
      new Map<number, unknown>([
        [0, "Pears"],
        ...[1, 2, 3].map((hole) =>
          [hole, new UnavailableValue("refused")] as const
        ),
      ]),
      () => Promise.reject(new Error("No event is expected")),
      new AbortController().signal,
    );
    const refused = { unavailable: "refused", label: "public" };
    expect({ ...host.read({ items: { cursor: 0, count: 2 } })?.inputs })
      .toEqual({
        title: { value: "Pears", label: "public" },
        price: refused,
        fruit: refused,
        items: refused,
      });
  });
});

const bounds = {
  eventsPerSecond: 1,
  queuedEvents: 1,
  window: 2,
  presencePerSecond: 1,
  presenceBytes: 64,
};
