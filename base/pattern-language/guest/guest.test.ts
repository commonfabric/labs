import { expect } from "@std/expect";

import { afterEach, describe, it } from "@commonfabric/test-support/test";

import {
  connect,
  type GuestOutcome,
  type GuestSource,
  type GuestUpdate,
} from "./mod.ts";
import {
  createGuestTestHost,
  guestTestPrincipal,
  guestTestRow,
} from "./test-host.ts";

/** Contract shared by the fixture and its guest. */
type Board = {
  inputs: { title: string; cards: { text: string }[] };
  verbs: { rename: { name: string } };
  presence: { pointer: number };
  self: { color: string };
  participants: { color: string };
};

describe("guest", () => {
  const cleanup: { close(): void }[] = [];
  afterEach(() => {
    for (const item of cleanup.splice(0)) item.close();
  });

  it("accepts one parent transfer and ignores other senders and extra ports", async () => {
    const host = createGuestTestHost<Board>({ inputs: { title: "parent" } });
    const { port1, port2 } = new MessageChannel();
    cleanup.push(host, port1, port2);
    let removed = 0;
    const source: GuestSource = {
      parent: host.source.parent,
      addEventListener(type, receive) {
        const data = { kind: "guest-port" };
        receive(
          new MessageEvent(type, { data, source: port1, ports: [port2] }),
        );
        receive(
          new MessageEvent(type, {
            data,
            source: this.parent,
            ports: [port1, port2],
          }),
        );
        receive(
          new MessageEvent(type, {
            data: { kind: "other" },
            source: this.parent,
            ports: [port2],
          }),
        );
        expect(removed).toBe(0);
        host.source.addEventListener(type, receive);
      },
      removeEventListener() {
        removed++;
      },
    };
    const guest = await connect<Board>({ source });
    cleanup.push(guest);
    expect(removed).toBe(1);
    expect(guest.inputs.title).toBe("parent");
  });

  it("applies add, remove, move and field edits before notifying listeners", async () => {
    const cards = ["a", "b", "c", "d"].map((text) => guestTestRow({ text }));
    const host = createGuestTestHost<Board>({ collections: { cards } });
    const guest = await host.connect({
      windows: { cards: { cursor: 0, count: 3 } },
    });
    cleanup.push(guest, host);
    const rows = guest.inputs.cards!;
    expect(rows.map((r) => r.text)).toEqual(["a", "b", "c"]);
    expect(guest.more.cards).toBe(true);
    const id = guest.rowId(rows[1]);
    const next = Promise.withResolvers<GuestUpdate>();
    const off = guest.onChange(next.resolve);
    host.update({
      inputs: { title: "edited" },
      patches: {
        cards: {
          more: false,
          edits: [
            { kind: "remove", id: cards[0].id },
            { kind: "move", id, index: 1 },
            { kind: "add", index: 2, row: cards[3] },
            { kind: "change", id, fields: { text: "B" } },
          ],
        },
      },
    });
    expect((await next.promise).patches?.cards.edits.length).toBe(4);
    off();
    expect(rows.map((r) => r.text)).toEqual(["c", "B", "d"]);
    expect(guest.inputs.title).toBe("edited");
    expect(guest.rowId(rows[1])).toBe(id);
    expect(guest.more.cards).toBe(false);
    expect(() => guest.rowId({})).toThrow();
    expect(() => guest.window([], 0, 1)).toThrow();
    const moved = Promise.withResolvers<GuestUpdate>();
    guest.onChange(moved.resolve);
    guest.window(rows, 2, 2);
    await moved.promise;
    expect(guest.inputs.cards).toEqual([{ text: "c" }, { text: "d" }]);
  });

  it("retains one occurrence when paging past a repeated row", async () => {
    const card = guestTestRow({ text: "duplicate" });
    const host = createGuestTestHost<Board>({
      collections: { cards: [card, card] },
    });
    const guest = await host.connect();
    cleanup.push(guest, host);
    const rows = guest.inputs.cards!;
    expect(rows.length).toBe(2);
    const next = Promise.withResolvers<GuestUpdate>();
    guest.onChange(next.resolve);
    guest.window(rows, 1, 1);
    await next.promise;
    expect(rows.length).toBe(1);
    expect(guest.rowId(rows[0])).toBe(card.id);
  });

  it("correlates out-of-order outcomes and closes pending calls", async () => {
    const pending = Promise.withResolvers<GuestOutcome>();
    const host = createGuestTestHost<Board>({
      verbs: {
        rename: ({ name }) => {
          if (name === "wait") return pending.promise;
          if (name === "throw") throw new Error("Failure");
          return { kind: "committed", result: name };
        },
      },
    });
    const guest = await host.connect();
    cleanup.push(guest, host);
    const first = guest.verbs.rename({ name: "wait" });
    expect(await guest.verbs.rename({ name: "ok" })).toEqual({
      kind: "committed",
      result: "ok",
    });
    expect(await guest.verbs.rename({ name: "throw" })).toEqual({
      kind: "fault",
    });
    pending.resolve({ kind: "refused", class: "handler", reason: "name" });
    expect((await first).kind).toBe("refused");
    const last = guest.verbs.rename({ name: "last" });
    guest.close();
    expect(await last).toEqual({ kind: "closed" });
    expect(await guest.verbs.rename({ name: "later" })).toEqual({
      kind: "closed",
    });
  });

  it("updates profiles, room entries, unavailable inputs and theme together", async () => {
    const id = guestTestPrincipal();
    const host = createGuestTestHost<Board>({
      inputs: { title: "visible" },
      self: { id, color: "red" },
      participants: [{ id, role: "owner" }],
      presence: { pointer: [] },
      theme: { mode: "dark" },
    });
    const guest = await host.connect();
    cleanup.push(guest, host);
    expect(guest.self.id).toBe(guest.participants[0].id);
    const room = guest.presence.pointer;
    const change = () =>
      new Promise<GuestUpdate>((resolve) => {
        const off = guest.onChange((event) => {
          off();
          resolve(event);
        });
      });
    const set = change();
    room.set(3);
    await set;
    expect(room.entries).toEqual([{
      number: 1,
      own: true,
      principal: id,
      value: 3,
    }]);
    const cleared = change();
    room.clear();
    await cleared;
    expect(room.entries).toEqual([]);
    const changed = change();
    host.update({
      self: { id, displayName: "Me" },
      participants: [],
      theme: { mode: "light" },
      unavailable: { title: "refused" },
    });
    await changed;
    expect(guest.self.displayName).toBe("Me");
    expect(guest.self.color).toBeUndefined();
    expect(guest.participants).toEqual([]);
    expect(guest.theme.mode).toBe("light");
    expect(guest.unavailable.title).toBe("refused");
    expect(guest.inputs.title).toBeUndefined();
  });

  it("returns cloned asset and blob bytes and releases object URLs on close", async () => {
    const file = { type: "image/png", bytes: Uint8Array.of(1, 2, 3) };
    const host = createGuestTestHost<Board>({
      assets: { "icon.png": file },
      blob: () => file,
    });
    const guest = await host.connect();
    cleanup.push(guest, host);
    expect(guest.assets.list).toEqual([{
      path: "icon.png",
      type: "image/png",
      size: 3,
    }]);
    const bytes = await guest.assets.bytes("icon.png");
    expect(bytes).toEqual(file.bytes);
    expect(bytes).not.toBe(file.bytes);
    expect(await guest.assets.bytes("missing")).toBeUndefined();
    const url = await guest.assets.url({
      blob: "key",
      type: file.type,
      size: 3,
    });
    expect(url).toMatch(/^blob:/);
    expect((await fetch(url!)).headers.get("content-type")).toBe(file.type);
    guest.close();
    await expect(fetch(url!)).rejects.toThrow();
  });
});
