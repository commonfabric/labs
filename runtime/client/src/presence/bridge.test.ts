import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import { browserCoreCodec } from "../../../core/abi/browser-codec.ts";
import { type Bytes, FrameReader, FrameWriter } from "../protocol/binary.ts";
import type { Peer } from "../protocol/collaborative.ts";
import {
  decodePresence,
  encodePresence,
  type PresentMessage,
} from "../protocol/presence.ts";
import type { Welcome } from "../protocol/session.ts";
import { PresenceBridge } from "./bridge.ts";

describe("PresenceBridge", () => {
  const principal = "02".repeat(32);
  const room = {
    space: "03".repeat(32),
    ownerKind: "instance",
    owner: "04".repeat(32),
    field: 7,
    channel: "field",
  } as const;
  const welcome: Welcome = {
    kind: "welcome",
    offers: ["base", "presence"],
    session: 5,
    principal,
    expires: 100n,
    retryWindowMs: 1n,
    token: Uint8Array.of(),
    renewalNonce: Uint8Array.of(),
    serverSignature: Uint8Array.of(),
    limits: {
      message: 10000,
      window: 10,
      eventsPerSecond: 5,
      presence: {
        maxPresenceBytes: 16,
        maxPresenceRatePerSec: 20,
        maxRoomEntries: 4,
        maxPrincipalRoomEntries: 2,
        presenceFlushIntervalMs: 8,
      },
    },
  };
  const publication: PresentMessage = {
    kind: "present",
    room,
    subId: 1,
    label: Uint8Array.of(1),
  };
  function setup(session = welcome) {
    const sent: Bytes[] = [];
    const received: Bytes[] = [];
    const carets: Peer[][] = [];
    const frames: ((ms: number) => void)[] = [];
    const bridge = new PresenceBridge(
      session,
      (b) => !!sent.push(b),
      (b) => received.push(b),
      (_, p) => carets.push(p),
      (f) => frames.push(f),
    );
    return { bridge, sent, received, carets, frames };
  }
  it("coalesces committed snapshots and routes a clear without an event", () => {
    const { bridge, sent, frames } = setup();
    bridge.update([publication]);
    bridge.update([{ ...publication, value: Uint8Array.of(1) }]);
    bridge.update([{ ...publication, value: Uint8Array.of(2) }]);
    expect(sent).toHaveLength(0);
    frames.shift()!(0);
    expect(decodePresence(sent[0])).toEqual({
      ...publication,
      value: Uint8Array.of(2),
    });
    bridge.update([publication]);
    frames.shift()!(16);
    expect(sent).toHaveLength(1);
    frames.shift()!(50);
    expect(decodePresence(sent[1])).toEqual(publication);
    bridge.update([{ ...publication, value: new Uint8Array(17) }]);
    expect(frames).toHaveLength(0);
  });
  it("delivers only current subscriptions and empties the remote relation offline", () => {
    const { bridge, received } = setup();
    bridge.update([publication]);
    const message = encodePresence({
      kind: "presence",
      room,
      status: "delta",
      changed: [{ number: 9n, principal, value: Uint8Array.of(42) }],
      removed: [],
    });
    bridge.receive(message);
    bridge.disconnect();
    bridge.receive(message);
    expect(received).toHaveLength(2);
    for (const [i, b] of received.entries()) {
      const r = new FrameReader(b);
      expect(r.u8()).toBe(0x46);
      expect(r.u32()).toBe(b.length - 10);
      expect(r.u32()).toBe(1);
      expect(r.u32()).toBe(7);
      expect(r.list(() => [r.u64(), r.bytes(32).toHex(), r.blob()])).toEqual(
        i ? [] : [[9n, principal, Uint8Array.of(42)]],
      );
      r.endMessage();
    }
  });
  it("leaves editor traffic on the text transport when only limits are present", () => {
    const { bridge, frames } = setup({ ...welcome, offers: ["base"] });
    bridge.update([{ ...publication, room: { ...room, channel: "caret" } }]);
    const address = { kind: "editor", subId: 1, view: 2, hole: 3 } as const;
    expect(bridge.editor({ ...address, action: "join" })).toBe(false);
    expect(
      bridge.editor({
        ...address,
        action: "publish",
        name: "",
        version: 1n,
        from: 0,
        to: 0,
      }),
    ).toBe(false);
    expect(bridge.editor({ ...address, action: "leave" })).toBe(false);
    expect(frames).toHaveLength(0);
  });

  it("decodes a read-only room and an explicit empty snapshot from the core", () => {
    const batch = (ids: number[]) => {
      const w = new FrameWriter("payload");
      w.u32(0);
      w.u32(0);
      w.u64(0xffffffffffffffffn);
      w.list(ids, (id) => {
        w.u32(id);
        w.bytes(Uint8Array.fromHex(room.space));
        w.bytes(Uint8Array.fromHex(room.owner));
        w.u32(room.field);
        w.u8(0);
        w.blob(Uint8Array.of());
        w.u8(0);
      });
      return browserCoreCodec.decodeChanges(w.finish()).publications;
    };
    expect(batch([1])).toEqual([{ kind: "present", subId: 1, room }]);
    expect(batch([])).toEqual([]);
  });

  it("receives remote entries after a refused write and drops absent subscriptions", () => {
    const { bridge, frames, sent, received } = setup();
    const remote = encodePresence({
      kind: "presence",
      room,
      status: "delta",
      changed: [{ number: 7n, principal, value: Uint8Array.of(42) }],
      removed: [],
    });
    bridge.update([{ ...publication, value: Uint8Array.of(3) }]);
    bridge.update([{ kind: "present", room, subId: 1 }]);
    frames.shift()!(0);
    expect(sent).toHaveLength(0);
    bridge.receive(remote);
    expect(received).toHaveLength(1);
    bridge.update([{ ...publication, subId: 2 }]);
    bridge.receive(remote);
    expect(received).toHaveLength(2);
    bridge.update([]);
    bridge.receive(remote);
    expect(received).toHaveLength(2);
    expect(sent).toHaveLength(0);
  });

  it("does not republish a stale value after leaving the final room", () => {
    const { bridge, sent, frames } = setup();
    bridge.update([{ ...publication, value: Uint8Array.of(3) }]);
    bridge.update([]);
    bridge.update([publication]);
    frames.shift()!(0);
    expect(sent).toHaveLength(0);
  });

  it("leaves the carets of a page with two texts to the text transport", () => {
    const { bridge, carets } = setup();
    const caret = { ...room, channel: "caret" } as const;
    const present = { kind: "present", room: caret, subId: 1 } as const;
    bridge.update([present, { ...present, room: { ...caret, field: 8 } }]);
    bridge.receive(
      encodePresence({
        kind: "presence",
        room: caret,
        status: "delta",
        changed: [],
        removed: [],
      }),
    );
    const address = { kind: "editor", subId: 1, view: 2, hole: 3 } as const;
    expect(bridge.editor({ ...address, action: "join" })).toBe(false);
    expect(carets).toEqual([]);
  });

  it("shows current peers when a read-only editor joins without publishing", () => {
    const { bridge, carets, frames } = setup();
    const caret = { ...room, channel: "caret" } as const;
    bridge.update([{ kind: "present", room: caret, subId: 1 }]);
    const w = new FrameWriter("payload");
    w.u64(5n);
    w.u32(2);
    w.u32(3);
    bridge.receive(
      encodePresence({
        kind: "presence",
        room: caret,
        status: "delta",
        changed: [{ number: 7n, principal, value: w.finish() }],
        removed: [],
      }),
    );
    const address = { kind: "editor", subId: 1, view: 2, hole: 3 } as const;
    expect(bridge.editor({ ...address, action: "join" })).toBe(true);
    expect(carets).toHaveLength(2);
    expect(carets[1]).toEqual([{
      member: 7n,
      principal,
      version: 5n,
      from: 2,
      to: 3,
      name: "",
    }]);
    expect(bridge.editor({ ...address, action: "leave" })).toBe(true);
    expect(frames).toHaveLength(0);
  });

  it("keeps caret versions and entry numbers while ignoring client names", () => {
    const { bridge, carets, frames, sent } = setup();
    const caret = { ...room, channel: "caret" } as const;
    bridge.update([{ ...publication, room: caret }]);
    const address = { kind: "editor", subId: 1, view: 2, hole: 3 } as const;
    expect(bridge.editor({ ...address, action: "snapshot" })).toBe(false);
    expect(
      bridge.editor({
        ...address,
        action: "publish",
        name: "unused",
        version: 5n,
        from: 2,
        to: 3,
      }),
    ).toBe(true);
    frames.shift()!(1);
    const w = new FrameWriter("payload");
    w.u64(5n);
    w.u32(2);
    w.u32(3);
    const value = w.finish();
    expect(decodePresence(sent[0])).toEqual({
      ...publication,
      room: caret,
      value,
    });
    bridge.receive(
      encodePresence({
        kind: "presence",
        room: caret,
        status: "delta",
        changed: [{ number: 7n, principal, value }],
        removed: [],
      }),
    );
    expect(carets).toEqual([[{
      member: 7n,
      principal,
      version: 5n,
      from: 2,
      to: 3,
      name: "",
    }]]);
  });
});
