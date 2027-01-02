/** The shared byte corpus covers both directions and tagged read options. */

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import vectors from "../../../core/abi/vectors/messages.json" with {
  type: "json",
};
import {
  admitsNull,
  besideNull,
  decodeClientMessage,
  decodeDescription,
  decodeRows,
  decodeServerMessage,
  encodeDescription,
  encodeMessage,
  FrameWriter,
  type StructuralType,
} from "./mod.ts";
import { projectionEdits, reviewMounts } from "./rows.ts";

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
  it("keeps provider identifiers distinct from equal local identifiers", () => {
    const packet = decodeDescription(
      Uint8Array.fromHex(vectors.reads.delivery.interface),
    );
    if (packet.kind !== "described") throw new TypeError("Expected interface");
    const origin = {
      instance: "01".repeat(32),
      lineage: "02".repeat(32),
      planHash: "03".repeat(32),
    };
    const local = packet.exports[0]!;
    const inherited = { ...local, name: "inherited", origin };
    const message = {
      ...packet,
      delegated: true as const,
      exports: [local, inherited],
    };
    expect(decodeDescription(encodeDescription(message))).toEqual(message);
    expect(() =>
      encodeDescription({ ...message, exports: [local, { ...local, origin }] })
    ).toThrow();
    const shadowed = { ...message, exports: [local] };
    expect(decodeDescription(encodeDescription(shadowed))).toEqual(shadowed);
  });

  it("reads what a verb opens, which can be missing", () => {
    const packet = decodeDescription(
      Uint8Array.fromHex(vectors.reads.delivery.interface),
    );
    if (packet.kind !== "described") throw new TypeError("Expected interface");
    const { id, name, effects, requirements, work } = packet.exports[0]!;
    const verb = (element: StructuralType) => ({
      ...packet,
      exports: [{
        ...{ id, name, effects, requirements, work, parameters: [] },
        kind: "verb" as const,
        event: { kind: "record" as const, fields: [] },
        result: { kind: "opened" as const, element },
        needsPerson: false,
        callable: "meets" as const,
      }],
    });
    const optional = (element: StructuralType): StructuralType => ({
      kind: "optional",
      element,
    });
    const row = { kind: "reference", rowType: 1 } as const;
    const instance = { kind: "instance", interfaceId: 2 } as const;
    for (const element of [row, instance, optional(row), optional(instance)]) {
      const message = verb(element);
      expect(decodeDescription(encodeDescription(message))).toEqual(message);
    }
    const text = { kind: "scalar", name: "string" } as const;
    for (const element of [text, optional(text), optional(optional(row))]) {
      expect(() => decodeDescription(encodeDescription(verb(element))))
        .toThrow("Invalid opened result");
    }
  });

  it("keeps the server's mark on a system pattern", () => {
    const plain = decodeDescription(
      Uint8Array.fromHex(vectors.reads.delivery.interface),
    );
    if (plain.kind !== "described") throw new TypeError("Expected interface");
    expect(plain.system).toBeUndefined();
    const marked = { ...plain, system: true as const };
    const bytes = encodeDescription(marked);
    expect(decodeDescription(bytes)).toEqual(marked);
    // The mark is the last field and has no content.
    expect(bytes.slice(-5).toHex()).toBe("0900000000");
    const filled = new Uint8Array(bytes.length + 1);
    filled.set(bytes);
    filled[bytes.length - 4] = 1;
    new DataView(filled.buffer).setUint32(6, filled.length - 10, true);
    expect(() => decodeDescription(filled)).toThrow("Invalid system mark");
  });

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

  /** Returns a flat frame and the interface for its integer column. */
  function exportedFrame() {
    const description = decodeDescription(
      Uint8Array.fromHex(packets.interface),
    );
    const frame = decodeServerMessage(Uint8Array.fromHex(packets.frame));
    if (description.kind !== "described" || frame.kind !== "frame") {
      throw new TypeError("Unexpected delivery");
    }
    return { description, frame };
  }

  /** Declares another type for the column and delivers other bytes in it. */
  function deliver(type: StructuralType, value: string) {
    const { description, frame } = exportedFrame();
    const seven = "020700000000000000";
    const [before, after] = frame.deltas[0].delta.toHex().split(seven);
    const edited = {
      ...frame,
      deltas: [{
        ...frame.deltas[0],
        delta: Uint8Array.fromHex(before + value + after),
      }],
    };
    const exports = description.exports.map((item) =>
      item.kind === "verb" || item.rows.kind !== "record" ? item : {
        ...item,
        rows: {
          ...item.rows,
          fields: item.rows.fields.map((field) => ({ ...field, type })),
        },
      }
    );
    const { edits } = decodeRows(edited, 1, { ...description, exports });
    return edits.flatMap((edit) =>
      edit.kind === "update" ? [edit.fields.get(0)?.value] : []
    );
  }

  it("delivers `null` and the value of a nullable column", () => {
    const field = (id: number, name: string) => ({
      id,
      name: String(id),
      optional: false,
      label: "",
      type: { kind: "scalar", name } as const,
    });
    const type = {
      kind: "union",
      fields: [field(0, "null"), field(1, "int")],
    } as const;

    expect(deliver(type, "0b000000000100")).toEqual([
      { kind: "union", tag: 0, value: { kind: "unit" } },
    ]);
    expect(deliver(type, "0b0100000001020700000000000000")).toEqual([
      { kind: "union", tag: 1, value: { kind: "int", value: 7n } },
    ]);
    // The value of one case under the tag of the other.
    expect(() => deliver(type, "0b010000000100")).toThrow("declared type");
    expect(() => deliver(field(0, "null").type, "020700000000000000"))
      .toThrow("declared type");
  });

  it("finds `null` beside a value and behind absence", () => {
    const scalar = (name: string) => ({ kind: "scalar", name }) as const;
    const union = (...cases: [string, string][]): StructuralType => ({
      kind: "union",
      fields: cases.map(([name, type], id) => ({
        id,
        name,
        optional: false,
        label: "",
        type: scalar(type),
      })),
    });
    const optional = (element: StructuralType): StructuralType => ({
      kind: "optional",
      element,
    });
    const nullable = union(["0", "null"], ["1", "string"]);
    expect(besideNull(nullable)?.id).toBe(1);
    expect(admitsNull(optional(optional(nullable)))).toBe(true);
    expect(admitsNull(optional(scalar("string")))).toBe(false);

    // The name of the second case is its only value.
    const named = union(["0", "null"], ["open", "unit"]);
    expect(admitsNull(named)).toBe(true);
    expect(besideNull(named)).toBeUndefined();
  });

  it("finds the mounts of a page that computes some of its views", () => {
    const policies = new FrameWriter("payload");
    policies.u32(1); // Subscriptions.
    policies.u32(2);
    policies.bytes(new Uint8Array(3 * 8 + 4)); // Positions, time and partition.
    policies.blob(new Uint8Array());
    policies.u32(0); // Bindings.
    policies.u32(0); // Floors.
    policies.u32(0xffff_fffa); // The views that the page computes.
    policies.u32(2);
    policies.u32(7);
    policies.u32(8);
    policies.u32(0xffff_fff9); // An address with the rows that links name.
    policies.u32(1);
    policies.blob(new TextEncoder().encode("cf://host/space/cfrow1:"));
    policies.u32(2);
    policies.bytes(new Uint8Array(2 * 32));
    policies.u32(0xffff_fff8); // No looked-up value of a wish or an instance.
    policies.blob(new Uint8Array(2 * 4));
    policies.u32(0xffff_ffff); // One mount, which stays as it was.
    policies.u32(1);
    policies.u32(0xffff_ffff);
    policies.u32(3);
    policies.u32(0); // Inputs.
    const { frame } = exportedFrame();
    const message = { ...frame, identifiers: policies.finish() };
    expect(reviewMounts(message)).toEqual(new Map([[2, [3]]]));
  });

  it("finds the mounts of a page in a space with each kind of member", () => {
    const policies = new FrameWriter("payload");
    policies.u32(1); // Subscriptions.
    policies.u32(2);
    policies.bytes(new Uint8Array(3 * 8 + 4)); // Positions, time and partition.
    policies.blob(new Uint8Array());
    policies.u32(0); // Bindings.
    policies.u32(0); // Floors.
    policies.u32(0xffff_fffd); // Members, each with its row and its role.
    policies.u32(3);
    policies.bytes(new Uint8Array(33));
    policies.u8(0); // Everyone.
    policies.bytes(new Uint8Array(33));
    policies.u8(1); // A person.
    policies.bytes(new Uint8Array(32));
    policies.bytes(new Uint8Array(33));
    policies.u8(2); // A group.
    policies.text("group");
    policies.u32(0xffff_ffff); // One mount, which stays as it was.
    policies.u32(1);
    policies.u32(0xffff_ffff);
    policies.u32(3);
    policies.u32(0); // Inputs.
    const { frame } = exportedFrame();
    const message = { ...frame, identifiers: policies.finish() };
    expect(reviewMounts(message)).toEqual(new Map([[2, [3]]]));
  });

  it("decodes only exported rows in a frame shared with a browser", () => {
    const { description, frame } = exportedFrame();
    const identifiers = new FrameWriter("payload");
    identifiers.u32(0xffff_ffff);
    identifiers.u32(1);
    identifiers.bytes(frame.identifiers);
    // Subscription 2 has a browser policy with no mounted patterns.
    identifiers.u32(1);
    identifiers.u32(2);
    identifiers.bytes(new Uint8Array(3 * 8 + 4)); // Positions, time and partition.
    identifiers.blob(new Uint8Array());
    identifiers.u32(0); // Bindings.
    identifiers.u32(0); // Floors.
    identifiers.u32(0xffff_fffb); // Removed rows.
    identifiers.u32(1);
    identifiers.bytes(new Uint8Array(32).fill(7));
    identifiers.u32(0); // Inputs.
    const browser = { ...frame.deltas[0], subId: 2, delta: Uint8Array.of(42) };
    const mixed = {
      ...frame,
      identifiers: identifiers.finish(),
      deltas: [browser, ...frame.deltas],
    };
    expect(reviewMounts(mixed)).toEqual(new Map([[2, []]]));
    // The driver keeps both row bindings when it sends the browser its delta.
    const split = new FrameWriter("payload");
    split.u32(0xffff_ffff);
    split.u32(2);
    split.u32(3);
    split.bytes(frame.identifiers.subarray(4));
    split.bytes(mixed.identifiers.subarray(8));
    expect(
      reviewMounts({
        ...mixed,
        identifiers: split.finish(),
        deltas: [browser],
      }),
    )
      .toEqual(new Map([[2, []]]));
    expect(decodeRows(mixed, 1, description)).toEqual(
      decodeRows(frame, 1, description),
    );
    expect(() => decodeRows(mixed, 2, description)).toThrow(
      "Missing interface",
    );
    expect(() =>
      decodeRows(mixed, 1, { ...description, planHash: "00".repeat(32) })
    ).toThrow("Missing interface");
    const invalid = { ...mixed, identifiers: mixed.identifiers.slice() };
    invalid.identifiers[4] = 3;
    expect(() => decodeRows(invalid, 1, description)).toThrow(
      "Invalid row binding count",
    );
    const truncated = {
      ...mixed,
      identifiers: mixed.identifiers.slice(0, 8 + frame.identifiers.length - 1),
    };
    expect(() => decodeRows(truncated, 1, description)).toThrow();
    expect(() => reviewMounts(truncated)).toThrow();
    const reordered = { ...mixed, deltas: [...mixed.deltas].reverse() };
    expect(() => decodeRows(reordered, 1, description)).toThrow(
      "Invalid subscription order",
    );
  });

  it("accepts the maximum subscription ID in a flat frame", () => {
    const { description, frame } = exportedFrame();
    const subId = 0xffff_ffff;
    const flat = {
      ...frame,
      identifiers: frame.identifiers.slice().fill(0xff, 0, 4),
      deltas: [{ ...frame.deltas[0], subId }],
    };
    expect(decodeRows(flat, subId, description)).toEqual(
      decodeRows(frame, 1, description),
    );
  });

  it("keeps each label when a review updates the row just placed", () => {
    const w = new FrameWriter("payload");
    w.u32(1);
    w.u8(3);
    for (const word of [1, 7, 0, 2]) w.u32(word);
    const id = new Uint8Array(32).fill(7);
    w.u8(1);
    w.bytes(id);
    w.u32(0);
    w.u8(6);
    w.bool(false);
    w.u32(3);
    const text = "\uFEFFhello 🌴";
    for (const form of [2, 3, 4]) {
      w.u32(form);
      w.u8(form);
      if (form === 2) {
        w.u8(0);
        w.bool(true);
        w.u8(4);
        w.text(text);
      } else w.blob(new TextEncoder().encode(text));
      w.u32(form - 2);
      w.blob(Uint8Array.of(form));
    }
    const [place, update] =
      projectionEdits(w.finish(), true, "review")[0].edits;
    expect(place).toEqual({ kind: "place", id: id.toHex(), at: 0 });
    expect(update.kind).toBe("update");
    if (update.kind !== "update") throw new Error("Expected an update");
    expect(update.id).toBe(id.toHex());
    for (const form of [2, 3, 4]) {
      expect(update.fields.get(form)).toEqual({
        wrapped: form === 4,
        value: { kind: "text", value: text },
        labels: [Uint8Array.of(form)],
      });
    }
  });

  it("orders references by the entire row ID within each field", () => {
    const read = (last: number) => {
      const w = new FrameWriter("payload");
      w.u32(1);
      w.u8(3);
      for (const word of [1, 7, 0, 1]) w.u32(word);
      w.u8(2);
      w.bytes(new Uint8Array(32));
      w.bool(false);
      w.u32(2);
      for (const field of [1, 2]) {
        w.u32(field);
        w.u8(1);
        w.u8(0);
        w.bool(false);
        w.u32(1);
        w.u32(0);
        if (field === 1) w.blob(Uint8Array.of(1));
        w.u32(2);
        for (const id of [2, last]) {
          w.bytes(new Uint8Array(32).fill(id, 31));
          w.u32(7);
        }
      }
      return projectionEdits(w.finish(), true, "review")[0].edits[0];
    };
    const edit = read(3);
    if (edit.kind !== "update") throw new Error("Expected an update");
    expect(edit.fields.get(2)?.references?.map((r) => r[31])).toEqual([2, 3]);
    expect(() => read(2)).toThrow("strictly increasing");
    expect(() => read(1)).toThrow("strictly increasing");
  });

  it("requires a placement in the same window for a placed update", () => {
    const w = new FrameWriter("payload");
    w.u32(1);
    w.u8(3);
    for (const word of [2, 7, 0, 1]) w.u32(word);
    w.u8(1);
    w.bytes(new Uint8Array(32));
    w.u32(0);
    for (const word of [8, 0, 1]) w.u32(word);
    w.u8(6);
    expect(() => projectionEdits(w.finish(), true, "review")).toThrow(
      "preceding placement",
    );
  });

  it("keeps the labels of a review beside the values of a tab", () => {
    const w = new FrameWriter("payload");
    // The label of one window, then values and list changes in the tab.
    w.u32(3);
    w.u8(3);
    for (const word of [1, 7, 0, 1]) w.u32(word);
    w.u8(3);
    w.u32(0);
    w.blob(Uint8Array.of(5));
    w.u8(4);
    w.blob(Uint8Array.of(1, 2, 3));
    w.u8(5);
    w.blob(Uint8Array.of(6, 7));
    const bytes = w.finish();
    for (const mode of ["review", "row"] as const) {
      expect(projectionEdits(bytes, true, mode)).toEqual([{
        view: 7,
        template: 0,
        edits: [{ kind: "existence", label: Uint8Array.of(5) }],
      }]);
    }
  });

  it("reads a delta that brings only what an event left in the tab", () => {
    const { description, frame } = exportedFrame();
    for (const tag of [4, 5]) {
      const w = new FrameWriter("payload");
      w.u32(1);
      w.u8(tag);
      w.blob(Uint8Array.of(1, 2, 3));
      const delta = w.finish();
      const deltas = [{ ...frame.deltas[0], delta }];
      expect(decodeRows({ ...frame, deltas }, 1, description).edits)
        .toEqual([]);
      expect(projectionEdits(delta, true, "review")).toEqual([]);
    }
  });

  it("reads why a list of a page has no rows, which a row client never gets", () => {
    const edits = (state: readonly number[]) => {
      const w = new FrameWriter("payload");
      // One confirmed projection of one window, with one edit.
      w.u32(1);
      w.u8(3);
      for (const word of [1, 7, 2, 1]) w.u32(word);
      w.u8(5);
      w.bytes(Uint8Array.from(state));
      return projectionEdits(w.finish(), true)[0].edits;
    };
    expect(edits([1, 3])).toEqual([{ kind: "reason", reason: "error" }]);
    expect(edits([0])).toEqual([{ kind: "reason" }]);
    expect(() => edits([1, 5])).toThrow("Invalid reason");
  });

  it("reads the reason of a column that has no value", () => {
    const column = (state: readonly number[], labels: number) => {
      const w = new FrameWriter("payload");
      // One confirmed projection of one window, with one updated row.
      w.u32(1);
      w.u8(3);
      for (const word of [1, 0, 0, 1]) w.u32(word);
      w.u8(2);
      w.bytes(new Uint8Array(32));
      w.bool(false);
      w.u32(1);
      w.u32(4);
      w.bool(true);
      w.bytes(Uint8Array.from(state));
      w.u32(labels);
      for (let i = 0; i < labels; i++) {
        w.u32(i);
        w.blob(Uint8Array.of(i));
      }
      w.u32(0);
      const [edit] = projectionEdits(w.finish(), true)[0].edits;
      return edit.kind === "update" ? edit.fields.get(4) : undefined;
    };
    const reasons = ["pending", "syncing", "refused", "error", "obsolete"];
    for (const [index, unavailable] of reasons.entries()) {
      expect(column([2, index], 1)).toEqual({
        wrapped: false,
        unavailable,
        labels: [Uint8Array.of(0)],
      });
    }
    expect(column([1, 0], 1)).toEqual({
      wrapped: true,
      labels: [Uint8Array.of(0)],
    });
    expect(() => column([2, 5], 1)).toThrow("Invalid reason");
    expect(() => column([3, 0], 1)).toThrow("Invalid column state");
    for (const labels of [0, 2]) {
      expect(() => column([2, 3], labels)).toThrow("label of a reason");
    }
  });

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
      const wrap = (instance: string, planHash: string) => ({
        ...description,
        planHash: "00".repeat(32),
        delegated: true as const,
        exports: description.exports.map((e) => ({
          ...e,
          origin: { instance, planHash, lineage: description.lineage },
        })),
      });
      expect(decodeRows(packet, 1, wrap(rows.instance, rows.planHash))).toEqual(
        rows,
      );
      expect(() => decodeRows(packet, 1, wrap("ff".repeat(32), rows.planHash)))
        .toThrow();
      expect(() => decodeRows(packet, 1, wrap(rows.instance, "ff".repeat(32))))
        .toThrow();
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
