import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { PendingEventsStore } from "../src/host/pending-events.ts";
import { parseDid, SigningKey } from "../src/identity/mod.ts";
import type { Bytes } from "../src/protocol/mod.ts";
import { Setter, VisibleRows } from "../src/trusted/burst.ts";
import {
  checkDelivery,
  decodeMicro,
  decodeSigned,
  disclosesDigest,
  initialHead,
  type Review,
  sessionAnchor,
  sign,
  signInvocation,
  snapshotDigest,
  spaceDigest,
  stepHead,
  verify,
} from "../src/trusted/interaction.ts";

const bytes = (n = 32, b = 0) => new Uint8Array(n).fill(b);
function fixture() {
  const key = new SigningKey(bytes());
  const publicKey = key.publicKey;
  const anchor = sessionAnchor(key.did, bytes(16), bytes(16, 1), publicKey);
  const binding = {
    sessionSlot: 3,
    sessionAnchor: anchor,
    welcome: {
      microMacKey: bytes(32, 7),
      sealAgeMs: 500,
      maxUnsealedFrames: 2,
      maxUnsealedBytes: 1024,
      sealDeadlineMs: 1000,
      renderValidityMs: 100n,
    },
  };
  const target = { instance: bytes(), handler: 1 };
  const space = {
    digest: spaceDigest(publicKey),
    instance: bytes(32, 8),
    planHash: bytes(),
  };
  return { key, publicKey, binding, target, space };
}

