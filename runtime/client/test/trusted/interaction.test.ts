/** Shared C.1 wire and signature vectors. */

import { sha256 } from "@noble/hashes/sha2.js";
import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import vectors from "../../../core/abi/vectors/interactions.json" with {
  type: "json",
};
import { RowDriver } from "../../src/driver/mod.ts";
import { decodeRowDelivery } from "../../src/host/transport.ts";
import { SigningKey } from "../../src/identity/mod.ts";
import type { Bytes } from "../../src/protocol/binary.ts";
import {
  decodeSettled,
  encodeMessage,
  encodeSettled,
} from "../../src/protocol/codec.ts";
import { decodeControl, encodeControl } from "../../src/protocol/session.ts";
import { spaceArguments } from "../../src/protocol/space.ts";
import * as codec from "../../src/trusted/interaction.ts";

const hex = Uint8Array.fromHex;
const key = new SigningKey(hex(vectors.seed)).publicKey;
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
  it("refuses an action whose failure has an unknown reason (CONN-28)", () => {
    const failure = {
      session: 3,
      seq: 1n,
      requestId: 2,
      clientEventId: new Uint8Array(16).fill(4),
      reason: "unknown",
    } as const;
    const bytes = codec.encodeFailure(failure);
    expect(codec.decodeFailure(bytes)).toEqual(failure);
    const delivery = decodeRowDelivery(bytes);
    if (delivery.kind !== "frame") throw new Error("Expected a frame");
    expect(delivery.outcomes).toEqual([{
      clientEventId: failure.clientEventId.toHex(),
      kind: "rejected",
      reason: { class: "unknown" },
    }]);
  });
  it("counts a failure before the next frame in the session transcript", async () => {
    const socket = { close() {} } as WebSocket;
    const driver = RowDriver.directory(
      socket,
      vectors.space,
      new SigningKey(hex(vectors.seed)),
    );
    const deliver = (bytes: Bytes) =>
      socket.onmessage!(
        new MessageEvent("message", { data: bytes.slice().buffer }),
      );
    deliver(codec.encodeFailure({
      seq: 1n,
      requestId: 7,
      clientEventId: new Uint8Array(32),
      reason: "stale-render",
    }));
    deliver(encodeMessage({
      kind: "frame",
      seq: 2n,
      plans: new Uint8Array(),
      identifiers: new Uint8Array(),
      labels: new Uint8Array(),
      deltas: [],
      outcomes: [],
    }));
    expect(await driver.receive(0)).toMatchObject({
      kind: "interaction-failure",
      seq: 1n,
      reason: "stale-render",
    });
    expect(await driver.receive(1)).toMatchObject({ kind: "frame", seq: 2n });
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
      expect(decodeSettled(encodeSettled(reply))).toEqual(reply);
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
    const openings = new Map<number, boolean>();
    for (const v of vectors.accepted) {
      if (!v.step) continue;
      const bytes = hex(v.hex);
      const m = codec.decodeMicro(bytes, 0, mac);
      expect(() => codec.decodeMicro(bytes, 0, new Uint8Array(32))).toThrow();
      expect(codec.authenticate(m, mac).mac).toEqual(m.mac);
      expect(m.stepBytes.toHex()).toEqual(v.step);
      const value =
        [["abc", "d"], ["XYZ", "!"], ["solo"]][m.burstSlot - 1][m.burstSeq - 1];
      expect(m.stepBytes).toEqual(
        spaceArguments(new Map([[1, { kind: "text", value }]])),
      );
      if (m.opening) {
        openings.set(m.burstSlot, m.opening.target.owningRow !== undefined);
        if (m.burstSlot === 3) {
          expect(m.opening.afterBurstId).toBeUndefined();
        } else {
          expect(m.opening.afterBurstId).toEqual(previous?.burstId);
          if (previous) expect(m.opening.target).toEqual(previous.target);
          previous = m.opening;
        }
      }
      expect(bytes.length - m.stepBytes.length).toBeLessThanOrEqual(
        m.opening ? 256 : 36,
      );
      const expected = (seq: number) =>
        vectors.trace.find((t) => t.slot === m.burstSlot && t.seq === seq);
      if (m.opening) {
        const first = codec.initialHead(anchor, m.opening);
        expect(first.toHex()).toEqual(expected(0)?.head);
        heads.set(m.burstSlot, first);
      }
      const head = codec.stepHead(
        heads.get(m.burstSlot)!,
        m.burstSeq,
        m.stepBytes,
      );
      expect(expected(m.burstSeq)).toMatchObject({
        step: v.step,
        head: head.toHex(),
      });
      heads.set(m.burstSlot, head);
    }
    expect([...openings]).toEqual([[1, true], [2, true], [3, false]]);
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
      if (msg.kind === "event" && msg.authority.kind === "spaceConfirmation") {
        expect(msg.target.handler).toBe(6);
        const grant = codec.sign(
          { ...msg, target: { ...msg.target, handler: 1 } },
          anchor,
          new SigningKey(hex(vectors.seed)),
        );
        expect(codec.verify(grant, session, key, space)).toBe(false);
      }
      if (msg.kind === "event" && msg.authority.kind === "space") {
        const destination = msg.authority.act.space.slice();
        destination[0] ^= 1;
        const other = codec.sign(
          {
            ...msg,
            authority: {
              ...msg.authority,
              act: { ...msg.authority.act, space: destination },
            },
          },
          anchor,
          new SigningKey(hex(vectors.seed)),
        );
        expect(codec.verify(other, session, key, space)).toBe(false);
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
          renderedAtMs: 90n,
          validUntilMs: 110n,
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
        if (v.name === "review-without-acts") {
          expect(msg.authority.acts).toEqual([]);
        } else {
          const shown = msg.authority.acts[0];
          shown.terms[0] ^= 1;
          expect(codec.verify(msg, session, key, space)).toBe(false);
          shown.terms[0] ^= 1;
        }
        msg.authority.renderSeq++;
        expect(codec.verify(msg, session, key, space)).toBe(false);
      }
    }
  });
});
