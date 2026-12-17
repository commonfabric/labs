/** Shared C.1 wire and signature vectors. */

import { sha256 } from "@noble/hashes/sha2.js";
import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import vectors from "../../../core/abi/vectors/interactions.json" with {
  type: "json",
};
import { SigningKey } from "../../src/identity/mod.ts";
import type { Bytes } from "../../src/protocol/binary.ts";
import { decodeControl, encodeControl } from "../../src/protocol/session.ts";
import * as codec from "../../src/trusted/interaction.ts";

const hex = Uint8Array.fromHex;
const key = new SigningKey(hex(vectors.seed)).sign(new Uint8Array(), true)
  .slice(0, 1952);
const mac = new Uint8Array(32).fill(8);
const anchor = codec.sessionAnchor(
  vectors.serverDid,
  new Uint8Array(16).fill(1),
  new Uint8Array(16).fill(2),
  key,
);
const space = {
  digest: hex(vectors.space),
  instance: new Uint8Array(32),
  planHash: new Uint8Array(32).fill(3),
};
const session = { sessionSlot: 0, sessionAnchor: anchor };
function roundTrip(f: Bytes) {
  switch (f[5]) {
    case 14:
    case 15:
      return codec.attachSession(
        encodeControl(decodeControl(f)),
        codec.decodeSession(f),
      );
    case 39:
      return codec.encodeMicro(codec.decodeMicro(f, 0, mac));
    case 43:
      return codec.encodeFailure(codec.decodeFailure(f));
    default:
      return codec.encodeSigned(codec.decodeSigned(f));
  }
}
describe("Session interactions", () => {
  it("preserves every envelope byte and rejects incomplete or illegal attachments", () => {
    for (const v of vectors.accepted) {
      expect(roundTrip(hex(v.hex)).toHex()).toEqual(v.hex);
    }
    for (const v of vectors.refused) {
      expect(() => roundTrip(hex(v.hex))).toThrow();
    }
  });
  it("advances independent chains over the exact step bytes", () => {
    const heads = new Map<number, Bytes>();
    for (const v of vectors.accepted) {
      if (!v.step) continue;
      const bytes = hex(v.hex);
      const m = codec.decodeMicro(bytes, 0, mac);
      expect(() => codec.decodeMicro(bytes, 0, new Uint8Array(32))).toThrow();
      expect(codec.authenticate(m, mac).mac).toEqual(m.mac);
      expect(m.stepBytes.toHex()).toEqual(v.step);
      expect(bytes.length - m.stepBytes.length).toBeLessThanOrEqual(
        m.opening ? 256 : 36,
      );
      const expected = (seq: number) =>
        vectors.trace.find((t) => t.slot === m.burstSlot && t.seq === seq)
          ?.head;
      if (m.opening) {
        const first = codec.initialHead(anchor, m.opening);
        expect(first.toHex()).toEqual(expected(0));
        heads.set(m.burstSlot, first);
      }
      const head = codec.stepHead(
        heads.get(m.burstSlot)!,
        m.burstSeq,
        m.stepBytes,
      );
      expect(head.toHex()).toEqual(expected(m.burstSeq));
      heads.set(m.burstSlot, head);
    }
  });
  it("binds signatures to the opening key, session, and render sequence", () => {
    expect(anchor.toHex()).toEqual(vectors.anchor);
    expect(codec.spaceDigest(new Uint8Array(1952).fill(12)).toHex()).toEqual(
      vectors.space,
    );
    const target = codec.decodeMicro(
      hex(vectors.accepted.find((v) => v.name === "micro-2-1")!.hex),
      0,
      mac,
    ).opening!.target;
    for (const v of vectors.accepted) {
      if (!v.payloadHash) continue;
      const msg = codec.decodeSigned(hex(v.hex));
      expect(sha256(codec.signingPayload(msg, anchor, target)).toHex()).toEqual(
        v.payloadHash,
      );
      expect(codec.verify(msg, session, key, space, target)).toBe(true);
      expect(
        codec.verify(msg, { ...session, sessionSlot: 1 }, key, space, target),
      )
        .toBe(false);
      expect(
        codec.verify(
          msg,
          { ...session, sessionAnchor: new Uint8Array(32) },
          key,
          space,
          target,
        ),
      ).toBe(false);
      if (msg.kind === "event" && msg.authority.kind === "space") {
        expect(
          codec.verify(msg, session, key, {
            ...space,
            instance: new Uint8Array(32).fill(1),
          }),
        ).toBe(false);
      }
      if (msg.kind === "event" && msg.authority.kind === "review") {
        const enc = (s: string) => new TextEncoder().encode(s);
        const b = {
          name: enc("cost"),
          value: enc("10"),
          label: enc("label"),
          provenance: enc("provenance"),
          threshold: enc("threshold"),
        };
        expect(codec.snapshotDigest([b])).toEqual(msg.authority.snapshotDigest);
        expect(codec.disclosesDigest([b])).toEqual(
          msg.authority.disclosesDigest,
        );
        const delivery = {
          expected: msg.authority,
          renderedAtMs: 100n,
          validityMs: 10n,
          actsFor: false,
        };
        expect(codec.checkDelivery(delivery, msg.authority, 110n, [b])).toEqual(
          "valid",
        );
        expect(codec.checkDelivery(delivery, msg.authority, 111n, [b])).toEqual(
          "stale-render",
        );
        expect(
          codec.checkDelivery(delivery, msg.authority, 110n, [{
            ...b,
            threshold: enc("changed"),
          }]),
        ).toEqual("invalid");
        msg.authority.renderSeq++;
        expect(codec.verify(msg, session, key, space)).toBe(false);
      }
    }
  });
});
