import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import {
  type Bytes,
  decodeClientMessage,
  decodeMessage,
  decodeServerMessage,
  encodeMessage,
  type RowMessage,
} from "../src/mod.ts";

describe("protocol", () => {
  const empty = new Uint8Array();
  const bytes = Uint8Array.of(0, 0xff);
  const text = "\uFEFF\ud800\uFFFD\udc00\uD83D\uDE00";
  const window = { cursor: bytes, count: 50 };
  const positions = { space: 9_007_199_254_740_999n, user: 12n };
  const dictionaries = { plans: bytes, identifiers: bytes, labels: bytes };

  const messages: readonly RowMessage[] = [
    {
      kind: "subscribe",
      subId: 1,
      requestId: 11,
      space: "0100",
      instance: "0080",
      view: 2,
      parameters: bytes,
      window,
      heldPlanHashes: ["a".repeat(64), "b".repeat(64)],
      positions,
      includeChanges: true,
    },
    { kind: "window", subId: 1, requestId: 12, window },
    { kind: "unsubscribe", subId: 1 },
    {
      kind: "event",
      clientEventId: "00d8",
      space: "0100",
      instance: "0080",
      verb: 3,
      createdAtMs: 12.5,
      owningRow: bytes,
      arguments: bytes,
      sessionValues: empty,
      dependencies: ["ff00"],
      evidence: empty,
    },
    {
      kind: "first",
      seq: 1n,
      subId: 1,
      requestId: 11,
      positions,
      ...dictionaries,
      rows: bytes,
      supportRows: bytes,
      changes: empty,
    },
    {
      kind: "frame",
      seq: 2n,
      ...dictionaries,
      deltas: [{ subId: 1, requestId: 12, positions, delta: bytes }],
      outcomes: [
        { clientEventId: "61", kind: "committed", allocations: bytes },
        { clientEventId: "62", kind: "refused", reason: text },
        { clientEventId: "63", kind: "fault" },
        { clientEventId: "64", kind: "busy", retryAfterMs: 120 },
        { clientEventId: "65", kind: "plan-changed" },
      ],
    },
    { kind: "refusal", seq: 3n, subId: 1, requestId: 12, reason: "refused" },
    {
      kind: "refusal",
      seq: 4n,
      subId: 1,
      requestId: 12,
      reason: "busy",
      retryAfterMs: 0,
    },
    { kind: "stream", seq: 5n, subId: 1, hole: bytes, text },
  ];

  for (const message of messages) {
    const detail = message.kind === "refusal" ? ` (${message.reason})` : "";
    it(`round-trips \`${message.kind}\`${detail}`, () => {
      const encoded = encodeMessage(message);
      const decoded = "seq" in message
        ? decodeServerMessage(encoded)
        : decodeClientMessage(encoded);
      expect(decoded).toEqual(message);
      expect(encodeMessage(decoded)).toEqual(encoded);
    });
  }

  it("preserves individual UTF-16 code units on the wire", () => {
    const message = {
      kind: "stream",
      seq: 1n,
      subId: 1,
      hole: empty,
      text: "\uFEFF\ud800\uFFFD\udc00",
    } as const;
    const encoded = encodeMessage(message);
    expect([...encoded.slice(-8)]).toEqual([
      0xff,
      0xfe,
      0,
      0xd8,
      0xfd,
      0xff,
      0,
      0xdc,
    ]);
    expect(decodeMessage(encoded)).toEqual(message);
  });

  it("uses one encoding for the held plan set", () => {
    const subscribe = messages.find((message) => message.kind === "subscribe")!;
    const encoded = encodeMessage(subscribe);
    expect(encodeMessage({
      ...subscribe,
      heldPlanHashes: [...subscribe.heldPlanHashes].reverse(),
    })).toEqual(encoded);
    expect(() =>
      encodeMessage({
        ...subscribe,
        heldPlanHashes: [
          subscribe.heldPlanHashes[0]!,
          subscribe.heldPlanHashes[0]!,
        ],
      })
    ).toThrow("Duplicate frame field");

    const changed = encoded.slice();
    const firstHash = changed.indexOf(0xaa);
    changed.set(Uint8Array.fromHex("c".repeat(64)), firstHash);
    expect(() => decodeMessage(changed)).toThrow("Unsorted plan hashes");
  });

  it("rejects every truncated prefix and a trailing byte for each message", () => {
    for (const message of messages) {
      const encoded = encodeMessage(message);
      for (let length = 0; length < encoded.length; length++) {
        expect(() => decodeMessage(encoded.subarray(0, length))).toThrow();
      }
      const padded = new Uint8Array(encoded.length + 1);
      padded.set(encoded);
      expect(() => decodeMessage(padded)).toThrow("Trailing frame bytes");
    }
  });

  it("rejects unsupported headers, tags, lengths, and directions", () => {
    const stream = encodeMessage({
      kind: "stream",
      seq: 1n,
      subId: 1,
      hole: empty,
      text: "x",
    });
    const corrupt = (offset: number, value: number): Bytes => {
      const result = stream.slice();
      result[offset] = value;
      return result;
    };
    expect(() => decodeMessage(corrupt(0, 0))).toThrow("Invalid CRAB header");
    expect(() => decodeMessage(corrupt(4, 2))).toThrow("Invalid CRAB header");
    expect(() => decodeMessage(corrupt(5, 255))).toThrow("Invalid message tag");
    expect(() => decodeMessage(corrupt(18, 255))).toThrow("Truncated frame");
    expect(() => decodeMessage(corrupt(23, 255))).toThrow(
      "Oversized text field",
    );
    expect(() => decodeClientMessage(stream)).toThrow("Expected a client");
    expect(() =>
      decodeServerMessage(encodeMessage({
        kind: "unsubscribe",
        subId: 1,
      }))
    ).toThrow("Expected a server");
  });
});