describe("D52 session-bound interactions", () => {
  it("CONN-26 and CLIENT-112 sign immediately, rotate and retain the predecessor", () => {
    const { key, publicKey, binding, target, space } = fixture();
    const sent: Bytes[] = [];
    let slot = 0;
    const sender = new Setter(
      {
        binding,
        key,
        nextSlot: () => ++slot,
        nextSequence: () => 1n,
        send: (m) => sent.push(m),
      },
      publicKey,
      bytes(),
      target,
    );
    sender.edit(bytes(1, 1), 1);
    expect(sent).toHaveLength(1);
    const event = decodeSigned(sent[0]);
    expect(verify(event, binding, publicKey, space)).toBe(true);
    expect(verify(event, { ...binding, sessionSlot: 1 }, publicKey, space))
      .toBe(false);
    expect(
      verify(event, { ...binding, sessionAnchor: bytes() }, publicKey, space),
    ).toBe(false);
    sender.edit(bytes(1, 2), 2);
    sender.edit(bytes(1, 3), 3);
    const first = decodeMicro(sent[1], 3, binding.welcome.microMacKey);
    const second = decodeMicro(sent[2], 3, binding.welcome.microMacKey);
    expect(() => decodeMicro(sent[2], 3, bytes())).toThrow();
    const head = stepHead(
      stepHead(
        initialHead(binding.sessionAnchor, first.opening!),
        1,
        first.stepBytes,
      ),
      2,
      second.stepBytes,
    );
    const seal = decodeSigned(sent[3]);
    if (seal.kind !== "seal") throw new Error("Missing seal");
    expect(verify(seal, binding, publicKey, space, target)).toBe(true);
    expect(seal.burst.chainHead).toEqual(head);
    sender.edit(bytes(1, 4), 4);
    sender.disconnect();
    expect(
      decodeMicro(sent[4], 3, binding.welcome.microMacKey).opening
        ?.afterBurstId,
    ).toEqual(seal.burst.burstId);
    expect(sender.pending[0].coalescedArgument).toEqual(bytes(1, 3));
    expect(sender.replay()).toEqual(seal.burst.burstId);
    const replay = decodeSigned(sent[5]);
    if (replay.kind !== "event") throw new Error("Missing standalone recovery");
    expect(replay.clientEventId).toEqual(seal.burst.burstId);
    expect(replay.arguments).toEqual(bytes(1, 3));
    expect(verify(replay, binding, publicKey, space)).toBe(true);
    sender.settled(seal.burst.burstId);
    expect(sender.pending).toHaveLength(1);
    sender.replay();
    const successor = decodeSigned(sent[6]);
    if (successor.kind !== "event") throw new Error("Missing successor");
    expect(successor.afterBurstId).toEqual(replay.clientEventId);
    expect(successor.dependencies.length).toBe(0);
  });

  it("CLIENT-112 re-signs the logical event on reconnect with its dependencies intact", () => {
    const { key, publicKey, binding, space, target } = fixture();
    const request = {
      kind: "event" as const,
      instance: target.instance.toHex(),
      handler: 1,
      arguments: bytes(5),
      sessionValues: bytes(0),
      createdAtMs: 50,
      clientEventId: bytes(32, 4).toHex(),
      space: parseDid(key.did)!.toHex(),
      planHash: space.planHash.toHex(),
      dependencies: [bytes(16, 6).toHex()],
    };
    const second = { ...binding, sessionSlot: 4, sessionAnchor: bytes(32, 9) };
    const a = decodeSigned(
      signInvocation(request, publicKey, binding, key, 3n, 0),
    );
    const b = decodeSigned(
      signInvocation(request, publicKey, second, key, 1n, 0),
    );
    if (a.kind !== "event" || b.kind !== "event") {
      throw new Error("Missing event");
    }
    expect(a.clientEventId).toEqual(b.clientEventId);
    expect(a.dependencies.toHex()).toEqual(
      "0100000010000000" + request.dependencies[0],
    );
    expect(a.dependencies).toEqual(b.dependencies);
    expect(verify(a, second, publicKey, space)).toBe(false);
    expect(verify(b, second, publicKey, space)).toBe(true);
    expect(() => signInvocation(request, bytes(1952, 1), second, key, 1n, 0))
      .toThrow();
  });

  it("SPACE-25 signs the reserved verb without a challenge and rejects another target", () => {
    const { key, publicKey, binding, space } = fixture();
    const proof = sign(
      {
        kind: "event",
        sessionSlot: binding.sessionSlot,
        requestId: 1,
        spaceId: publicKey,
        target: { instance: space.instance, handler: 1 },
        authority: { kind: "space", surface: 1 },
        createdAtMs: 42n,
        eventSeq: 1n,
        planHash: space.planHash,
        arguments: bytes(12),
        dependencies: bytes(0),
        sessionScopeValues: bytes(0),
        clientEventId: bytes(32),
      },
      binding.sessionAnchor,
      key,
    );
    if (proof.kind !== "event") throw new Error("Expected event");
    expect(verify(proof, binding, publicKey, space)).toBe(true);
    expect(
      verify(
        { ...proof, target: { ...proof.target, instance: bytes(32, 4) } },
        binding,
        publicKey,
        space,
      ),
    ).toBe(false);
    expect(
      verify({ ...proof, arguments: bytes(12, 7) }, binding, publicKey, space),
    ).toBe(false);
  });

  it("CLIENT-65 binds the disclosed labels, delivered sequence and inclusive render lifetime", () => {
    const { key, publicKey, binding, target, space } = fixture();
    const current = [{
      name: bytes(1),
      value: bytes(2),
      label: bytes(1),
      provenance: bytes(1),
      threshold: bytes(1),
    }];
    const review: Review = {
      kind: "review",
      templateHash: bytes(),
      actionNode: 1,
      path: bytes(1),
      instanceHandle: bytes(1),
      rowHandle: bytes(1),
      renderedPositions: bytes(8),
      renderSeq: 5n,
      snapshotDigest: snapshotDigest(current),
      disclosesDigest: disclosesDigest(current),
      inputsDigest: bytes(),
    };
    const event = sign(
      {
        kind: "event",
        sessionSlot: 3,
        requestId: 1,
        spaceId: publicKey,
        target,
        authority: review,
        createdAtMs: 100n,
        eventSeq: 1n,
        planHash: bytes(),
        arguments: bytes(),
        dependencies: bytes(0),
        sessionScopeValues: bytes(0),
        clientEventId: bytes(16),
      },
      binding.sessionAnchor,
      key,
    );
    expect(verify(event, binding, publicKey, space)).toBe(true);
    const delivery = {
      expected: review,
      renderedAtMs: 10n,
      validityMs: binding.welcome.renderValidityMs,
      actsFor: false,
    };
    expect(checkDelivery(delivery, review, 110n, current)).toBe("valid");
    expect(checkDelivery(delivery, review, 111n, current)).toBe("stale-render");
    expect(checkDelivery(delivery, { ...review, renderSeq: 6n }, 110n, current))
      .toBe("invalid");
    current[0].label[0] = 2;
    expect(checkDelivery(delivery, review, 110n, current)).toBe("invalid");
  });

  it("VIEW-93 keeps trusted rows confirmed while pending edits survive reversion", () => {
    const rows = new VisibleRows("a");
    rows.provisional(1n, { rows: "ab" });
    expect(rows.confirmed).toBe("a");
    expect(rows.visible((r) => r + "c")).toBe("abc");
    rows.provisional(2n);
    expect(rows.visible((r) => r + "c")).toBe("ac");
    expect(() => rows.sealed(1n)).toThrow();
    rows.provisional(3n, { rows: "ad" });
    rows.sealed(3n);
    expect(rows.confirmed).toBe("ad");
  });

  it("CALL-10 holds uncertain actions across a restore gap and requires fresh review on a proven miss", async () => {
    const store = new PendingEventsStore("d52", "principal", "tab", {
      read: () => undefined,
      write: () => {},
    });
    for (
      const [id, gen, kind] of [["01", 1n, "unknowable"], [
        "02",
        2n,
        "fresh-gesture-required",
      ], ["03", undefined, "unknowable"]] as const
    ) {
      store.track(
        {
          kind: "event",
          clientEventId: id,
          space: "aa",
          instance: "bb",
          handler: 1,
          arguments: bytes(),
          dependencies: [],
          createdAtMs: 100,
          sessionValues: bytes(0),
          evidence: bytes(),
        },
        "Grant",
        gen,
      );
      const result = await store.recover(
        id,
        () =>
          Promise.resolve({
            kind: "not-recorded",
            trimmedBeforeMs: 100n,
            generation: 3n,
            journalGapGen: 2n,
          }),
      );
      expect(result?.kind).toBe(kind);
    }
  });
});
