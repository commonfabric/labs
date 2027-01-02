import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  type EventStorage,
  PendingEventsStore,
} from "../host/pending-events.ts";
import { encodeMessage, type EventMessage } from "../protocol/mod.ts";
import { StoreFirst, type StoreFirstOptions } from "./store-first.ts";

/** A sender whose store answers when the test says so. */
function sender(connected = true) {
  const sent: number[] = [];
  const errors: unknown[] = [];
  const writes: PromiseWithResolvers<
    Awaited<ReturnType<StoreFirstOptions["store"]>>
  >[] = [];
  const messages = new StoreFirst({
    store() {
      const write: typeof writes[number] = Promise.withResolvers();
      writes.push(write);
      return write.promise;
    },
    onError: (error) => errors.push(error),
    transmit(bytes) {
      if (connected) sent.push(bytes[0]);
      return connected;
    },
  });
  return {
    sent,
    errors,
    messages,
    event: (id: number) => messages.send(Uint8Array.of(id), true),
    other: (id: number) => messages.send(Uint8Array.of(id), false),
    open() {
      connected = true;
      messages.opened();
    },
    /** Answers write `n` and waits until the sender has seen it. */
    async stored(n: number, error?: Error) {
      writes[n].resolve(error ? { saved: false, error } : { saved: true });
      await writes[n].promise;
    },
  };
}

describe("StoreFirst", () => {
  it("sends a message at once while no event is being stored", async () => {
    const { sent, event, other, stored } = sender();
    expect(other(1)).toBe(true);
    expect(sent).toEqual([1]);
    event(2);
    await stored(0);
    other(3);
    expect(sent).toEqual([1, 2, 3]);
  });

  it("holds an event and the messages after it until it is stored", async () => {
    const { sent, errors, event, other, stored } = sender();
    expect(event(1)).toBe(true);
    expect(other(2)).toBe(true);
    expect(sent).toEqual([]);
    await stored(0);
    expect(sent).toEqual([1, 2]);
    expect(errors).toEqual([]);
  });

  it("keeps the order of two events when the first is stored first", async () => {
    const { sent, event, other, stored } = sender();
    event(1);
    other(2);
    event(3);
    await stored(0);
    expect(sent).toEqual([]);
    await stored(1);
    expect(sent).toEqual([1, 2, 3]);
  });

  it("reports a failure to store and sends the messages", async () => {
    const { sent, errors, event, other, stored } = sender();
    const error = new Error("No store");
    event(1);
    other(2);
    await stored(0, error);
    expect(errors).toEqual([error]);
    expect(sent).toEqual([1, 2]);
  });

  it("waits for both the store and the connection", async () => {
    const early = sender(false);
    early.other(1);
    early.event(2);
    early.open();
    expect(early.sent).toEqual([]);
    await early.stored(0);
    expect(early.sent).toEqual([1, 2]);

    const late = sender(false);
    late.other(1);
    late.event(2);
    await late.stored(0);
    late.other(3);
    expect(late.sent).toEqual([]);
    late.open();
    expect(late.sent).toEqual([1, 2, 3]);
  });

  it("stores an event also when no more messages can wait", async () => {
    const { sent, event, other, stored } = sender();
    event(0);
    for (let id = 1; id < 256; id++) expect(other(id)).toBe(true);
    expect(other(1)).toBe(false);
    expect(event(1)).toBe(false);
    await stored(0);
    expect(sent).toEqual([]);
    await stored(1);
    expect(sent).toEqual(Array.from({ length: 256 }, (_, id) => id));
  });

  it("forgets what waits when the session ends, and sends what follows", async () => {
    const { sent, messages, event, other, stored } = sender();
    event(1);
    other(2);
    messages.drop();
    other(3);
    event(1);
    await stored(0);
    expect(sent).toEqual([]);
    await stored(1);
    expect(sent).toEqual([3, 1]);
  });

  it("sends what waits when the page closes before the store answers", async () => {
    const { sent, messages, event, other, stored } = sender();
    event(1);
    other(2);
    const closed = messages.close();
    other(3);
    expect(sent).toEqual([1, 2, 3]);
    await stored(0);
    await closed;
    expect(sent).toEqual([1, 2, 3]);
  });

  describe("an event whose message is replaced", () => {
    const first: EventMessage = {
      kind: "event",
      clientEventId: "01",
      space: "aa",
      instance: "ab",
      handler: 0,
      createdAtMs: 123,
      arguments: Uint8Array.of(1),
      sessionValues: Uint8Array.of(2),
      dependencies: [],
    };
    const stated = { ...first, sessionValues: Uint8Array.of(3) };

    /** A page that has sent `first` and then replaces it by `stated`. */
    async function replaced() {
      let stored: Uint8Array[] = [];
      let gate = Promise.resolve();
      const disk: EventStorage = {
        read: () => undefined,
        async write(_key, records) {
          await gate;
          stored = (records ?? []).map(({ bytes }) => bytes);
        },
        update() {},
      };
      const events = new PendingEventsStore("server", "actor", "tab", disk);
      /** Each message with what the store held when it went out. */
      const sent: { bytes: Uint8Array; stored: Uint8Array[] }[] = [];
      let went = Promise.withResolvers<void>();
      const messages = new StoreFirst({
        store: () => events.persist(),
        onError(error) {
          throw error;
        },
        transmit(bytes) {
          sent.push({ bytes, stored });
          went.resolve();
          return true;
        },
      });
      events.track(first, "Save");
      messages.send(encodeMessage(first), true);
      await went.promise;
      went = Promise.withResolvers();
      const write = Promise.withResolvers<void>();
      gate = write.promise;
      events.restate(stated);
      messages.store();
      return {
        sent,
        messages,
        write,
        stored: () => stored,
        next: went.promise,
      };
    }

    it("goes out only after its new message is stored", async () => {
      const { sent, messages, write, next } = await replaced();
      const before = encodeMessage(first);
      const after = encodeMessage(stated);
      expect(sent).toEqual([{ bytes: before, stored: [before] }]);
      messages.send(after, true);
      expect(sent.length).toBe(1);
      write.resolve();
      await next;
      expect(sent.slice(1)).toEqual([{ bytes: after, stored: [after] }]);
    });

    it("is stored before a page has closed that does not send it", async () => {
      const { sent, messages, write, stored } = await replaced();
      let closed = false;
      const closing = messages.close().then(() => closed = true);
      expect(stored()).toEqual([encodeMessage(first)]);
      expect(closed).toBe(false);
      write.resolve();
      await closing;
      expect(stored()).toEqual([encodeMessage(stated)]);
      expect(sent.length).toBe(1);
    });
  });
});
