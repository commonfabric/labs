/** T-CONN-1 checks the same CRAB vectors as the Rust server and source codecs. */

import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import {
  type Bytes,
  FrameReader,
  FrameWriter,
  MAX_FRAME_BYTES,
} from "./binary.ts";
import {
  decodeClientMessage,
  decodeMessage,
  decodeServerMessage,
  encodeMessage,
} from "./codec.ts";
import type { RowMessage } from "./messages.ts";

/** Reads the complete frames used by the Rust round-trip tests. */
function vectors(): Bytes[] {
  const core = new URL("../../../core/", import.meta.url);
  return ["server/tests/protocol-vectors.hex", "abi/tests/source.hex"]
    .flatMap((file) =>
      Deno.readTextFileSync(new URL(file, core)).trim().split("\n")
    )
    .map((hex) => Uint8Array.fromHex(hex));
}

/** Replaces the empty field list and accounts for it in the body length. */
function withFields(frame: Bytes, count: number, fields: number[]): Bytes {
  const result = new Uint8Array(frame.length + fields.length);
  result.set(frame);
  const view = new DataView(result.buffer);
  view.setUint32(6, result.length - 10, true);
  view.setUint32(frame.length - 4, count, true);
  result.set(fields, frame.length);
  return result;
}

describe("codec", () => {
  it("round-trips identifiers through the four-delegation open byte limit", () => {
    for (const length of [5_261, 65_536]) {
      const writer = new FrameWriter();
      const id = "ab".repeat(length);
      writer.identifier(id);
      expect(new FrameReader(writer.finish()).identifier()).toBe(id);
    }
    const oversized = new Uint8Array(65_537);
    const writer = new FrameWriter();
    expect(() => writer.identifier(oversized.toHex())).toThrow(
      "Invalid hex identifier",
    );
    writer.blob(oversized);
    expect(() => new FrameReader(writer.finish()).identifier()).toThrow(
      "Invalid identifier length",
    );
  });

  describe("T-CONN-1", () => {
    it("round-trips every Rust kind and skips unknown tagged fields", () => {
      const kinds = {
        subscribe: 0,
        window: 1,
        unsubscribe: 2,
        event: 3,
        first: 4,
        frame: 5,
        refusal: 6,
        stream: 7,
        save: 8,
        source: 9,
        saved: 10,
        bundle: 11,
        designateRoot: 12,
      } satisfies Record<RowMessage["kind"], number>;
      const seen = new Set<string>();
      for (const frame of vectors()) {
        const message = decodeMessage(frame);
        if (message.kind === "unknown") throw new Error("Missing decoder");
        seen.add(message.kind);
        expect(frame[5]).toBe(kinds[message.kind]);
        expect(new DataView(frame.buffer).getUint32(6, true)).toBe(
          frame.length - 10,
        );
        expect(encodeMessage(message)).toEqual(frame);
        const decode = "seq" in message
          ? decodeServerMessage
          : decodeClientMessage;
        const fields = [87, 0, 0, 0, 0, 255, 3, 0, 0, 0, 1, 0, 2];
        const extended = withFields(frame, 2, fields);
        expect(decode(extended)).toEqual(message);
        expect(decode(frame)).toEqual(message);
      }
      expect(seen).toEqual(new Set(Object.keys(kinds)));
    });

    it("keeps the event plan separate from the instance and rejects ambiguous versions", () => {
      const frame = vectors().find((bytes) => bytes[5] === 3)!;
      const event = decodeClientMessage(frame);
      if (event.kind !== "event") throw new Error("Expected event");
      const versioned = { ...event, planHash: "ab".repeat(32) };
      const field = [1, 32, 0, 0, 0, ...new Array(32).fill(171)];
      expect(encodeMessage(versioned)).toEqual(withFields(frame, 1, field));
      expect(
        decodeClientMessage(withFields(frame, 2, [87, 0, 0, 0, 0, ...field])),
      ).toEqual(versioned);
      expect(() =>
        decodeClientMessage(withFields(frame, 2, [...field, ...field]))
      ).toThrow();
      expect(() => decodeClientMessage(withFields(frame, 1, [1, 0, 0, 0, 0])))
        .toThrow();
    });

    it("skips one opaque frame without interpreting its body", () => {
      const writer = new FrameWriter();
      writer.u8(254);
      writer.blob(Uint8Array.of(1, 255, 2));
      const unknown = writer.finish();
      const next = { kind: "unsubscribe", subId: 7 } as const;
      const skipped = { kind: "unknown", tag: 254 };
      expect(decodeServerMessage(unknown)).toEqual(skipped);
      expect([unknown, encodeMessage(next)].map(decodeClientMessage)).toEqual([
        skipped,
        next,
      ]);
      for (const length of [0, 2, 4, 0xffff_ffff]) {
        const invalid = unknown.slice();
        new DataView(invalid.buffer).setUint32(6, length, true);
        expect(() => decodeMessage(invalid)).toThrow();
      }
    });

    it("rejects incomplete or overflowing lengths and unclaimed bytes", () => {
      const malformed = [
        [],
        [87, 0],
        [87, 1, 0, 0, 0],
        [87, 255, 255, 255, 255, 0],
      ];
      for (const frame of vectors()) {
        for (const fields of malformed) {
          expect(() => decodeMessage(withFields(frame, 1, fields))).toThrow();
        }
        expect(() => decodeMessage(withFields(frame, 0xffff_ffff, [])))
          .toThrow();
        expect(() => decodeMessage(withFields(frame, 0, [1]))).toThrow();
        const bad = frame.slice();
        bad.fill(255, 6, 10);
        expect(() => decodeMessage(bad)).toThrow();
      }
    });

    it("counts the envelope and field list against the frame limit", () => {
      const message = {
        kind: "stream",
        seq: 1n,
        subId: 1,
        text: "",
        hole: new Uint8Array(),
      } as const;
      const capacity = MAX_FRAME_BYTES - encodeMessage(message).length;
      const hole = new Uint8Array(capacity + 1);
      const full = encodeMessage({ ...message, hole: hole.subarray(1) });
      expect(full.length).toBe(MAX_FRAME_BYTES);
      expect(decodeServerMessage(full).kind).toBe("stream");
      expect(() => encodeMessage({ ...message, hole })).toThrow(
        "Oversized frame",
      );
    });
  });
});
