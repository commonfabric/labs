import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import vectors from "../../../core/abi/vectors/messages.json" with {
  type: "json",
};
import {
  decodeClientMessage,
  decodeServerMessage,
  encodeMessage,
} from "../protocol/mod.ts";

function decoder(direction: string) {
  if (direction === "client") return decodeClientMessage;
  if (direction === "server") return decodeServerMessage;
  throw new Error("Missing vector direction");
}

/** Compares the full decoded value in the vector file's JSON vocabulary. */
function check(vector: {
  direction: string;
  hex: string;
  value: { kind: string };
  canonical?: string;
}) {
  const message = decoder(vector.direction)(Uint8Array.fromHex(vector.hex));
  const actual = JSON.stringify(message, (_, value) => {
    if (typeof value === "bigint") return value.toString();
    if (value instanceof Uint8Array) return value.toHex();
    if (value instanceof Map) return Object.fromEntries(value);
    return value;
  });
  expect(JSON.parse(actual)).toEqual(vector.value);
  if (message.kind !== "unknown") {
    expect(encodeMessage(message).toHex()).toBe(vector.canonical ?? vector.hex);
  }
}

describe("T-CONN-1", () => {
  it("decodes and re-encodes every accepted message", () => {
    for (const vector of vectors.accepted) check(vector);
  });

  it("reads the next envelope after skipping an unknown kind or field", () => {
    for (const vector of vectors.skipped) {
      check(vector);
      const next = vectors.accepted.find(({ value }) =>
        value.kind === vector.after
      );
      if (!next) throw new Error("Missing following envelope");
      check(next);
    }
  });

  for (const vector of vectors.refused) {
    it("refuses " + vector.name, () => {
      const prefix = Uint8Array.fromHex(vector.hex);
      const bytes = new Uint8Array(prefix.length + (vector.zeroBytes ?? 0));
      bytes.set(prefix);
      const decode = decoder(vector.direction);
      expect(() => decode(bytes)).toThrow();
    });
  }
});
