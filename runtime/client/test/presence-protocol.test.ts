import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import {
  coseSign1,
  decodeControl,
  decodePresence,
  encodeControl,
  encodePresence,
  FrameWriter,
  type PresenceMessage,
  type PresentMessage,
  type Welcome,
} from "../src/protocol/mod.ts";

describe("presence protocol", () => {
  const room = {
    space: "01".repeat(32),
    ownerKind: "row",
    owner: "02".repeat(32),
    field: 513,
    channel: "caret",
  } as const;
  const publication = {
    kind: "present",
    room,
    subId: 7,
    label: Uint8Array.of(3),
  } as const;
  const message = { kind: "presence", room } as const;
  const delta = {
    ...message,
    status: "delta",
    changed: [{
      number: 9007199254740993n,
      principal: "03".repeat(32),
      value: Uint8Array.of(6),
    }],
    removed: [2n],
  } as const;
  it("matches the shared Rust vectors in both directions", async () => {
    const messages: (PresentMessage | PresenceMessage)[] = [
      { ...publication, session: 5, value: Uint8Array.of(4, 5) },
      publication,
      { ...publication, value: new Uint8Array() },
      delta,
      { ...message, status: "refused" },
      { ...message, status: "notRelayed" },
    ];
    const vectors = (await Deno.readTextFile(
      new URL("../../core/protocol/tests/presence.hex", import.meta.url),
    )).trim().split("\n");
    expect(messages.map((m) => encodePresence(m).toHex())).toEqual(vectors);
    expect(vectors.map((v) => decodePresence(Uint8Array.fromHex(v)))).toEqual(
      messages,
    );
  });
  it("skips extensions and rejects duplicate tags and conflicting numbers", () => {
    const bytes = encodePresence(delta);
    const withField = (tag: number) => {
      const w = new FrameWriter();
      w.messageKind(38);
      const room = bytes.slice(19, 89);
      const body = bytes.slice(94);
      return w.finishMessage([[1, room], [2, body], [tag, new Uint8Array()]]);
    };
    expect(decodePresence(withField(90))).toEqual(delta);
    expect(() => decodePresence(withField(2))).toThrow();
    expect(() => decodePresence(bytes.slice(0, -1))).toThrow();
    expect(() =>
      encodePresence({ ...delta, removed: [delta.changed[0].number] })
    ).toThrow();
  });
  it("negotiates the same optional welcome field as Rust", () => {
    const limits = { message: 100000, window: 1, eventsPerSecond: 2 };
    const base: Welcome = {
      kind: "welcome",
      offers: ["presence"],
      principal: "a".repeat(57),
      expires: 5n,
      renewalNonce: new Uint8Array(16),
      retryWindowMs: 7n,
      limits,
      token: new Uint8Array(32),
      serverSignature: coseSign1(new Uint8Array(3309)),
    };
    const presence = {
      maxPresenceBytes: 256,
      maxPresenceRatePerSec: 30,
      maxRoomEntries: 200,
      maxPrincipalRoomEntries: 2,
      presenceFlushIntervalMs: 16,
    };
    const welcome = { ...base, limits: { ...limits, presence } };
    expect(
      encodeControl(welcome).toHex().endsWith(
        "0c14000000000100001e000000c80000000200000010000000",
      ),
    ).toBe(true);
    for (const m of [base, welcome]) {
      expect(decodeControl(encodeControl(m))).toEqual(m);
    }
    expect(() =>
      encodeControl({
        ...base,
        limits: {
          ...limits,
          presence: { ...presence, maxPresenceRatePerSec: 0 },
        },
      })
    ).toThrow();
  });
});
