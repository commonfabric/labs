/** Shared C.1 wire and signature vectors. */

import { sha256 } from "@noble/hashes/sha2.js";
import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import vectors from "../../../core/abi/vectors/interactions.json" with {
  type: "json",
};
import { SigningKey } from "../../src/identity/mod.ts";
import type { Bytes } from "../../src/protocol/binary.ts";
import { decodeSettled, encodeSettled } from "../../src/protocol/codec.ts";
import { decodeControl, encodeControl } from "../../src/protocol/session.ts";
import { spaceArguments } from "../../src/protocol/space.ts";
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
  it("routes failures in server sequence order", () => {
    const failures = vectors.accepted.map((v) => hex(v.hex)).filter((b) =>
      b[5] === 43
    ).map(codec.decodeFailure);
    expect(failures.map((f) => [f.session, f.seq, f.reason])).toEqual([
      [3, 1n, "expired-burst"],
      [3, 2n, "stale-render"],
      [3, 3n, "budget"],
    ]);
  });
  it("retains restore evidence and settled stale renders", () => {
    for (
      const state of [
        { kind: "not-recorded", trimmedBeforeMs: -1n },
        { kind: "not-recorded", trimmedBeforeMs: -1n, generation: 5n },
        {
          kind: "not-recorded",
          trimmedBeforeMs: -1n,
          generation: 5n,
          journalGapGen: 3n,
        },
        {
          kind: "found",
          outcome: {
            kind: "refused",
            clientEventId: "01".repeat(32),
            generation: 5n,
            reason: { class: "stale-render" },
          },
        },
      ] as const
    ) {
      const reply = { kind: "settled", seq: 9n, requestId: 7, state } as const;
      expect(decodeSettled(encodeSettled(reply), true)).toEqual(reply);
    }
  });
  it("signs the replay burst alone under its original identifier", () => {
    const event = codec.decodeSigned(
      hex(vectors.accepted.find((v) => v.name === "replay")!.hex),
    );
    if (event.kind !== "event" || event.sealedBurst?.kind !== "replay") {
      throw new Error("Expected replay");
    }
    const recovered = codec.recover(event, event.sealedBurst, event.eventSeq);
    const signed = codec.sign(
      recovered,
      anchor,
      new SigningKey(hex(vectors.seed)),
    );
    const decoded = codec.decodeSigned(codec.encodeSigned(signed));
    expect(codec.verify(decoded, session, key, space)).toBe(true);
    expect(decoded).toMatchObject({
      kind: "event",
      clientEventId: event.sealedBurst.burstId,
      arguments: event.sealedBurst.coalescedArgument,
    });
    expect(recovered.sealedBurst).toBeUndefined();
  });
  it("advances independent chains over the exact step bytes", () => {
    const heads = new Map<number, Bytes>();
    let previous: codec.Opening | undefined;
    for (const v of vectors.accepted) {
      if (!v.step) continue;
      const bytes = hex(v.hex);
      const m = codec.decodeMicro(bytes, 0, mac);
      expect(() => codec.decodeMicro(bytes, 0, new Uint8Array(32))).toThrow();
      expect(codec.authenticate(m, mac).mac).toEqual(m.mac);
      expect(m.stepBytes.toHex()).toEqual(v.step);
      const value =
        [["abc", "d"], ["XYZ", "!"]][m.burstSlot - 1][m.burstSeq - 1];
      expect(m.stepBytes).toEqual(
        spaceArguments(new Map([[1, { kind: "text", value }]])),
      );
      if (m.opening) {
        expect(m.opening.target.owningRow).toBeDefined();
        expect(m.opening.afterBurstId).toEqual(previous?.burstId);
        if (previous) expect(m.opening.target).toEqual(previous.target);
        previous = m.opening;
      }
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
