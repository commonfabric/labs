import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import type { PresenceEntry, PresentMessage } from "../protocol/mod.ts";
import { PresenceStore } from "./mod.ts";

describe("PresenceStore", () => {
  const room = {
    space: "01".repeat(32),
    ownerKind: "instance",
    owner: "02".repeat(32),
    field: 1,
    channel: "field",
  } as const;
  const caret = { ...room, channel: "caret" } as const;
  const principal = "03".repeat(32);
  const limits = {
    maxPresenceBytes: 2,
    maxPresenceRatePerSec: 10,
    maxRoomEntries: 10,
    maxPrincipalRoomEntries: 2,
    presenceFlushIntervalMs: 16,
  };
  const bytes = (...n: number[]) => Uint8Array.of(...n);
  const label = bytes(7);
  const peer = (number: bigint, n: number) => ({
    number,
    principal,
    value: bytes(n),
  });
  function setup() {
    const sent: PresentMessage[] = [];
    let frame: ((n: number) => void) | undefined;
    const store = new PresenceStore(
      principal,
      limits,
      (m) => sent.push(m),
      (callback) => {
        expect(frame).toBeUndefined();
        frame = callback;
      },
    );
    store.replaceSubscription(1, [room]);
    return {
      store,
      sent,
      tick(time: number) {
        const run = frame;
        frame = undefined;
        run?.(time);
      },
      delta(changed: PresenceEntry[], removed: bigint[] = []) {
        store.receive({
          kind: "presence",
          room,
          status: "delta",
          changed,
          removed,
        });
      },
    };
  }

  describe("instance members", () => {
    it("coalesces each room independently to the latest value per frame and rate", () => {
      const { store, sent, tick } = setup();
      store.replaceSubscription(1, [room, caret]);
      store.write(room, bytes(1), label);
      store.write(room, bytes(2), label);
      store.write(caret, bytes(3), label);
      expect(store.entries(room)).toEqual([{
        own: true,
        principal,
        value: bytes(2),
      }]);
      expect(sent).toEqual([]);
      tick(0);
      expect(sent).toEqual([{
        kind: "present",
        room,
        subId: 1,
        label,
        value: bytes(2),
      }, { kind: "present", room: caret, subId: 1, label, value: bytes(3) }]);
      store.write(room, bytes(4), label);
      tick(99);
      expect(sent.length).toBe(2);
      store.write(room, undefined, label);
      expect(store.entries(room)).toEqual([]);
      tick(100);
      expect(sent[2]).toEqual({ kind: "present", room, subId: 1, label });
    });
    it("isolates buffers and rejects an over-budget prediction without losing a valid write", () => {
      const { store, sent, tick } = setup();
      const value = bytes(1, 2);
      expect(store.write(room, value, label)).toEqual({ ok: true });
      value.fill(0);
      store.entries(room)[0].value.fill(0);
      expect(store.write(room, bytes(1, 2, 3), label, "a")).toEqual({
        ok: false,
        reason: "budget",
        bound: "maxPresenceBytes",
        limit: 2,
        actual: 3,
      });
      store.commit("a");
      tick(0);
      expect(sent[0].value).toEqual(bytes(1, 2));
      expect(store.entries(room)[0].value).toEqual(bytes(1, 2));
    });
    it("publishes a predicted drop only on commit and restores a refused drag", () => {
      const { store, sent, tick } = setup();
      store.write(room, bytes(1), label);
      tick(0);
      store.write(room, undefined, label, "refused");
      expect(store.entries(room)).toEqual([]);
      tick(150);
      store.refuse("refused");
      expect(store.entries(room)[0].value).toEqual(bytes(1));
      tick(200);
      expect(sent.length).toBe(1);
      store.write(room, undefined, label, "drop");
      tick(300);
      expect(sent.length).toBe(1);
      store.commit("drop");
      tick(400);
      expect(sent[1]).toEqual({ kind: "present", room, subId: 1, label });
    });
    it("settles overlapping predictions without republishing superseded writes", () => {
      const { store, sent, tick } = setup();
      store.write(room, bytes(1), label, "a");
      store.write(room, bytes(2), label, "b");
      store.commit("a");
      tick(0);
      expect(sent).toEqual([]);
      expect(store.entries(room)[0].value).toEqual(bytes(2));
      store.refuse("b");
      tick(100);
      expect(sent[0].value).toEqual(bytes(1));
      store.write(room, bytes(3), label, "c");
      store.write(room, bytes(4), label, "d");
      store.commit("d");
      store.commit("c");
      tick(200);
      expect(sent[1].value).toEqual(bytes(4));
      store.write(room, bytes(5), label, "e");
      store.write(room, bytes(6), label);
      store.refuse("e");
      tick(300);
      expect(sent[2].value).toEqual(bytes(6));
    });
    it("distinguishes peers of the same principal and keeps only own while offline", () => {
      const { store, sent, tick, delta } = setup();
      store.write(room, bytes(1), label);
      tick(0);
      delta([peer(1n, 2), peer(2n, 3)]);
      expect(store.entries(room).map((e) => e.own)).toEqual([
        true,
        false,
        false,
      ]);
      delta([peer(2n, 4)], [1n]);
      expect(store.entries(room)[1]).toEqual({ ...peer(2n, 4), own: false });
      store.disconnect();
      delta([peer(3n, 5)]);
      expect(store.entries(room)).toEqual([{
        own: true,
        principal,
        value: bytes(1),
      }]);
      store.write(room, bytes(6), label);
      store.reconnect(limits);
      tick(150);
      expect(sent.length).toBe(1);
      store.replaceSubscription(2, [room]);
      tick(160);
      expect(sent[1]).toEqual({
        kind: "present",
        room,
        subId: 2,
        label,
        value: bytes(6),
      });
    });
    it("shares overlapping windows and republishes defaults after reentry", () => {
      const { store, sent, tick, delta } = setup();
      store.replaceSubscription(1, []);
      store.write(room, bytes(1), label);
      store.replaceSubscription(2, [room]);
      store.replaceSubscription(3, [room]);
      delta([peer(1n, 2)]);
      store.replaceSubscription(2, []);
      expect(store.entries(room).length).toBe(2);
      tick(0);
      expect(sent[0].subId).toBe(3);
      store.replaceSubscription(3, [caret]);
      expect(store.entries(room).length).toBe(1);
      store.replaceSubscription(4, [room]);
      tick(100);
      expect(sent[1].value).toEqual(bytes(1));
    });
    it("handles refusals and type changes without sending stale values", () => {
      const { store, sent, tick, delta } = setup();
      store.write(room, bytes(1), label);
      delta([peer(1n, 2)]);
      store.receive({ kind: "presence", room, status: "notRelayed" });
      expect(store.entries(room).length).toBe(2);
      store.receive({ kind: "presence", room, status: "refused" });
      expect(store.entries(room).length).toBe(1);
      tick(0);
      expect(sent).toEqual([]);
      delta([]);
      tick(100);
      expect(sent.length).toBe(1);
      store.write(room, bytes(2), label, "pending");
      store.resetRoom(room);
      store.commit("pending");
      expect(store.entries(room)).toEqual([]);
      store.write(room, bytes(3), label);
      tick(200);
      expect(sent[1].value).toEqual(bytes(3));
    });
    it("keeps remote deltas within negotiated bounds across messages", () => {
      const { store, delta } = setup();
      store.disconnect();
      store.reconnect({ ...limits, maxRoomEntries: 1 });
      store.replaceSubscription(1, [room]);
      delta([peer(1n, 1)]);
      delta([peer(2n, 2)]);
      delta([{ ...peer(1n, 1), value: bytes(1, 2, 3) }]);
      expect(store.entries(room)).toEqual([{ ...peer(1n, 1), own: false }]);
      delta([peer(2n, 2)], [1n]);
      expect(store.entries(room)).toEqual([{ ...peer(2n, 2), own: false }]);
    });
    it("rechecks a smaller welcome budget before republication", () => {
      const { store, sent, tick } = setup();
      store.write(room, bytes(1, 2), label);
      store.disconnect();
      store.reconnect({ ...limits, maxPresenceBytes: 1 });
      store.replaceSubscription(1, [room]);
      tick(0);
      expect(sent).toEqual([]);
      store.write(room, bytes(3), label);
      tick(100);
      expect(sent[0].value).toEqual(bytes(3));
    });
  });
});
