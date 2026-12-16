/** The shared byte corpus covers both directions and tagged read options. */

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import vectors from "../../../core/abi/vectors/messages.json" with {
  type: "json",
};
import {
  decodeClientMessage,
  decodeDescription,
  decodeRows,
  decodeServerMessage,
  encodeDescription,
  encodeMessage,
} from "./mod.ts";

function roundTrip(hex: string) {
  const bytes = Uint8Array.fromHex(hex);
  if (bytes[5] === 0) {
    const m = decodeClientMessage(bytes);
    if (m.kind !== "subscribe") throw new TypeError("Expected subscription");
    return {
      value: {
        ...m,
        parameters: m.parameters.toHex(),
        window: { ...m.window, cursor: m.window.cursor.toHex() },
        positions: {
          space: String(m.positions?.space),
          generation: String(m.positions?.generation),
        },
      },
      hex: encodeMessage(m).toHex(),
    };
  }
  const m = decodeDescription(bytes);
  const tagged = { ...m, session: 42 };
  expect(decodeDescription(encodeDescription(tagged))).toEqual(tagged);
  return {
    value: m.kind === "describe" ? m : { ...m, seq: String(m.seq) },
    hex: encodeDescription(m).toHex(),
  };
}

describe("describe", () => {
  it("round trips an instance contract inside an optional", () => {
    const packet = decodeDescription(
      Uint8Array.fromHex(vectors.reads.delivery.interface),
    );
    if (packet.kind !== "described") {
      throw new TypeError("Expected description");
    }
    const rows = {
      kind: "optional",
      element: { kind: "instance", interfaceId: 7 },
    } as const;
    const description = {
      ...packet,
      exports: packet.exports.map((item) =>
        item.kind === "verb" ? item : { ...item, rows }
      ),
    };
    expect(decodeDescription(encodeDescription(description))).toEqual(
      description,
    );
  });

  it("round trips the declared indexes of exported expressions", () => {
    const reply = decodeDescription(
      Uint8Array.fromHex(vectors.reads.delivery.interface),
    );
    if (reply.kind !== "described") throw new TypeError("Expected interface");
    const message = {
      ...reply,
      indexes: [{
        relation: 1,
        index: 2,
        query: 3,
        expression: "thread",
        keys: [
          "field(4) asc",
          "field(5) desc",
          "input-order asc",
          "row-id asc",
        ],
      }],
    };
    expect(decodeDescription(encodeDescription(message))).toEqual(message);
  });

  for (const v of [...vectors.reads.accepted, ...vectors.reads.skipped]) {
    it(
      ("canonical" in v ? "skips unknown fields on " : "round trips ") + v.name,
      () => {
        expect(roundTrip(v.hex)).toEqual({
          value: v.value,
          hex: "canonical" in v ? v.canonical : v.hex,
        });
      },
    );
  }
  for (const v of vectors.reads.refused) {
    it("refuses " + v.name, () => {
      expect(() => roundTrip(v.hex)).toThrow();
    });
  }
});

describe("row deliveries from the signed socket", () => {
  const packets = vectors.reads.delivery;
  for (const kind of ["first", "frame"] as const) {
    it("checks and decodes a plan-free " + kind, () => {
      const description = decodeDescription(
        Uint8Array.fromHex(packets.interface),
      );
      const packet = decodeServerMessage(Uint8Array.fromHex(packets[kind]));
      if (description.kind !== "described" || packet.kind !== kind) {
        throw new TypeError("Unexpected delivery");
      }
      const rows = decodeRows(packet, 1, description);
      expect(rows.planHash).toEqual(description.planHash);
      expect(rows.view).toBe(0);
      const values = rows.edits.flatMap((edit) =>
        edit.kind === "update" ? [edit.fields.get(0)?.value] : []
      );
      expect(values).toEqual([{
        kind: "int",
        value: kind === "first" ? 0n : 7n,
      }]);
      expect(() =>
        decodeRows(packet, 1, { ...description, planHash: "00".repeat(32) })
      ).toThrow();
    });
  }
});
